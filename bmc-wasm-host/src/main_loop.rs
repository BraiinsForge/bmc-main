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

use std::collections::HashMap;
use std::convert::Infallible;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use bmc_render::gpu::FemtoVgRenderer;
#[cfg(feature = "profiling")]
use bmc_render::profile::{MemProbe, TARGET as RENDER_PROFILE_TARGET};
use bmc_render::renderer::Renderer;
use bmc_system_overlay::HostedOverlay;

use crate::cache_gc;
use crate::control::{AdmissionAdvance, ListenSocket, PendingAdmission};
use crate::host::SharedHost;
use crate::lifecycle::LifecycleHook;
use crate::slot::{SlotSurface, WidgetSlot};

/// Let a startup/scene burst settle before the next GC, per review.
const GC_SETTLE_DELAY: Duration = Duration::from_secs(5);

/// Pure-function inputs that `compute_poll_timeout_from_inputs` consumes per slot.
///
/// Extracted so the timeout policy can be unit-tested in isolation without standing up
/// a `WidgetSlot` (which needs a wasm runtime). The thin `compute_poll_timeout` wrapper
/// below collects these from each slot in production.
///
/// `min_inter_frame_remaining` collapses the production code's two-call pattern
/// (`has_min_inter_frame_elapsed` then `min_inter_frame_remaining`) into a single
/// field: `None` means the inter-frame floor has already elapsed (poll may return 0
/// immediately); `Some(Duration::ZERO)` is treated the same way; any other `Some(d)`
/// is the time remaining before the slot may render again.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a distinct widget-slot predicate; a flags enum would be less readable at the call sites"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotPollInputs {
    pub retry_in: Option<Duration>,
    pub timer_due_in: Option<Duration>,
    pub is_renderable: bool,
    pub is_blocked: bool,
    pub frame_callback_enabled: bool,
    pub animation_wants_immediate: bool,
    pub surface_needs_render: bool,
    pub min_inter_frame_remaining: Option<Duration>,
    pub next_frame_delay: Option<u32>,
    pub has_pending_io: bool,
}

/// Pure: fold per-slot inputs into a single `poll(2)` timeout in milliseconds.
/// `-1` is `poll(2)`'s indefinite-block sentinel, returned when nothing
/// contributes a finite value.
#[must_use]
pub fn compute_poll_timeout_from_inputs(slots: &[SlotPollInputs]) -> i32 {
    let mut best: Option<Duration> = None;
    let push = |best: &mut Option<Duration>, candidate: Duration| {
        *best = match *best {
            None => Some(candidate),
            Some(prev) => Some(prev.min(candidate)),
        };
    };

    for slot in slots {
        // `retry_in` drives lifecycle progression (e.g. Entering→Visible), not rendering,
        // so it contributes regardless of whether the slot wants to render right now.
        if let Some(d) = slot.retry_in {
            push(&mut best, d);
        }
        // Widget timers tick in every lifecycle state, dormant included.
        if let Some(d) = slot.timer_due_in {
            push(&mut best, d);
        }
        if !slot.is_renderable || slot.is_blocked {
            continue;
        }

        // Runtime-driven wakeups only contribute while Visible.
        // The surface flag arrives already masked by the off-screen dirty gate,
        // so a held-back update cannot wake the host for a render `needs_render` refuses.
        let animation_active = slot.frame_callback_enabled && slot.animation_wants_immediate;
        if slot.surface_needs_render || animation_active {
            match slot.min_inter_frame_remaining {
                None => return 0,
                Some(d) if d.is_zero() => return 0,
                Some(d) => push(&mut best, d),
            }
        } else if slot.frame_callback_enabled
            && let Some(d) = slot.next_frame_delay
        {
            // `Some(0)` is unreachable on this branch: animation_wants_immediate is
            // exactly `next_frame_delay == Some(0)`, which the branch above handles.
            push(&mut best, Duration::from_millis(d.into()));
        }
    }
    if slots.iter().any(|s| s.has_pending_io) {
        push(&mut best, Duration::from_millis(100));
    }
    match best {
        None => -1,
        Some(d) => i32::try_from(d.as_millis()).unwrap_or(i32::MAX),
    }
}

/// Production wrapper: gather every slot's inputs and forward to the pure core.
#[must_use]
pub fn compute_poll_timeout(slots: &SlotTable, now: Instant) -> i32 {
    let inputs: Vec<SlotPollInputs> = slots.iter().map(|s| s.poll_inputs(now)).collect();
    compute_poll_timeout_from_inputs(&inputs)
}

#[derive(Debug)]
pub enum FatalError {
    PollFailed(std::io::Error),
    ListenerLost(i16),
    AcceptFailed(std::io::Error),
    ControlSocketBindFailed(std::io::Error),
    EglContextLost,
}

#[derive(Debug)]
pub enum PollDecision {
    Retry,
    Fatal(std::io::Error),
}

pub fn classify_listener_revents(revents: i16) -> Result<(), FatalError> {
    const FATAL: i16 = libc::POLLERR | libc::POLLNVAL | libc::POLLHUP;
    if (revents & FATAL) != 0 {
        Err(FatalError::ListenerLost(revents))
    } else {
        Ok(())
    }
}

#[must_use]
pub fn classify_poll_errno(err: &std::io::Error) -> PollDecision {
    match err.raw_os_error() {
        Some(libc::EINTR) => PollDecision::Retry,
        _ => PollDecision::Fatal(std::io::Error::from_raw_os_error(
            err.raw_os_error().unwrap_or(0),
        )),
    }
}

#[must_use]
fn compact_error_message(message: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in message.chars().take(max_chars) {
        out.push(ch);
    }
    out
}

#[must_use]
fn overlay_dispatch_error_kind(error: &anyhow::Error) -> String {
    for cause in error.chain() {
        if let Some(dispatch) = cause.downcast_ref::<wayland_client::DispatchError>() {
            return match dispatch {
                wayland_client::DispatchError::BadMessage {
                    sender_id,
                    interface,
                    opcode,
                } => format!("badmsg {interface}@{sender_id} op={opcode}"),
                wayland_client::DispatchError::Backend(backend) => {
                    overlay_wayland_error_kind(backend)
                }
            };
        }
        if let Some(backend) = cause.downcast_ref::<wayland_client::backend::WaylandError>() {
            return overlay_wayland_error_kind(backend);
        }
        if cause
            .downcast_ref::<wayland_client::backend::InvalidId>()
            .is_some()
        {
            return "invalid-id".to_owned();
        }
    }
    format!("other {}", compact_error_message(&error.to_string(), 35))
}

#[must_use]
fn overlay_wayland_error_kind(error: &wayland_client::backend::WaylandError) -> String {
    match error {
        wayland_client::backend::WaylandError::Io(err) => {
            format!("io {:?} os={:?}", err.kind(), err.raw_os_error())
        }
        wayland_client::backend::WaylandError::Protocol(protocol) => {
            let message = compact_error_message(&protocol.message, 24);
            format!(
                "proto {}@{} code={} msg={}",
                protocol.object_interface, protocol.object_id, protocol.code, message
            )
        }
    }
}

pub type SlotId = u64;

pub trait ControlFirstSlot {
    fn dispatch_control(&mut self) -> anyhow::Result<()>;
    fn shutdown_wayland(&self) -> anyhow::Result<()>;
}

impl<S: SlotSurface> ControlFirstSlot for WidgetSlot<S> {
    fn dispatch_control(&mut self) -> anyhow::Result<()> {
        self.dispatch_control_socket()
    }

    fn shutdown_wayland(&self) -> anyhow::Result<()> {
        self.shutdown_wayland_connection()
    }
}

pub fn process_control_sockets<'a, S: ControlFirstSlot + 'a>(
    slots: impl IntoIterator<Item = (SlotId, &'a mut S)>,
) -> Vec<SlotId> {
    let mut disconnected = Vec::new();
    for (id, slot) in slots {
        let Err(control_error) = slot.dispatch_control() else {
            continue;
        };
        tracing::info!(id, ?control_error, "slot control connection closed");
        if let Err(error) = slot.shutdown_wayland() {
            tracing::warn!(
                id,
                ?error,
                "failed to shut down disconnected slot's Wayland transport"
            );
        }
        disconnected.push(id);
    }
    disconnected
}

pub trait ControlFirstPostPoll {
    type Error;

    fn process_established_controls(&mut self) -> Result<(), Self::Error>;
    fn process_pending_controls(&mut self) -> Result<(), Self::Error>;
    fn process_listener(&mut self) -> Result<(), Self::Error>;
    fn process_pending_admissions(&mut self) -> Result<(), Self::Error>;
    fn process_widgets(&mut self) -> Result<(), Self::Error>;
}

pub fn run_control_first_post_poll<State: ControlFirstPostPoll>(
    state: &mut State,
) -> Result<(), State::Error> {
    state.process_established_controls()?;
    state.process_pending_controls()?;
    state.process_listener()?;
    state.process_pending_admissions()?;
    state.process_widgets()
}

#[expect(missing_debug_implementations)]
pub struct SlotTable {
    next: SlotId,
    map: HashMap<SlotId, WidgetSlot>,
}

impl SlotTable {
    #[must_use]
    pub fn new() -> Self {
        Self {
            next: 0,
            map: HashMap::new(),
        }
    }
    pub fn insert(&mut self, slot: WidgetSlot) -> SlotId {
        let id = self.next;
        self.next += 1;
        self.map.insert(id, slot);
        id
    }
    pub fn remove(&mut self, id: &SlotId) -> Option<WidgetSlot> {
        self.map.remove(id)
    }
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &WidgetSlot> {
        self.map.values()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&SlotId, &mut WidgetSlot)> {
        self.map.iter_mut()
    }
}

pub fn drain_and_shutdown(
    slots: &mut SlotTable,
    pending_shutdown: &mut Vec<WidgetSlot>,
    shared: &mut SharedHost,
    renderer: &mut FemtoVgRenderer,
) -> usize {
    let ids: Vec<SlotId> = slots.iter_mut().map(|(id, _)| *id).collect();
    let mut count = 0;
    for id in ids {
        if let Some(slot) = slots.remove(&id) {
            tracing::info!(
                peer_pid = ?slot.peer_pid,
                wasm = %slot.wasm_basename,
                "slot drained on fatal exit",
            );
            if let Err(error) = slot.shutdown(shared, renderer) {
                tracing::error!(?error, "failed to release drained widget GPU resources");
            }
            count += 1;
        }
    }
    for slot in pending_shutdown.drain(..) {
        tracing::info!(
            peer_pid = ?slot.peer_pid,
            wasm = %slot.wasm_basename,
            "pending slot drained on fatal exit",
        );
        if let Err(error) = slot.shutdown(shared, renderer) {
            tracing::error!(?error, "failed to release pending widget GPU resources");
        }
        count += 1;
    }
    count
}

pub fn drain_if_err<T>(
    result: Result<T, FatalError>,
    slots: &mut SlotTable,
    pending_shutdown: &mut Vec<WidgetSlot>,
    shared: &mut SharedHost,
    renderer: &mut FemtoVgRenderer,
) -> Result<T, FatalError> {
    if result.is_err() {
        let drained = drain_and_shutdown(slots, pending_shutdown, shared, renderer);
        tracing::warn!(drained, "fatal exit drained slots");
    }
    result
}

const LISTENER_INDEX: usize = 0;
const GPU_CLEANUP_RETRY_AFTER_FAILURE: Duration = Duration::from_secs(1);

/// Publish this host's live cache tokens to its GC-root file. Best-effort: a
/// write failure is logged, never fatal — the next tick retries.
fn publish_gc_root(slots: &SlotTable) {
    let tokens: Vec<String> = slots.iter().filter_map(|s| s.cache_token.clone()).collect();
    if let Err(err) = cache_gc::write_root(&tokens) {
        tracing::warn!(%err, "failed to publish widget cache GC root");
    }
}

/// Accept every connection currently queued on the (non-blocking) listener.
///
/// One `POLLIN` can back several pending connections — a scene or post-upgrade
/// restart reconnects every thin at once — so accepting one per wake would
/// stall the rest behind the poll timeout.
pub fn accept_pending(listener: &UnixListener) -> Result<Vec<UnixStream>, FatalError> {
    let mut pending = Vec::new();
    loop {
        match listener.accept() {
            Ok((client, _)) => pending.push(client),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) if e.raw_os_error() == Some(libc::EINTR) => continue,
            Err(e) => return Err(FatalError::AcceptFailed(e)),
        }
    }
    Ok(pending)
}

fn stage_accept_burst(
    listener: &ListenSocket,
    pending: &mut Vec<PendingAdmission>,
) -> Result<(), FatalError> {
    for client in accept_pending(listener.as_listener())? {
        match PendingAdmission::new(client, Instant::now()) {
            Ok(admission) => pending.push(admission),
            Err(error) => {
                tracing::warn!(?error, "admission setup failed; slot rejected");
            }
        }
    }
    Ok(())
}

fn schedule_gc_after_load(loaded: usize, next_gc: &mut Instant) {
    if loaded > 0 {
        *next_gc = (*next_gc).min(Instant::now() + GC_SETTLE_DELAY);
    }
}

enum AdmissionStep<Pending, Loaded, Rejected> {
    Pending(Pending),
    Loaded(Loaded),
    Rejected(Rejected),
}

struct AdmissionPass<Pending, Loaded, Rejected> {
    pending: Vec<Pending>,
    loaded: Vec<Loaded>,
    rejected: Vec<Rejected>,
}

fn fold_admission_pass<Pending, Loaded, Rejected>(
    admissions: Vec<Pending>,
    mut advance: impl FnMut(Pending) -> AdmissionStep<Pending, Loaded, Rejected>,
) -> AdmissionPass<Pending, Loaded, Rejected> {
    let mut pass = AdmissionPass {
        pending: Vec::with_capacity(admissions.len()),
        loaded: Vec::new(),
        rejected: Vec::new(),
    };
    for admission in admissions {
        match advance(admission) {
            AdmissionStep::Pending(admission) => pass.pending.push(admission),
            AdmissionStep::Loaded(slot) => pass.loaded.push(slot),
            AdmissionStep::Rejected(error) => pass.rejected.push(error),
        }
    }
    pass
}

fn advance_pending_controls(pending: &mut Vec<PendingAdmission>) {
    let pass: AdmissionPass<PendingAdmission, Box<WidgetSlot>, anyhow::Error> =
        fold_admission_pass(std::mem::take(pending), |admission| {
            match admission.advance_control(Instant::now()) {
                AdmissionAdvance::Pending(admission) => AdmissionStep::Pending(admission),
                AdmissionAdvance::Rejected(error) => AdmissionStep::Rejected(error),
                AdmissionAdvance::Loaded(_) => {
                    unreachable!("BUG: control progress cannot load a widget")
                }
            }
        });
    for error in &pass.rejected {
        tracing::warn!(?error, "admission control failed; slot rejected");
    }
    *pending = pass.pending;
}

fn advance_pending_configures(
    pending: &mut Vec<PendingAdmission>,
    slots: &mut SlotTable,
    shared: &SharedHost,
    next_gc: &mut Instant,
) {
    let pass = fold_admission_pass(std::mem::take(pending), |admission| {
        match admission.advance_configure(shared) {
            AdmissionAdvance::Pending(admission) => AdmissionStep::Pending(admission),
            AdmissionAdvance::Loaded(slot) => AdmissionStep::Loaded(slot),
            AdmissionAdvance::Rejected(error) => AdmissionStep::Rejected(error),
        }
    });
    let loaded = pass.loaded.len();
    for slot in pass.loaded {
        let peer_pid = slot.peer_pid;
        let wasm = slot.wasm_basename.clone();
        let slot_id = slots.insert(*slot);
        tracing::info!(slot_id, ?peer_pid, wasm = %wasm, "slot inserted");
    }
    for error in &pass.rejected {
        tracing::warn!(?error, "admission configure failed; slot rejected");
    }
    *pending = pass.pending;
    schedule_gc_after_load(loaded, next_gc);
}

fn run_renderer_delivery_scope_if_ready<Guard>(
    ready: bool,
    mut acquire: impl FnMut() -> anyhow::Result<Guard>,
    deliver: impl FnOnce(&mut dyn FnMut() -> anyhow::Result<()>) -> anyhow::Result<bool>,
    fence: impl FnOnce(),
) -> anyhow::Result<bool> {
    if !ready {
        return Ok(false);
    }
    let _validation = bmc_render::gpu_access::GpuAccessValidationScope::enter();
    let mut guard = None;
    let delivery_result = {
        let mut require_gpu_access = || {
            if guard.is_none() {
                guard = Some(acquire()?);
            }
            Ok(())
        };
        deliver(&mut require_gpu_access)
    };
    let gpu_accessed = guard.is_some();
    if gpu_accessed {
        fence();
    }
    drop(guard);
    let runtime_reported_gpu_access = delivery_result?;
    debug_assert_eq!(runtime_reported_gpu_access, gpu_accessed);
    Ok(gpu_accessed)
}

struct PostPollState<'a> {
    shared: &'a mut SharedHost,
    listener: &'a ListenSocket,
    slots: &'a mut SlotTable,
    pending_admissions: &'a mut Vec<PendingAdmission>,
    pending_shutdown: &'a mut Vec<WidgetSlot>,
    next_gc: &'a mut Instant,
    listener_revents: i16,
    renderer_ptr: NonNull<dyn Renderer>,
    to_teardown: Vec<SlotId>,
}

/// Apply a slot's lifecycle transition, releasing its cached static layer when
/// that transition puts the slot to sleep.
///
/// A free function rather than a method: the caller holds `slot` borrowed out
/// of `self.slots`, so a `&mut self` receiver would collide with it.
///
/// The layer is the largest thing a dormant slot keeps, and the renderer owning
/// it lives on the host rather than the slot. Dropping it deletes a texture, so
/// it takes the GPU lock like any other renderer mutation; waking pre-warms a
/// render, so the re-capture lands before the scene is on screen.
///
/// `Err(())` means the GPU lock failed and the caller should skip this slot.
fn advance_slot_lifecycle(
    shared: &mut SharedHost,
    slot: &mut WidgetSlot,
    now: Instant,
    renderer_ptr: NonNull<dyn bmc_render::renderer::Renderer>,
) -> Result<(), ()> {
    let hook = if slot.has_lifecycle_gpu_work(now) {
        match shared.with_gpu_render_lock("host_widget_lifecycle", |shared| {
            Ok(slot.apply_lifecycle(now, &shared.egl))
        }) {
            Ok(hook) => hook,
            Err(error) => {
                tracing::error!(?error, "failed to apply widget GPU lifecycle work");
                return Err(());
            }
        }
    } else {
        slot.apply_lifecycle(now, &shared.egl)
    };
    if hook == Some(LifecycleHook::Sleep)
        && let Err(error) = shared.with_gpu_render_lock("host_widget_layer_release", |_shared| {
            slot.runtime.release_static_layer(renderer_ptr);
            Ok(())
        })
    {
        tracing::error!(?error, "failed to release the dormant static layer");
    }
    Ok(())
}

impl ControlFirstPostPoll for PostPollState<'_> {
    type Error = FatalError;

    fn process_established_controls(&mut self) -> Result<(), FatalError> {
        let disconnected =
            process_control_sockets(self.slots.iter_mut().map(|(id, slot)| (*id, slot)));
        for id in disconnected {
            if let Some(slot) = self.slots.remove(&id) {
                self.pending_shutdown.push(slot);
            }
        }
        Ok(())
    }

    fn process_pending_controls(&mut self) -> Result<(), FatalError> {
        advance_pending_controls(self.pending_admissions);
        Ok(())
    }

    fn process_listener(&mut self) -> Result<(), FatalError> {
        classify_listener_revents(self.listener_revents)?;
        if (self.listener_revents & libc::POLLIN) != 0 {
            stage_accept_burst(self.listener, self.pending_admissions)?;
        }
        Ok(())
    }

    fn process_pending_admissions(&mut self) -> Result<(), FatalError> {
        advance_pending_configures(
            self.pending_admissions,
            self.slots,
            self.shared,
            self.next_gc,
        );
        Ok(())
    }

    fn process_widgets(&mut self) -> Result<(), FatalError> {
        for (id, slot) in self.slots.iter_mut() {
            if slot.dispatch_wayland_events().is_err() {
                self.to_teardown.push(*id);
                continue;
            }
            slot.refresh_network();
            if slot.has_retired_render_target_cleanup()
                && let Err(error) =
                    self.shared
                        .with_gpu_render_lock("host_widget_target_reclaim", |shared| {
                            slot.reclaim_retired_render_targets(shared);
                            Ok(())
                        })
            {
                tracing::error!(?error, "failed to reclaim retired widget GPU resources");
            }
            let now = Instant::now();
            if advance_slot_lifecycle(self.shared, slot, now, self.renderer_ptr).is_err() {
                continue;
            }
            slot.advance_runtime_time(chrono::Local::now().fixed_offset(), now);
            slot.runtime.stage_deliveries();
            let renderer_delivery_ready = slot.runtime.has_staged_renderer_delivery();
            #[cfg(feature = "profiling")]
            let mut delivery_memory = None;
            // Delivery runs the guest's `__on_*` callbacks, so a widget's log line
            // from a fetch reply is emitted here, not under the render scope's span.
            // Gated like the scope itself: an idle slot runs no guest code,
            // and the span would otherwise allocate once per slot per iteration.
            let _delivery_span = renderer_delivery_ready
                .then(|| tracing::info_span!("widget", wasm = %slot.wasm_basename).entered());
            let delivery_result = run_renderer_delivery_scope_if_ready(
                renderer_delivery_ready,
                || self.shared.acquire_gpu_render_lock("host_widget_delivery"),
                |require_gpu_access| {
                    #[cfg(feature = "profiling")]
                    {
                        delivery_memory = Some(MemProbe::start());
                    }
                    slot.runtime
                        .poll_staged_deliveries_with_renderer_and_gpu_access(
                            self.renderer_ptr,
                            require_gpu_access,
                        )
                },
                || self.shared.flush_and_wait_gl(),
            );
            let renderer_accessed = match delivery_result {
                Ok(renderer_accessed) => renderer_accessed,
                Err(e) => {
                    if self.shared.is_context_lost() {
                        return Err(FatalError::EglContextLost);
                    }
                    tracing::error!(
                        peer_pid = ?slot.peer_pid, wasm = %slot.wasm_basename, error = ?e,
                        "widget delivery failed; tearing down slot"
                    );
                    self.to_teardown.push(*id);
                    continue;
                }
            };
            #[cfg(not(feature = "profiling"))]
            let _ = renderer_accessed;
            #[cfg(feature = "profiling")]
            if renderer_accessed {
                let memory = delivery_memory
                    .expect("BUG: renderer access requires a ready delivery")
                    .snapshot();
                tracing::info!(
                    target: RENDER_PROFILE_TARGET,
                    instance_id = %slot.runtime.asset_namespace(),
                    wasm = %slot.wasm_basename,
                    vmrss_delta_kb = memory.vmrss_delta_kb,
                    rss_anon_delta_kb = memory.rss_anon_delta_kb,
                    rss_file_delta_kb = memory.rss_file_delta_kb,
                    rss_shmem_delta_kb = memory.rss_shmem_delta_kb,
                    mem_free_delta_kb = memory.mem_free_delta_kb,
                    mem_available_delta_kb = memory.mem_available_delta_kb,
                    cma_free_delta_kb = memory.cma_free_delta_kb,
                    cma_free_kb = memory.cma_free_kb,
                    mem_free_kb = memory.mem_free_kb,
                    mem_available_kb = memory.mem_available_kb,
                    delivery_us = memory.elapsed_us,
                    "widget renderer delivery memory delta"
                );
            }
            slot.refresh_next_runtime_frame_after_delivery(now);
            if slot.flush_led_requests().is_err() {
                self.to_teardown.push(*id);
            }
        }
        Ok(())
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the main loop body is a single coherent dispatch cycle; splitting would obscure the control flow"
)]
fn run_loop(
    shared: &mut SharedHost,
    renderer: &mut FemtoVgRenderer,
    listener: &ListenSocket,
    slots: &mut SlotTable,
    pending_shutdown: &mut Vec<WidgetSlot>,
    overlays: &mut Vec<HostedOverlay>,
) -> Result<Infallible, FatalError> {
    listener
        .set_nonblocking()
        .map_err(FatalError::ControlSocketBindFailed)?;

    let renderer_raw: *mut dyn Renderer = &raw mut *renderer;
    let renderer_ptr = NonNull::new(renderer_raw)
        .expect("BUG: &raw mut from a live &mut produces a non-null pointer");

    // Pay overlays' one-time renderer setup (SVG icons, glyph atlas) before the
    // event loop so the first screen-edge reveal is not slowed by it.
    for overlay in overlays.iter_mut() {
        if let Err(e) = crate::overlays::prewarm_hosted_overlay(overlay, renderer_ptr, shared) {
            tracing::warn!("overlay prewarm failed: {e}");
        }
    }

    let mut pending_admissions: Vec<PendingAdmission> = Vec::new();

    // Defer the first publish + reconcile until widgets load.
    // An empty root now would let a peer's sweep wipe buckets we re-use;
    // the previous run's root protects them until the scheduled pass.
    let mut next_gc = Instant::now() + GC_SETTLE_DELAY;
    loop {
        let poll_now = Instant::now();
        let slot_ms = compute_poll_timeout(slots, poll_now);
        let mut wake = u64::try_from(slot_ms).ok().map(Duration::from_millis);
        for overlay in overlays.iter() {
            if let Some(d) = overlay.poll_timeout(poll_now) {
                wake = Some(wake.map_or(d, |w| w.min(d)));
            }
        }
        if let Some(remaining) = pending_admissions
            .iter()
            .map(|admission| admission.remaining(poll_now))
            .min()
        {
            wake = Some(wake.map_or(remaining, |current| current.min(remaining)));
        }
        if !pending_shutdown.is_empty()
            || overlays
                .iter()
                .any(|overlay| !overlay.running() || overlay.is_failed())
        {
            wake = Some(wake.map_or(GPU_CLEANUP_RETRY_AFTER_FAILURE, |duration| {
                duration.min(GPU_CLEANUP_RETRY_AFTER_FAILURE)
            }));
        }
        // -1 = block-forever sentinel; only when slots, pending admissions,
        // and overlays have no deadline or work.
        let slot_timeout = wake.map_or(-1, |d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX));
        // Cap the wait by the next GC tick so an idle host still wakes to tick.
        let gc_ms = i32::try_from(
            next_gc
                .saturating_duration_since(Instant::now())
                .as_millis(),
        )
        .unwrap_or(i32::MAX);
        let timeout_ms = if slot_timeout < 0 {
            gc_ms
        } else {
            slot_timeout.min(gc_ms)
        };

        let pending_fds = pending_admissions
            .iter()
            .map(|admission| 1 + usize::from(admission.wayland_fd().is_some()))
            .sum::<usize>();
        let mut pollfds: Vec<libc::pollfd> =
            Vec::with_capacity(1 + 2 * slots.len() + pending_fds + overlays.len());
        pollfds.push(libc::pollfd {
            fd: listener.as_listener().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        for slot in slots.iter() {
            pollfds.push(libc::pollfd {
                fd: slot.surface.fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            pollfds.push(libc::pollfd {
                fd: slot.control_socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        for admission in &pending_admissions {
            pollfds.push(libc::pollfd {
                fd: admission.control_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            if let Some(fd) = admission.wayland_fd() {
                pollfds.push(libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }
        }
        for overlay in overlays.iter() {
            pollfds.push(libc::pollfd {
                fd: overlay.connection_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }

        match unsafe {
            libc::poll(
                pollfds.as_mut_ptr(),
                pollfds.len() as libc::nfds_t,
                timeout_ms,
            )
        } {
            n if n >= 0 => {}
            _ => match classify_poll_errno(&std::io::Error::last_os_error()) {
                PollDecision::Retry => continue,
                PollDecision::Fatal(e) => return Err(FatalError::PollFailed(e)),
            },
        }

        let mut post_poll = PostPollState {
            shared,
            listener,
            slots,
            pending_admissions: &mut pending_admissions,
            pending_shutdown,
            next_gc: &mut next_gc,
            listener_revents: pollfds[LISTENER_INDEX].revents,
            renderer_ptr,
            to_teardown: Vec::new(),
        };
        run_control_first_post_poll(&mut post_poll)?;
        let mut to_teardown = std::mem::take(&mut post_poll.to_teardown);
        drop(post_poll);

        for overlay in overlays.iter_mut() {
            if let Err(e) = overlay.dispatch_with_target_resize(
                |target, client, free_before_resize, width, height| {
                    shared.with_gpu_render_lock("host_overlay_dispatch_resize", |shared| {
                        if free_before_resize {
                            target.free_for_hide(&shared.egl, client)?;
                        }
                        target.resize(&shared.egl, client, width, height)
                    })
                },
            ) {
                // A persistent dispatch error that never delivers Closed would
                // otherwise log every pass. Treat it as terminal; the cleanup
                // loop below drops + cleans it up.
                tracing::error!("ovl-dsp {}", overlay_dispatch_error_kind(&e));
                overlay.mark_failed();
            }
            if let Err(e) = crate::overlays::release_hidden_overlay(overlay, renderer_ptr, shared) {
                tracing::error!("overlay release error, dropping overlay: {e}");
                overlay.mark_failed();
            }
        }

        for overlay in overlays.iter_mut() {
            let now = Instant::now();
            overlay.tick(now);
            if overlay.needs_hide() {
                if let Err(e) = overlay.hide_with_target_cleanup(|target, client| {
                    shared.with_gpu_render_lock("host_overlay_hide", |shared| {
                        target.free_for_hide(&shared.egl, client)
                    })
                }) {
                    tracing::error!("overlay hide error, dropping overlay: {e}");
                    overlay.mark_failed();
                }
                if let Err(e) =
                    crate::overlays::release_hidden_overlay(overlay, renderer_ptr, shared)
                {
                    tracing::error!("overlay release error, dropping overlay: {e}");
                    overlay.mark_failed();
                }
                continue;
            }
            if !overlay.needs_render(now) {
                #[cfg(feature = "profiling")]
                overlay.touch_latency_held(now);
            } else if let Err(e) =
                crate::overlays::render_hosted_overlay(overlay, renderer_ptr, shared, now)
            {
                // Mirror the slot render-error path: a lost EGL context is
                // fatal and must propagate, not be swallowed until the next
                // widget render notices it.
                if shared.is_context_lost() {
                    return Err(FatalError::EglContextLost);
                }
                tracing::error!("overlay render error, dropping overlay: {e}");
                overlay.mark_failed();
            }
            overlay.forward_settings_requests();
            overlay.forward_alarm_requests();
            overlay.forward_alarm_management_requests();
            overlay.forward_wifi_setup_requests();
            overlay.forward_localization_requests();
            overlay.forward_device_info_requests();
        }

        let now = Instant::now();
        for (id, slot) in slots.iter_mut() {
            if to_teardown.contains(id) {
                continue;
            }
            if !slot.needs_render(now) {
                continue;
            }
            let delta_ms = slot.tick_delta(now);
            slot.advance_runtime_time(chrono::Local::now().fixed_offset(), now);

            // Bind the guard — an unbound `.entered()` exits the span at once,
            // before the render whose panics it should tag with the widget.
            let _span = tracing::info_span!("widget", wasm = %slot.wasm_basename).entered();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                slot.render(renderer_ptr, delta_ms, shared)
            }));
            match result {
                Ok(Ok(bmc_wasm_runtime::RenderStatus::Ok)) => {}
                Ok(Ok(bmc_wasm_runtime::RenderStatus::Dead)) => {
                    if shared.is_context_lost() {
                        return Err(FatalError::EglContextLost);
                    }
                    tracing::error!(
                        peer_pid = ?slot.peer_pid, wasm = %slot.wasm_basename,
                        "widget runtime dead; tearing down slot"
                    );
                    to_teardown.push(*id);
                }
                Ok(Err(e)) => {
                    if shared.is_context_lost() {
                        return Err(FatalError::EglContextLost);
                    }
                    tracing::error!(
                        peer_pid = ?slot.peer_pid, wasm = %slot.wasm_basename, error = ?e,
                        "widget render failed; tearing down slot"
                    );
                    to_teardown.push(*id);
                }
                Err(_) => {
                    if shared.is_context_lost() {
                        return Err(FatalError::EglContextLost);
                    }
                    tracing::error!(
                        peer_pid = ?slot.peer_pid, wasm = %slot.wasm_basename,
                        "widget render panicked; tearing down slot"
                    );
                    to_teardown.push(*id);
                }
            }

            // A widget can emit LED requests from render-time input handling,
            // which land after the pre-render flush. Drain them now so an
            // otherwise-idle widget doesn't strand them on poll(-1) until some
            // unrelated event wakes the loop.
            if !to_teardown.contains(id) && slot.flush_led_requests().is_err() {
                to_teardown.push(*id);
            }
        }

        // Drop overlays whose client closed or that hit a terminal error,
        // shutting down each first so its GPU resources are freed. A plain
        // `retain` would Drop them without `shutdown(egl)` and leak.
        let mut idx = 0;
        while idx < overlays.len() {
            if !overlays[idx].running() || overlays[idx].is_failed() {
                if let Err(error) = shared.with_gpu_render_lock("host_overlay_shutdown", |shared| {
                    // SAFETY: the renderer outlives the loop, and the single-threaded host
                    // holds no other mutable reference to it during this pass.
                    let renderer = unsafe { &mut *renderer_ptr.as_ptr() };
                    overlays[idx].shutdown(&shared.egl, renderer);
                    Ok(())
                }) {
                    tracing::error!(?error, "failed to release hosted overlay GPU resources");
                    idx += 1;
                    continue;
                }
                overlays.remove(idx);
            } else {
                idx += 1;
            }
        }

        if !to_teardown.is_empty() {
            for id in to_teardown {
                if let Some(slot) = slots.remove(&id) {
                    tracing::info!(peer_pid = ?slot.peer_pid, wasm = %slot.wasm_basename, "slot teardown");
                    pending_shutdown.push(slot);
                }
            }
        }

        let mut retry_shutdown = Vec::new();
        for slot in pending_shutdown.drain(..) {
            match shared.acquire_gpu_render_lock("host_widget_shutdown") {
                Ok(gpu_render_lock) => {
                    slot.shutdown_with_gpu_access(shared, renderer);
                    shared.flush_and_wait_gl();
                    drop(gpu_render_lock);
                }
                Err(error) => {
                    tracing::error!(?error, "failed to release widget GPU resources; retrying");
                    retry_shutdown.push(slot);
                }
            }
        }
        *pending_shutdown = retry_shutdown;

        // Heartbeat + sweep on the next_gc deadline; republishing also picks up
        // teardowns. After a run the deadline resets a full period out.
        if Instant::now() >= next_gc {
            publish_gc_root(slots);
            let stats = cache_gc::reconcile();
            tracing::debug!(?stats, "widget asset cache GC");
            next_gc = Instant::now() + cache_gc::gc_period();
        }
    }
}

pub fn run_with_slots(
    shared: &mut SharedHost,
    renderer: &mut FemtoVgRenderer,
    listener: &ListenSocket,
    slots: &mut SlotTable,
) -> Result<Infallible, FatalError> {
    let mut overlays = crate::overlays::build_overlays(&shared.egl);
    let mut pending_shutdown = Vec::new();
    let result = run_loop(
        shared,
        renderer,
        listener,
        slots,
        &mut pending_shutdown,
        &mut overlays,
    );
    for overlay in &mut overlays {
        if let Err(error) = shared.with_gpu_render_lock("host_overlay_shutdown", |shared| {
            overlay.shutdown(&shared.egl, renderer);
            Ok(())
        }) {
            tracing::error!(?error, "failed to release hosted overlay GPU resources");
        }
    }
    drain_if_err(result, slots, &mut pending_shutdown, shared, renderer)
}

pub fn run(
    shared: &mut SharedHost,
    renderer: &mut FemtoVgRenderer,
    listener: &ListenSocket,
) -> Result<Infallible, FatalError> {
    let mut slots = SlotTable::new();
    run_with_slots(shared, renderer, listener, &mut slots)
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd as _;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    use bmc_wasm_thin_protocol::{HelloMsg, send_hello_with_fd};

    use super::{
        AdmissionStep, ListenSocket, PendingAdmission, advance_pending_controls,
        compact_error_message, fold_admission_pass, overlay_dispatch_error_kind,
        run_renderer_delivery_scope_if_ready, stage_accept_burst,
    };

    fn send_load_hello(thin: &UnixStream, widget_key: &str) -> UnixStream {
        let (wayland_host, wayland_peer) =
            UnixStream::pair().expect("BUG: Wayland socketpair must be available");
        send_hello_with_fd(
            thin,
            &HelloMsg::Load {
                widget_key: widget_key.to_owned(),
                wasm_path: "/test/widget.wasm".to_owned(),
                asset_root: None,
            },
            wayland_host.as_fd(),
        )
        .expect("BUG: test Hello must send");
        wayland_peer
    }

    #[test]
    fn listener_burst_accepts_and_removes_a_malformed_admission_once() {
        let directory = tempfile::tempdir().expect("BUG: temporary socket directory");
        let listener = ListenSocket::bind(&directory.path().join("host.sock"))
            .expect("BUG: loopback listener must bind");
        listener
            .set_nonblocking()
            .expect("BUG: test listener must become nonblocking");
        let thin = UnixStream::connect(directory.path().join("host.sock"))
            .expect("BUG: thin must enter listener backlog");
        let _wayland_peer = send_load_hello(&thin, "not-a-widget-key");
        let mut pending = Vec::new();

        stage_accept_burst(&listener, &mut pending).expect("BUG: listener must accept backlog");
        assert_eq!(pending.len(), 1);

        advance_pending_controls(&mut pending);
        assert!(pending.is_empty());

        advance_pending_controls(&mut pending);
        assert!(pending.is_empty());
    }

    #[test]
    fn configuring_control_eof_is_folded_and_tallied_once() {
        let (host, thin) = UnixStream::pair().expect("BUG: control socketpair must be available");
        let _wayland_peer = send_load_hello(&thin, "550e8400-e29b-41d4-a716-446655440000");
        let mut pending = vec![
            PendingAdmission::new(host, Instant::now()).expect("BUG: local admission must start"),
        ];

        advance_pending_controls(&mut pending);
        assert!(matches!(
            pending.as_slice(),
            [PendingAdmission::AwaitConfigure { .. }]
        ));
        drop(thin);

        advance_pending_controls(&mut pending);
        assert!(pending.is_empty());

        advance_pending_controls(&mut pending);
        assert!(pending.is_empty());
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ScriptedConfigure {
        Stalled,
        Ready,
        Rejected,
    }

    #[test]
    fn configure_pass_progresses_siblings_and_removes_terminals_once() {
        let calls = std::cell::Cell::new(0_usize);
        let pass = fold_admission_pass(
            vec![
                ScriptedConfigure::Stalled,
                ScriptedConfigure::Ready,
                ScriptedConfigure::Rejected,
            ],
            |admission| {
                calls.set(calls.get() + 1);
                match admission {
                    ScriptedConfigure::Stalled => AdmissionStep::Pending(admission),
                    ScriptedConfigure::Ready => AdmissionStep::Loaded("ready"),
                    ScriptedConfigure::Rejected => AdmissionStep::Rejected("rejected"),
                }
            },
        );

        assert_eq!(pass.pending, [ScriptedConfigure::Stalled]);
        assert_eq!(pass.loaded, ["ready"]);
        assert_eq!(pass.rejected, ["rejected"]);
        assert_eq!(calls.get(), 3);

        let second = fold_admission_pass(pass.pending, |admission| {
            calls.set(calls.get() + 1);
            AdmissionStep::<_, &str, &str>::Pending(admission)
        });
        assert_eq!(second.pending, [ScriptedConfigure::Stalled]);
        assert!(second.loaded.is_empty());
        assert!(second.rejected.is_empty());
        assert_eq!(
            calls.get(),
            4,
            "terminal admissions must not run a second time"
        );
    }

    #[test]
    fn idle_delivery_skips_the_gpu_scope() {
        let lock_count = std::cell::Cell::new(0);
        let delivery_count = std::cell::Cell::new(0);
        let fence_count = std::cell::Cell::new(0);

        run_renderer_delivery_scope_if_ready(
            false,
            || {
                lock_count.set(lock_count.get() + 1);
                Ok(())
            },
            |_require_gpu_access| {
                delivery_count.set(delivery_count.get() + 1);
                Ok(false)
            },
            || fence_count.set(fence_count.get() + 1),
        )
        .expect("BUG: skipping an idle delivery scope cannot fail");

        assert_eq!(
            (lock_count.get(), delivery_count.get(), fence_count.get()),
            (0, 0, 0),
            "an idle slot must acquire no GPU lock and issue no completion fence"
        );

        run_renderer_delivery_scope_if_ready(
            true,
            || {
                lock_count.set(lock_count.get() + 1);
                Ok(())
            },
            |require_gpu_access| {
                delivery_count.set(delivery_count.get() + 1);
                require_gpu_access()?;
                require_gpu_access()?;
                Ok(true)
            },
            || fence_count.set(fence_count.get() + 1),
        )
        .expect("BUG: ready delivery scope must run successfully");
        assert_eq!(
            (lock_count.get(), delivery_count.get(), fence_count.get()),
            (1, 1, 1),
            "ready guest work must run under one lock and one completion fence"
        );

        run_renderer_delivery_scope_if_ready(
            true,
            || {
                lock_count.set(lock_count.get() + 1);
                Ok(())
            },
            |_require_gpu_access| {
                delivery_count.set(delivery_count.get() + 1);
                Ok(false)
            },
            || fence_count.set(fence_count.get() + 1),
        )
        .expect("BUG: a staged event without a guest callback cannot fail");
        assert_eq!(
            (lock_count.get(), delivery_count.get(), fence_count.get()),
            (1, 2, 1),
            "a staged event without runnable guest work must not issue a fence"
        );
    }

    #[test]
    fn failed_delivery_fences_gpu_work_before_releasing_the_lock() {
        let lock_count = std::cell::Cell::new(0);
        let fence_count = std::cell::Cell::new(0);

        let result = run_renderer_delivery_scope_if_ready(
            true,
            || {
                lock_count.set(lock_count.get() + 1);
                Ok(())
            },
            |require_gpu_access| {
                require_gpu_access()?;
                anyhow::bail!("guest trapped after upload")
            },
            || fence_count.set(fence_count.get() + 1),
        );

        assert!(result.is_err(), "the delivery error must propagate");
        assert_eq!(
            (lock_count.get(), fence_count.get()),
            (1, 1),
            "submitted GPU work must be fenced before an error releases the lock"
        );
    }

    #[test]
    fn acquisition_failure_prevents_delivery_gpu_work() {
        let fence_count = std::cell::Cell::new(0);
        let gpu_work = std::cell::Cell::new(0);

        let result = run_renderer_delivery_scope_if_ready(
            true,
            || -> anyhow::Result<()> { anyhow::bail!("flock failed") },
            |require_gpu_access| {
                require_gpu_access()?;
                gpu_work.set(gpu_work.get() + 1);
                Ok(true)
            },
            || fence_count.set(fence_count.get() + 1),
        );

        assert!(result.is_err(), "the acquisition failure must propagate");
        assert_eq!(
            (gpu_work.get(), fence_count.get()),
            (0, 0),
            "failed acquisition must prevent mutation and requires no completion fence"
        );
    }

    #[test]
    fn compact_error_message_caps_long_protocol_text() {
        assert_eq!(compact_error_message("abcdef", 3), "abc");
    }

    #[test]
    fn overlay_dispatch_error_kind_keeps_protocol_details_short() {
        let protocol = wayland_client::backend::protocol::ProtocolError {
            code: 7,
            object_id: 42,
            object_interface: "wl_buffer".to_owned(),
            message: "message that is deliberately too long for device logs".to_owned(),
        };
        let error = anyhow::Error::new(wayland_client::backend::WaylandError::Protocol(protocol))
            .context("poll_dispatch");

        assert_eq!(
            overlay_dispatch_error_kind(&error),
            "proto wl_buffer@42 code=7 msg=message that is delibera"
        );
    }

    #[test]
    fn overlay_dispatch_error_kind_reports_io_class() {
        let error = anyhow::Error::new(wayland_client::backend::WaylandError::Io(
            std::io::Error::from_raw_os_error(libc::EPIPE),
        ));

        assert_eq!(
            overlay_dispatch_error_kind(&error),
            "io BrokenPipe os=Some(32)"
        );
    }

    #[test]
    fn overlay_dispatch_error_kind_keeps_unknown_context_short() {
        let error = anyhow::anyhow!(
            "resize failed because the reusable overlay target could not allocate the requested buffer"
        );

        assert_eq!(
            overlay_dispatch_error_kind(&error),
            "other resize failed because the reusable "
        );
    }
}
