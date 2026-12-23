// Copyright (C) 2025  Braiins Systems s.r.o.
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

//! Compositor state management combining Smithay handlers with deck_widget protocol.

use std::collections::HashMap;

use super::lifecycle_emitter::LifecycleEmitter;
use super::output_damage::{OutputDamage, SurfaceDamage};
use super::protocol::{
    DeckWidgetHandler, DeckWidgetProtocolState, WidgetManagerUserData, WidgetSurfaceUserData,
};
use super::settings::{SettingsState, caps_for_profile};
use super::widget_tracker::{LifecycleState, WidgetTracker};
use crate::compositor::layer_surface::{
    LayerEntry, LayerRenderItem, region_covers, replace_buffer,
};
use bmc::compositor::InstanceId;
use bmc_widget_protocol::server::{
    deck_widget_manager_v3::DeckWidgetManagerV3, deck_widget_surface_v2::DeckWidgetSurfaceV2,
};
use deck_screen_edge_v1::server::deck_screen_edge_manager_v1::Border;
use smithay::{
    backend::allocator::{Buffer, Format, Fourcc, Modifier, dmabuf::Dmabuf},
    delegate_compositor, delegate_data_device, delegate_dmabuf, delegate_image_capture_source,
    delegate_image_copy_capture, delegate_layer_shell, delegate_output,
    delegate_output_capture_source, delegate_seat, delegate_shm, delegate_xdg_shell,
    input::{Seat, SeatHandler, SeatState, pointer::CursorImageStatus, touch::TouchHandle},
    output::{Mode as OutputMode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::{
        self as wl, Client, Display, DisplayHandle, Resource,
        backend::{ClientData, ClientId, DisconnectReason, ObjectId},
        protocol::{
            wl_buffer::WlBuffer, wl_callback::WlCallback, wl_output::WlOutput, wl_seat::WlSeat,
            wl_shm, wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Rectangle, Serial, Size},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler,
            CompositorState as SmithayCompositorState, SurfaceAttributes, with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
            OutputCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, Frame, ImageCopyCaptureHandler, ImageCopyCaptureState, Session,
            SessionRef,
        },
        output::OutputHandler,
        selection::{
            SelectionHandler,
            data_device::{DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler},
        },
        shell::{
            wlr_layer::{
                Layer, LayerSurface, LayerSurfaceCachedState, WlrLayerShellHandler,
                WlrLayerShellState,
            },
            xdg::{PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState},
        },
        shm::{ShmHandler, ShmState},
    },
};
use std::num::NonZeroU64;
use std::time::{Duration, Instant};

/// Send `wl_buffer.release` for every buffer the compositor still holds for
/// `instance_id` and queue its textures for eviction. Returns the clients
/// that received a release so the caller can flush them. A free function
/// over the buffer fields rather than a `CompositorState` method because
/// lifecycle emission calls it while `deck_widget_state` is mutably
/// borrowed from the same struct.
pub fn release_widget_buffers(
    widget_buffers: &mut Vec<(WlBuffer, InstanceId)>,
    invalidated_buffers: &mut Vec<ObjectId>,
    instance_id: &InstanceId,
) -> Vec<ClientId> {
    let removed: Vec<_> = widget_buffers
        .extract_if(.., |(_, id)| id == instance_id)
        .collect();

    let mut clients = Vec::new();
    for (buffer, _) in removed {
        tracing::debug!("Releasing off-screen buffer for dormant widget {instance_id}");
        invalidated_buffers.push(buffer.id());
        buffer.release();
        if let Some(client_id) = buffer.client().map(|client| client.id())
            && !clients.contains(&client_id)
        {
            clients.push(client_id);
        }
    }
    clients
}

fn remove_destroyed_widget_buffers<T>(
    widget_buffers: &mut Vec<(T, InstanceId)>,
    destroyed_id: &ObjectId,
    buffer_id: impl Fn(&T) -> ObjectId,
) -> Vec<InstanceId> {
    let mut removed = Vec::new();
    widget_buffers.retain(|(buffer, instance_id)| {
        if buffer_id(buffer) == *destroyed_id {
            removed.push(instance_id.clone());
            false
        } else {
            true
        }
    });
    removed
}

#[expect(clippy::struct_field_names)]
pub struct CompositorState {
    display_handle: DisplayHandle,
    pub compositor_state: SmithayCompositorState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    _dmabuf_global: DmabufGlobal,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    /// Tracked wlr-layer-shell surfaces, drawn above the scene.
    pub layer_surfaces: Vec<crate::compositor::layer_surface::LayerEntry>,
    pub screen_edge_sessions: Vec<crate::compositor::screen_edge::ScreenEdgeSession>,
    pub settings: crate::compositor::settings::SettingsState,
    pub wifi_setup: crate::compositor::wifi_setup::WifiSetupState,
    pub alarm_management: crate::compositor::alarm_management::AlarmManagementState,
    pub scene_management: crate::compositor::scene_management::SceneManagementState,
    pub alarm: crate::compositor::alarm::AlarmState,
    pub localization: crate::compositor::localization::LocalizationState,
    pub upgrade: crate::compositor::upgrade::UpgradeState,
    pub device_info: crate::compositor::device_info::DeviceInfoState,
    pub platform: crate::compositor::platform::PlatformState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub deck_widget_state: DeckWidgetProtocolState,
    pub output_capture_source_state: OutputCaptureSourceState,
    pub image_copy_capture_state: ImageCopyCaptureState,
    pub capture_sessions: Vec<Session>,
    /// Logical display size (after rotation, used for widget layout).
    pub width: u32,
    pub height: u32,
    /// Physical framebuffer size (before rotation, used for capture).
    pub physical_width: u32,
    pub physical_height: u32,
    pub widget_buffers: Vec<(WlBuffer, InstanceId)>,
    pub pending_frame_callbacks: Vec<PendingFrameCallback>,
    pub pending_layer_frame_callbacks: Vec<WlCallback>,

    pub widgets: WidgetTracker,

    /// Tracks the last-emitted lifecycle state per widget to compute
    /// release/acquire batches on scene changes.
    pub lifecycle: LifecycleEmitter,

    /// Per-widget commit sequence and callback pacing state.
    widget_frame_clocks: std::collections::HashMap<InstanceId, WidgetFrameClockState>,

    /// Touch handle for sending wl_touch events to widget surfaces.
    pub touch_handle: TouchHandle<Self>,

    /// Render surfaces indexed by widget instance_id (populated during surface commit).
    pub render_surfaces: HashMap<InstanceId, WlSurface>,

    /// Buffer IDs that have been destroyed and need texture cache invalidation.
    pub invalidated_buffers: Vec<ObjectId>,

    /// Buffer IDs that were newly committed and need texture reimport.
    /// Populated in the commit handler, drained by the renderer.
    pub dirty_buffers: Vec<ObjectId>,

    /// Capture frames waiting to be fulfilled after the next render pass.
    pub pending_capture_frames: Vec<Frame>,

    /// Whether image-copy capture is currently usable on this renderer.
    /// Disabled permanently after a fatal readback failure so capture clients
    /// fail cleanly instead of poisoning normal rendering.
    pub capture_enabled: bool,

    output_damage: OutputDamage,
}

#[derive(Debug)]
pub struct PendingFrameCallback {
    pub callback: WlCallback,
    /// Unknown surfaces remain deferred because they cannot be associated
    /// with presented widget content.
    pub instance_id: Option<InstanceId>,
    /// Commit sequence captured when the callback was requested.
    pub generation: Option<NonZeroU64>,
}

/// Per-widget bookkeeping for the frame-callback delivery path.
///
/// - `latest_generation` advances on every widget commit (new content
///   published). `None` means the widget has never committed.
/// - `last_presented_generation` advances only at the fire site in
///   [`CompositorState::send_frame_callbacks_for_presented_widgets`],
///   so a callback deferred by the rate cap stays eligible on the
///   next tick rather than being dropped from eligibility. `None` means
///   no callback has ever fired for this widget.
/// - `last_callback_fired_at` drives the per-widget rate cap.
///   `None` means "never fired yet" — the first callback fires without
///   waiting.
/// - `rendered_generation` is `latest_generation` as of the last render.
///
/// `NonZeroU64` rather than `u64` makes the "never happened" state a
/// type-level property (`None`) rather than an opaque `0` sentinel, and
/// niche optimisation keeps the fields the same size as bare `u64`.
#[derive(Debug, Default, Clone, Copy)]
struct WidgetFrameClockState {
    latest_generation: Option<NonZeroU64>,
    last_presented_generation: Option<NonZeroU64>,
    last_callback_fired_at: Option<Instant>,
    rendered_generation: Option<NonZeroU64>,
}

/// Which of a widget's commits a frame callback may answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallbacksUpTo {
    LatestCommit,
    /// Only commits made before the last render: one made while a flip was pending
    /// reaches the panel one flip later, and is called back then.
    LastRender,
}

fn should_complete_frame_callback(
    instance_id: Option<&InstanceId>,
    generation: Option<NonZeroU64>,
    eligible_generations: &std::collections::HashMap<InstanceId, NonZeroU64>,
) -> bool {
    let (Some(instance_id), Some(generation)) = (instance_id, generation) else {
        return false;
    };
    eligible_generations
        .get(instance_id)
        .is_some_and(|eligible_generation| generation <= *eligible_generation)
}

/// Advertise the `deck_*` protocols, those a product lacks the hardware for left out.
fn advertise_deck_globals(display: &DisplayHandle, profile: &bmc_platform::HardwareProfile) {
    super::protocol::create_global::<CompositorState>(display);
    super::screen_edge::create_global(display);
    super::alarm::create_global(display);
    super::alarm_management::create_global(display, profile);
    super::scene_management::create_global(display, profile);
    super::upgrade::create_global(display);
    super::settings::create_global(display);
    super::device_info::create_global(display);
    super::platform::create_global(display);
    super::localization::create_global(display);
    super::wifi_setup::create_global(display, profile);
}

impl CompositorState {
    pub fn deactivate_retained_widget(&mut self, key: bmc::compositor::WidgetInstanceKey) -> bool {
        let instance_id = key.to_string();
        let Some(detached) = self.deck_widget_state.deactivate_widget(key) else {
            return false;
        };
        self.lifecycle.forget(&instance_id);
        self.drop_widget_render_state(&instance_id);
        if let Some(client_id) = detached.client_id {
            self.display_handle
                .backend_handle()
                .kill_client(client_id, DisconnectReason::ConnectionClosed);
        }
        true
    }

    pub fn unregister_retained_widget(&mut self, key: bmc::compositor::WidgetInstanceKey) -> bool {
        let instance_id = key.to_string();
        let Some(detached) = self.deck_widget_state.unregister_retained_widget(key) else {
            return false;
        };
        self.drop_widget_render_state(&instance_id);
        self.lifecycle.forget(&instance_id);
        if let Some(client_id) = detached.client_id {
            self.display_handle
                .backend_handle()
                .kill_client(client_id, DisconnectReason::ConnectionClosed);
        }
        true
    }

    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "compositor construction threads display geometry, seat, and the hardware profile"
    )]
    pub fn new(
        display: &Display<Self>,
        width: u32,
        height: u32,
        physical_width: u32,
        physical_height: u32,
        refresh_mhz: i32,
        seat_name: &str,
        profile: &bmc_platform::HardwareProfile,
    ) -> Self {
        let display_handle = display.handle();

        let compositor_state = SmithayCompositorState::new::<Self>(&display_handle);
        let shm_state = ShmState::new::<Self>(&display_handle, vec![]);

        // Vivante-tiled lets the GC400 sample client buffers directly instead
        // of allocating a full-size tiled shadow copy per linear import.
        // No YUV format here: Mesa 26.2 imports it through the NV12 RS tiler,
        // whose configuration and RS kick a command-stream flush can split apart.
        // With concurrent GPU clients, the kick can then run
        // on another process's state and fault the MMU.
        let dmabuf_formats = [
            Format {
                code: Fourcc::Xrgb8888,
                modifier: Modifier::Vivante_tiled,
            },
            Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::Vivante_tiled,
            },
            Format {
                code: Fourcc::Xrgb8888,
                modifier: Modifier::Linear,
            },
            Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::Linear,
            },
        ];
        let mut dmabuf_state = DmabufState::new();
        let dmabuf_global = dmabuf_state.create_global::<Self>(&display_handle, dmabuf_formats);

        let xdg_shell_state = XdgShellState::new::<Self>(&display_handle);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&display_handle);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&display_handle);

        let mut seat = seat_state.new_wl_seat(&display_handle, seat_name);
        let touch_handle = seat.add_touch();

        let deck_widget_state = DeckWidgetProtocolState::new();
        advertise_deck_globals(&display_handle, profile);

        // Advertise the display as a wl_output so capture clients can reference it.
        let output = Output::new(
            "DRM-1".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Braiins".into(),
                model: "Deck".into(),
                serial_number: String::new(),
            },
        );
        #[expect(clippy::cast_possible_wrap, reason = "display dimensions fit in i32")]
        let output_mode = OutputMode {
            size: (physical_width as i32, physical_height as i32).into(),
            refresh: refresh_mhz,
        };
        output.set_preferred(output_mode);
        output.change_current_state(Some(output_mode), None, None, None);
        output.create_global::<Self>(&display_handle);

        let output_capture_source_state = OutputCaptureSourceState::new::<Self>(&display_handle);
        let image_copy_capture_state = ImageCopyCaptureState::new::<Self>(&display_handle);

        Self {
            display_handle,
            compositor_state,
            shm_state,
            dmabuf_state,
            _dmabuf_global: dmabuf_global,
            xdg_shell_state,
            layer_shell_state,
            layer_surfaces: Vec::new(),
            screen_edge_sessions: Vec::new(),
            settings: SettingsState::new(caps_for_profile(profile, &profile.capabilities())),
            wifi_setup: crate::compositor::wifi_setup::WifiSetupState::default(),
            alarm: crate::compositor::alarm::AlarmState::default(),
            alarm_management: crate::compositor::alarm_management::AlarmManagementState::default(),
            scene_management: crate::compositor::scene_management::SceneManagementState::default(),
            localization: crate::compositor::localization::LocalizationState::default(),
            upgrade: crate::compositor::upgrade::UpgradeState::default(),
            device_info: crate::compositor::device_info::DeviceInfoState::default(),
            platform: crate::compositor::platform::PlatformState::new(profile),
            seat_state,
            data_device_state,
            deck_widget_state,
            output_capture_source_state,
            image_copy_capture_state,
            capture_sessions: Vec::new(),
            width,
            height,
            physical_width,
            physical_height,
            widget_buffers: Vec::new(),
            pending_frame_callbacks: Vec::new(),
            pending_layer_frame_callbacks: Vec::new(),
            widgets: WidgetTracker::with_screen_width(width)
                .with_seam_overlap(profile.display.seam_overlap_px),
            lifecycle: LifecycleEmitter::new(),
            widget_frame_clocks: std::collections::HashMap::new(),
            touch_handle,
            render_surfaces: HashMap::new(),
            invalidated_buffers: Vec::new(),
            dirty_buffers: Vec::new(),
            pending_capture_frames: Vec::new(),
            capture_enabled: true,
            output_damage: OutputDamage::Full,
        }
    }

    fn advance_widget_frame_generation(&mut self, instance_id: &InstanceId) -> NonZeroU64 {
        let state = self
            .widget_frame_clocks
            .entry(instance_id.clone())
            .or_default();
        // `saturating_add` never wraps to zero; u64 would take ~18.9B years
        // to overflow at 31 Hz per widget, so the pin-at-MAX degenerate is
        // purely academic.
        let next = state
            .latest_generation
            .map_or(NonZeroU64::MIN, |g| g.saturating_add(1));
        state.latest_generation = Some(next);
        next
    }

    pub fn latest_widget_generation(&self, instance_id: &InstanceId) -> Option<NonZeroU64> {
        self.widget_frame_clocks
            .get(instance_id)
            .and_then(|state| state.latest_generation)
    }

    fn queue_frame_callbacks(
        &mut self,
        callbacks: &mut Vec<WlCallback>,
        instance_id: Option<&InstanceId>,
        generation: Option<NonZeroU64>,
    ) {
        let pending_instance_id = instance_id.cloned();

        // Protocol-compliant clients wait for `done` before requesting another
        // frame, so the queue stays at most one deep per widget. Misbehaving or
        // hidden-widget clients can keep requesting frames indefinitely; bound
        // the queue to one pending callback per widget to prevent unbounded
        // growth. Earlier pending callbacks are dropped silently — firing
        // `done` on them would drive an even-faster submission loop for hidden
        // widgets, which is worse than the client's missing event.
        if let Some(id) = pending_instance_id.as_ref() {
            self.pending_frame_callbacks
                .retain(|pending| pending.instance_id.as_ref() != Some(id));
        }

        self.pending_frame_callbacks
            .extend(callbacks.drain(..).map(|callback| PendingFrameCallback {
                callback,
                instance_id: pending_instance_id.clone(),
                generation,
            }));
    }

    /// Hit-test a point against mapped layer surfaces (topmost painted first,
    /// honoring the input region) and then visible widgets in the active scene.
    /// A revealed screen edge blocks widget input at uncovered points.
    /// Returns the surface and its origin in logical coords if one is hit.
    #[must_use]
    pub fn touch_focus_at(&self, x: f64, y: f64) -> Option<(WlSurface, Point<f64, Logical>)> {
        use crate::compositor::layer_surface::{layer_rank, paint_order};

        // Layer pass: topmost painted surface that is mapped, contains the
        // point, and accepts input at that point.
        let mapped: Vec<&crate::compositor::layer_surface::LayerEntry> = self
            .layer_surfaces
            .iter()
            .filter(|e| e.is_mapped())
            .collect();
        let ranks: Vec<u8> = mapped.iter().map(|e| layer_rank(e.layer)).collect();
        for &i in paint_order(&ranks).iter().rev() {
            let entry = mapped[i];
            let Some(g) = entry.last_geometry else {
                continue;
            };
            let gx = f64::from(g.loc.x);
            let gy = f64::from(g.loc.y);
            let gw = f64::from(g.size.w);
            let gh = f64::from(g.size.h);
            if !(x >= gx && x < gx + gw && y >= gy && y < gy + gh) {
                continue;
            }
            let surface = entry.surface.wl_surface();
            if !surface.is_alive() {
                continue;
            }
            // Honor the surface input region: None means whole surface accepts
            // input; an explicit region must contain the surface-local point.
            let local = Point::<f64, Logical>::from((x - gx, y - gy));
            let accepts = with_states(surface, |states| {
                let mut guard = states.cached_state.get::<SurfaceAttributes>();
                match &guard.current().input_region {
                    None => true,
                    Some(region) => region.contains(local.to_i32_round()),
                }
            });
            if accepts {
                return Some((surface.clone(), Point::from((gx, gy))));
            }
            // Region rejects: continue to the next layer surface, then widgets if none match.
        }

        if self.any_screen_edge_revealed() {
            return None;
        }

        let scene = self.widgets.active_scene();

        for widget in &scene.widgets {
            if !widget.visible {
                continue;
            }

            let wx = f64::from(widget.position.x);
            let wy = f64::from(widget.position.y);
            let ww = f64::from(widget.size.width);
            let wh = f64::from(widget.size.height);

            if x >= wx
                && x < wx + ww
                && y >= wy
                && y < wy + wh
                && let Some(surface) = self.render_surfaces.get(&widget.instance_id)
                && surface.is_alive()
            {
                return Some((surface.clone(), Point::from((wx, wy))));
            }
        }

        None
    }

    pub fn drop_widget_render_surface(&mut self, instance_id: &InstanceId) {
        self.render_surfaces.remove(instance_id);
    }

    /// Eagerly invalidates textures on disconnect rather than waiting
    /// for `buffer_destroyed` to fire when the dead client is reaped.
    /// A late `buffer_destroyed` for the same buffer will push a
    /// duplicate id; `invalidate_textures` tolerates duplicates
    /// (a re-invalidate of an already-evicted texture is a no-op).
    pub fn drop_widget_buffers(&mut self, instance_id: &InstanceId) {
        let removed: Vec<_> = self
            .widget_buffers
            .extract_if(.., |(_, id)| id == instance_id)
            .collect();

        for (buffer, _) in removed {
            self.invalidated_buffers.push(buffer.id());
        }
    }

    fn widget_has_buffer(&self, instance_id: &InstanceId) -> bool {
        self.widget_buffers
            .iter()
            .any(|(_buffer, existing_id)| existing_id == instance_id)
    }

    fn eligible_callback_generations(
        &self,
        up_to: CallbacksUpTo,
    ) -> std::collections::HashMap<InstanceId, NonZeroU64> {
        let visible_widgets = self.widgets.presented_widget_ids();
        let mut eligible = std::collections::HashMap::new();

        for (_buffer, instance_id) in &self.widget_buffers {
            if !visible_widgets.contains(instance_id) {
                continue;
            }

            let Some(state) = self.widget_frame_clocks.get(instance_id) else {
                continue;
            };

            let answerable = match up_to {
                CallbacksUpTo::LatestCommit => state.latest_generation,
                CallbacksUpTo::LastRender => state.rendered_generation,
            };
            if let Some(answerable) = answerable
                && state.last_presented_generation < Some(answerable)
            {
                eligible.insert(instance_id.clone(), answerable);
            }
        }

        for instance_id in visible_widgets {
            let Some(state) = self.widget_frame_clocks.get(&instance_id) else {
                continue;
            };

            // Bootstrap visible widgets that still wait for their first frame
            // callback and have not attached a buffer yet.
            if state.last_presented_generation.is_none()
                && !self.widget_has_buffer(&instance_id)
                && let Some(latest) = state.latest_generation
            {
                eligible.insert(instance_id, latest);
            }
        }

        eligible
    }

    /// `min_interval` defers a widget's callback until that long after its previous one.
    pub fn send_frame_callbacks_for_presented_widgets(
        &mut self,
        time: u32,
        min_interval: Option<Duration>,
        up_to: CallbacksUpTo,
    ) {
        let eligible_generations = self.eligible_callback_generations(up_to);
        let pending_callbacks = std::mem::take(&mut self.pending_frame_callbacks);
        let mut deferred = Vec::with_capacity(pending_callbacks.len());
        let now = Instant::now();

        for pending in pending_callbacks {
            if !should_complete_frame_callback(
                pending.instance_id.as_ref(),
                pending.generation,
                &eligible_generations,
            ) {
                deferred.push(pending);
                continue;
            }

            if let Some(min_interval) = min_interval
                && let Some(id) = pending.instance_id.as_ref()
                && let Some(state) = self.widget_frame_clocks.get(id)
                && let Some(last) = state.last_callback_fired_at
                && now.saturating_duration_since(last) < min_interval
            {
                deferred.push(pending);
                continue;
            }

            if let Some(id) = pending.instance_id.as_ref()
                && let Some(state) = self.widget_frame_clocks.get_mut(id)
            {
                state.last_callback_fired_at = Some(now);
                if let Some(pending_gen) = pending.generation
                    && state
                        .last_presented_generation
                        .is_none_or(|p| pending_gen > p)
                {
                    state.last_presented_generation = Some(pending_gen);
                }
            }

            pending.callback.done(time);
        }

        self.pending_frame_callbacks = deferred;
    }

    pub fn send_layer_frame_callbacks(&mut self, time: u32) {
        for callback in self.pending_layer_frame_callbacks.drain(..) {
            callback.done(time);
        }
    }

    pub fn drop_widget_callback_state(&mut self, instance_id: &InstanceId) {
        self.widget_frame_clocks.remove(instance_id);
        self.pending_frame_callbacks
            .retain(|pending| pending.instance_id.as_ref() != Some(instance_id));
    }

    pub fn mark_output_damage(&mut self) {
        self.output_damage.mark_full();
    }

    /// The change the next render has to draw.
    pub fn output_damage(&self) -> &OutputDamage {
        &self.output_damage
    }

    /// Derived from output damage — any pending damage means the next
    /// iteration must render. Collapsing the two flags into one source of
    /// truth removes a class of "marked damage but forgot to flag redraw"
    /// bugs.
    pub fn needs_redraw(&self) -> bool {
        !self.output_damage.is_empty()
    }

    pub fn clear_output_damage(&mut self) {
        self.output_damage.clear();
    }

    pub fn mark_widgets_rendered(&mut self) {
        for state in self.widget_frame_clocks.values_mut() {
            state.rendered_generation = state.latest_generation;
        }
    }

    /// Send the initial `lifecycle` event for a widget that has just
    /// connected and atomically sync the [`LifecycleEmitter`] cache so
    /// the next scene-step does not re-emit the same state.
    ///
    /// Returns the receiving widget's [`ClientId`] so the caller can
    /// scope the subsequent flush, or `None` when the widget has no
    /// attached surface yet (the next scene-step will deliver the
    /// lifecycle as a regular acquire).
    pub fn send_initial_lifecycle(
        &mut self,
        instance_id: &InstanceId,
        state: LifecycleState,
    ) -> Option<ClientId> {
        let client_id = self.deck_widget_state.send_lifecycle(instance_id, state)?;
        self.lifecycle.record_initial(instance_id, state);
        Some(client_id)
    }

    /// Mapped layer surfaces as (buffer, logical destination rect) in paint
    /// order (bottom first). The renderer scales each buffer into the rect,
    /// so visuals always agree with the geometry-sized touch hit-box; a
    /// buffer that actually mismatches the rect is warned about at the
    /// commit boundary (see `LayerEntry::warn_on_buffer_mismatch`).
    #[must_use]
    pub fn layer_render_items(&self) -> Vec<LayerRenderItem> {
        use crate::compositor::layer_surface::{layer_rank, paint_order};
        let mapped: Vec<&crate::compositor::layer_surface::LayerEntry> = self
            .layer_surfaces
            .iter()
            .filter(|e| e.is_mapped())
            .collect();
        let ranks: Vec<u8> = mapped.iter().map(|e| layer_rank(e.layer)).collect();
        paint_order(&ranks)
            .into_iter()
            .filter_map(|i| {
                let e = mapped[i];
                Some(LayerRenderItem {
                    surface: e.surface.wl_surface().id(),
                    buffer: e.buffer.clone()?,
                    geometry: e.last_geometry?,
                })
            })
            .collect()
    }

    /// True when a mapped layer surface above the background covers the whole
    /// output. While such a blocker is up, scene-drag is suppressed and
    /// scene-swipe neighbors are demoted from `Prepared` to `Dormant`.
    #[must_use]
    pub fn fullscreen_blocker_active(&self) -> bool {
        use crate::compositor::layer_surface::is_fullscreen_blocker;
        let output = self.output_size();
        self.layer_surfaces.iter().any(|e| {
            e.is_mapped()
                && e.last_geometry
                    .is_some_and(|g| is_fullscreen_blocker(e.layer, g, output))
        })
    }

    fn output_size(&self) -> Size<i32, Logical> {
        Size::from((
            i32::try_from(self.width).expect("BUG: logical display width fits i32"),
            i32::try_from(self.height).expect("BUG: logical display height fits i32"),
        ))
    }

    /// True when a mapped layer surface covers the whole output
    /// with opaque pixels, so nothing under it can show.
    #[must_use]
    pub fn opaque_layer_covers_output(&self) -> bool {
        let output = Rectangle::from_size(self.output_size());
        self.layer_surfaces.iter().any(|e| {
            e.is_mapped() && e.opaque && e.last_geometry.is_some_and(|g| g.contains_rect(output))
        })
    }

    /// The mapped full-screen overlays *below* the top (`Overlay`) layer covering the scene:
    /// the firing alarm, the startup screen or the firmware blocker, never the settings tray itself,
    /// which lives on `Overlay` and is excluded by the layer-rank filter.
    /// Purely geometric, so a new modal overlay needs no wiring here.
    /// Each is listed by its surface, so a second one mapping over the first can preempt the tray again.
    #[must_use]
    pub fn modal_overlays(&self) -> Vec<ObjectId> {
        use crate::compositor::layer_surface::{is_fullscreen_blocker, layer_rank};
        let output = Size::from((
            i32::try_from(self.width).expect("BUG: logical display width fits i32"),
            i32::try_from(self.height).expect("BUG: logical display height fits i32"),
        ));
        self.layer_surfaces
            .iter()
            .filter(|e| {
                e.is_mapped()
                    && layer_rank(e.layer) < layer_rank(Layer::Overlay)
                    && e.last_geometry
                        .is_some_and(|g| is_fullscreen_blocker(e.layer, g, output))
            })
            .map(|e| e.surface.wl_surface().id())
            .collect()
    }

    /// True when `surface` is tracked as a wlr-layer-shell surface.
    #[must_use]
    pub fn surface_has_layer_role(&self, surface: &WlSurface) -> bool {
        self.layer_surfaces
            .iter()
            .any(|entry| entry.surface.wl_surface() == surface)
    }

    #[must_use]
    pub fn any_screen_edge_revealed(&self) -> bool {
        self.screen_edge_sessions
            .iter()
            .any(|session| session.flags.revealed)
    }

    #[must_use]
    pub fn neighbors_suppressed(&self) -> bool {
        self.fullscreen_blocker_active() || self.any_screen_edge_revealed()
    }

    /// The lifecycle each widget is told,
    /// as [`emitted_lifecycle`] derives it.
    ///
    /// [`emitted_lifecycle`]: crate::compositor::layer_surface::emitted_lifecycle
    #[must_use]
    pub fn emitted_lifecycle_states(&self) -> HashMap<InstanceId, LifecycleState> {
        crate::compositor::layer_surface::emitted_lifecycle(
            self.widgets.lifecycle_states(),
            self.neighbors_suppressed(),
            self.opaque_layer_covers_output(),
        )
    }

    pub fn trigger_screen_edge(&mut self, border: Border) -> bool {
        let mut resource = None;
        for session in &mut self.screen_edge_sessions {
            if session.flags.try_trigger(border) {
                resource = Some(session.resource.clone());
                break;
            }
        }

        let Some(resource) = resource else {
            return false;
        };

        resource.revealed();
        self.mark_output_damage();
        true
    }

    /// Re-arm the screen edge bound to `surface` (if any) when `unmapped`. An
    /// unmap is the hidden resting state, so an overlay that unmaps without
    /// re-arming would otherwise leave `revealed` set and the scene-drag
    /// suppression it drives (`any_screen_edge_revealed`) pinned on.
    fn rearm_screen_edge_on_unmap(&mut self, surface: &WlSurface, unmapped: bool) {
        if !unmapped {
            return;
        }
        if let Some(session) = self
            .screen_edge_sessions
            .iter_mut()
            .find(|session| session.surface == *surface)
        {
            session.flags.rearm();
        }
    }

    /// Handle a commit for a tracked layer surface. Returns `true` if `surface`
    /// is a layer surface (and was handled), `false` otherwise.
    #[expect(
        clippy::too_many_lines,
        reason = "one with_states pass collects what the bookkeeping after it acts on"
    )]
    fn commit_layer_surface(&mut self, surface: &WlSurface) -> bool {
        use crate::compositor::layer_surface::{
            LayerPlacement, layer_commit_effects, layer_geometry, replace_buffer,
        };

        let Some(idx) = self
            .layer_surfaces
            .iter()
            .position(|e| e.surface.wl_surface() == surface)
        else {
            return false;
        };

        let layer_surface = self.layer_surfaces[idx].surface.clone();
        let needs_configure = layer_surface.has_pending_changes();

        // Read placement AND layer from the committed cached state, so a client
        // that changes its layer or anchor is reflected.
        let (placement, layer) = layer_surface.with_cached_state(|s: &LayerSurfaceCachedState| {
            (
                LayerPlacement {
                    size: s.size,
                    anchor: s.anchor,
                    margin: s.margin,
                },
                s.layer,
            )
        });
        let geometry = layer_geometry(&placement, self.output_size());
        let old_layer = self.layer_surfaces[idx].layer;
        let old_geometry = self.layer_surfaces[idx].last_geometry;
        let effects = layer_commit_effects(
            self.layer_surfaces[idx].is_mapped(),
            old_layer,
            old_geometry,
            layer,
            geometry,
        );
        self.layer_surfaces[idx].layer = layer;
        if effects.geometry_changed {
            self.layer_surfaces[idx].last_geometry = Some(geometry);
        }

        if needs_configure {
            layer_surface.with_pending_state(|state| state.size = Some(geometry.size));
            layer_surface.send_configure();
        }

        // Buffer handling. Collect bookkeeping into locals to avoid borrowing
        // self inside the with_states closure.
        let mut release: Option<WlBuffer> = None;
        let mut invalidate: Option<ObjectId> = None;
        let mut dirty: Option<ObjectId> = None;
        let mut had_buffer_change = false;
        let mut had_damage = false;
        let mut buffer_swapped = false;
        let mut unmapped = false;
        let mut drained_callbacks: Vec<WlCallback> = Vec::new();
        let was_opaque = self.layer_surfaces[idx].opaque;
        let mut commit_damage = SurfaceDamage::Whole;

        with_states(surface, |states| {
            let mut guard = states.cached_state.get::<SurfaceAttributes>();
            let attributes = guard.current();

            had_damage = !attributes.damage.is_empty();
            commit_damage = SurfaceDamage::of_commit(&attributes.damage);
            self.layer_surfaces[idx].opaque =
                region_covers(attributes.opaque_region.as_ref(), geometry.size);
            drained_callbacks.append(&mut attributes.frame_callbacks);
            let buffer_scale = attributes.buffer_scale;

            if let Some(assignment) = attributes.buffer.take() {
                had_buffer_change = true;
                let entry = &mut self.layer_surfaces[idx];
                match assignment {
                    BufferAssignment::NewBuffer(buffer) => {
                        entry.warn_on_buffer_mismatch(&buffer, geometry, buffer_scale);
                        let new_id = buffer.id();
                        let (old_buf, old_id) = replace_buffer(
                            &mut entry.buffer,
                            &mut entry.buffer_id,
                            Some((buffer, new_id.clone())),
                        );
                        buffer_swapped = old_buf.is_some();
                        release = old_buf;
                        invalidate = old_id;
                        dirty = Some(new_id);
                        entry.last_geometry = Some(geometry);
                    }
                    BufferAssignment::Removed => {
                        let (old_buf, old_id) =
                            replace_buffer(&mut entry.buffer, &mut entry.buffer_id, None);
                        release = old_buf;
                        invalidate = old_id;
                        unmapped = true;
                        // last_geometry stays so the renderer repaints the vacated region.
                    }
                }
            }
            attributes.damage.clear();
        });

        let had_callbacks = !drained_callbacks.is_empty();
        self.pending_layer_frame_callbacks
            .append(&mut drained_callbacks);

        if let Some(buf) = release {
            buf.release();
        }
        if let Some(id) = invalidate {
            self.invalidated_buffers.push(id);
        }
        if let Some(id) = dirty {
            self.dirty_buffers.push(id);
        }
        let opacity_changed = was_opaque != self.layer_surfaces[idx].opaque;
        let only_pixels_changed = buffer_swapped && !effects.needs_damage && !opacity_changed;
        if only_pixels_changed {
            self.output_damage.mark_layer(&surface.id(), commit_damage);
        } else if had_buffer_change
            || effects.needs_damage
            || opacity_changed
            || had_damage
            || had_callbacks
        {
            self.mark_output_damage();
        }
        self.rearm_screen_edge_on_unmap(surface, unmapped);

        true
    }
}

impl DeckWidgetHandler for CompositorState {
    fn deck_widget_state(&mut self) -> &mut DeckWidgetProtocolState {
        &mut self.deck_widget_state
    }

    fn drop_widget_render_state(&mut self, instance_id: &InstanceId) {
        self.mark_output_damage();
        self.drop_widget_callback_state(instance_id);
        self.drop_widget_render_surface(instance_id);
        self.drop_widget_buffers(instance_id);
    }

    fn forget_widget_lifecycle(&mut self, instance_id: &InstanceId) {
        self.lifecycle.forget(instance_id);
    }
}

impl CompositorHandler for CompositorState {
    fn compositor_state(&mut self) -> &mut SmithayCompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        client
            .get_data::<ClientState>()
            .expect("BUG: client missing ClientState")
            .compositor_state()
    }

    fn commit(&mut self, surface: &WlSurface) {
        if self.commit_layer_surface(surface) {
            return;
        }

        tracing::trace!("Surface committed: {:?}", surface.id());
        let instance_id = self
            .deck_widget_state
            .instance_id_for_surface(surface)
            .cloned();

        // Track render surface → instance_id mapping for wl_touch event routing.
        // Always insert (not or_insert) so reconnecting widgets update the surface.
        if let Some(ref id) = instance_id {
            self.render_surfaces.insert(id.clone(), surface.clone());
        }

        with_states(surface, |states| {
            let mut guard = states.cached_state.get::<SurfaceAttributes>();
            let attributes = guard.current();
            let had_buffer_assignment = attributes.buffer.is_some();
            let had_frame_callbacks = !attributes.frame_callbacks.is_empty();

            let callback_generation = instance_id.as_ref().and_then(|id| {
                if had_buffer_assignment || had_frame_callbacks {
                    Some(self.advance_widget_frame_generation(id))
                } else {
                    None
                }
            });

            self.queue_frame_callbacks(
                &mut attributes.frame_callbacks,
                instance_id.as_ref(),
                callback_generation,
            );

            if let Some(assignment) = attributes.buffer.take() {
                match assignment {
                    BufferAssignment::NewBuffer(buffer) => {
                        if let Some(id) = instance_id.as_ref() {
                            self.output_damage
                                .mark_widget(id, SurfaceDamage::of_commit(&attributes.damage));
                            // Release previous buffer so the client can reuse or
                            // destroy it.  Without this the client allocates a new
                            // buffer every frame and old textures leak.
                            for (old_buf, _) in
                                self.widget_buffers.iter().filter(|(_, eid)| eid == id)
                            {
                                old_buf.release();
                            }
                            self.widget_buffers
                                .retain(|(_, existing_id)| existing_id != id);
                            tracing::trace!(
                                "Buffer attached for widget {} (total buffers: {})",
                                id,
                                self.widget_buffers.len() + 1
                            );
                            self.dirty_buffers.push(buffer.id());
                            self.widget_buffers.push((buffer.clone(), id.clone()));
                        } else {
                            self.mark_output_damage();
                            tracing::debug!("Buffer attached to unknown surface (no instance_id)");
                        }
                    }
                    BufferAssignment::Removed => {
                        if let Some(ref id) = instance_id {
                            self.mark_output_damage();
                            for (old_buf, _) in
                                self.widget_buffers.iter().filter(|(_, eid)| eid == id)
                            {
                                old_buf.release();
                            }
                            self.widget_buffers
                                .retain(|(_, existing_id)| existing_id != id);
                            tracing::debug!("Buffer removed for widget {}", id);
                        }
                    }
                }
            }

            // Frame callbacks without a new buffer mean the client rendered into the one
            // already attached, as Slint widgets do, so nothing says what changed.
            if had_frame_callbacks && !had_buffer_assignment {
                self.mark_output_damage();
            }

            // Drain frame_callbacks and damage to prevent unbounded accumulation.
            // Smithay's merge_into() uses extend() on these fields, so they grow
            // indefinitely if not cleared after processing.
            attributes.damage.clear();
        });
    }
}

impl ShmHandler for CompositorState {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl BufferHandler for CompositorState {
    fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        // Track destroyed buffer for texture cache invalidation.
        let buffer_id = buffer.id();
        self.invalidated_buffers.push(buffer_id.clone());

        // Smithay reports destroyed buffers as no longer usable. If a widget
        // still points at this buffer, drop the render candidate too; otherwise
        // scene transitions keep trying to draw an id whose texture was just
        // evicted.
        let removed_instances =
            remove_destroyed_widget_buffers(&mut self.widget_buffers, &buffer_id, WlBuffer::id);
        if !removed_instances.is_empty() {
            self.dirty_buffers.retain(|id| id != &buffer_id);
        }
        for instance_id in removed_instances {
            self.mark_output_damage();
            tracing::debug!(
                "Dropped destroyed buffer {:?} for widget {}",
                buffer_id,
                instance_id
            );
        }

        // Clear a matching layer entry buffer so the renderer does not try to
        // draw a dead texture.
        let cleared_layer = self
            .layer_surfaces
            .iter_mut()
            .find(|e| e.buffer_id.as_ref() == Some(&buffer_id))
            .map(|entry| {
                entry.buffer = None;
                entry.buffer_id = None;
            })
            .is_some();
        if cleared_layer {
            self.dirty_buffers.retain(|id| id != &buffer_id);
            self.mark_output_damage();
            tracing::debug!("Dropped destroyed buffer {:?} for layer surface", buffer_id);
        }
    }
}

impl DmabufHandler for CompositorState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        tracing::debug!(
            "DMA-BUF imported: {}x{}, format={:?}",
            dmabuf.width(),
            dmabuf.height(),
            dmabuf.format()
        );
        let _ = notifier.successful::<CompositorState>();
    }
}

impl SeatHandler for CompositorState {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _: &Seat<Self>, _: Option<&Self::KeyboardFocus>) {}

    fn cursor_image(&mut self, _: &Seat<Self>, _: CursorImageStatus) {}
}

impl XdgShellHandler for CompositorState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        tracing::info!("New toplevel surface created");
        #[expect(
            clippy::cast_possible_wrap,
            reason = "display dimensions are always small enough"
        )]
        surface.with_pending_state(|state| {
            state.size = Some((self.width as i32, self.height as i32).into());
        });
        surface.send_configure();
    }

    fn new_popup(&mut self, _: PopupSurface, _: PositionerState) {}

    fn grab(&mut self, _: PopupSurface, _: WlSeat, _: Serial) {}

    fn reposition_request(&mut self, _: PopupSurface, _: PositionerState, _: u32) {}
}

impl WlrLayerShellHandler for CompositorState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
        layer: Layer,
        _namespace: String,
    ) {
        self.layer_surfaces.push(LayerEntry::new(surface, layer));
        self.mark_output_damage();
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        if let Some(pos) = self
            .layer_surfaces
            .iter()
            .position(|e| e.surface.wl_surface() == surface.wl_surface())
        {
            let mut entry = self.layer_surfaces.remove(pos);
            let (old_buf, old_id) = replace_buffer(&mut entry.buffer, &mut entry.buffer_id, None);
            if let Some(buf) = old_buf {
                buf.release();
            }
            if let Some(id) = old_id {
                self.invalidated_buffers.push(id);
            }
            self.mark_output_damage();
            let destroyed_surface = surface.wl_surface().clone();
            self.screen_edge_sessions
                .retain(|session| session.surface != destroyed_surface);
        } else {
            tracing::warn!("layer_destroyed for untracked surface");
        }
    }
}

// ---- Image capture protocol handlers ----

impl OutputHandler for CompositorState {
    fn output_bound(&mut self, _: Output, _: WlOutput) {}
}

impl ImageCaptureSourceHandler for CompositorState {}

impl OutputCaptureSourceHandler for CompositorState {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.output_capture_source_state
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing(|| output.downgrade());
    }
}

impl ImageCopyCaptureHandler for CompositorState {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.image_copy_capture_state
    }

    #[expect(clippy::cast_possible_wrap, reason = "display dimensions fit in i32")]
    fn capture_constraints(&mut self, _: &ImageCaptureSource) -> Option<BufferConstraints> {
        if !self.capture_enabled {
            return None;
        }

        Some(BufferConstraints {
            size: Size::from((self.physical_width as i32, self.physical_height as i32)),
            shm: vec![wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888],
            dma: None,
        })
    }

    fn new_session(&mut self, session: Session) {
        if !self.capture_enabled {
            session.stop();
            return;
        }

        #[expect(clippy::cast_possible_wrap, reason = "display dimensions fit in i32")]
        let constraints = BufferConstraints {
            size: Size::from((self.physical_width as i32, self.physical_height as i32)),
            shm: vec![wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888],
            dma: None,
        };
        session.update_constraints(constraints);
        self.capture_sessions.push(session);
    }

    fn frame(&mut self, _: &SessionRef, frame: Frame) {
        if !self.capture_enabled {
            frame.fail(smithay::wayland::image_copy_capture::CaptureFailureReason::Stopped);
            return;
        }

        // Frames are collected here and fulfilled from the last rendered content.
        // Do NOT set needs_redraw — capture is passive, it reads whatever was
        // last rendered without triggering additional render passes.
        self.pending_capture_frames.push(frame);
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture_sessions.retain(|s| s.as_ref() != session);
    }
}

impl SelectionHandler for CompositorState {
    type SelectionUserData = ();
}

impl CompositorState {
    pub fn disable_capture(&mut self) {
        if !self.capture_enabled {
            return;
        }

        self.capture_enabled = false;

        for frame in self.pending_capture_frames.drain(..) {
            frame.fail(smithay::wayland::image_copy_capture::CaptureFailureReason::Stopped);
        }

        self.capture_sessions.clear();
    }
}

impl DataDeviceHandler for CompositorState {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.data_device_state
    }
}

impl WaylandDndGrabHandler for CompositorState {}

#[derive(Debug, Default)]
pub struct ClientState {
    compositor_state: CompositorClientState,
}

impl ClientState {
    pub fn compositor_state(&self) -> &CompositorClientState {
        &self.compositor_state
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

delegate_compositor!(self::CompositorState);
delegate_shm!(self::CompositorState);
delegate_dmabuf!(self::CompositorState);
delegate_seat!(self::CompositorState);
delegate_xdg_shell!(self::CompositorState);
delegate_layer_shell!(self::CompositorState);
delegate_data_device!(self::CompositorState);
delegate_output!(self::CompositorState);
delegate_image_capture_source!(self::CompositorState);
delegate_output_capture_source!(self::CompositorState);
delegate_image_copy_capture!(self::CompositorState);

wl::delegate_global_dispatch!(
    CompositorState: [DeckWidgetManagerV3: ()] => DeckWidgetProtocolState
);
wl::delegate_dispatch!(
    CompositorState: [DeckWidgetManagerV3: WidgetManagerUserData] => DeckWidgetProtocolState
);
wl::delegate_dispatch!(
    CompositorState: [DeckWidgetSurfaceV2: WidgetSurfaceUserData] => DeckWidgetProtocolState
);

/// An `Argb8888` SHM buffer of `width`×`height` for a test client to attach.
#[cfg(test)]
pub(super) fn create_test_shm_buffer<D>(
    shm: &wayland_client::protocol::wl_shm::WlShm,
    qh: &wayland_client::QueueHandle<D>,
    width: u32,
    height: u32,
) -> wayland_client::protocol::wl_buffer::WlBuffer
where
    D: wayland_client::Dispatch<wayland_client::protocol::wl_shm_pool::WlShmPool, ()>
        + wayland_client::Dispatch<wayland_client::protocol::wl_buffer::WlBuffer, ()>
        + 'static,
{
    use std::os::fd::AsFd as _;

    let stride = width * 4;
    let pool_size = stride * height;
    let backing = tempfile::tempfile().expect("BUG: shm backing file should be creatable");
    backing
        .set_len(u64::from(pool_size))
        .expect("BUG: shm backing file should grow to the pool size");
    let pool = shm.create_pool(
        backing.as_fd(),
        i32::try_from(pool_size).expect("BUG: test pool size fits i32"),
        qh,
        (),
    );
    pool.create_buffer(
        0,
        i32::try_from(width).expect("BUG: test width fits i32"),
        i32::try_from(height).expect("BUG: test height fits i32"),
        i32::try_from(stride).expect("BUG: test stride fits i32"),
        wayland_client::protocol::wl_shm::Format::Argb8888,
        qh,
        (),
    )
}

#[cfg(test)]
mod tests {
    use super::{remove_destroyed_widget_buffers, should_complete_frame_callback};
    use std::collections::HashMap;
    use std::num::NonZeroU64;

    use smithay::reexports::wayland_server::backend::ObjectId;

    fn gen_n(n: u64) -> NonZeroU64 {
        NonZeroU64::new(n).expect("BUG: test generation must be non-zero")
    }

    #[test]
    fn unknown_surface_callback_is_never_completed() {
        assert!(!should_complete_frame_callback(
            None,
            Some(gen_n(1)),
            &HashMap::new(),
        ));
    }

    #[test]
    fn presented_generation_completes_equal_or_older_callback() {
        let mut presented = HashMap::new();
        presented.insert(String::from("clock-left"), gen_n(3));

        assert!(should_complete_frame_callback(
            Some(&String::from("clock-left")),
            Some(gen_n(3)),
            &presented,
        ));
        assert!(should_complete_frame_callback(
            Some(&String::from("clock-left")),
            Some(gen_n(2)),
            &presented,
        ));
    }

    #[test]
    fn newer_or_unpresented_widget_callback_is_deferred() {
        let mut eligible_generations = HashMap::new();
        eligible_generations.insert(String::from("clock-left"), gen_n(2));

        assert!(!should_complete_frame_callback(
            Some(&String::from("clock-left")),
            Some(gen_n(3)),
            &eligible_generations,
        ));
        assert!(!should_complete_frame_callback(
            Some(&String::from("clock-right")),
            Some(gen_n(1)),
            &eligible_generations,
        ));
    }

    #[test]
    fn bootstrap_generation_allows_initial_widget_callback() {
        let mut eligible_generations = HashMap::new();
        eligible_generations.insert(String::from("clock-left"), gen_n(1));

        assert!(should_complete_frame_callback(
            Some(&String::from("clock-left")),
            Some(gen_n(1)),
            &eligible_generations,
        ));
    }

    #[test]
    fn destroyed_widget_buffer_is_removed_from_render_set() {
        #[derive(Clone)]
        struct TestBuffer {
            id: ObjectId,
            name: &'static str,
        }

        let destroyed_id = ObjectId::null();
        let survivor_id = ObjectId::null();

        let destroyed_buffer = TestBuffer {
            id: destroyed_id.clone(),
            name: "destroyed",
        };
        let survivor_buffer = TestBuffer {
            id: survivor_id.clone(),
            name: "survivor",
        };

        let mut widget_buffers = vec![
            (destroyed_buffer, String::from("destroyed-instance")),
            (survivor_buffer, String::from("survivor-instance")),
        ];

        let removed = remove_destroyed_widget_buffers(
            &mut widget_buffers,
            &destroyed_id,
            |buffer: &TestBuffer| buffer.id.clone(),
        );

        assert_eq!(removed, vec![String::from("destroyed-instance")]);
        assert_eq!(widget_buffers.len(), 1);
        assert_eq!(widget_buffers[0].0.name, "survivor");
    }
}

#[cfg(test)]
pub(super) mod compositor_protocol_test {
    use std::collections::BTreeMap;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::Arc;

    use bmc::compositor::{
        Position, SceneLayout, Size, WidgetConnectionMode, WidgetInstanceKey, WidgetPlacement,
        WidgetRegistration,
    };
    use bmc_widget_protocol::client::{
        deck_widget_manager_v3::{self, DeckWidgetManagerV3},
        deck_widget_surface_v2::{self, DeckWidgetSurfaceV2},
    };
    use bmc_widget_protocol::{
        CredentialSecrets, Language, SettingUpdate, ViewportShape, WidgetInitialConfig,
    };
    use smithay::reexports::wayland_server::{Display, Resource as _, backend::ClientId};
    use wayland_client::protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
    };
    use wayland_client::{Connection, Dispatch, EventQueue, Proxy as _, QueueHandle, WEnum};

    use super::{CallbacksUpTo, ClientState, CompositorState};
    use crate::compositor::screen_edge::{EdgeFlags, ScreenEdgeSession, ScreenEdgeUserData};
    use deck_screen_edge_v1::server::{
        deck_auto_hide_screen_edge_v1::DeckAutoHideScreenEdgeV1,
        deck_screen_edge_manager_v1::Border,
    };

    #[derive(Default)]
    pub(in crate::compositor) struct TestClient {
        /// The manager version to bind at; 1 unless a test asks for a later one.
        manager_version: Option<u32>,
        compositor: Option<wl_compositor::WlCompositor>,
        shm: Option<wl_shm::WlShm>,
        manager: Option<DeckWidgetManagerV3>,
        files: Option<String>,
        /// `files` and `params`, in arrival order.
        payload_order: Vec<&'static str>,
        params: Option<String>,
        credentials: Option<String>,
        credential_secrets: Option<String>,
        languages: Vec<Option<String>>,
        date_formats: Vec<WEnum<deck_widget_surface_v2::DateFormat>>,
        number_formats: Vec<WEnum<deck_widget_surface_v2::NumberFormat>>,
        configure_done: bool,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for TestClient {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            (): &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                match interface.as_str() {
                    "wl_compositor" => {
                        state.compositor = Some(registry.bind(name, version.min(6), qh, ()));
                    }
                    "wl_shm" => {
                        state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                    }
                    "deck_widget_manager_v3" => {
                        let wanted = state.manager_version.unwrap_or(1);
                        state.manager = Some(registry.bind(name, version.min(wanted), qh, ()));
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<wl_compositor::WlCompositor, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_compositor::WlCompositor,
            _: wl_compositor::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<DeckWidgetManagerV3, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &DeckWidgetManagerV3,
            _: deck_widget_manager_v3::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_surface::WlSurface, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_surface::WlSurface,
            _: wl_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_callback::WlCallback,
            _: wl_callback::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm::WlShm, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm::WlShm,
            _: wl_shm::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm_pool::WlShmPool, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm_pool::WlShmPool,
            _: wl_shm_pool::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_buffer::WlBuffer, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_buffer::WlBuffer,
            _: wl_buffer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<DeckWidgetSurfaceV2, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &DeckWidgetSurfaceV2,
            event: deck_widget_surface_v2::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let read = |fd, size| {
                bmc_widget_protocol::read_json_fd(fd, size)
                    .expect("BUG: a payload fd must hold the JSON its event announced")
            };
            #[expect(
                clippy::wildcard_enum_match_arm,
                reason = "the test client records only the JSON payloads, their order, the language, the date and number formats and configure_done"
            )]
            match event {
                deck_widget_surface_v2::Event::Language { value } => state.languages.push(value),
                deck_widget_surface_v2::Event::Files { fd, size } => {
                    state.payload_order.push("files");
                    state.files = Some(read(fd, size));
                }
                deck_widget_surface_v2::Event::DateFormat { value } => {
                    state.date_formats.push(value);
                }
                deck_widget_surface_v2::Event::NumberFormat { value } => {
                    state.number_formats.push(value);
                }
                deck_widget_surface_v2::Event::Params { fd, size } => {
                    state.payload_order.push("params");
                    state.params = Some(read(fd, size));
                }
                deck_widget_surface_v2::Event::Credentials { fd, size } => {
                    state.credentials = Some(read(fd, size));
                }
                deck_widget_surface_v2::Event::CredentialSecrets { fd, size } => {
                    state.credential_secrets = Some(read(fd, size));
                }
                deck_widget_surface_v2::Event::ConfigureDone => {
                    state.configure_done = true;
                }
                _ => {}
            }
        }
    }

    fn pump(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
        queue: &mut EventQueue<TestClient>,
        client: &mut TestClient,
    ) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        display
            .dispatch_clients(compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        queue
            .blocking_dispatch(client)
            .expect("BUG: keyed factory should produce events for client dispatch");
    }

    fn new_server() -> (Display<CompositorState>, CompositorState) {
        let display = Display::new().expect("BUG: test Wayland display should initialize");
        let compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
        );
        (display, compositor)
    }

    fn connect_client(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
    ) -> (Connection, EventQueue<TestClient>, TestClient, ClientId) {
        connect(display, compositor, TestClient::default())
    }

    fn connect(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        mut client: TestClient,
    ) -> (Connection, EventQueue<TestClient>, TestClient, ClientId) {
        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: Unix socket pair should initialize");
        let server_client = display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client should register with the display");
        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a Wayland connection");
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        pump(display, compositor, &conn, &mut queue, &mut client);
        (conn, queue, client, server_client.id())
    }

    fn request_keyed_surface(
        client: &TestClient,
        qh: &QueueHandle<TestClient>,
        key: String,
    ) -> DeckWidgetSurfaceV2 {
        let wl_compositor = client
            .compositor
            .as_ref()
            .expect("BUG: compositor global should be advertised");
        let manager = client
            .manager
            .as_ref()
            .expect("BUG: keyed manager global should be advertised");
        let surface = wl_compositor.create_surface(qh, ());
        manager.get_widget_surface(key, &surface, qh, ())
    }

    #[test]
    fn revealed_screen_edge_blocks_widget_focus_until_unmap() {
        let (mut display, mut compositor) = new_server();
        let (conn, queue, client, client_id) = connect_client(&mut display, &mut compositor);
        let wl_compositor = client
            .compositor
            .expect("BUG: compositor global must be bound");
        let widget = wl_compositor.create_surface(&queue.handle(), ());
        let tray = wl_compositor.create_surface(&queue.handle(), ());
        conn.flush()
            .expect("BUG: test surfaces must reach the server");
        display
            .dispatch_clients(&mut compositor)
            .expect("BUG: test surfaces must be created");
        let handle = display.handle();
        let widget_id = handle
            .backend_handle()
            .object_for_protocol_id(
                client_id,
                super::WlSurface::interface(),
                widget.id().protocol_id(),
            )
            .expect("BUG: widget must have a server object ID");
        let server_client = handle
            .get_client(widget_id)
            .expect("BUG: test client must be alive");
        let widget = server_client
            .object_from_protocol_id::<super::WlSurface>(&handle, widget.id().protocol_id())
            .expect("BUG: widget surface must exist");
        let tray = server_client
            .object_from_protocol_id::<super::WlSurface>(&handle, tray.id().protocol_id())
            .expect("BUG: tray surface must exist");
        let instance_id = "touch-target".to_owned();
        compositor.widgets.set_active_scene(SceneLayout {
            widgets: vec![WidgetPlacement {
                instance_id: instance_id.clone(),
                position: Position { x: 0, y: 0 },
                size: Size {
                    width: 480,
                    height: 1_280,
                },
                visible: true,
            }],
            ..SceneLayout::default()
        });
        compositor
            .render_surfaces
            .insert(instance_id, widget.clone());
        let edge = server_client
            .create_resource::<DeckAutoHideScreenEdgeV1, _, CompositorState>(
                &handle,
                1,
                ScreenEdgeUserData {
                    surface: tray.clone(),
                },
            )
            .expect("BUG: test screen-edge resource must be created");
        compositor.screen_edge_sessions.push(ScreenEdgeSession {
            resource: edge,
            surface: tray.clone(),
            flags: EdgeFlags {
                border: Border::Top,
                armed: true,
                revealed: false,
            },
        });

        assert_eq!(
            compositor
                .touch_focus_at(100.0, 100.0)
                .map(|(surface, _)| surface),
            Some(widget.clone())
        );
        assert!(
            compositor.screen_edge_sessions[0]
                .flags
                .try_trigger(Border::Top)
        );
        assert!(
            compositor.touch_focus_at(100.0, 100.0).is_none(),
            "an uncovered point must not activate a widget while the tray is revealed"
        );
        compositor.rearm_screen_edge_on_unmap(&tray, false);
        assert!(
            compositor.touch_focus_at(100.0, 100.0).is_none(),
            "the tray owns input until it actually unmaps"
        );
        compositor.rearm_screen_edge_on_unmap(&tray, true);
        assert_eq!(
            compositor
                .touch_focus_at(100.0, 100.0)
                .map(|(surface, _)| surface),
            Some(widget)
        );
    }

    fn register_keyed_widget(
        compositor: &mut CompositorState,
        key: WidgetInstanceKey,
        initial_config: WidgetInitialConfig,
    ) {
        compositor
            .deck_widget_state
            .register_retained_widget(WidgetRegistration {
                key,
                connection_mode: WidgetConnectionMode::Accepting,
                initial_config,
            });
    }

    fn pump_protocol_error(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
        queue: &mut EventQueue<TestClient>,
        client: &mut TestClient,
    ) -> wayland_client::backend::protocol::ProtocolError {
        conn.flush()
            .expect("BUG: invalid keyed request should reach the server");
        display
            .dispatch_clients(compositor)
            .expect("BUG: rejecting one client must not fail server dispatch");
        display
            .flush_clients()
            .expect("BUG: protocol error should flush to the rejected client");
        assert!(
            queue.blocking_dispatch(client).is_err(),
            "protocol error must terminate the rejected client"
        );
        conn.protocol_error()
            .expect("BUG: rejected client must retain its protocol error")
    }

    fn files_config(files: BTreeMap<String, PathBuf>) -> WidgetInitialConfig {
        WidgetInitialConfig {
            width: 100,
            height: 100,
            viewport_shape: ViewportShape::Rectangular,
            display: bmc_widget_protocol::DisplayInfo::BMC100,
            params: serde_json::Map::new(),
            credentials: serde_json::Map::new(),
            credential_secrets: CredentialSecrets::new(serde_json::Map::new()),
            files,
            token: "files-test".to_owned(),
        }
    }

    fn one_file() -> BTreeMap<String, PathBuf> {
        let id = "a".repeat(64);
        let path = PathBuf::from(format!("/mnt/data/bmc/uploads/{id}"));
        BTreeMap::from([(id, path)])
    }

    /// A keyed widget whose surface is bound at `version`, past its initial batch.
    fn connect_keyed(
        version: u32,
        config: WidgetInitialConfig,
    ) -> (
        Display<CompositorState>,
        CompositorState,
        Connection,
        EventQueue<TestClient>,
        TestClient,
        WidgetInstanceKey,
    ) {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        register_keyed_widget(&mut compositor, key, config);
        let client = TestClient {
            manager_version: Some(version),
            ..TestClient::default()
        };
        let (conn, mut queue, mut client, _) = connect(&mut display, &mut compositor, client);
        let surface = request_keyed_surface(&client, &queue.handle(), key.to_string());
        assert_eq!(surface.version(), version);
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        (display, compositor, conn, queue, client, key)
    }

    #[test]
    fn only_a_v3_surface_receives_each_id_mapped_to_its_stored_file() {
        for (manager_version, order, files) in [
            (2, vec!["params"], None),
            (3, vec!["files", "params"], Some(one_file())),
        ] {
            let (_display, _compositor, conn, _queue, client, _) =
                connect_keyed(manager_version, files_config(one_file()));

            let received = client.files.as_deref().map(|json| {
                serde_json::from_str::<BTreeMap<String, PathBuf>>(json)
                    .expect("BUG: the files payload must be an id-to-path object")
            });
            assert!(conn.protocol_error().is_none(), "v{manager_version}");
            assert_eq!(
                (client.payload_order, received),
                (order, files),
                "v{manager_version}"
            );
        }
    }

    #[test]
    fn a_params_update_resends_files_only_when_the_set_changed() {
        let (mut display, mut compositor, conn, mut queue, mut client, key) =
            connect_keyed(3, files_config(BTreeMap::new()));
        let qh = queue.handle();
        client.payload_order.clear();

        for _ in 0..2 {
            compositor.deck_widget_state.update_widget_params(
                key,
                serde_json::Map::new(),
                one_file(),
            );
            conn.display().sync(&qh, ());
            pump(
                &mut display,
                &mut compositor,
                &conn,
                &mut queue,
                &mut client,
            );
        }

        assert_eq!(
            client.payload_order,
            ["files", "params", "params"],
            "a changed set precedes its params; an unchanged one is not resent"
        );
    }

    /// What a surface bound at `manager_version` hears of `replayed`,
    /// sent before it binds, and of `live`, sent after.
    fn heard_at(
        manager_version: u32,
        replayed: &[SettingUpdate],
        live: &[SettingUpdate],
    ) -> TestClient {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        register_keyed_widget(
            &mut compositor,
            key,
            WidgetInitialConfig {
                width: 100,
                height: 100,
                viewport_shape: ViewportShape::Rectangular,
                display: bmc_widget_protocol::DisplayInfo::BMC100,
                params: serde_json::Map::new(),
                credentials: serde_json::Map::new(),
                credential_secrets: CredentialSecrets::new(serde_json::Map::new()),
                files: BTreeMap::new(),
                token: "settings-test".to_owned(),
            },
        );
        for setting in replayed {
            compositor.deck_widget_state.broadcast_setting(setting);
        }

        let client = TestClient {
            manager_version: Some(manager_version),
            ..TestClient::default()
        };
        let (conn, mut queue, mut client, _) = connect(&mut display, &mut compositor, client);
        let qh = queue.handle();
        let surface = request_keyed_surface(&client, &qh, key.to_string());
        assert_eq!(surface.version(), manager_version);
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        for setting in live {
            compositor.deck_widget_state.broadcast_setting(setting);
        }
        conn.display().sync(&qh, ());
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert!(conn.protocol_error().is_none(), "v{manager_version}");
        client
    }

    #[test]
    fn a_widget_surface_hears_the_language_from_v2() {
        for (manager_version, heard) in [
            (1, vec![]),
            (2, vec![Some("zh"), None]),
            (4, vec![Some("zh"), None]),
        ] {
            let client = heard_at(
                manager_version,
                &[SettingUpdate::Language(Some(Language::ZH))],
                &[SettingUpdate::Language(None)],
            );
            assert_eq!(
                client
                    .languages
                    .iter()
                    .map(Option::as_deref)
                    .collect::<Vec<_>>(),
                heard,
                "v{manager_version}: replayed, then live"
            );
        }
    }

    #[test]
    fn a_surface_bound_before_follow_hears_the_nearest_fixed_formats_again_on_a_language_change() {
        use deck_widget_surface_v2::{DateFormat as Date, NumberFormat as Number};

        for (manager_version, dates, numbers) in [
            (
                3,
                vec![Date::MDYyyySlash, Date::DdMmYyyySlash],
                vec![Number::CommaGroupDotDecimal, Number::CommaGroupDotDecimal],
            ),
            (4, vec![Date::FollowLanguage], vec![Number::FollowLanguage]),
        ] {
            let client = heard_at(
                manager_version,
                &[
                    SettingUpdate::Language(Some(Language::EN_US)),
                    SettingUpdate::DateFormat(bmc_widget_protocol::DateLayout::FollowLanguage),
                    SettingUpdate::NumberFormat(bmc_widget_protocol::NumberStyle::FollowLanguage),
                ],
                &[SettingUpdate::Language(Some(Language::EN_GB))],
            );
            assert_eq!(
                client.date_formats,
                dates.into_iter().map(WEnum::Value).collect::<Vec<_>>(),
                "v{manager_version}: replayed, then live"
            );
            assert_eq!(
                client.number_formats,
                numbers.into_iter().map(WEnum::Value).collect::<Vec<_>>(),
                "v{manager_version}: replayed, then live"
            );
        }
    }

    #[test]
    fn malformed_key_kills_only_its_client_with_invalid_key() {
        let (mut display, mut compositor) = new_server();
        let (conn, mut queue, mut client, _) = connect_client(&mut display, &mut compositor);
        let qh = queue.handle();
        request_keyed_surface(&client, &qh, "not-a-uuid".to_owned());

        let error = pump_protocol_error(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert_eq!(error.code, deck_widget_manager_v3::Error::InvalidKey as u32);
        assert_eq!(error.object_interface, "deck_widget_manager_v3");

        let (survivor, _, survivor_state, _) = connect_client(&mut display, &mut compositor);
        assert!(survivor.protocol_error().is_none());
        assert_eq!(
            survivor_state
                .manager
                .expect("BUG: server must keep advertising after rejecting one client")
                .version(),
            1
        );
    }

    #[test]
    fn params_far_past_one_wayland_message_arrive_whole() {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        let params: serde_json::Map<String, serde_json::Value> = (0..100)
            .map(|i| (format!("param_{i}"), serde_json::json!("x".repeat(1_000))))
            .collect();
        let params_json = serde_json::Value::Object(params.clone()).to_string();
        assert!(
            params_json.len() > usize::from(u16::MAX),
            "the payload must exceed even the 64 KiB wire-header ceiling"
        );
        register_keyed_widget(&mut compositor, key, config_with_params(params.clone()));

        let (conn, mut queue, mut client, _) = connect_client(&mut display, &mut compositor);
        let qh = queue.handle();
        request_keyed_surface(&client, &qh, key.to_string());
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        assert!(conn.protocol_error().is_none());
        assert!(client.configure_done);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                client
                    .params
                    .as_deref()
                    .expect("BUG: the initial batch must carry params")
            )
            .expect("BUG: params event must contain JSON"),
            serde_json::Value::Object(params)
        );
    }

    fn config_with_params(
        params: serde_json::Map<String, serde_json::Value>,
    ) -> WidgetInitialConfig {
        WidgetInitialConfig {
            width: 100,
            height: 100,
            viewport_shape: ViewportShape::Rectangular,
            display: bmc_widget_protocol::DisplayInfo::BMC100,
            params,
            credentials: serde_json::Map::new(),
            credential_secrets: CredentialSecrets::default(),
            files: BTreeMap::new(),
            token: "payload-test".to_owned(),
        }
    }

    /// A connected keyed widget's `wl_surface`, with the compositor's damage cleared.
    fn connected_widget_surface(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        key: WidgetInstanceKey,
    ) -> (
        Connection,
        EventQueue<TestClient>,
        TestClient,
        wl_surface::WlSurface,
    ) {
        register_keyed_widget(compositor, key, config_with_params(serde_json::Map::new()));
        let (conn, mut queue, mut client, _) = connect_client(display, compositor);
        let qh = queue.handle();
        let surface = client
            .compositor
            .as_ref()
            .expect("BUG: compositor global should be advertised")
            .create_surface(&qh, ());
        client
            .manager
            .as_ref()
            .expect("BUG: keyed manager global should be advertised")
            .get_widget_surface(key.to_string(), &surface, &qh, ());
        pump(display, compositor, &conn, &mut queue, &mut client);
        compositor.clear_output_damage();
        (conn, queue, client, surface)
    }

    pub(in crate::compositor) fn dispatch_server(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
    ) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        display
            .dispatch_clients(compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
    }

    #[test]
    fn a_widget_buffer_commit_owes_only_that_widgets_damage() {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        let (conn, queue, client, surface) =
            connected_widget_surface(&mut display, &mut compositor, key);
        let shm = client
            .shm
            .as_ref()
            .expect("BUG: wl_shm global should be advertised");
        let buffer = super::create_test_shm_buffer(shm, &queue.handle(), 100, 100);

        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(10, 20, 30, 40);
        surface.frame(&queue.handle(), ());
        surface.commit();
        dispatch_server(&mut display, &mut compositor, &conn);

        let damage = compositor.output_damage();
        assert!(
            !damage.is_full(),
            "a widget commit must not redraw everything"
        );
        assert_eq!(
            damage.widget(&key.to_string()),
            Some(&super::SurfaceDamage::Regions(vec![
                smithay::utils::Rectangle::new((10, 20).into(), (30, 40).into())
            ]))
        );
    }

    /// A client rendering into the buffer already attached says nothing about what changed.
    #[test]
    fn a_widget_commit_with_only_a_frame_callback_redraws_everything() {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        let (conn, queue, _client, surface) =
            connected_widget_surface(&mut display, &mut compositor, key);

        surface.frame(&queue.handle(), ());
        surface.commit();
        dispatch_server(&mut display, &mut compositor, &conn);

        assert!(compositor.output_damage().is_full());
    }

    /// Shows the widget alone in the active scene, commits a frame with a callback
    /// and fires that first callback, so the next one falls within any floor.
    pub(in crate::compositor) fn widget_after_its_first_callback(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
    ) -> (
        Connection,
        EventQueue<TestClient>,
        wl_surface::WlSurface,
        wl_buffer::WlBuffer,
    ) {
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        let (conn, queue, client, surface) = connected_widget_surface(display, compositor, key);
        compositor.widgets.set_active_scene(SceneLayout {
            widgets: vec![WidgetPlacement {
                instance_id: key.to_string(),
                position: Position { x: 0, y: 0 },
                size: Size {
                    width: 480,
                    height: 1_280,
                },
                visible: true,
            }],
            ..SceneLayout::default()
        });
        let shm = client
            .shm
            .as_ref()
            .expect("BUG: wl_shm global should be advertised");
        let buffer = super::create_test_shm_buffer(shm, &queue.handle(), 100, 100);
        commit_frame(&surface, &buffer, &queue);
        dispatch_server(display, compositor, &conn);
        compositor.send_frame_callbacks_for_presented_widgets(0, None, CallbacksUpTo::LatestCommit);
        assert!(
            compositor.pending_frame_callbacks.is_empty(),
            "BUG: a widget's first callback fires without waiting"
        );
        (conn, queue, surface, buffer)
    }

    /// Dates every widget's last callback `at`, so a test does not depend on how long it takes.
    pub(in crate::compositor) fn date_last_callbacks(
        compositor: &mut CompositorState,
        at: std::time::Instant,
    ) {
        for clock in compositor.widget_frame_clocks.values_mut() {
            clock.last_callback_fired_at = Some(at);
        }
    }

    pub(in crate::compositor) fn commit_frame(
        surface: &wl_surface::WlSurface,
        buffer: &wl_buffer::WlBuffer,
        queue: &EventQueue<TestClient>,
    ) {
        surface.attach(Some(buffer), 0, 0);
        surface.damage_buffer(0, 0, 100, 100);
        surface.frame(&queue.handle(), ());
        surface.commit();
    }

    #[test]
    fn a_callback_floor_defers_a_widgets_next_callback() {
        let (mut display, mut compositor) = new_server();
        let (conn, queue, surface, buffer) =
            widget_after_its_first_callback(&mut display, &mut compositor);

        commit_frame(&surface, &buffer, &queue);
        dispatch_server(&mut display, &mut compositor, &conn);
        compositor.send_frame_callbacks_for_presented_widgets(
            0,
            Some(std::time::Duration::from_secs(3_600)),
            CallbacksUpTo::LatestCommit,
        );

        assert_eq!(compositor.pending_frame_callbacks.len(), 1);
    }

    #[test]
    fn without_a_callback_floor_every_new_frame_gets_its_callback() {
        let (mut display, mut compositor) = new_server();
        let (conn, queue, surface, buffer) =
            widget_after_its_first_callback(&mut display, &mut compositor);

        commit_frame(&surface, &buffer, &queue);
        dispatch_server(&mut display, &mut compositor, &conn);
        compositor.send_frame_callbacks_for_presented_widgets(0, None, CallbacksUpTo::LatestCommit);

        assert!(compositor.pending_frame_callbacks.is_empty());
    }

    #[test]
    fn unregistered_canonical_key_is_rejected_as_unknown_widget() {
        let (mut display, mut compositor) = new_server();
        let (conn, mut queue, mut client, _) = connect_client(&mut display, &mut compositor);
        let qh = queue.handle();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        request_keyed_surface(&client, &qh, key.to_string());

        let error = pump_protocol_error(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert_eq!(
            error.code,
            deck_widget_manager_v3::Error::UnknownWidget as u32
        );
        assert_eq!(error.object_interface, "deck_widget_manager_v3");
    }

    #[test]
    fn keyed_factory_creates_a_surface_with_initial_credentials() {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        let credentials = serde_json::json!({
            "weather": {"type": "weather-api", "account": "home"}
        });
        let credential_secrets = serde_json::json!({
            "weather": {"fields": {"token": "secret-value"}}
        });
        register_keyed_widget(
            &mut compositor,
            key,
            WidgetInitialConfig {
                width: 100,
                height: 100,
                viewport_shape: ViewportShape::Rectangular,
                display: bmc_widget_protocol::DisplayInfo::BMC100,
                params: serde_json::Map::new(),
                credentials: credentials
                    .as_object()
                    .expect("BUG: credentials fixture must be an object")
                    .clone(),
                credential_secrets: CredentialSecrets::new(
                    credential_secrets
                        .as_object()
                        .expect("BUG: credential secrets fixture must be an object")
                        .clone(),
                ),
                files: BTreeMap::new(),
                token: "keyed-v2-test".to_owned(),
            },
        );

        let (conn, mut queue, mut client, _) = connect_client(&mut display, &mut compositor);
        let qh = queue.handle();
        let manager = client
            .manager
            .clone()
            .expect("BUG: keyed manager global should be advertised");
        assert_eq!(manager.version(), 1);

        let widget_surface = request_keyed_surface(&client, &qh, key.to_string());
        assert_eq!(widget_surface.version(), 1);
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        assert_eq!(
            compositor.deck_widget_state.drain_connected(),
            vec![key.to_string()]
        );
        assert!(client.configure_done);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                client
                    .credentials
                    .as_deref()
                    .expect("BUG: a keyed surface must receive credentials")
            )
            .expect("BUG: credentials event must contain JSON"),
            credentials
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                client
                    .credential_secrets
                    .as_deref()
                    .expect("BUG: a keyed surface must receive credential secrets")
            )
            .expect("BUG: credential secrets event must contain JSON"),
            credential_secrets
        );
    }

    #[test]
    fn keyed_factory_disconnects_a_replaced_client() {
        let (mut display, mut compositor) = new_server();
        let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
        register_keyed_widget(
            &mut compositor,
            key,
            WidgetInitialConfig {
                width: 100,
                height: 100,
                viewport_shape: ViewportShape::Rectangular,
                display: bmc_widget_protocol::DisplayInfo::BMC100,
                params: serde_json::Map::new(),
                credentials: serde_json::Map::new(),
                credential_secrets: CredentialSecrets::default(),
                files: BTreeMap::new(),
                token: "replacement-test".to_owned(),
            },
        );

        let (first_conn, mut first_queue, mut first_client, first_client_id) =
            connect_client(&mut display, &mut compositor);
        let first_qh = first_queue.handle();
        request_keyed_surface(&first_client, &first_qh, key.to_string());
        pump(
            &mut display,
            &mut compositor,
            &first_conn,
            &mut first_queue,
            &mut first_client,
        );

        let (second_conn, mut second_queue, mut second_client, _) =
            connect_client(&mut display, &mut compositor);
        let second_qh = second_queue.handle();
        let second_surface = request_keyed_surface(&second_client, &second_qh, key.to_string());
        second_surface.stop_sound();
        pump(
            &mut display,
            &mut compositor,
            &second_conn,
            &mut second_queue,
            &mut second_client,
        );

        assert!(
            display
                .handle()
                .backend_handle()
                .get_client_data(first_client_id)
                .is_err(),
            "replacing a registration must disconnect its previous client"
        );
        assert!(second_conn.protocol_error().is_none());
        assert_eq!(
            compositor.deck_widget_state.drain_actions(),
            vec![(
                key.to_string(),
                bmc_widget_protocol::ActionPayload::StopSound {}
            )]
        );
    }
}

/// Drives a real in-process Wayland client/server handshake over a
/// `UnixStream::pair()` to lock in the invariant that keeps a callback-only
/// layer-surface commit from starving its own callback: `commit_layer_surface`
/// must mark output damage whenever it drained any queued frame
/// callbacks, even when the commit carried no buffer and no damage, because
/// `send_layer_frame_callbacks` only ever runs after a render.
#[cfg(test)]
mod layer_frame_callback_damage_test {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use smithay::reexports::wayland_server::{Display, Resource as _};
    use wayland_client::protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool,
        wl_surface,
    };
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1, zwlr_layer_surface_v1,
    };

    use super::{ClientState, CompositorState};

    #[derive(Default)]
    struct TestClient {
        compositor: Option<wl_compositor::WlCompositor>,
        shm: Option<wl_shm::WlShm>,
        layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
        configure_count: usize,
        frame_done: bool,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for TestClient {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            (): &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                match interface.as_str() {
                    "wl_compositor" => {
                        state.compositor =
                            Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                                name,
                                version.min(6),
                                qh,
                                (),
                            ));
                    }
                    "wl_shm" => {
                        state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(
                            name,
                            version.min(1),
                            qh,
                            (),
                        ));
                    }
                    "zwlr_layer_shell_v1" => {
                        state.layer_shell = Some(
                            registry.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(
                                name,
                                version.min(4),
                                qh,
                                (),
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<wl_compositor::WlCompositor, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_compositor::WlCompositor,
            _: wl_compositor::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm::WlShm, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm::WlShm,
            _: wl_shm::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm_pool::WlShmPool, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm_pool::WlShmPool,
            _: wl_shm_pool::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_buffer::WlBuffer, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_buffer::WlBuffer,
            _: wl_buffer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_region::WlRegion, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_region::WlRegion,
            _: wl_region::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
            _: zwlr_layer_shell_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_surface::WlSurface, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_surface::WlSurface,
            _: wl_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for TestClient {
        fn event(
            state: &mut Self,
            layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                layer_surface.ack_configure(serial);
                state.configure_count += 1;
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                state.frame_done = true;
            }
        }
    }

    /// Flush the client's queued requests, let the server dispatch and flush
    /// them, then dispatch the server's replies client-side. Only call this
    /// where the preceding requests are guaranteed to produce at least one
    /// server event (a fresh registry, a configure, a frame `done`) —
    /// `blocking_dispatch` really does block if nothing is queued to read.
    fn pump(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
        queue: &mut EventQueue<TestClient>,
        client: &mut TestClient,
    ) {
        pump_server_only(display, compositor, conn);
        queue
            .blocking_dispatch(client)
            .expect("BUG: test client dispatch should succeed once the server has replied");
    }

    /// Flush the client's queued requests and let the server dispatch and
    /// flush them, without a client-side dispatch. Used for requests that are
    /// not expected to produce a reply (binds, acks, the callback-only probe
    /// commit itself).
    fn pump_server_only(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
    ) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        display
            .dispatch_clients(compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
    }

    fn create_shm_buffer(
        client: &TestClient,
        qh: &QueueHandle<TestClient>,
        width: u32,
        height: u32,
    ) -> wl_buffer::WlBuffer {
        let shm = client
            .shm
            .as_ref()
            .expect("BUG: wl_shm global should have been advertised");
        super::create_test_shm_buffer(shm, qh, width, height)
    }

    #[test]
    fn margin_only_layer_commit_does_not_repeat_configure() {
        let mut display: Display<CompositorState> =
            Display::new().expect("BUG: test Wayland display should initialize");
        let mut compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
        );

        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: unix socket pair should be creatable");
        display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client stream should be insertable into a fresh display");

        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a valid connection");
        let mut queue: EventQueue<TestClient> = conn.new_event_queue();
        let qh = queue.handle();
        let mut client = TestClient::default();

        conn.display().get_registry(&qh, ());
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        let compositor_global = client
            .compositor
            .clone()
            .expect("BUG: wl_compositor global should have been advertised");
        let layer_shell = client
            .layer_shell
            .clone()
            .expect("BUG: zwlr_layer_shell_v1 global should have been advertised");
        let surface = compositor_global.create_surface(&qh, ());
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Top,
            "bdk-849-margin-configure-test".to_owned(),
            &qh,
            (),
        );
        let (width, height) = (480, 128);
        layer_surface.set_size(width, height);
        surface.commit();
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert_eq!(client.configure_count, 1);

        // Map the surface first, so the margin commit below runs against
        // the same state as a real slide frame: a mapped tray moving margin-only.
        let buffer = create_shm_buffer(&client, &qh, width, height);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        pump_server_only(&mut display, &mut compositor, &conn);
        assert!(
            compositor.layer_surfaces[0].is_mapped(),
            "attaching a buffer should map the layer surface"
        );

        layer_surface.set_margin(1, 0, -1, 0);
        surface.commit();
        // The margin commit produces no reply; the sync is what lets `pump` return.
        let _sync = conn.display().sync(&qh, ());
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        assert_eq!(
            client.configure_count, 1,
            "a client-side margin change must not create compositor-side configure state"
        );
    }

    #[test]
    fn callback_only_layer_commit_marks_output_damage() {
        let mut display: Display<CompositorState> =
            Display::new().expect("BUG: test Wayland display should initialize");
        let mut compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
        );

        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: unix socket pair should be creatable");
        display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client stream should be insertable into a fresh display");

        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a valid connection");
        let mut queue: EventQueue<TestClient> = conn.new_event_queue();
        let qh = queue.handle();
        let mut client = TestClient::default();

        conn.display().get_registry(&qh, ());
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        let compositor_global = client
            .compositor
            .clone()
            .expect("BUG: wl_compositor global should have been advertised");
        let layer_shell = client
            .layer_shell
            .clone()
            .expect("BUG: zwlr_layer_shell_v1 global should have been advertised");

        let surface = compositor_global.create_surface(&qh, ());
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Top,
            "bdk-564-callback-only-commit-test".to_owned(),
            &qh,
            (),
        );
        // An explicit size is required: zero size on an axis is a protocol
        // error unless that axis is anchored to both opposite edges.
        layer_surface.set_size(480, 128);
        // Initial commit with no buffer: this is what makes the compositor
        // send the first Configure.
        surface.commit();
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert_eq!(
            client.configure_count, 1,
            "initial commit should produce exactly one layer-surface configure"
        );

        pump_server_only(&mut display, &mut compositor, &conn);
        compositor.clear_output_damage();
        assert!(
            !compositor.needs_redraw(),
            "test setup should start from a clean damage state before the probe commit"
        );

        // The probe: request a frame callback and commit with no buffer
        // attach and no damage, isolating the callback-only path.
        let callback = surface.frame(&qh, ());
        surface.commit();
        pump_server_only(&mut display, &mut compositor, &conn);

        assert_eq!(
            compositor.pending_layer_frame_callbacks.len(),
            1,
            "callback-only commit should have queued the frame callback"
        );
        assert!(
            compositor.needs_redraw(),
            "callback-only commit must mark output damage, or its callback \
             would starve forever since send_layer_frame_callbacks only runs after a render"
        );

        // Bonus: firing the queued callback (as a render would) reaches the
        // client as a wl_callback::Done.
        compositor.send_layer_frame_callbacks(0);
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        queue
            .blocking_dispatch(&mut client)
            .expect("BUG: test client dispatch should succeed once the server has replied");
        assert!(
            client.frame_done,
            "BUG: a fired layer frame callback should reach the client as wl_callback::Done"
        );

        drop(callback);
        drop(layer_surface);
    }

    /// A mapped 480×128 layer surface, with the compositor's damage cleared.
    struct MappedLayer {
        display: Display<CompositorState>,
        compositor: CompositorState,
        conn: Connection,
        queue: EventQueue<TestClient>,
        client: TestClient,
        surface: wl_surface::WlSurface,
        layer_surface: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    }

    impl MappedLayer {
        const SIZE: (u32, u32) = (480, 128);
        /// The test output, logical width by height.
        const OUTPUT: (u32, u32) = (480, 1280);

        fn new() -> Self {
            Self::sized(Self::SIZE)
        }

        fn sized((width, height): (u32, u32)) -> Self {
            let mut display: Display<CompositorState> =
                Display::new().expect("BUG: test Wayland display should initialize");
            let mut compositor = CompositorState::new(
                &display,
                480,
                1280,
                480,
                1280,
                60_000,
                "test-seat",
                &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
            );
            let (server_stream, client_stream) =
                UnixStream::pair().expect("BUG: unix socket pair should be creatable");
            display
                .handle()
                .insert_client(server_stream, Arc::new(ClientState::default()))
                .expect("BUG: test client stream should be insertable into a fresh display");
            let conn = Connection::from_socket(client_stream)
                .expect("BUG: test client socket should form a valid connection");
            let mut queue: EventQueue<TestClient> = conn.new_event_queue();
            let qh = queue.handle();
            let mut client = TestClient::default();
            conn.display().get_registry(&qh, ());
            pump(
                &mut display,
                &mut compositor,
                &conn,
                &mut queue,
                &mut client,
            );

            let surface = client
                .compositor
                .as_ref()
                .expect("BUG: wl_compositor global should have been advertised")
                .create_surface(&qh, ());
            let layer_surface = client
                .layer_shell
                .as_ref()
                .expect("BUG: zwlr_layer_shell_v1 global should have been advertised")
                .get_layer_surface(
                    &surface,
                    None,
                    zwlr_layer_shell_v1::Layer::Top,
                    "layer-damage-test".to_owned(),
                    &qh,
                    (),
                );
            layer_surface.set_size(width, height);
            surface.commit();
            pump(
                &mut display,
                &mut compositor,
                &conn,
                &mut queue,
                &mut client,
            );
            let buffer = create_shm_buffer(&client, &qh, width, height);
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            pump_server_only(&mut display, &mut compositor, &conn);
            compositor.clear_output_damage();
            Self {
                display,
                compositor,
                conn,
                queue,
                client,
                surface,
                layer_surface,
            }
        }

        /// Attach a new buffer damaged at `region` (x, y, w, h), and commit.
        fn swap_buffer(&mut self, region: (i32, i32, i32, i32)) {
            let (width, height) = Self::SIZE;
            let buffer = create_shm_buffer(&self.client, &self.queue.handle(), width, height);
            self.surface.attach(Some(&buffer), 0, 0);
            self.surface
                .damage_buffer(region.0, region.1, region.2, region.3);
            self.surface.commit();
            pump_server_only(&mut self.display, &mut self.compositor, &self.conn);
        }

        /// Commit an opaque region over the whole surface, or none.
        fn commit_opaque(&mut self, opaque: bool) {
            let region = opaque.then(|| {
                let region = self
                    .client
                    .compositor
                    .as_ref()
                    .expect("BUG: wl_compositor global should have been advertised")
                    .create_region(&self.queue.handle(), ());
                region.add(0, 0, i32::MAX, i32::MAX);
                region
            });
            self.surface.set_opaque_region(region.as_ref());
            self.surface.commit();
            pump_server_only(&mut self.display, &mut self.compositor, &self.conn);
        }

        fn unmap(&mut self) {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            pump_server_only(&mut self.display, &mut self.compositor, &self.conn);
        }
    }

    #[test]
    fn an_opaque_layer_the_size_of_the_output_covers_it() {
        let mut layer = MappedLayer::sized(MappedLayer::OUTPUT);
        layer.commit_opaque(true);
        assert!(layer.compositor.opaque_layer_covers_output());
    }

    #[test]
    fn a_translucent_layer_the_size_of_the_output_does_not_cover_it() {
        let mut layer = MappedLayer::sized(MappedLayer::OUTPUT);
        layer.commit_opaque(false);
        assert!(!layer.compositor.opaque_layer_covers_output());
    }

    #[test]
    fn an_opaque_layer_smaller_than_the_output_does_not_cover_it() {
        let mut layer = MappedLayer::new();
        layer.commit_opaque(true);
        assert!(!layer.compositor.opaque_layer_covers_output());
    }

    #[test]
    fn an_unmapped_opaque_layer_no_longer_covers_the_output() {
        let mut layer = MappedLayer::sized(MappedLayer::OUTPUT);
        layer.commit_opaque(true);
        layer.unmap();
        assert!(
            !layer.compositor.opaque_layer_covers_output(),
            "the geometry an unmap keeps must not leave the scene hidden"
        );
    }

    #[test]
    fn a_commit_that_only_turns_the_layer_opaque_redraws_everything() {
        let mut layer = MappedLayer::new();

        layer.commit_opaque(true);

        assert!(
            layer.compositor.output_damage().is_full(),
            "what the layer now hides, or no longer hides, is in no buffer damage"
        );
    }

    #[test]
    fn a_buffer_swap_that_turns_the_layer_translucent_redraws_everything() {
        let mut layer = MappedLayer::new();
        layer.commit_opaque(true);
        layer.compositor.clear_output_damage();

        layer.surface.set_opaque_region(None);
        layer.swap_buffer((10, 20, 30, 40));

        assert!(
            layer.compositor.output_damage().is_full(),
            "the scene under a layer turning translucent shows again, outside its damage"
        );
    }

    #[test]
    fn a_layer_buffer_swap_owes_only_the_damaged_regions() {
        let mut layer = MappedLayer::new();

        layer.swap_buffer((10, 20, 30, 40));

        let surface = layer.compositor.layer_surfaces[0].surface.wl_surface().id();
        let damage = layer.compositor.output_damage();
        assert_eq!(
            (damage.is_full(), damage.layer(&surface)),
            (
                false,
                Some(&super::SurfaceDamage::Regions(vec![
                    smithay::utils::Rectangle::new((10, 20).into(), (30, 40).into())
                ]))
            ),
            "a layer that only changed pixels must not redraw everything"
        );
    }

    #[test]
    fn a_layer_buffer_swap_that_also_moves_redraws_everything() {
        let mut layer = MappedLayer::new();

        layer
            .layer_surface
            .set_anchor(zwlr_layer_surface_v1::Anchor::Top);
        layer.swap_buffer((10, 20, 30, 40));

        assert!(
            layer.compositor.output_damage().is_full(),
            "the area the layer left is in no buffer damage"
        );
    }
}
