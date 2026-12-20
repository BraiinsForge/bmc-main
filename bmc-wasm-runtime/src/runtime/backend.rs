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

//! WASM runtime wrapper using wasmi.

#![expect(clippy::cast_possible_truncation)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ptr::NonNull;
use std::time::Instant;

use anyhow::{Result, bail, ensure};
use bmc_ui::{BLACK, BitmapId, Color, MeshId, SVG_RESERVED_MIN, SvgId};
use bmc_wasm_protocol::{ON_TIMER_EXPORT, PROTOCOL_VERSION, SDK_INIT_EXPORT, version_unpack};
use chrono::{DateTime, FixedOffset};
use wasmi::{Caller, Extern, Linker};

use bmc_render::renderer::{AssetSuspendResult, AssetTagState, Renderer};
pub use bmc_render::repaint::TargetContents;
use bmc_render::repaint::{FrameRepaint, FrameSource};
use bmc_render::tree;
use bmc_render::tree::TouchHit;
use bmc_render::{FrameTimings, RendererAssetResolver, layout_and_render_with_asset_resolver};

use crate::host_api::{
    CachedTree, FixtureEvent, GuestTree, HermeticRun, HostState, Lifecycle, namespaced_tag,
};
use crate::network::NetworkInfo;
use crate::renderer_assets::{
    AssetBacking, RendererAssetId, RendererAssetKind, RendererAssetRecord, cached_bitmap_dimensions,
};
use crate::system::SystemSnapshot;

use super::{CredentialView, FetchAgent, ParamsSnapshot};

/// Logical display geometry handed to [`WasmWidgetRuntime::new`].
///
/// Always supplied by the host from the Wayland handshake; there is no
/// `Default` impl so an accidental fallback can't silently mask a missing
/// handshake plumbing.
#[derive(Debug, Clone, Copy)]
pub struct DisplayInfo {
    pub width: u32,
    pub height: u32,
    pub shape: bmc_ui::DisplayShape,
    pub dpi: u32,
}

impl From<bmc_widget_protocol::DisplayInfo> for DisplayInfo {
    fn from(info: bmc_widget_protocol::DisplayInfo) -> Self {
        Self {
            width: info.width,
            height: info.height,
            shape: info.shape.into(),
            dpi: info.dpi,
        }
    }
}

impl From<DisplayInfo> for bmc_widget_protocol::DisplayInfo {
    fn from(info: DisplayInfo) -> Self {
        Self {
            width: info.width,
            height: info.height,
            shape: info.shape.into(),
            dpi: info.dpi,
        }
    }
}

/// Write a `TouchHit` (4×f32 LE = 16 bytes) to WASM memory at `out_ptr`.
pub(super) fn write_touch_hit(caller: &mut Caller<'_, HostState>, out_ptr: u32, hit: &TouchHit) {
    let memory = caller.get_export("memory").and_then(Extern::into_memory);
    if let Some(memory) = memory {
        let data = memory.data_mut(caller);
        let start = out_ptr as usize;
        if start + 16 <= data.len() {
            data[start..start + 4].copy_from_slice(&hit.x.to_le_bytes());
            data[start + 4..start + 8].copy_from_slice(&hit.y.to_le_bytes());
            data[start + 8..start + 12].copy_from_slice(&hit.width.to_le_bytes());
            data[start + 12..start + 16].copy_from_slice(&hit.height.to_le_bytes());
        }
    }
}

/// Run a guest call inside the given [`Lifecycle`] phase, restoring the previous phase
/// before returning.
///
/// Save/restore makes the helper re-entrancy-safe by construction:
/// if a host import ever re-enters a guest export,
/// the inner phase doesn't clobber the outer on return.
///
/// Today's lifecycle is flat (`Lifecycle`'s doc spells out the single-threaded,
/// host-serialised guarantee), so `previous` is `Idle` on every outermost call
/// — the save/restore is defence in depth, not currently load-bearing.
///
/// Not panic-safe by design: wasmi reports traps via `Err`, not panic.
/// A Rust-side panic from a guest call indicates a host-import bug
/// we want to surface and abort on, not silently recover from.
fn in_lifecycle<R>(
    store: &mut wasmi::Store<HostState>,
    phase: Lifecycle,
    f: impl FnOnce(&mut wasmi::Store<HostState>) -> R,
) -> R {
    let previous = store.data().current_lifecycle;
    store.data_mut().current_lifecycle = phase;
    let result = f(store);
    store.data_mut().current_lifecycle = previous;
    result
}

/// Call the widget's `__bmc_sdk_init` export and validate against the host.
///
/// Returns the widget's `(major, minor, patch)` version on success.
/// Rejects on missing export or major version mismatch.
fn check_protocol_version(
    instance: wasmi::Instance,
    store: &mut wasmi::Store<HostState>,
) -> Result<(u16, u16, u16)> {
    let (major, minor, patch) = PROTOCOL_VERSION;

    let version_func = instance
        .get_typed_func::<(), u64>(&*store, SDK_INIT_EXPORT)
        .map_err(|_| {
            anyhow::anyhow!(
                "widget missing '{SDK_INIT_EXPORT}' export — \
             if using Rust SDK, update bmc-wasm-sdk; \
             otherwise export a `{SDK_INIT_EXPORT}() -> u64` function \
             (packed major|minor<<16|patch<<32, host expects {major}.{minor}.{patch})"
            )
        })?;

    let packed = version_func.call(store, ())?;
    let widget_version = version_unpack(packed);
    let (w_major, w_minor, w_patch) = widget_version;

    if w_major != major {
        bail!(
            "WASM protocol major version mismatch: widget is {w_major}.{w_minor}.{w_patch}, \
             host expects {major}.{minor}.{patch}"
        );
    }

    tracing::info!(
        "widget WASM protocol version {w_major}.{w_minor}.{w_patch} \
         (host {major}.{minor}.{patch})"
    );
    Ok(widget_version)
}

/// Result of a single `render()` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderStatus {
    /// Frame rendered successfully within fuel budget.
    Ok,
    /// Widget has stopped for good, for trapping or losing its assets.
    /// An error overlay is shown and the guest's `render` export is not entered again;
    /// a widget that trapped is never entered again, `unload` included.
    Dead,
}

/// A reply an interceptor answers with in place of the network.
#[derive(Debug)]
pub struct InterceptedReply {
    pub status: u32,
    /// Stands in for the origin's own, so a replayed reply is judged
    /// by whatever the live one would have been judged by.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl InterceptedReply {
    /// A reply carrying no headers, standing in only a status and a body.
    #[must_use]
    pub fn new(status: u32, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body,
        }
    }
}

/// A callback that can intercept fetch requests before they hit the network.
/// Return `Some(reply)` to short-circuit, `None` to proceed normally.
///
/// `Send`, so a host can build the config on one thread
/// and construct the runtime on another; the runtime stays where it is built.
pub type FetchInterceptor = Box<dyn Fn(&str, &str) -> Option<InterceptedReply> + Send>;

/// A callback invoked when a fetch response is delivered.
/// Called with `(method_and_url, status, headers, body)`.
///
/// `Send` for the same reason as [`FetchInterceptor`].
pub type FetchObserver = Box<dyn Fn(&str, u32, &[(String, String)], &[u8]) + Send>;

/// Takes each `host_log` line in place of `tracing`.
#[cfg(any(test, feature = "hermetic-host"))]
pub type GuestLogSink = Box<dyn FnMut(tracing::Level, &str) + Send>;

/// How [`WasmWidgetRuntime::from_module_with_entry`] enters a module.
///
/// A shipped host has only `Widget`: the test entry, its imports and its readers
/// come with `hermetic-host`, so production code cannot enter a module as a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryPolicy {
    /// A widget: `render` is required, and `init` runs before the first frame.
    Widget,
    /// A test binary: `init` does not run, nothing renders,
    /// and the test-only imports (`host_test_*`) are offered.
    #[cfg(any(test, feature = "hermetic-host"))]
    TestModule,
}

/// What [`WasmWidgetRuntime::deliver_system_update`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemDelivered {
    /// Whether the guest's `on_system_update` ran.
    pub hook_ran: bool,
    /// Whether the formatter changed, by language or by any reload of the packs.
    /// What the host drew itself, such as relative times, the stopped-widget banner
    /// and text cased by the language, then needs a redraw the widget may not ask for.
    /// That frame replays the cached tree, unless the widget's hook asked to render.
    pub host_text_stale: bool,
}

/// How a runtime was entered, with the `render` export each entry guarantees.
#[derive(Clone, Copy)]
enum Entry {
    Widget {
        render: wasmi::TypedFunc<u32, ()>,
    },
    #[cfg(any(test, feature = "hermetic-host"))]
    TestModule,
}

/// A panic the guest reported through `host_test_panic` before it aborted.
#[cfg(any(test, feature = "hermetic-host"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestPanic {
    pub message: String,
    pub file: String,
    pub line: u32,
}

/// Why [`WasmWidgetRuntime::call_test_export`] did not return normally.
#[cfg(any(test, feature = "hermetic-host"))]
#[derive(Debug, thiserror::Error)]
pub enum TestExportError {
    #[error("the module has no `{0}` export of type `() -> ()`")]
    Missing(String),
    #[error("the test ran out of fuel after {0} units")]
    OutOfFuel(u64),
    #[error("the test trapped")]
    Trap(#[source] wasmi::Error),
}

/// Host-side limits for resources spawned on behalf of a widget.
pub use crate::runtime_limits::RuntimeResourceLimits;

/// Configuration for creating a [`WasmWidgetRuntime`].
///
/// All optional fields are applied **before** the WASM `init()` export runs,
/// so interceptors and KV are available from the widget's first instruction.
#[expect(missing_debug_implementations)]
pub struct RuntimeConfig {
    /// Instruction budget per frame (default: [`WasmWidgetRuntime::FUEL_PER_FRAME`]).
    pub fuel_per_frame: u64,
    /// Deck-wide system snapshot (timezone, time/date/number/temperature/unit
    /// formats, week start, next-alarm). Staged into the runtime before
    /// `init()` runs so the widget's first frame already sees the operator's
    /// values via `bmc_wasm_sdk::system::current()`. The runtime bumps the
    /// version counter once on install; subsequent deliveries arrive through
    /// [`WasmWidgetRuntime::deliver_system_update`].
    pub system: SystemSnapshot,
    /// Key-value storage directory for this widget.
    pub kv_store_path: Option<std::path::PathBuf>,
    /// Intercept fetch requests before they hit the network.
    /// Return `Some((status, body))` to short-circuit, `None` to proceed normally.
    pub fetch_interceptor: Option<FetchInterceptor>,
    /// Base-URL rewrites `(from_prefix, to_prefix)` applied at the last hop,
    /// ahead of secret substitution and the egress check — dev plumbing
    /// that points a widget's hard-coded API base at a simulator.
    pub url_rewrites: Vec<(String, String)>,
    /// Hermetic-run mode: refuse (and record) any live external I/O a fixture
    /// does not satisfy, instead of hitting the network.
    ///
    /// The capture harness sets this so a stale/missing fixture fails loudly
    /// rather than pulling live data into a visual baseline.
    pub hermetic: bool,
    /// Called when a fetch response is delivered. Use for recording/logging.
    pub fetch_observer: Option<FetchObserver>,
    /// Takes the guest's `host_log` lines; `None` sends them to `tracing`.
    #[cfg(any(test, feature = "hermetic-host"))]
    pub guest_log_sink: Option<GuestLogSink>,
    /// HTTP agent cloned into this runtime's fetch threads.
    ///
    /// The default creates an isolated pool.
    pub fetch_agent: FetchAgent,
    /// Enable recording of network events (SSDP, mDNS, WebSocket, etc.).
    /// Recorded events are drained via [`WasmWidgetRuntime::take_recorded_events`].
    pub record_events: bool,
    /// Pre-recorded event timeline for deterministic replay.
    pub event_fixtures: Vec<FixtureEvent>,
    /// Per-runtime caps for host-side resources such as fetches and sockets.
    pub resource_limits: RuntimeResourceLimits,
    /// Shared file whose exclusive lock permits one image decode at a time.
    pub image_decode_lock_path: Option<std::path::PathBuf>,
    /// MSAA samples used by the mesh atlas renderer. `0` disables mesh MSAA.
    pub mesh_msaa_samples: u32,
    /// Seed for the host RNG.
    ///
    /// - `None` keeps the default time-derived auto-seeding (the host picks a
    ///   non-zero seed from `monotonic_ms` on first use).
    /// - `Some(s)` honours the seed verbatim, including `Some(0)`. Note that
    ///   `Some(0)` makes the xorshift state stuck at zero (the RNG returns
    ///   `0` indefinitely); pick any non-zero seed for varied deterministic
    ///   output.
    pub rng_seed: Option<u64>,
    /// Sender for widget-perspective LED requests. Widgets call
    /// `led::set_effect()` / `led::stop()`; the runtime translates each call
    /// into a `LedRequest` published through this channel. `None` = LED
    /// control unavailable.
    pub led_request_sender: Option<std::sync::mpsc::Sender<crate::led_request::LedRequest>>,
    /// Bounded sender for the widget's catalogue requests. `None` = no store.
    pub store_request_sender:
        Option<std::sync::mpsc::SyncSender<crate::store_request::StoreRequest>>,
    /// Frame poll cadence (ms) capping the effective host wake while host-side
    /// animations are active, so a widget's `request_frame_after(longer)`
    /// (e.g. a 1Hz clock tick) does not starve cached-tree animation replays.
    /// Defaults to [`bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS`] (~30 fps), which
    /// matches the Deck's hardware ceiling for 3D content. Hosts on faster
    /// targets can lower this toward 16 ms (60 fps) per the BDK-266 NFR.
    pub animation_frame_delay_ms: u32,
    /// Initial widget params, staged into the runtime **before** the guest's `init()`
    /// runs so the widget's first frame already sees operator-configured values
    /// via `bmc_wasm_sdk::params::current()`. The manifest's per-`ParamKind` defaults
    /// are expected to be folded in by the caller (compositor / testbed).
    /// The runtime stores the table verbatim and does not re-apply defaults.
    ///
    /// The host bumps the version counter once when these are installed.
    /// The bump is observed by the guest's lazy `params::current()` fetch on first read,
    /// not as a separate `on_params_update` invocation (that hook only fires for **subsequent**
    /// deliveries through [`WasmWidgetRuntime::deliver_params_update`]).
    pub params:
        std::collections::BTreeMap<bmc_widget_manifest::ParamKey, bmc_widget_manifest::ParamValue>,
    /// Which credential slots are bound, staged before `init`
    /// so the widget's first frame renders live rather than degraded.
    pub credentials: CredentialView,
    pub credential_secrets: bmc_widget_protocol::CredentialSecrets,
    /// Per-instance asset cache, curried to this widget's bucket; `None` disables it.
    pub asset_cache: Option<crate::disk_cache::DiskCache>,
    /// Immutable package source for assets extracted from this widget's WASM.
    pub package_assets: Option<crate::PackageAssetStore>,
    /// Compositor token for asset-tag namespacing; `None` → synthetic `dev-N`.
    pub instance_token: Option<String>,
    /// The stored files the params name, by id; replaced whole by [`WasmWidgetRuntime::set_files`].
    pub files: HashMap<bmc_widget_manifest::FileHash, std::path::PathBuf>,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            fuel_per_frame: WasmWidgetRuntime::FUEL_PER_FRAME,
            system: SystemSnapshot::default(),
            kv_store_path: None,
            fetch_interceptor: None,
            url_rewrites: Vec::new(),
            hermetic: false,
            fetch_observer: None,
            #[cfg(any(test, feature = "hermetic-host"))]
            guest_log_sink: None,
            fetch_agent: FetchAgent::default(),
            record_events: false,
            event_fixtures: Vec::new(),
            resource_limits: RuntimeResourceLimits::default(),
            image_decode_lock_path: None,
            mesh_msaa_samples: 0,
            rng_seed: None,
            led_request_sender: None,
            store_request_sender: None,
            animation_frame_delay_ms: bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS,
            params: std::collections::BTreeMap::new(),
            credentials: CredentialView::default(),
            credential_secrets: bmc_widget_protocol::CredentialSecrets::default(),
            asset_cache: None,
            package_assets: None,
            instance_token: None,
            files: HashMap::new(),
        }
    }
}

/// Coalesced lifecycle work awaiting renderer-backed delivery.
/// Opposite edges preserve both hooks in committed order.
enum PendingHook {
    Wake,
    Sleep,
    SleepThenWake,
    WakeThenSleep,
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RendererAssetSuspensionObservation {
    pub svg_suspended: usize,
    pub bitmap_suspended: usize,
    pub mesh_suspended: usize,
    #[cfg(feature = "profiling")]
    pub svg_heap_bytes_released: u64,
    #[cfg(feature = "profiling")]
    pub svg_path_bytes_released: u64,
    #[cfg(feature = "profiling")]
    pub bitmap_released: u64,
    #[cfg(feature = "profiling")]
    pub mesh_bytes_released: u64,
    #[cfg(feature = "profiling")]
    pub svg_path_bytes_resident_total_before: u64,
    #[cfg(feature = "profiling")]
    pub svg_path_bytes_resident_total_after: u64,
    #[cfg(feature = "profiling")]
    pub bitmap_resident_total_before: u64,
    #[cfg(feature = "profiling")]
    pub bitmap_resident_total_after: u64,
    #[cfg(feature = "profiling")]
    pub mesh_bytes_resident_total_before: u64,
    #[cfg(feature = "profiling")]
    pub mesh_bytes_resident_total_after: u64,
}

impl RendererAssetSuspensionObservation {
    #[cfg(feature = "profiling")]
    fn start(renderer: &dyn Renderer) -> Self {
        Self {
            svg_path_bytes_resident_total_before: renderer.svg_resident_path_bytes(),
            bitmap_resident_total_before: renderer.bitmap_resident_bytes(),
            mesh_bytes_resident_total_before: renderer.mesh_resident_bytes(),
            ..Self::default()
        }
    }

    #[cfg(not(feature = "profiling"))]
    fn start(_renderer: &dyn Renderer) -> Self {
        Self::default()
    }

    #[cfg(feature = "profiling")]
    fn finish(mut self, renderer: &dyn Renderer) -> Self {
        self.svg_path_bytes_resident_total_after = renderer.svg_resident_path_bytes();
        self.bitmap_resident_total_after = renderer.bitmap_resident_bytes();
        self.mesh_bytes_resident_total_after = renderer.mesh_resident_bytes();
        self.svg_path_bytes_released = self
            .svg_path_bytes_resident_total_before
            .saturating_sub(self.svg_path_bytes_resident_total_after);
        self.bitmap_released = self
            .bitmap_resident_total_before
            .saturating_sub(self.bitmap_resident_total_after);
        self.mesh_bytes_released = self
            .mesh_bytes_resident_total_before
            .saturating_sub(self.mesh_bytes_resident_total_after);
        self
    }

    #[cfg(not(feature = "profiling"))]
    fn finish(self, _renderer: &dyn Renderer) -> Self {
        self
    }
}

#[cfg(feature = "profiling")]
fn suspend_svg_profiled(
    renderer: &mut dyn Renderer,
    tag: &str,
    instance_id: &str,
    raw_tag: &str,
    observation: &mut RendererAssetSuspensionObservation,
) -> AssetSuspendResult<bmc_ui::SvgId> {
    let deallocation_probe = bmc_render::profile::DeallocationProbe::start();
    let result = renderer.suspend_svg(tag);
    if let Some(probe) = deallocation_probe {
        let svg_heap_bytes_released = probe.finish();
        observation.svg_heap_bytes_released = observation
            .svg_heap_bytes_released
            .saturating_add(svg_heap_bytes_released);
        tracing::info!(
            target: bmc_render::profile::TARGET,
            instance_id,
            tag = raw_tag,
            svg_heap_bytes_released,
            "widget SVG heap released"
        );
    }
    result
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RendererAssetRestorationObservation {
    pub svg_restored: usize,
    pub bitmap_restored: usize,
    pub mesh_restored: usize,
    pub already_resident: usize,
    pub skipped: usize,
}

enum RendererAssetRestore {
    Restored,
    AlreadyResident,
    Skipped,
}

#[derive(Debug, PartialEq, Eq)]
enum DeadOverlayBackground {
    PreserveFrame,
    ReplaceFrame,
}

impl DeadOverlayBackground {
    fn for_stopped_widget(renderer_asset_failure: Option<&str>) -> Self {
        if renderer_asset_failure.is_some() {
            Self::ReplaceFrame
        } else {
            Self::PreserveFrame
        }
    }

    fn scrim(self) -> Color {
        match self {
            Self::PreserveFrame => BLACK.with_alpha(0.69),
            Self::ReplaceFrame => BLACK,
        }
    }
}

pub(super) struct RendererAssetRestorer<'a> {
    instance_id: &'a str,
    asset_cache: Option<&'a crate::disk_cache::DiskCache>,
    package_assets: Option<&'a crate::PackageAssetStore>,
    renderer_assets: &'a mut crate::renderer_assets::RendererAssetLedger,
    profile_sections: &'a mut BTreeMap<String, u64>,
    has_pending: bool,
    resolved: HashSet<RendererAssetId>,
    observation: RendererAssetRestorationObservation,
    failure: Option<String>,
    #[cfg(feature = "profiling")]
    restore_us: u64,
}

impl<'a> RendererAssetRestorer<'a> {
    pub(super) fn new(
        instance_id: &'a str,
        asset_cache: Option<&'a crate::disk_cache::DiskCache>,
        package_assets: Option<&'a crate::PackageAssetStore>,
        renderer_assets: &'a mut crate::renderer_assets::RendererAssetLedger,
        profile_sections: &'a mut BTreeMap<String, u64>,
    ) -> Self {
        let has_pending = renderer_assets.has_pending_restorable();
        Self {
            instance_id,
            asset_cache,
            package_assets,
            renderer_assets,
            profile_sections,
            has_pending,
            resolved: HashSet::new(),
            observation: RendererAssetRestorationObservation::default(),
            failure: None,
            #[cfg(feature = "profiling")]
            restore_us: 0,
        }
    }

    fn resolve(&mut self, renderer: &mut dyn Renderer, id: RendererAssetId) -> bool {
        if self.failure.is_some() {
            return false;
        }
        if is_host_renderer_asset(id) {
            return true;
        }
        if !self.renderer_assets.owns(id) {
            if self.renderer_assets.should_warn_unowned() {
                tracing::warn!(
                    instance_id = self.instance_id,
                    asset_kind = id.kind_name(),
                    asset_id = id.to_ffi(),
                    "widget draw skipped an unowned renderer asset; further warnings suppressed"
                );
            }
            return false;
        }
        if !self.has_pending {
            return true;
        }
        if !self.resolved.insert(id) {
            return true;
        }
        let Some((raw_tag, record)) = self.renderer_assets.pending_by_id(id) else {
            return true;
        };
        let restore_started = Instant::now();
        let restore_result = restore_renderer_asset(
            self.instance_id,
            self.asset_cache,
            self.package_assets,
            renderer,
            &raw_tag,
            &record,
        );
        let restore_us = u64::try_from(restore_started.elapsed().as_micros()).unwrap_or(u64::MAX);
        #[cfg(feature = "profiling")]
        {
            self.restore_us = self.restore_us.saturating_add(restore_us);
        }
        match restore_result {
            Ok(RendererAssetRestore::Restored) => {
                self.renderer_assets.mark_resident(&raw_tag);
                *self
                    .profile_sections
                    .entry("asset_restore_us".to_owned())
                    .or_default() += restore_us;
                match record.kind {
                    RendererAssetKind::Svg => self.observation.svg_restored += 1,
                    RendererAssetKind::Bitmap(_) => self.observation.bitmap_restored += 1,
                    RendererAssetKind::Mesh => self.observation.mesh_restored += 1,
                }
                #[cfg(feature = "profiling")]
                tracing::info!(
                    target: bmc_render::profile::TARGET,
                    instance_id = self.instance_id,
                    tag = %raw_tag,
                    asset_kind = record.kind.name(),
                    asset_id = record.id.to_ffi(),
                    "widget renderer asset restored on demand"
                );
            }
            Ok(RendererAssetRestore::AlreadyResident) => {
                self.observation.already_resident += 1;
                self.renderer_assets.mark_resident(&raw_tag);
            }
            Ok(RendererAssetRestore::Skipped) => {
                self.observation.skipped += 1;
                self.renderer_assets.disable_restoration(&raw_tag);
            }
            Err(error) => {
                tracing::error!(
                    instance_id = self.instance_id,
                    %error,
                    "renderer asset restoration failed"
                );
                self.failure = Some(error);
                return false;
            }
        }
        self.has_pending = self.renderer_assets.has_pending_restorable();
        true
    }

    pub(super) fn finish(self) -> Result<Option<RendererAssetRestorationObservation>, String> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        let observation = self.observation;
        let demand_work = observation.svg_restored
            + observation.bitmap_restored
            + observation.mesh_restored
            + observation.already_resident
            + observation.skipped;
        if demand_work == 0 {
            return Ok(None);
        }
        #[cfg(feature = "profiling")]
        tracing::info!(
            target: bmc_render::profile::TARGET,
            instance_id = self.instance_id,
            svg_restored = observation.svg_restored,
            bitmap_restored = observation.bitmap_restored,
            mesh_restored = observation.mesh_restored,
            already_resident = observation.already_resident,
            assets_skipped = observation.skipped,
            restore_us = self.restore_us,
            "widget renderer assets restored on demand"
        );
        Ok(Some(observation))
    }
}

fn is_host_renderer_asset(id: RendererAssetId) -> bool {
    matches!(id, RendererAssetId::Svg(id) if id.to_wire() >= SVG_RESERVED_MIN)
}

impl RendererAssetResolver for RendererAssetRestorer<'_> {
    fn resolve_svg(&mut self, renderer: &mut dyn Renderer, id: SvgId) -> bool {
        self.resolve(renderer, RendererAssetId::Svg(id))
    }

    fn resolve_bitmap(&mut self, renderer: &mut dyn Renderer, id: BitmapId) -> bool {
        self.resolve(renderer, RendererAssetId::Bitmap(id))
    }

    fn resolve_mesh(&mut self, renderer: &mut dyn Renderer, id: MeshId) -> bool {
        self.resolve(renderer, RendererAssetId::Mesh(id))
    }
}

fn restore_renderer_asset(
    instance_id: &str,
    asset_cache: Option<&crate::disk_cache::DiskCache>,
    package_assets: Option<&crate::PackageAssetStore>,
    renderer: &mut dyn Renderer,
    raw_tag: &str,
    record: &RendererAssetRecord,
) -> Result<RendererAssetRestore, String> {
    let tag = namespaced_tag(instance_id, raw_tag);
    let already_resident = match (record.kind, record.id) {
        (RendererAssetKind::Svg, RendererAssetId::Svg(expected)) => {
            renderer.svg_tag_state(&tag) == AssetTagState::Resident(expected)
        }
        (RendererAssetKind::Bitmap(_), RendererAssetId::Bitmap(expected)) => {
            renderer.bitmap_tag_state(&tag) == AssetTagState::Resident(expected)
        }
        (RendererAssetKind::Mesh, RendererAssetId::Mesh(expected)) => {
            renderer.mesh_tag_state(&tag) == AssetTagState::Resident(expected)
        }
        _ => false,
    };
    if already_resident {
        return Ok(RendererAssetRestore::AlreadyResident);
    }
    let restored = match &record.backing {
        AssetBacking::Package(id) => {
            restore_package_asset(package_assets, renderer, raw_tag, &tag, record, *id)?
        }
        AssetBacking::FlashCache(key) => {
            let Some(cache) = asset_cache else {
                return Ok(RendererAssetRestore::Skipped);
            };
            let Some(blob) = cache.get(key) else {
                return Ok(RendererAssetRestore::Skipped);
            };
            let Some((width, height)) = cached_bitmap_dimensions(&blob) else {
                cache.evict(key);
                return Ok(RendererAssetRestore::Skipped);
            };
            renderer
                .register_bitmap_rgba(&tag, blob.bytes(), width, height)
                .map(RendererAssetId::Bitmap)
        }
        AssetBacking::Pinned | AssetBacking::Unsaved => return Ok(RendererAssetRestore::Skipped),
    };
    let Some(restored) = restored else {
        return Err(format!(
            "renderer failed to register asset while restoring {raw_tag}"
        ));
    };
    if restored == record.id {
        Ok(RendererAssetRestore::Restored)
    } else {
        Err(format!(
            "asset reservation changed while restoring {raw_tag}"
        ))
    }
}

fn restore_package_asset(
    package_assets: Option<&crate::PackageAssetStore>,
    renderer: &mut dyn Renderer,
    raw_tag: &str,
    tag: &str,
    record: &RendererAssetRecord,
    id: bmc_ui::PackageAssetId,
) -> Result<Option<RendererAssetId>, String> {
    let Some(store) = package_assets else {
        return Err(format!(
            "package store unavailable while restoring {raw_tag}"
        ));
    };
    let kind = match record.kind {
        RendererAssetKind::Svg => bmc_ui::PackageAssetKind::Svg,
        RendererAssetKind::Bitmap(_) => bmc_ui::PackageAssetKind::Bitmap,
        RendererAssetKind::Mesh => bmc_ui::PackageAssetKind::Mesh,
    };
    let payload = store
        .load(kind, id)
        .map_err(|error| format!("load package asset {raw_tag}: {error}"))?;
    let restored = match record.kind {
        RendererAssetKind::Svg => renderer
            .register_svg(tag, &payload)
            .map(RendererAssetId::Svg),
        RendererAssetKind::Bitmap(bmc_wasm_protocol::BitmapSampling::Linear) => renderer
            .register_bitmap(tag, &payload)
            .map(RendererAssetId::Bitmap),
        RendererAssetKind::Bitmap(bmc_wasm_protocol::BitmapSampling::Nearest) => renderer
            .register_bitmap_nearest(tag, &payload)
            .map(RendererAssetId::Bitmap),
        RendererAssetKind::Mesh => renderer
            .register_mesh(tag, &payload)
            .map(RendererAssetId::Mesh),
    };
    Ok(restored)
}

/// A validated WebAssembly widget and its shared engine.
#[expect(missing_debug_implementations)]
pub struct WasmWidgetModule {
    module: wasmi::Module,
}

impl WasmWidgetModule {
    /// Validate a WebAssembly widget using the runtime's process-wide configuration.
    pub fn compile(wasm_bytes: &[u8]) -> Result<Self> {
        let started = Instant::now();
        let span = tracing::trace_span!("wasm_module_compile", bytes = wasm_bytes.len());
        let _entered = span.enter();
        let result = (|| {
            crate::package_assets::reject_embedded_package_assets(wasm_bytes)?;
            let mut engine_config = wasmi::Config::default();
            engine_config.consume_fuel(true);
            // Wasmi 2.0's EngineStacks::reuse_or_new allocates on pool exhaustion;
            // execute_root_func resets reused stacks and CallStack::push zero-fills
            // every newly live local slot. Re-audit on upgrade.
            engine_config.set_max_cached_stacks(4);
            // Disable Wasm proposals not used by our Rust-compiled widgets.
            // Saves validation/translation overhead.
            engine_config.wasm_tail_call(false);
            engine_config.wasm_multi_memory(false);
            engine_config.wasm_memory64(false);
            engine_config.wasm_extended_const(false);
            engine_config.wasm_custom_page_sizes(false);
            engine_config.wasm_wide_arithmetic(false);
            let engine = wasmi::Engine::new(&engine_config);
            // Wasmi validates eagerly; its default lazy mode defers function translation.
            // First call stores translated code in the shared engine's code map.
            // That call consumes 7 fuel per function-body byte from its Store;
            // later sibling instances do not pay.
            let module = wasmi::Module::new(&engine, wasm_bytes)?;
            Ok(Self { module })
        })();
        match &result {
            Ok(_) => tracing::trace!(
                elapsed_us = started.elapsed().as_micros(),
                "wasm module compiled"
            ),
            Err(error) => {
                tracing::trace!(elapsed_us = started.elapsed().as_micros(), %error, "wasm module compilation failed");
            }
        }
        result
    }
}

/// WebAssembly widget runtime.
///
/// Executes WASM modules in a sandboxed environment with fuel metering.
/// The GPU renderer is owned by the caller and installed for each
/// render scope via [`Self::with_renderer`].
#[expect(missing_debug_implementations)]
pub struct WasmWidgetRuntime {
    pub(super) store: wasmi::Store<HostState>,
    pub(super) instance: wasmi::Instance,
    entry: Entry,
    /// Optional guest export called best-effort during teardown.
    /// Symmetric counterpart to `init`; gives a widget a chance to release
    /// its own ephemeral state before the host-side safety sweep runs.
    unload_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Optional guest export fired for every params-snapshot delivery
    /// **after** the initial one.
    /// The first delivery is observed through `params::current()` inside `init`.
    /// Subsequent deliveries arrive via [`Self::deliver_params_update`], which calls
    /// this hook under [`Lifecycle::ParamsUpdate`].
    on_params_update_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Optional guest export fired for every system-snapshot delivery
    /// **after** the initial one. Sibling of [`Self::on_params_update_func`]
    /// for the `system` channel; isolating the two hooks lets a widget diff
    /// `system::current()` vs `system::previous()` inside this export without
    /// risking a stale read on the params channel (which doesn't rotate
    /// on a system-only delivery).
    on_system_update_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Sibling of the two above for the credential channel.
    on_credentials_update_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Optional guest export fired once per Wayland drain that delivered touch
    /// activity. A widget that wants to respond to touch must export this and
    /// call `request_frame()` from it — the host never force-renders on touch,
    /// so without the hook the widget's touch is dropped.
    on_touch_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Optional guest export fired when the Deck's own SSID or IP changed.
    /// The widget re-reads `network::info()` and calls `request_frame()`
    /// if the change is visible on its current screen —
    /// the host never force-renders on network changes.
    on_network_update_func: Option<wasmi::TypedFunc<(), ()>>,
    /// Optional guest exports fired on the dormancy/wake edge.
    on_wake_func: Option<wasmi::TypedFunc<(), ()>>,
    on_sleep_func: Option<wasmi::TypedFunc<(), ()>>,

    /// Optional guest export that receives timer ticks;
    /// timers start only when it is present.
    pub(super) on_timer_func: Option<wasmi::TypedFunc<(u32, u32), ()>>,
    pending_hook: Option<PendingHook>,
    protocol_version: (u16, u16, u16),
    /// Instruction budget reset before each WASM frame execution.
    pub(super) fuel_per_frame: u64,
    /// The first trap the guest took; once set, the guest is never entered again.
    ///
    /// A trap cuts the guest's wasm frames without running their epilogues,
    /// so `__stack_pointer` keeps whatever value it had when the trap fired,
    /// and the guest's own state can be left halfway through an update.
    pub(super) guest_trap: Option<anyhow::Error>,
    #[cfg(feature = "capture")]
    lifecycle_trap: Option<anyhow::Error>,
    last_asset_suspension: Option<RendererAssetSuspensionObservation>,
    #[cfg(feature = "profiling")]
    wasm_w: ii_stopwatch::StopWatch,
    #[cfg(feature = "profiling")]
    wasm_every: ii_stopwatch::Every,
}

impl WasmWidgetRuntime {
    /// Maximum fuel per frame, one unit per Wasm operator.
    pub const FUEL_PER_FRAME: u64 = 25_000_000;

    /// Create a new runtime from WASM bytes.
    ///
    /// See [`Self::from_module`] for the initialization contract.
    pub fn new(
        wasm_bytes: &[u8],
        width: u32,
        height: u32,
        viewport_shape: bmc_ui::ViewportShape,
        display: DisplayInfo,
        initial_system_time: DateTime<FixedOffset>,
        config: RuntimeConfig,
    ) -> Result<Self> {
        let module = WasmWidgetModule::compile(wasm_bytes)?;
        Self::from_module(
            &module,
            width,
            height,
            viewport_shape,
            display,
            initial_system_time,
            config,
        )
    }

    /// Create per-instance runtime state from an already validated widget module.
    ///
    /// The renderer is owned by the caller; reach it per-frame via
    /// [`Self::with_renderer`]. `width` / `height` describe widget surface
    /// dimensions and are also installed on `HostState` before `init()` runs.
    ///
    /// All configuration from [`RuntimeConfig`] is applied **before** the WASM
    /// `init()` export runs, so interceptors, KV, and event fixtures are available
    /// from the widget's first instruction.
    pub fn from_module(
        module: &WasmWidgetModule,
        width: u32,
        height: u32,
        viewport_shape: bmc_ui::ViewportShape,
        display: DisplayInfo,
        initial_system_time: DateTime<FixedOffset>,
        config: RuntimeConfig,
    ) -> Result<Self> {
        Self::from_module_with_entry(
            module,
            width,
            height,
            viewport_shape,
            display,
            initial_system_time,
            config,
            EntryPolicy::Widget,
        )
    }

    /// [`Self::from_module`], entering the module as `entry` says.
    #[expect(
        clippy::too_many_arguments,
        reason = "`from_module`'s arguments plus the entry policy"
    )]
    pub fn from_module_with_entry(
        module: &WasmWidgetModule,
        width: u32,
        height: u32,
        viewport_shape: bmc_ui::ViewportShape,
        display: DisplayInfo,
        initial_system_time: DateTime<FixedOffset>,
        config: RuntimeConfig,
        entry: EntryPolicy,
    ) -> Result<Self> {
        let started = Instant::now();
        let span = tracing::trace_span!("wasm_runtime_instantiate", width, height);
        let _entered = span.enter();
        let result = Self::from_module_inner(
            module,
            width,
            height,
            viewport_shape,
            display,
            initial_system_time,
            config,
            entry,
        );
        match &result {
            Ok(_) => tracing::trace!(
                elapsed_us = started.elapsed().as_micros(),
                "wasm runtime instantiated"
            ),
            Err(error) => {
                tracing::trace!(elapsed_us = started.elapsed().as_micros(), %error, "wasm runtime instantiation failed");
            }
        }
        result
    }

    #[expect(
        clippy::too_many_lines,
        reason = "construction sets up store, linker, host state, and stages \
                  all RuntimeConfig fields before init() runs — splitting helpers \
                  would scatter the ordering contract"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "`from_module`'s arguments plus the entry policy"
    )]
    fn from_module_inner(
        module: &WasmWidgetModule,
        width: u32,
        height: u32,
        viewport_shape: bmc_ui::ViewportShape,
        display: DisplayInfo,
        initial_system_time: DateTime<FixedOffset>,
        config: RuntimeConfig,
        entry: EntryPolicy,
    ) -> Result<Self> {
        // `mesh_msaa_samples` belongs to the caller-owned `FemtoVgRenderer` and is
        // dropped here via `..`. The field stays on `RuntimeConfig` so the capture
        // binary can plumb it through to its `FemtoVgRenderer::new` call.
        let RuntimeConfig {
            fuel_per_frame,
            system,
            kv_store_path,
            fetch_interceptor,
            url_rewrites,
            hermetic,
            fetch_observer,
            #[cfg(any(test, feature = "hermetic-host"))]
            guest_log_sink,
            fetch_agent,
            record_events,
            event_fixtures,
            resource_limits,
            image_decode_lock_path,
            rng_seed,
            led_request_sender,
            store_request_sender,
            animation_frame_delay_ms,
            params,
            credentials,
            credential_secrets,
            asset_cache,
            package_assets,
            instance_token,
            files,
            ..
        } = config;

        let engine = module.module.engine();

        let host_state = HostState::new(resource_limits, initial_system_time, fetch_agent);

        let mut store = wasmi::Store::new(engine, host_state);
        store.set_fuel(fuel_per_frame)?;

        let mut linker = Linker::new(engine);
        super::imports::register_host_functions(&mut linker, entry)?;

        // Stage geometry + all RuntimeConfig before instantiation. wasmi runs
        // the module's `start` section eagerly inside `instantiate_and_start`,
        // so staging here guarantees no guest code — start section or later
        // exports — ever observes the zero defaults from `HostState::new`.
        let state = store.data_mut();
        state.widget_width = width;
        state.widget_height = height;
        state.viewport_shape = viewport_shape;
        state.display_width = display.width;
        state.display_height = display.height;
        state.display_shape = display.shape;
        state.display_dpi = display.dpi;
        state.kv_store_path = kv_store_path;
        state.asset_cache = asset_cache;
        state.package_assets = package_assets;
        state.image_decode_lock_path = image_decode_lock_path;
        if let Some(token) = instance_token {
            state.set_instance_id(token);
        }
        state.fetch_interceptor = fetch_interceptor;
        state.url_rewrites = url_rewrites;
        state.hermetic = hermetic.then(HermeticRun::default);
        state.fetch_observer = fetch_observer;
        #[cfg(any(test, feature = "hermetic-host"))]
        {
            state.guest_log_sink = guest_log_sink;
        }
        state.record_events = record_events;
        state.rng_state = rng_seed;
        state.led_request_sender = led_request_sender;
        state.store_request_sender = store_request_sender;
        state.frame_schedule.animation_frame_delay_ms = animation_frame_delay_ms;
        state.set_language(system.settings.language);
        // Stage the initial snapshots before `init` runs so the guest's
        // first `params::current()` / `system::current()` calls observe
        // operator-configured values, not defaults.
        //
        // Both channels always replace — including the empty-params
        // and default-system cases — so the post-construction invariant
        // is uniform: version is always ≥ 1, and the SDK's first fetch
        // always hits a real snapshot rather than the v0 placeholder.
        // Subsequent operator changes go through `deliver_*_update`,
        // which bumps again and fires `on_params_update`.
        state.params.replace(ParamsSnapshot::new(params));
        state.system.replace(system);
        state.credentials.replace(credentials);
        state.credential_secrets = credential_secrets;
        state.files = files;
        if !event_fixtures.is_empty() {
            state.event_fixtures = Some(crate::host_api::FixtureEventState {
                events: event_fixtures,
                cursor: 0,
                ws_event_txs: HashMap::new(),
                socket_event_txs: HashMap::new(),
                mdns_event_txs: HashMap::new(),
                ssdp_event_txs: HashMap::new(),
                udp_event_txs: HashMap::new(),
            });
        }
        let instance_id = state.instance_id.as_str().to_owned();

        // State is staged; instantiate (running `start`, if any) and resolve exports.
        let instance = linker.instantiate_and_start(&mut store, &module.module)?;
        let protocol_version = check_protocol_version(instance, &mut store)?;
        store.data_mut().widget_protocol_version = Some(protocol_version);
        let entered = match entry {
            EntryPolicy::Widget => Entry::Widget {
                render: instance.get_typed_func::<u32, ()>(&store, "render")?,
            },
            #[cfg(any(test, feature = "hermetic-host"))]
            EntryPolicy::TestModule => Entry::TestModule,
        };
        let unload_func = instance.get_typed_func::<(), ()>(&store, "unload").ok();
        let on_params_update_func = instance
            .get_typed_func::<(), ()>(&store, "on_params_update")
            .ok();
        let on_system_update_func = instance
            .get_typed_func::<(), ()>(&store, "on_system_update")
            .ok();
        let on_credentials_update_func = instance
            .get_typed_func::<(), ()>(&store, "on_credentials_update")
            .ok();
        let on_touch_func = instance.get_typed_func::<(), ()>(&store, "on_touch").ok();
        let on_network_update_func = instance
            .get_typed_func::<(), ()>(&store, "on_network_update")
            .ok();
        let on_wake_func = instance.get_typed_func::<(), ()>(&store, "on_wake").ok();
        let on_sleep_func = instance.get_typed_func::<(), ()>(&store, "on_sleep").ok();
        let on_timer_func = instance
            .get_typed_func::<(u32, u32), ()>(&store, ON_TIMER_EXPORT)
            .ok();
        store
            .data_mut()
            .timers
            .set_exports_on_timer(on_timer_func.is_some());
        tracing::info!(
            instance_id = %instance_id,
            width,
            height,
            has_unload = unload_func.is_some(),
            has_on_params_update = on_params_update_func.is_some(),
            has_on_system_update = on_system_update_func.is_some(),
            has_on_touch = on_touch_func.is_some(),
            has_on_network_update = on_network_update_func.is_some(),
            has_on_timer = on_timer_func.is_some(),
            "runtime instantiated"
        );

        // Call init — all host config (including widget dimensions) is in place.
        // The guest reads its viewport via `widget_size()` / `host_widget_size`
        // rather than init arguments, so the typed func is `() -> ()`.
        if entry == EntryPolicy::Widget
            && let Ok(init_func) = instance.get_typed_func::<(), ()>(&store, "init")
        {
            tracing::trace!(instance_id = %instance_id, "calling widget init");
            in_lifecycle(&mut store, Lifecycle::Init, |s| init_func.call(s, ()))?;
            tracing::trace!(instance_id = %instance_id, "widget init completed");
        }

        Ok(Self {
            store,
            instance,
            entry: entered,
            unload_func,
            on_params_update_func,
            on_system_update_func,
            on_credentials_update_func,
            on_touch_func,
            on_network_update_func,
            on_wake_func,
            on_sleep_func,
            on_timer_func,
            pending_hook: None,
            protocol_version,
            fuel_per_frame,
            guest_trap: None,
            #[cfg(feature = "capture")]
            lifecycle_trap: None,
            last_asset_suspension: None,
            #[cfg(feature = "profiling")]
            wasm_w: ii_stopwatch::StopWatch::default(),
            #[cfg(feature = "profiling")]
            wasm_every: ii_stopwatch::Every::new(std::time::Duration::from_secs(5)),
        })
    }

    /// Render a frame. Caller calls `begin_frame` on its renderer before and
    /// `flush` after, with this call bracketed by [`Self::with_renderer`].
    ///
    /// On animation-only frames (no pending input, host auto-requested),
    /// skips WASM execution and re-renders from cached tree data.
    ///
    /// A widget that traps is never entered again:
    /// [`RenderStatus::Dead`] is returned from then on.
    pub fn render(&mut self, delta_ms: u32, target: TargetContents) -> Result<RenderStatus> {
        ensure!(
            target == TargetContents::Cleared || self.store.data().renderer_ptr.is_some(),
            "a render over a kept target runs inside `with_renderer`, which can clear it"
        );
        let status = self.render_frame(delta_ms, target);
        Self::finish_render(self.store.data_mut());
        status
    }

    /// Settle the render's target, and account for what it drew besides one tree.
    fn finish_render(state: &mut HostState) {
        if state.layered.settle() {
            let mut ptr = state
                .renderer_ptr
                .expect("BUG: `render` refuses a kept target outside `with_renderer`");
            // SAFETY: as in `render_cached_tree`.
            unsafe { ptr.as_mut() }.clear_frame();
        }
        let extras = std::mem::take(&mut state.frame_extras);
        if extras.owe_every_buffer() {
            state.last_repaint = if extras.trees_walked == 0 {
                FrameRepaint::OutsideTree
            } else {
                FrameRepaint::Full
            };
            state.layered.owe_every_buffer();
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "carries trace-level instrumentation for BDK-293 hot-reload freeze investigation; remove the expect when the tracing comes back out"
    )]
    fn render_frame(&mut self, delta_ms: u32, target: TargetContents) -> Result<RenderStatus> {
        let render_func = match self.entry {
            Entry::Widget { render } => render,
            #[cfg(any(test, feature = "hermetic-host"))]
            Entry::TestModule => bail!("a test module does not render"),
        };
        let state = self.store.data_mut();
        state.last_asset_restoration = None;
        state.last_repaint = FrameRepaint::NoTree;
        state.last_layer = None;
        state.layered.hold_target(target);
        tracing::trace!(
            instance_id = %state.instance_id,
            delta_ms,
            trapped = self.guest_trap.is_some(),
            cached_tree = state.cached_tree.is_some(),
            interaction_pending = state.walk.interaction.has_pending_events(),
            animation_only_candidate = state.frame_schedule.is_animation_only_frame(),
            deferred_wasm_render_at_ms = state.frame_schedule.deferred_wasm_render_at_ms,
            monotonic_ms = state.monotonic_ms,
            "render start"
        );

        if let Some(error) = &state.renderer_asset_failure {
            tracing::error!(instance_id = %state.instance_id, %error, "widget renderer assets failed");
            state.walk.interaction.begin_frame();
            state.begin_render_frame();
            Self::draw_dead_overlay(state, DeadOverlayBackground::ReplaceFrame);
            return Ok(RenderStatus::Dead);
        }

        // Dead widget — show overlay on every frame.
        if self.guest_trap.is_some() {
            state.walk.interaction.begin_frame();
            state.begin_render_frame();
            Self::render_stopped_cached_tree(state, delta_ms);
            let background =
                DeadOverlayBackground::for_stopped_widget(state.renderer_asset_failure.as_deref());
            Self::draw_dead_overlay(state, background);
            tracing::trace!(instance_id = %state.instance_id, "render skipped because widget is dead");
            return Ok(RenderStatus::Dead);
        }

        // Decide frame type BEFORE begin_frame consumes events
        let animation_only = state.will_replay_cached_tree();

        // The deadline has done its job once the guest is running again.
        if state.deferred_wasm_render_due() {
            state.frame_schedule.deferred_wasm_render_at_ms = None;
        }

        state.walk.interaction.begin_frame();
        state.begin_render_frame();
        state.delta_ms = delta_ms;

        if animation_only {
            if !Self::render_cached_tree(state, delta_ms) {
                Self::draw_dead_overlay(state, DeadOverlayBackground::ReplaceFrame);
                return Ok(RenderStatus::Dead);
            }
            tracing::trace!(
                instance_id = %state.instance_id,
                delta_ms,
                "render replayed cached tree without wasm"
            );
            return Ok(RenderStatus::Ok);
        }

        // Full WASM frame: compute real elapsed time since last WASM render
        // (not just the animation frame's ~0-16ms delta).
        let wasm_delta = (state.monotonic_ms - state.frame_schedule.last_wasm_render_at_ms) as u32;
        state.frame_schedule.last_wasm_render_at_ms = state.monotonic_ms;
        state.guest_tree = GuestTree::Pending;

        // Full frame: run WASM with per-frame fuel budget.
        self.store.set_fuel(self.fuel_per_frame)?;
        let wasm_t0 = Instant::now();
        ii_stopwatch::stopwatch_start!(self.wasm_w);
        tracing::trace!(
            instance_id = %self.store.data().instance_id,
            wasm_delta,
            fuel_per_frame = self.fuel_per_frame,
            "calling widget render"
        );
        let call_result = in_lifecycle(&mut self.store, Lifecycle::Render, |s| {
            render_func.call(s, wasm_delta)
        });
        ii_stopwatch::stopwatch_stop!(self.wasm_w);

        #[cfg(feature = "profiling")]
        if ii_stopwatch::every_expired!(self.wasm_every) {
            let rss = bmc_render::proc_mem::read_self_rss();
            let vm_rss_kb = rss.map_or(0, |s| s.vm_rss_kb);
            let rss_shmem_kb = rss.map_or(0, |s| s.rss_shmem_kb);
            tracing::info!(
                target: bmc_render::profile::TARGET,
                "wasm_tick {wasm} vm_rss_kb={vm_rss_kb} rss_shmem_kb={rss_shmem_kb}",
                wasm = self.wasm_w,
            );
            // Each profiling span's share of cumulative guest fuel
            // — which spans dominate the wasm render on this hardware.
            //
            // Read-only: the host never drains `profile_sections`,
            // and draining here would starve the testbed's per-frame capture.
            let sections = &self.store.data().profile_sections;
            let total: u64 = sections.values().sum();
            if total > 0 {
                let mut ranked: Vec<(&str, u64)> = sections
                    .iter()
                    .map(|(name, fuel)| (name.as_str(), *fuel))
                    .collect();
                ranked.sort_unstable_by_key(|(_, fuel)| std::cmp::Reverse(*fuel));
                #[expect(
                    clippy::integer_division,
                    reason = "an integer percent is the intended log format"
                )]
                let shares = ranked
                    .iter()
                    .take(6)
                    .map(|(name, fuel)| format!("{name}={}%", fuel * 100 / total))
                    .collect::<Vec<_>>()
                    .join(" ");
                tracing::info!(target: bmc_render::profile::TARGET, "wasm_sections {shares}");
            }
            ii_stopwatch::stopwatch_reset!(self.wasm_w);
        }

        match call_result {
            Ok(()) => {
                let wasm_us = wasm_t0.elapsed().as_micros() as u32;
                let state = self.store.data_mut();
                #[cfg(feature = "frame-timings")]
                {
                    state.last_timings.wasm_us = wasm_us;
                }
                if state.renderer_asset_failure.is_some() {
                    Self::draw_dead_overlay(state, DeadOverlayBackground::ReplaceFrame);
                    return Ok(RenderStatus::Dead);
                }
                tracing::trace!(
                    instance_id = %self.store.data().instance_id,
                    wasm_delta,
                    wasm_us,
                    wants_next_frame = self.wants_next_frame(),
                    next_frame_delay_ms = self.next_frame_delay(),
                    has_deferred_render = self.has_deferred_render(),
                    "widget render completed"
                );
                Ok(RenderStatus::Ok)
            }
            Err(e) if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) => {
                let _ = self.record_guest_trap("render", &e);
                let state = self.store.data_mut();
                if state.guest_tree == GuestTree::Committed {
                    state.begin_render_frame();
                } else {
                    Self::render_stopped_cached_tree(state, delta_ms);
                }
                let background = DeadOverlayBackground::for_stopped_widget(
                    state.renderer_asset_failure.as_deref(),
                );
                Self::draw_dead_overlay(state, background);
                Ok(RenderStatus::Dead)
            }
            Err(e) => {
                let _ = self.record_guest_trap("render", &e);
                Err(e.into())
            }
        }
    }

    /// Re-render the last successfully submitted tree (no WASM execution).
    ///
    /// Runs the cached `Node` through the layout-and-render pipeline
    /// without deserializing it again.
    ///
    /// Invariant: callers must be inside a [`Self::with_renderer`] scope so
    /// `HostState::renderer_ptr` is installed; the `expect` below asserts the
    /// host's own invariant, not the guest's.
    fn render_cached_tree(state: &mut HostState, delta_ms: u32) -> bool {
        state.last_asset_restoration = None;
        if state.cached_tree.is_none() {
            return true;
        }
        let target = state.layered.take_target();
        let mut ptr = state
            .renderer_ptr
            .expect("BUG: render_cached_tree called outside `with_renderer` scope");
        // SAFETY: `ptr` was installed by `WasmWidgetRuntime::with_renderer` on this
        // thread; single-threaded wasmi dispatch keeps it unique for this borrow.
        let renderer: &mut dyn Renderer = unsafe { ptr.as_mut() };
        Self::layout_cached_tree(state, renderer, delta_ms, target)
    }

    fn layout_cached_tree(
        state: &mut HostState,
        renderer: &mut dyn Renderer,
        delta_ms: u32,
        target: TargetContents,
    ) -> bool {
        let Some(CachedTree {
            node: ref tree_node,
            width,
            height,
            ref hashes,
        }) = state.cached_tree
        else {
            return true;
        };
        let now_unix_secs = state.system_time.timestamp();
        let mut timings = FrameTimings::default();

        // The key moves with an asset restored since the capture, whose pixels a static draw
        // may show though the tree is unchanged, and with a `RelTime` label that changed width
        // and resized the static content around it.
        // The recapture is also the draw a suspended asset is restored on.
        let tree = state.layer_frame(tree_node, hashes.static_bytes, false, now_unix_secs);
        let frame = state.layered.begin(renderer, tree, target, width, height);
        let mut ctx = bmc_render::ProcessContext {
            layout_outlines: state.layout_outlines.is_some(),
            stroke_outlines: bmc_render::tree::debug_layout_enabled(),
            ..state.layered.walk_context(
                &frame,
                Some(&hashes.nodes),
                state
                    .walk
                    .next_context(delta_ms, now_unix_secs, &state.host_intl),
            )
        };
        let mut resolver = RendererAssetRestorer::new(
            state.instance_id.as_str(),
            state.asset_cache.as_ref(),
            state.package_assets.as_ref(),
            &mut state.renderer_assets,
            &mut state.profile_sections,
        );
        let render_result = layout_and_render_with_asset_resolver(
            tree_node,
            width,
            height,
            renderer,
            &mut resolver,
            &mut timings,
            &mut ctx,
        );
        match resolver.finish() {
            Ok(observation) => state.last_asset_restoration = observation,
            Err(error) => {
                state.renderer_asset_failure = Some(error);
                state.layered.fail_walk(renderer, &frame);
                return false;
            }
        }
        #[cfg(test)]
        let render_result = if std::mem::take(&mut state.fail_next_walk) {
            Err(anyhow::anyhow!("injected walk failure"))
        } else {
            render_result
        };
        match render_result {
            Ok((mut result, has_active)) => {
                state.last_timings = timings;
                state.finish_walk(renderer, &frame, &mut result);
                state.keep_outlines(result.layout_outlines);
                let had_interaction = !result.clicks.is_empty() || !result.drags.is_empty();
                // No WASM execution, no deserialization on cached frames
                state.tree_clicks = result.clicks;
                state.tree_drags = result.drags;
                state.frame_schedule.has_active_animations = has_active;
                state.frame_schedule.interaction_pending = had_interaction;
                state.frame_schedule.host_frame_delay_ms = result.next_frame_delay_ms;
                true
            }
            Err(e) => {
                tracing::error!("cached tree render failed: {e}");
                state.layered.fail_walk(renderer, &frame);
                true
            }
        }
    }

    fn render_stopped_cached_tree(state: &mut HostState, delta_ms: u32) {
        let _ = Self::render_cached_tree(state, delta_ms);
        state.begin_render_frame();
    }

    /// Full error overlay for a dead widget — CDS notification banner.
    fn draw_dead_overlay(state: &mut HostState, background: DeadOverlayBackground) {
        let mut ptr = state
            .renderer_ptr
            .expect("BUG: draw_dead_overlay called outside `with_renderer` scope");
        // SAFETY: same as `render_cached_tree`.
        let renderer: &mut dyn Renderer = unsafe { ptr.as_mut() };
        // Over a kept target nothing has drawn over, the scrim would dim the frame before last.
        state.draw_outside_tree(renderer);
        tree::render_stopped_widget_banner(&state.host_intl, background.scrim(), renderer);
    }

    /// Set the wall-clock time and monotonic clock for the next render.
    ///
    /// Must be called before each `render()`. The testbed sets these from real
    /// clocks; the capture binary increments by fixed 16ms steps.
    pub fn set_time(&mut self, system_time: DateTime<FixedOffset>, monotonic_ms: u64) {
        let state = self.store.data_mut();
        state.system_time = system_time;
        state.monotonic_ms = monotonic_ms;
        state.timers.observe_clock(monotonic_ms);
        // Clamp so that wasm_delta doesn't underflow when time rewinds
        // (e.g. after a capture span resets the timeline cursor).
        state.frame_schedule.last_wasm_render_at_ms = state
            .frame_schedule
            .last_wasm_render_at_ms
            .min(monotonic_ms);
    }

    /// Replace the host-side widget params snapshot **without** firing the guest's
    /// `on_params_update` hook.
    ///
    /// The version counter is bumped via `wrapping_add(1)` so guests observing it
    /// re-fetch the snapshot on the next read of `params::current()`. Intended for
    /// initial-delivery test scenarios and the rare host code path that wants to
    /// stage a snapshot before the first render without notifying the guest.
    /// Production deliveries should use [`Self::deliver_params_update`].
    pub fn set_params(
        &mut self,
        params: std::collections::BTreeMap<
            bmc_widget_manifest::ParamKey,
            bmc_widget_manifest::ParamValue,
        >,
    ) {
        self.store
            .data_mut()
            .params
            .replace(ParamsSnapshot::new(params));
    }

    /// Deliver an operator-driven params update to the running widget.
    ///
    /// Stages the snapshot via [`Self::set_params`] (bumping the version) and, if the
    /// widget exported `on_params_update`, calls it under [`Lifecycle::ParamsUpdate`]
    /// with a fresh fuel budget. A trap in the hook ends the widget like any other trap.
    ///
    /// Use this for every params delivery **after** the initial one (initial deliveries
    /// belong in [`RuntimeConfig::params`] so they're observable from `init`).
    ///
    /// Returns whether the guest's hook actually ran (`true` = widget exports
    /// `on_params_update` and the call completed without a trap;
    /// `false` = no hook, or a trap in this call or an earlier one).
    /// Most callers ignore the return; tests use it to assert wiring.
    pub fn deliver_params_update(
        &mut self,
        params: std::collections::BTreeMap<
            bmc_widget_manifest::ParamKey,
            bmc_widget_manifest::ParamValue,
        >,
    ) -> bool {
        self.set_params(params);
        self.fire_update_hook(
            self.on_params_update_func,
            "on_params_update",
            Lifecycle::ParamsUpdate,
        )
    }

    /// Deliver an updated deck-wide [`SystemSnapshot`] (timezone, formatting
    /// preferences, next-alarm, night-mode flag) to the running widget.
    ///
    /// Parallel to [`Self::deliver_params_update`] for the `system` channel:
    /// stages the snapshot, bumps the version counter, invalidates the
    /// encoded-cache, and — if the widget exported `on_system_update` — calls
    /// it under [`Lifecycle::SystemUpdate`] with a fresh fuel budget.
    ///
    /// The two channels have **separate** hooks (`on_params_update`
    /// for the params channel, `on_system_update` for the system channel)
    /// so a widget diffing snapshots can rely on `*::previous()`
    /// being fresh — a unified hook would re-fire on the *other*
    /// channel's deliveries and surface the previous-channel's
    /// stale rotation as a spurious diff.
    ///
    /// A trap in the hook ends the widget like any other trap.
    ///
    /// Use this for every system delivery **after** the initial one (initial
    /// deliveries belong in [`RuntimeConfig::system`] so they're observable
    /// from `init`).
    ///
    /// The snapshot's language also swaps the host's formatter,
    /// as [`SystemDelivered::host_text_stale`] reports.
    pub fn deliver_system_update(&mut self, snapshot: SystemSnapshot) -> SystemDelivered {
        let state = self.store.data_mut();
        let host_text_stale = state.set_language(snapshot.settings.language);
        state.frame_schedule.host_text_stale |= host_text_stale;
        state.system.replace(snapshot);
        let hook_ran = self.fire_update_hook(
            self.on_system_update_func,
            "on_system_update",
            Lifecycle::SystemUpdate,
        );
        SystemDelivered {
            hook_ran,
            host_text_stale,
        }
    }

    /// Set the Deck's network info for the `host_network_info` getter.
    /// Fires no hook by itself; the caller follows up with
    /// [`Self::deliver_network_update`] when the value changed.
    pub fn set_network_info(&mut self, info: NetworkInfo) {
        self.store.data_mut().network_info = info;
    }

    /// Replace the stored files the params name.
    /// Fires no hook: the params that name them follow.
    pub fn set_files(&mut self, files: HashMap<bmc_widget_manifest::FileHash, std::path::PathBuf>) {
        self.store.data_mut().files = files;
    }

    /// The hook observes the view only, so a rotated secret fires it
    /// without the guest being able to tell what changed.
    ///
    /// A trap in the hook ends the widget like any other trap.
    pub fn deliver_credentials_update(
        &mut self,
        view: CredentialView,
        secrets: bmc_widget_protocol::CredentialSecrets,
    ) -> bool {
        let data = self.store.data_mut();
        data.close_websockets_on_account_change(&secrets);
        data.credentials.replace(view);
        data.credential_secrets = secrets;
        self.fire_update_hook(
            self.on_credentials_update_func,
            "on_credentials_update",
            Lifecycle::CredentialsUpdate,
        )
    }

    /// Whether the widget exported `on_touch`.
    ///
    /// The host uses this to gate touch delivery: a widget without the hook is
    /// non-interactive, so its touch events are dropped rather than queued for a
    /// render that will never be requested.
    #[must_use]
    pub fn exports_on_touch(&self) -> bool {
        self.on_touch_func.is_some()
    }

    /// Notify the widget that touch activity occurred this drain.
    ///
    /// Unlike [`Self::deliver_params_update`] / [`Self::deliver_system_update`]
    /// there is no snapshot to stage — the touch events themselves are queued
    /// separately via [`Self::push_touch_event`] and consumed at the next
    /// `render`. This hook is purely the "a touch happened, decide whether to
    /// re-render" notification; the widget responds by calling `request_frame()`
    /// under [`Lifecycle::Touch`].
    ///
    /// Returns whether the guest's hook actually ran (`false` = no hook,
    /// or a trap in this call or an earlier one), matching the other deliver methods.
    pub fn deliver_touch(&mut self) -> bool {
        self.fire_update_hook(self.on_touch_func, "on_touch", Lifecycle::Touch)
    }

    /// Notify the widget that the Deck's SSID or IP changed.
    ///
    /// Like [`Self::deliver_touch`] there is no snapshot to stage —
    /// the caller already stored the new value via [`Self::set_network_info`],
    /// and the guest re-reads it through `host_network_info`.
    /// The hook is purely the "decide whether to re-render" notification;
    /// the widget responds by calling `request_frame()` under
    /// [`Lifecycle::NetworkUpdate`].
    ///
    /// Returns whether the guest's hook actually ran (`false` = no hook,
    /// or a trap in this call or an earlier one), matching the other deliver methods.
    pub fn deliver_network_update(&mut self) -> bool {
        self.fire_update_hook(
            self.on_network_update_func,
            "on_network_update",
            Lifecycle::NetworkUpdate,
        )
    }

    /// Mark a newly attached runtime dormant without delivering a lifecycle hook.
    pub fn initialize_dormant(&mut self) {
        debug_assert!(
            self.pending_hook.is_none(),
            "initial dormancy must be established before lifecycle edges are queued"
        );
        self.store.data_mut().mark_renderer_assets_dormant();
    }

    /// Queue the dormant edge; the hook fires later, in `poll_deliveries` scope.
    pub fn notify_dormant(&mut self) -> bool {
        self.store.data_mut().mark_renderer_assets_dormant();
        self.pending_hook = match self.pending_hook.take() {
            Some(PendingHook::Wake | PendingHook::WakeThenSleep) => {
                Some(PendingHook::WakeThenSleep)
            }
            Some(PendingHook::Sleep | PendingHook::SleepThenWake) | None => {
                Some(PendingHook::Sleep)
            }
        };
        self.on_sleep_func.is_some()
    }

    /// Queue the wake edge; the hook fires later, in `poll_deliveries` scope.
    pub fn notify_wake(&mut self) -> bool {
        self.pending_hook = match self.pending_hook.take() {
            Some(PendingHook::Sleep | PendingHook::SleepThenWake) => {
                Some(PendingHook::SleepThenWake)
            }
            Some(PendingHook::Wake | PendingHook::WakeThenSleep) | None => Some(PendingHook::Wake),
        };
        let state = self.store.data_mut();
        state.mark_renderer_assets_active();
        let now = state.monotonic_ms;
        state.frame_schedule.request_frame_after(0, now);
        self.on_wake_func.is_some()
    }

    #[must_use]
    pub fn has_pending_lifecycle(&self) -> bool {
        self.pending_hook.is_some()
    }

    /// Drop the cached static layer for the duration of dormancy.
    ///
    /// Pure cache: the tree it was rasterised from is still in hand, so waking
    /// re-captures it.
    ///
    /// The cache forgets the key along with the layer: kept, the first guest
    /// frame back would key the same tree and ask to blit a layer that no
    /// longer exists, and the miss would stop caching until the tree changed.
    pub fn release_static_layer(&mut self, renderer: NonNull<dyn Renderer>) {
        self.with_renderer(renderer, |rt| {
            let state = rt.store.data_mut();
            let Some(mut ptr) = state.renderer_ptr else {
                return;
            };
            // SAFETY: `with_renderer` installed this pointer for this call on
            // the same thread, and single-threaded wasmi dispatch keeps the
            // borrow unique for its duration.
            let renderer: &mut dyn Renderer = unsafe { ptr.as_mut() };
            state.layered.release(renderer);
        });
    }

    /// Report that the slot acquired a fresh render target.
    ///
    /// Its export buffers hold nothing, while the damage history survived and
    /// describes the target they replaced. Scissoring to it would paint the
    /// moving regions onto an undefined buffer and leave the rest black.
    pub fn invalidate_export_buffers(&mut self) {
        self.store.data_mut().layered.owe_every_buffer();
    }

    /// Deliver queued hooks with renderer access for suspension and guest imports.
    pub(super) fn flush_pending_lifecycle(&mut self) {
        if self.pending_hook.is_some() && self.store.data().renderer_ptr.is_none() {
            return;
        }
        match self.pending_hook.take() {
            Some(PendingHook::Wake) => {
                self.fire_update_hook(self.on_wake_func, "on_wake", Lifecycle::Wake);
            }
            Some(PendingHook::Sleep) => {
                self.fire_sleep();
            }
            Some(PendingHook::SleepThenWake) => {
                self.store.data_mut().mark_renderer_assets_dormant();
                self.fire_update_hook(self.on_sleep_func, "on_sleep", Lifecycle::Sleep);
                self.store.data_mut().mark_renderer_assets_active();
                self.fire_update_hook(self.on_wake_func, "on_wake", Lifecycle::Wake);
            }
            Some(PendingHook::WakeThenSleep) => {
                self.fire_update_hook(self.on_wake_func, "on_wake", Lifecycle::Wake);
                self.fire_update_hook(self.on_sleep_func, "on_sleep", Lifecycle::Sleep);
            }
            None => {}
        }
    }

    fn fire_sleep(&mut self) {
        self.fire_update_hook(self.on_sleep_func, "on_sleep", Lifecycle::Sleep);
        if self.guest_trap.is_some() {
            return;
        }
        match self.suspend_renderer_assets() {
            Ok((observation, released)) => {
                self.last_asset_suspension = Some(observation);
                #[cfg(feature = "profiling")]
                tracing::info!(
                    target: bmc_render::profile::TARGET,
                    instance_id = %self.store.data().instance_id,
                    svg_suspended = observation.svg_suspended,
                    bitmap_suspended = observation.bitmap_suspended,
                    mesh_suspended = observation.mesh_suspended,
                    svg_heap_bytes_released = observation.svg_heap_bytes_released,
                    svg_path_bytes_released = observation.svg_path_bytes_released,
                    bitmap_released = observation.bitmap_released,
                    mesh_bytes_released = observation.mesh_bytes_released,
                    svg_path_bytes_resident_total_before = observation.svg_path_bytes_resident_total_before,
                    svg_path_bytes_resident_total_after = observation.svg_path_bytes_resident_total_after,
                    bitmap_resident_total_before = observation.bitmap_resident_total_before,
                    bitmap_resident_total_after = observation.bitmap_resident_total_after,
                    mesh_bytes_resident_total_before = observation.mesh_bytes_resident_total_before,
                    mesh_bytes_resident_total_after = observation.mesh_bytes_resident_total_after,
                    "widget renderer assets suspended"
                );
                self.notify_released_bitmaps(&released);
            }
            Err(error) => {
                tracing::error!(
                    instance_id = %self.store.data().instance_id,
                    %error,
                    "renderer asset suspension failed"
                );
                self.store.data_mut().renderer_asset_failure = Some(error);
            }
        }
    }

    /// Tell the widget which unsaved bitmaps sleep released; the host cannot rebuild them.
    fn notify_released_bitmaps(&mut self, released: &[BitmapId]) {
        if released.is_empty() {
            return;
        }
        let Ok(on_released) = self
            .instance
            .get_typed_func::<u32, ()>(&self.store, "__on_bitmap_released")
        else {
            return;
        };
        for id in released {
            if !self.call_hook(
                on_released,
                id.to_ffi(),
                "__on_bitmap_released",
                Lifecycle::Sleep,
            ) {
                return;
            }
        }
    }

    fn suspend_renderer_assets(
        &mut self,
    ) -> Result<(RendererAssetSuspensionObservation, Vec<BitmapId>), String> {
        let records = self.store.data().renderer_assets.released_on_sleep();
        let Some(mut pointer) = self.store.data().renderer_ptr else {
            return Err("renderer unavailable during asset suspension".to_owned());
        };
        // SAFETY: lifecycle delivery runs inside `with_renderer`; no guest import is
        // active while this exact-tag pass owns the renderer reborrow.
        let renderer: &mut dyn Renderer = unsafe { pointer.as_mut() };
        let mut observation = RendererAssetSuspensionObservation::start(renderer);
        let mut released_unsaved = Vec::new();
        for (raw_tag, record) in records {
            let tag = self.store.data().namespaced_tag(&raw_tag);
            let mut newly_suspended = false;
            let result_matches = match (record.kind, record.id) {
                (RendererAssetKind::Svg, RendererAssetId::Svg(expected)) => {
                    #[cfg(feature = "profiling")]
                    let result = suspend_svg_profiled(
                        renderer,
                        &tag,
                        self.store.data().instance_id.as_str(),
                        &raw_tag,
                        &mut observation,
                    );
                    #[cfg(not(feature = "profiling"))]
                    let result = renderer.suspend_svg(&tag);
                    match result {
                        AssetSuspendResult::Suspended(id) if id == expected => {
                            newly_suspended = true;
                            true
                        }
                        AssetSuspendResult::AlreadySuspended(id) if id == expected => true,
                        AssetSuspendResult::Suspended(_)
                        | AssetSuspendResult::AlreadySuspended(_)
                        | AssetSuspendResult::Unknown => false,
                    }
                }
                (RendererAssetKind::Bitmap(_), RendererAssetId::Bitmap(expected)) => {
                    if matches!(renderer.bitmap_tag_state(&tag), AssetTagState::Resident(_)) {
                        self.store.data_mut().record_renderer_gpu_access();
                    }
                    let result = renderer.suspend_bitmap(&tag);
                    match result {
                        AssetSuspendResult::Suspended(id) if id == expected => {
                            newly_suspended = true;
                            true
                        }
                        AssetSuspendResult::AlreadySuspended(id) if id == expected => true,
                        AssetSuspendResult::Suspended(_)
                        | AssetSuspendResult::AlreadySuspended(_)
                        | AssetSuspendResult::Unknown => false,
                    }
                }
                (RendererAssetKind::Mesh, RendererAssetId::Mesh(expected)) => {
                    if matches!(renderer.mesh_tag_state(&tag), AssetTagState::Resident(_)) {
                        self.store.data_mut().record_renderer_gpu_access();
                    }
                    let result = renderer.suspend_mesh(&tag);
                    match result {
                        AssetSuspendResult::Suspended(id) if id == expected => {
                            newly_suspended = true;
                            true
                        }
                        AssetSuspendResult::AlreadySuspended(id) if id == expected => true,
                        AssetSuspendResult::Suspended(_)
                        | AssetSuspendResult::AlreadySuspended(_)
                        | AssetSuspendResult::Unknown => false,
                    }
                }
                _ => false,
            };
            if !result_matches {
                return Err(format!(
                    "asset reservation changed while suspending {raw_tag}"
                ));
            }
            self.store.data_mut().renderer_assets.mark_pending(&raw_tag);
            if newly_suspended {
                match record.kind {
                    RendererAssetKind::Svg => observation.svg_suspended += 1,
                    RendererAssetKind::Bitmap(_) => observation.bitmap_suspended += 1,
                    RendererAssetKind::Mesh => observation.mesh_suspended += 1,
                }
                if let (AssetBacking::Unsaved, RendererAssetId::Bitmap(id)) =
                    (&record.backing, record.id)
                {
                    released_unsaved.push(id);
                }
            }
            #[cfg(feature = "profiling")]
            tracing::info!(
                target: bmc_render::profile::TARGET,
                instance_id = %self.store.data().instance_id,
                tag = %raw_tag,
                asset_kind = record.kind.name(),
                asset_id = record.id.to_ffi(),
                newly_suspended,
                "widget renderer asset suspension observed"
            );
        }
        Ok((observation.finish(renderer), released_unsaved))
    }

    /// Invoke the named guest export with a fresh fuel budget under the matching lifecycle phase.
    /// A trap ends the widget, which the next delivery pass reports as an error and `render` as `Dead`.
    fn fire_update_hook(
        &mut self,
        hook: Option<wasmi::TypedFunc<(), ()>>,
        hook_name: &'static str,
        phase: Lifecycle,
    ) -> bool {
        let Some(hook) = hook else {
            return false;
        };
        self.call_hook(hook, (), hook_name, phase)
    }

    /// Invoke a guest export with a fresh fuel budget under `phase`; a trap or a fuel failure ends the widget.
    fn call_hook<Params: wasmi::WasmParams>(
        &mut self,
        hook: wasmi::TypedFunc<Params, ()>,
        params: Params,
        hook_name: &'static str,
        phase: Lifecycle,
    ) -> bool {
        if self.guest_trap.is_some() {
            return false;
        }
        if let Err(e) = self.store.set_fuel(self.fuel_per_frame) {
            tracing::warn!("{hook_name}: could not set fuel: {e}");
            self.guest_trap = Some(anyhow::anyhow!("{hook_name}: could not set fuel: {e}"));
            #[cfg(feature = "capture")]
            {
                self.lifecycle_trap = Some(anyhow::anyhow!("{hook_name}: could not set fuel: {e}"));
            }
            return false;
        }
        let call_result = in_lifecycle(&mut self.store, phase, |s| hook.call(s, params));
        match call_result {
            Ok(()) => true,
            Err(e) => {
                let _ = self.record_guest_trap(hook_name, &e);
                #[cfg(feature = "capture")]
                {
                    self.lifecycle_trap = Some(anyhow::anyhow!("{hook_name} trapped: {e}"));
                }
                false
            }
        }
    }

    /// Reject a capture replay after a lifecycle hook trapped.
    ///
    /// # Errors
    ///
    /// Returns the first hook trap since the previous call.
    #[cfg(feature = "capture")]
    pub fn take_lifecycle_trap(&mut self) -> Result<()> {
        match self.lifecycle_trap.take() {
            Some(trap) => Err(trap),
            None => Ok(()),
        }
    }

    /// Install `renderer` on `HostState::renderer_ptr` for the duration of `f`,
    /// then clear it on normal exit. Host imports inside `f` reach the renderer
    /// through `runtime::imports::with_renderer_and_state`, which traps the guest (does
    /// **not** panic the host) if called outside this scope.
    ///
    /// # Soundness
    /// Every dereference of the parked pointer falls within this call:
    /// the deferred-eviction flush before `f`, then host imports and host-side helpers inside `f`.
    /// Each one's soundness depends on the parked pointer being valid
    /// and exclusively borrowed for the whole call.
    ///
    /// Callers must derive the pointer with `ptr::addr_of_mut!` (not
    /// `NonNull::from(&mut renderer)`) so the parent `&mut Renderer` reborrow
    /// does not enter the Tree-Borrows stack while parked. If a caller hands a
    /// stale or aliasing `NonNull` here, any of those derefs is UB;
    /// this safe signature is the single documented contact point for that obligation.
    ///
    /// # Panic safety
    /// The parked pointer is cleared before a panic resumes unwinding.
    pub fn with_renderer<R>(
        &mut self,
        renderer: NonNull<dyn Renderer>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.store.data_mut().renderer_ptr = Some(renderer);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.flush_deferred_evictions(renderer);
            f(self)
        }));
        self.store.data_mut().renderer_ptr = None;
        match result {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Runs before the scope can upload, so the queue never evicts what lands in it.
    fn flush_deferred_evictions(&mut self, mut renderer: NonNull<dyn Renderer>) {
        let state = self.store.data_mut();
        if state.deferred_evictions.is_empty() {
            return;
        }
        // SAFETY: the caller of `with_renderer` vouches for the pointer,
        // as for `imports::with_renderer_and_state`; no guest code runs during the flush.
        let renderer: &mut dyn Renderer = unsafe { renderer.as_mut() };
        for eviction in std::mem::take(&mut state.deferred_evictions) {
            super::imports::evict_renderer_assets(renderer, state, &eviction);
        }
    }

    /// What the next frame may find in its target: kept when it may repaint
    /// only its damaged regions, leaving the rest of the target as it is.
    ///
    /// The host has to know before it clears: the clear happens on the way in,
    /// and it would wipe exactly the pixels a damage-tracked frame reuses.
    ///
    /// A replay keeps it when it has damage to scissor to;
    /// its half of the answer comes from the same `will_replay_cached_tree`
    /// that [`Self::render`] branches on, so the two cannot disagree.
    /// A guest frame keeps it when its tree may patch the layer,
    /// which the guest has yet to build: a frame that does not patch after all
    /// repaints the whole target, and one that draws no tree clears it.
    ///
    /// A dead widget never preserves: its overlay's scrim is not damage,
    /// so each preserved frame would dim the last good frame once more.
    #[must_use]
    pub fn next_frame_target(&self, width: u32, height: u32) -> TargetContents {
        let state = self.store.data();
        if self.guest_trap.is_some() {
            TargetContents::Cleared
        } else {
            let source = if state.will_replay_cached_tree() {
                FrameSource::Replay
            } else {
                FrameSource::NewTree
            };
            state.layered.next_target(source, (width, height))
        }
    }

    /// Per-component timing breakdown from the last rendered frame.
    #[must_use]
    pub fn last_timings(&self) -> FrameTimings {
        self.store.data().last_timings
    }

    /// How the last frame repainted its target.
    #[must_use]
    pub fn last_repaint(&self) -> &FrameRepaint {
        &self.store.data().last_repaint
    }

    /// What the last frame did with its static layer; `None` when it walked no tree.
    #[must_use]
    pub fn last_layer(&self) -> Option<bmc_render::repaint::WalkOutcome> {
        self.store.data().last_layer
    }

    /// Start or stop collecting each walk's laid-out boxes for [`Self::layout_outlines`].
    ///
    /// Turning it on collects nothing until the next frame walks the tree.
    pub fn set_layout_outlines(&mut self, on: bool) {
        let outlines = &mut self.store.data_mut().layout_outlines;
        if on != outlines.is_some() {
            *outlines = on.then(|| Vec::new().into());
        }
    }

    /// The boxes the last walk laid out, modal frames included, in widget pixels;
    /// `None` unless [`Self::set_layout_outlines`] turned collecting on.
    #[must_use]
    pub fn layout_outlines(&self) -> Option<&std::sync::Arc<[bmc_render::tree::LayoutOutline]>> {
        self.store.data().layout_outlines.as_ref()
    }

    /// As [`bmc_render::repaint::LayeredTree::committed_damage`], for the last frame.
    #[must_use]
    pub fn committed_damage(&self) -> Option<Vec<bmc_render::interaction::Rect>> {
        let state = self.store.data();
        state.layered.committed_damage(&state.last_repaint)
    }

    /// What the last frame's walk reported moving, which the next two frames repaint;
    /// `None` when that frame painted no tree.
    #[must_use]
    pub fn last_dynamic_rects(&self) -> Option<&[bmc_render::interaction::Rect]> {
        let state = self.store.data();
        match state.last_repaint {
            FrameRepaint::NoTree | FrameRepaint::OutsideTree => None,
            FrameRepaint::Full | FrameRepaint::Damage { .. } => {
                Some(state.layered.damage().newest())
            }
        }
    }

    /// Drains the fuel charged to each profiling section this frame.
    pub fn take_profile_sections(&mut self) -> std::collections::BTreeMap<String, u64> {
        std::mem::take(&mut self.store.data_mut().profile_sections)
    }

    /// Seal or unseal live I/O at runtime; while sealed every egress is refused
    /// (a fetch returns `FetchOutcome::Network`), simulating offline.
    pub fn set_hermetic(&mut self, sealed: bool) {
        let state = self.store.data_mut();
        match (sealed, state.hermetic.is_some()) {
            (true, false) => state.hermetic = Some(HermeticRun::default()),
            (false, true) => state.hermetic = None,
            _ => {}
        }
    }

    /// Breaches recorded during a hermetic run (empty otherwise).
    #[must_use]
    pub fn hermetic_breaches(&self) -> &[String] {
        self.store
            .data()
            .hermetic
            .as_ref()
            .map_or(&[], |run| run.breaches.as_slice())
    }

    /// Prefix used to namespace every host-managed asset tag for this widget.
    ///
    /// Every tag the widget registers (icons, bitmaps, meshes) is stored on
    /// the renderer under `<asset_namespace()>:<tag>`. Hosts that share a
    /// single renderer across multiple widgets call
    /// `renderer.evict_prefix(&runtime.asset_namespace())` when a widget
    /// goes away, so the renderer-side entries are reclaimed without
    /// dropping the renderer itself.
    #[must_use]
    pub fn asset_namespace(&self) -> String {
        self.store.data().instance_namespace().to_owned()
    }

    /// Whether the widget needs another frame rendered.
    ///
    /// Returns `true` after the widget calls `request_frame()` or
    /// `request_frame_after(ms)`, and also while cached-tree animations still
    /// require host-side replay frames. The host **must not** call
    /// [`Self::render`] when this returns `false` — doing so wastes CPU and GPU
    /// for an identical frame.
    ///
    /// When this returns `true`, check [`Self::next_frame_delay`] to see if
    /// the frame should be rendered immediately or after a delay.
    #[must_use]
    pub fn wants_next_frame(&self) -> bool {
        let state = self.store.data();
        state.frame_schedule.wants_next_frame(state.monotonic_ms)
    }

    /// Delay before the next host wake, if another frame was requested.
    ///
    /// Returns `None` for immediate frames (`request_frame()`), or `Some(ms)`
    /// for delayed wakes. This may be shorter than the widget's original
    /// `request_frame_after(ms)` delay while cached-tree animations are active;
    /// the widget's semantic full-WASM deadline remains tracked separately.
    ///
    /// The host should **sleep or schedule one timer** for the delay — not
    /// busy-wait or render immediately.
    #[must_use]
    pub fn next_frame_delay(&self) -> Option<u32> {
        let state = self.store.data();
        state.frame_schedule.effective_delay_ms(state.monotonic_ms)
    }

    /// Push a touch event to be processed next frame.
    pub fn push_touch_event(&mut self, event: bmc_render::interaction::TouchEvent) {
        self.store.data_mut().walk.interaction.push_event(event);
    }

    /// The protocol version the widget was compiled with (major, minor, patch).
    #[must_use]
    pub fn protocol_version(&self) -> (u16, u16, u16) {
        self.protocol_version
    }

    /// The protocol version the host expects (major, minor, patch).
    #[must_use]
    pub fn host_protocol_version() -> (u16, u16, u16) {
        PROTOCOL_VERSION
    }

    /// Look up the screen-space bounds of a registered UI element by string ID.
    ///
    /// Delegates to [`InteractionState::element_bounds`]. Must be called after
    /// a render pass (hit regions are rebuilt each frame).
    #[must_use]
    pub fn element_bounds(&self, id: &str) -> Option<bmc_render::interaction::Rect> {
        self.store.data().walk.interaction.element_bounds(id)
    }

    /// Return all registered hit region element IDs (sorted).
    #[must_use]
    pub fn element_ids(&self) -> Vec<&str> {
        self.store.data().walk.interaction.element_ids()
    }

    /// Hit test against registered UI regions.
    ///
    /// Delegates to [`InteractionState::hit_test`]. Must be called after
    /// a render pass (hit regions are rebuilt each frame).
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<String> {
        self.store.data().walk.interaction.hit_test(x, y)
    }

    /// Whether a deferred render is pending (widget called `request_frame_after`
    /// and the deadline hasn't been reached yet).
    #[must_use]
    pub fn has_deferred_render(&self) -> bool {
        let state = self.store.data();
        state
            .frame_schedule
            .deferred_wasm_render_at_ms
            .is_some_and(|deadline| state.monotonic_ms < deadline)
    }

    /// Get the instance for additional exports.
    #[must_use]
    pub fn instance(&self) -> &wasmi::Instance {
        &self.instance
    }

    /// Read an exported `i32` global without entering the guest.
    ///
    /// Hidden from the supported runtime API, like [`Self::call_export_i32`].
    #[doc(hidden)]
    #[must_use]
    pub fn exported_global_i32(&self, name: &str) -> Option<i32> {
        self.instance
            .get_global(&self.store, name)?
            .get(&self.store)
            .i32()
    }

    /// Observe the committed renderer-asset renderability state.
    ///
    /// Hidden from the supported runtime API; exposed for integration testing.
    #[doc(hidden)]
    #[must_use]
    pub fn renderer_assets_are_dormant_for_test(&self) -> bool {
        self.store.data().renderer_assets_are_dormant()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn last_asset_suspension_for_test(&self) -> Option<RendererAssetSuspensionObservation> {
        self.last_asset_suspension
    }

    #[doc(hidden)]
    #[must_use]
    pub fn last_asset_restoration_for_test(&self) -> Option<RendererAssetRestorationObservation> {
        self.store.data().last_asset_restoration
    }

    #[doc(hidden)]
    #[must_use]
    pub fn renderer_asset_failure_for_test(&self) -> Option<&str> {
        self.store.data().renderer_asset_failure.as_deref()
    }

    /// Whose static layer this widget's is in the renderer.
    #[doc(hidden)]
    #[must_use]
    pub fn static_layer_owner_for_test(&self) -> bmc_render::renderer::LayerOwner {
        self.store.data().layered.static_layer().owner().clone()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn frame_counter_for_test(&self) -> u64 {
        self.store.data().walk.frame_counter
    }

    #[doc(hidden)]
    pub fn replay_cached_tree_for_test(
        &mut self,
        renderer: NonNull<dyn Renderer>,
        delta_ms: u32,
        target: TargetContents,
    ) -> bool {
        self.with_renderer(renderer, |runtime| {
            let state = runtime.store.data_mut();
            state.layered.hold_target(target);
            Self::render_cached_tree(state, delta_ms)
        })
    }

    /// Run a test module's `() -> ()` export under [`Lifecycle::Test`] on a fresh fuel budget.
    ///
    /// A trap leaves the guest's stack pointer wherever the trap fired,
    /// so each test gets its own instance.
    #[cfg(any(test, feature = "hermetic-host"))]
    pub fn call_test_export(&mut self, export: &str) -> Result<(), TestExportError> {
        let func = self
            .instance
            .get_typed_func::<(), ()>(&self.store, export)
            .map_err(|_| TestExportError::Missing(export.to_owned()))?;
        self.store
            .set_fuel(self.fuel_per_frame)
            .expect("BUG: every widget engine meters fuel");
        in_lifecycle(&mut self.store, Lifecycle::Test, |s| func.call(s, ())).map_err(|error| {
            if error.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
                TestExportError::OutOfFuel(self.fuel_per_frame)
            } else {
                TestExportError::Trap(error)
            }
        })
    }

    /// The panic the guest reported through `host_test_panic`, if any, since the last take.
    #[cfg(any(test, feature = "hermetic-host"))]
    pub fn take_guest_panic(&mut self) -> Option<GuestPanic> {
        self.store.data_mut().guest_panic.take()
    }

    /// Test-only escape hatch: call an arbitrary `() -> i32` export by name.
    ///
    /// Reads counters out of hand-rolled WAT probe widgets without exposing the
    /// full `Store<HostState>` to test code. `None` when the widget does not
    /// export `name`, or the call traps.
    ///
    /// Marked `#[doc(hidden)]` because it is not part of the supported runtime API.
    /// `#[cfg(test)]` is not viable here because integration tests in `tests/` see
    /// the crate as a regular dependency, not with the `test` cfg set.
    #[doc(hidden)]
    pub fn call_export_i32(&mut self, name: &str) -> Option<i32> {
        let func = self
            .instance
            .get_typed_func::<(), i32>(&self.store, name)
            .ok()?;
        func.call(&mut self.store, ()).ok()
    }

    /// Test-only escape hatch: call an arbitrary `() -> i64` export by name.
    /// Used for `last_version` observations that thread the `u64` version counter
    /// through `i64` because wasmi typed funcs round-trip i64 cleanly.
    ///
    /// Same scoping notes as [`Self::call_export_i32`].
    #[doc(hidden)]
    pub fn call_export_i64(&mut self, name: &str) -> Option<i64> {
        let func = self
            .instance
            .get_typed_func::<(), i64>(&self.store, name)
            .ok()?;
        func.call(&mut self.store, ()).ok()
    }

    fn run_unload_with_fresh_fuel(&mut self) {
        if self.guest_trap.is_some() {
            return;
        }
        if let Some(unload) = self.unload_func {
            if let Err(e) = self.store.set_fuel(self.fuel_per_frame) {
                tracing::warn!("unload: could not set fuel: {e}");
            } else if let Err(e) =
                in_lifecycle(&mut self.store, Lifecycle::Unload, |s| unload.call(s, ()))
            {
                tracing::warn!("unload trapped: {e}");
            }
        }
        #[cfg(feature = "testing")]
        {
            self.store.data_mut().unload_ran = true;
        }
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_progress_counter(&self) -> u64 {
        self.store.data().delivered_events
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_fetch_failure_log_count(&self) -> usize {
        self.store.data().fetch_log_probe.failure_log_count
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_last_fetch_refusal(&self) -> Option<&str> {
        self.store.data().fetch_log_probe.last_refusal.as_deref()
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_active_fetch_body_count(&self) -> usize {
        self.store.data().active_fetch_bodies.len()
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_fetch_body_ref_count(&self) -> usize {
        self.store.data().fetch_body_refs.len()
    }

    #[cfg(test)]
    #[must_use]
    pub fn test_geometry(&self) -> (bmc_ui::ViewportShape, u32, u32, bmc_ui::DisplayShape, u32) {
        let s = self.store.data();
        (
            s.viewport_shape,
            s.display_width,
            s.display_height,
            s.display_shape,
            s.display_dpi,
        )
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn test_unload_ran(&self) -> bool {
        self.store.data().unload_ran
    }
}

#[cfg(feature = "testing")]
impl WasmWidgetRuntime {
    pub fn test_kick_fetch(&mut self) -> std::thread::JoinHandle<()> {
        let state = self.store.data_mut();
        let fetch_tx = state.fetches.test_settle_sender();
        state.fetches.queue_delayed(crate::host_api::DelayedFetch {
            fire_at_ms: 0,
            method: String::new(),
            url: String::new(),
            headers: Vec::new(),
            body: None,
            timeout: std::time::Duration::from_secs(10),
            request_id: bmc_wasm_protocol::FetchRequestId::alloc(&mut state.next_request_id),
        });
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(2));
                if fetch_tx
                    .send(crate::host_api::CompletedFetch::test_sentinel())
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    pub fn test_kick_ws_connect(&mut self) -> std::thread::JoinHandle<()> {
        let state = self.store.data_mut();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel::<crate::host_api::WsOutbound>();
        let (_evt_tx, event_rx) = std::sync::mpsc::channel();
        let id = bmc_wasm_protocol::WebsocketId::alloc(&mut state.next_ws_id);
        state.websockets.insert(
            id,
            crate::host_api::ActiveWebSocket {
                msg_tx,
                event_rx,
                destination: crate::host_api::WsDestination::Stub,
                spent_slots: std::collections::BTreeSet::new(),
                host_close: None,
            },
        );
        std::thread::spawn(move || while msg_rx.recv().is_ok() {})
    }

    pub fn test_kick_mdns_browse(&mut self) -> std::thread::JoinHandle<()> {
        let state = self.store.data_mut();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let (_evt_tx, event_rx) = std::sync::mpsc::channel();
        let id = bmc_wasm_protocol::MdnsBrowseId::alloc(&mut state.next_mdns_browse_id);
        state
            .mdns_browses
            .insert(id, crate::host_api::ActiveMdnsBrowse { event_rx, stop_tx });
        std::thread::spawn(move || {
            let _ = stop_rx.recv();
        })
    }

    pub fn test_start_mdns_browse(&mut self, service_type: &str) {
        use super::background::mdns_browse_thread;
        use crate::host_api::{ActiveMdnsBrowse, MdnsEvent};
        use bmc_wasm_protocol::MdnsBrowseId;

        let svc = if service_type.ends_with(".local.") {
            service_type.to_owned()
        } else {
            format!("{service_type}.local.")
        };

        let state = self.store.data_mut();
        let (event_tx, event_rx) = std::sync::mpsc::channel::<MdnsEvent>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let browse_id = MdnsBrowseId::alloc(&mut state.next_mdns_browse_id);
        state
            .mdns_browses
            .insert(browse_id, ActiveMdnsBrowse { event_rx, stop_tx });
        std::thread::spawn(move || {
            mdns_browse_thread(vec![svc], event_tx, stop_rx);
        });
    }

    pub fn test_register_mdns(
        &mut self,
        service_type: &str,
        instance_name: &str,
        host: &str,
        addr: &str,
        port: u16,
    ) {
        use crate::host_api::ActiveMdnsRegistration;
        use bmc_wasm_protocol::MdnsRegId;
        use std::collections::HashMap;

        let svc_type = if service_type.ends_with(".local.") {
            service_type.to_owned()
        } else {
            format!("{service_type}.local.")
        };

        let daemon = match mdns_sd::ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                tracing::error!("test_register_mdns: daemon creation failed: {e}");
                return;
            }
        };

        let info = match mdns_sd::ServiceInfo::new(
            &svc_type,
            instance_name,
            host,
            addr,
            port,
            HashMap::<String, String>::new(),
        ) {
            Ok(info) => info,
            Err(e) => {
                tracing::error!("test_register_mdns: ServiceInfo creation failed: {e}");
                return;
            }
        };
        let fullname = info.get_fullname().to_owned();

        if let Err(e) = daemon.register(info) {
            tracing::error!("test_register_mdns: register failed: {e}");
            return;
        }

        let state = self.store.data_mut();
        let reg_id = MdnsRegId::alloc(&mut state.next_mdns_reg_id);
        state
            .mdns_registrations
            .insert(reg_id, ActiveMdnsRegistration { daemon, fullname });
    }

    pub fn test_take_mdns_events(&mut self) -> Vec<crate::host_api::CapturedMdnsEvent> {
        std::mem::take(&mut self.store.data_mut().mdns_captured_events)
    }
}

impl Drop for WasmWidgetRuntime {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_unload_with_fresh_fuel();
        }));
        self.store.data_mut().shutdown_workers();
        let evicted = self.store.data_mut().evict_widget();
        if evicted > 0 {
            tracing::debug!("widget teardown evicted {evicted} asset(s)");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fmt::Write as _;
    use std::sync::{Arc, Mutex};

    use super::{
        DeadOverlayBackground, DisplayInfo, EntryPolicy, GuestPanic, RuntimeConfig, TargetContents,
        TestExportError, WasmWidgetModule, WasmWidgetRuntime, is_host_renderer_asset,
    };
    use crate::host_api::DeferredEviction;
    use crate::renderer_assets::RendererAssetId;
    use crate::system::{SystemSettings, SystemSnapshot};
    use bmc_render::interaction::Rect;
    use bmc_ui::{DisplayShape, SVG_RESERVED_MIN, SvgId, ViewportShape};

    /// Minimal widget that passes the version check so `WasmWidgetRuntime::new` finishes
    /// instantiation without needing a renderer or GL context.
    fn minimal_wat() -> String {
        format!(
            r#"
        (module
          (memory (export "memory") 1)
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32)))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        )
    }

    fn shared_state_wat() -> String {
        format!(
            r#"
        (module
          (memory (export "memory") 1)
          (global $value (mut i32) (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func $recurse (param $depth i32)
            local.get $depth
            i32.const 0
            i32.gt_s
            if
              local.get $depth
              i32.const 1
              i32.sub
              call $recurse
            end)
          (func (export "exercise_stack") (result i32)
            i32.const 8
            call $recurse
            global.get $value
            i32.const 1
            i32.add
            global.set $value
            i32.const 0
            i32.const 0
            i32.load8_u
            i32.const 1
            i32.add
            i32.store8
            global.get $value)
          (func (export "memory_value") (result i32)
            i32.const 0
            i32.load8_u)
          (func (export "global_value") (result i32)
            global.get $value))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        )
    }

    fn fuel_probe_wat() -> String {
        format!(
            r#"
        (module
          (memory (export "memory") 1)
          (global $completed (mut i32) (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func (export "on_params_update") (local $i i32)
            (block $done
              (loop $again
                local.get $i
                i32.const 10000
                i32.ge_u
                br_if $done
                local.get $i
                i32.const 1
                i32.add
                local.set $i
                br $again))
            i32.const 1
            global.set $completed)
          (func (export "completed") (result i32)
            global.get $completed))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        )
    }

    fn runtime_from_module(module: &WasmWidgetModule, config: RuntimeConfig) -> WasmWidgetRuntime {
        WasmWidgetRuntime::from_module(
            module,
            320,
            240,
            ViewportShape::Rectangular,
            DisplayInfo {
                width: 320,
                height: 240,
                shape: DisplayShape::Rectangular,
                dpi: 1,
            },
            chrono::Local::now().fixed_offset(),
            config,
        )
        .expect("BUG: shared-module test runtime must construct")
    }

    fn minimal_runtime() -> WasmWidgetRuntime {
        runtime_from_wat(&minimal_wat())
    }

    fn runtime_from_wat(wat: &str) -> WasmWidgetRuntime {
        runtime_from(wat, RuntimeConfig::default())
    }

    fn runtime_from(wat: &str, config: RuntimeConfig) -> WasmWidgetRuntime {
        let wasm = wat::parse_str(wat).expect("BUG: a test WAT must parse");
        WasmWidgetRuntime::new(
            &wasm,
            480,
            480,
            ViewportShape::Round,
            DisplayInfo {
                width: 480,
                height: 480,
                shape: DisplayShape::Rectangular,
                dpi: 42,
            },
            chrono::Local::now().fixed_offset(),
            config,
        )
        .expect("BUG: runtime should construct from a test fixture")
    }

    /// A widget of `protocol` that reads the system snapshot
    /// and answers the date and number tags at their offsets under an empty timezone.
    fn snapshot_tags_wat(protocol: (u16, u16, u16)) -> String {
        format!(
            r#"
        (module
          (import "env" "host_system_snapshot" (func $snapshot (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "init"))
          (func (export "render") (param i32))
          (func (export "date_tag") (result i32)
            (drop (call $snapshot (i32.const 0) (i32.const 4096)))
            (i32.load8_u (i32.const 10)))
          (func (export "number_tag") (result i32)
            (drop (call $snapshot (i32.const 0) (i32.const 4096)))
            (i32.load8_u (i32.const 12))))
        "#,
            bmc_wasm_protocol::version_pack(protocol)
        )
    }

    fn snapshot_tags_under_follow(protocol: (u16, u16, u16)) -> (Option<i32>, Option<i32>) {
        let mut runtime = runtime_from(
            &snapshot_tags_wat(protocol),
            RuntimeConfig {
                system: SystemSnapshot {
                    settings: crate::system::SystemSettings {
                        date_format: bmc_wasm_protocol::system::DateLayout::FollowLanguage,
                        number_format: bmc_wasm_protocol::system::NumberStyle::FollowLanguage,
                        language: bmc_intl::Language::EN_US,
                        ..crate::system::SystemSettings::default()
                    },
                    ..SystemSnapshot::default()
                },
                ..RuntimeConfig::default()
            },
        );
        (
            runtime.call_export_i32("date_tag"),
            runtime.call_export_i32("number_tag"),
        )
    }

    #[test]
    fn a_widget_that_reads_follow_is_handed_follow() {
        assert_eq!(
            snapshot_tags_under_follow(bmc_wasm_protocol::FOLLOW_LANGUAGE_PROTOCOL),
            (Some(8), Some(4))
        );
    }

    #[test]
    fn an_older_widget_is_handed_the_fixed_layout_and_format_nearest_the_language() {
        assert_eq!(
            snapshot_tags_under_follow((0, 12, 0)),
            (
                Some(i32::from(
                    bmc_wasm_protocol::system::DateFormat::MDYyyySlash as u8
                )),
                Some(i32::from(
                    bmc_wasm_protocol::system::NumberFormat::CommaGroupDotDecimal as u8
                ))
            ),
            "en-US writes 12/24/2026 and 1,234.5"
        );
    }

    #[test]
    fn the_host_speaks_the_language_of_the_initial_snapshot() {
        let runtime = runtime_from(
            &minimal_wat(),
            RuntimeConfig {
                system: SystemSnapshot {
                    settings: crate::system::SystemSettings {
                        language: bmc_intl::Language::ZH,
                        ..crate::system::SystemSettings::default()
                    },
                    ..SystemSnapshot::default()
                },
                ..RuntimeConfig::default()
            },
        );
        assert_eq!(
            runtime.store.data().host_intl.language(),
            bmc_intl::Language::ZH
        );
    }

    #[test]
    fn new_installs_geometry_on_host_state() {
        let rt = minimal_runtime();
        assert_eq!(
            rt.test_geometry(),
            (
                ViewportShape::Round,
                480,
                480,
                DisplayShape::Rectangular,
                42
            )
        );
    }

    /// A widget that tracks the edge itself starts dormant, so a wake lost
    /// before the first delivery scope would leave it there for good.
    #[test]
    fn a_wake_queued_before_any_renderer_scope_stays_pending() {
        let mut rt = minimal_runtime();

        rt.initialize_dormant();
        rt.notify_wake();

        assert!(
            rt.has_pending_lifecycle(),
            "the wake must wait for a renderer rather than being dropped"
        );
    }

    /// `#[widget]` holds the name of each hook a widget leaves out with a data export.
    #[test]
    fn a_hook_name_exported_as_data_is_no_hook() {
        let mut rt = runtime_from_wat(&format!(
            r#"
        (module
          (memory (export "memory") 1)
          (global (export "on_touch") i32 (i32.const 0))
          (global (export "on_wake") i32 (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32)))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));

        assert!(
            !rt.exports_on_touch() && !rt.notify_wake(),
            "a widget that leaves the hooks out must get neither touches nor a wake call"
        );
    }

    #[test]
    fn module_instances_keep_store_memory_and_host_state_independent() {
        let wasm = wat::parse_str(shared_state_wat()).expect("BUG: shared-state WAT must parse");
        let module =
            WasmWidgetModule::compile(&wasm).expect("BUG: shared-state module must compile");
        let mut first = runtime_from_module(
            &module,
            RuntimeConfig {
                instance_token: Some("first".to_owned()),
                ..RuntimeConfig::default()
            },
        );
        let mut second = runtime_from_module(
            &module,
            RuntimeConfig {
                instance_token: Some("second".to_owned()),
                ..RuntimeConfig::default()
            },
        );

        assert_eq!(first.call_export_i32("exercise_stack"), Some(1));
        assert_eq!(first.call_export_i32("memory_value"), Some(1));
        assert_eq!(
            second.call_export_i32("memory_value"),
            Some(0),
            "one Store's memory must not affect another"
        );
        assert_eq!(
            second.call_export_i32("global_value"),
            Some(0),
            "one Store's globals must not affect another"
        );
        assert_ne!(
            first.asset_namespace(),
            second.asset_namespace(),
            "instance identity must remain per Store"
        );
    }

    #[test]
    fn renderer_asset_failure_overlay_replaces_the_partial_frame() {
        let renderer_failure = DeadOverlayBackground::for_stopped_widget(Some("missing asset"));
        let fuel_failure = DeadOverlayBackground::for_stopped_widget(None);

        assert_eq!(renderer_failure, DeadOverlayBackground::ReplaceFrame);
        assert_eq!(renderer_failure.scrim().alpha(), 255);
        assert_eq!(fuel_failure, DeadOverlayBackground::PreserveFrame);
        assert!(fuel_failure.scrim().alpha() < 255);
    }

    #[test]
    fn recycled_engine_stack_preserves_store_isolation() {
        let wasm = wat::parse_str(shared_state_wat()).expect("BUG: shared-state WAT must parse");
        let module =
            WasmWidgetModule::compile(&wasm).expect("BUG: shared-state module must compile");
        let mut runtimes: Vec<_> = (0..5)
            .map(|_| runtime_from_module(&module, RuntimeConfig::default()))
            .collect();

        for runtime in &mut runtimes {
            assert_eq!(runtime.call_export_i32("exercise_stack"), Some(1));
        }
        assert_eq!(runtimes[0].call_export_i32("exercise_stack"), Some(2));

        for (index, runtime) in runtimes.iter_mut().enumerate() {
            let expected = if index == 0 { 2 } else { 1 };
            assert_eq!(runtime.call_export_i32("memory_value"), Some(expected));
            assert_eq!(runtime.call_export_i32("global_value"), Some(expected));
        }
    }

    #[test]
    fn shared_module_keeps_each_stores_fuel_budget_independent() {
        let wasm = wat::parse_str(fuel_probe_wat()).expect("BUG: fuel-probe WAT must parse");
        let module = WasmWidgetModule::compile(&wasm).expect("BUG: fuel-probe module must compile");
        let mut low = runtime_from_module(
            &module,
            RuntimeConfig {
                fuel_per_frame: 1_000,
                ..RuntimeConfig::default()
            },
        );
        let mut normal = runtime_from_module(&module, RuntimeConfig::default());

        assert_eq!(low.call_export_i32("completed"), Some(0));
        assert_eq!(normal.call_export_i32("completed"), Some(0));
        assert!(!low.deliver_params_update(BTreeMap::new()));
        let error = low
            .poll_deliveries()
            .expect_err("fuel exhaustion must reject the trapped runtime");
        assert!(error.to_string().contains("all fuel consumed"));
        assert!(normal.deliver_params_update(BTreeMap::new()));
        assert_eq!(normal.call_export_i32("completed"), Some(1));
    }

    #[test]
    fn a_dead_widget_never_preserves_its_target() {
        let mut runtime = minimal_runtime();
        let state = runtime.store.data_mut();
        state.frame_schedule.has_active_animations = true;
        state.cached_tree = Some(crate::host_api::CachedTree::keyed(
            bmc_render::tree::Node::Spacer { flex: 1.0 },
            40.0,
            40.0,
        ));
        *state.layered.damage_mut() =
            bmc_render::repaint::DamageHistory::settled(&[Rect::new(0.0, 0.0, 40.0, 40.0)]);
        assert!(
            runtime.next_frame_target(480, 480) == crate::TargetContents::Preserved,
            "the fixture must be one a live widget would preserve"
        );

        runtime.guest_trap = Some(anyhow::anyhow!("a trap"));

        assert_eq!(
            runtime.next_frame_target(480, 480),
            crate::TargetContents::Cleared
        );
    }

    /// `on_params_update` and `on_sleep` trap; `render`, `on_touch` and `unload` count their entries
    /// in a global, which the host reads without entering the guest.
    fn trap_fixture(render_body: &str, config: RuntimeConfig) -> WasmWidgetRuntime {
        let wasm = wat::parse_str(format!(
            r#"
        (module
          (memory (export "memory") 1)
          (global $entries (export "entries") (mut i32) (i32.const 0))
          (func $entered
            (global.set $entries (i32.add (global.get $entries) (i32.const 1))))
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {version})
          (func (export "render") (param i32)
            call $entered
            {render_body})
          (func (export "on_params_update")
            unreachable)
          (func (export "on_touch")
            call $entered)
          (func (export "on_sleep")
            unreachable)
          (func (export "unload")
            call $entered))
        "#,
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ))
        .expect("BUG: trap WAT must parse");
        let module = WasmWidgetModule::compile(&wasm).expect("BUG: trap WAT must compile");
        runtime_from_module(&module, config)
    }

    fn render_once(runtime: &mut WasmWidgetRuntime) -> anyhow::Result<crate::RenderStatus> {
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        runtime.with_renderer(renderer_ptr(&mut renderer), |runtime| {
            runtime.render(16, crate::TargetContents::Cleared)
        })
    }

    /// A render that only fills a rect repainted its whole buffer, but walked no tree:
    /// it has no damage to commit and no dynamic rects of its own.
    #[test]
    fn a_fill_without_a_tree_repaints_outside_any_tree() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_fill_rect" (func $fill_rect (param i32 i32 i32 i32 i32)))
          (memory (export "memory") 1)
          (func (export "__bmc_sdk_init") (result i64) i64.const {version})
          (func (export "render") (param i32)
            i32.const 10
            i32.const 10
            i32.const 40
            i32.const 40
            i32.const -1
            call $fill_rect))
        "#,
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        render_once(&mut runtime).expect("BUG: a fill renders");
        assert!(
            matches!(
                runtime.last_repaint(),
                bmc_render::repaint::FrameRepaint::OutsideTree
            ),
            "got {:?}",
            runtime.last_repaint()
        );
        assert_eq!(runtime.committed_damage(), None);
        assert_eq!(runtime.last_dynamic_rects(), None);
    }

    /// A hook's draw would land in whichever frame the host painted next,
    /// so it is skipped, and the next render accounts for no draw outside its tree.
    #[test]
    fn a_fill_from_a_hook_is_skipped() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_fill_rect" (func $fill_rect (param i32 i32 i32 i32 i32)))
          (memory (export "memory") 1)
          (func (export "__bmc_sdk_init") (result i64) i64.const {version})
          (func (export "on_wake")
            i32.const 10
            i32.const 10
            i32.const 40
            i32.const 40
            i32.const -1
            call $fill_rect)
          (func (export "render") (param i32)))
        "#,
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        assert!(runtime.notify_wake(), "the fixture has an on_wake hook");
        runtime
            .poll_deliveries_with_renderer(renderer_ptr(&mut renderer))
            .expect("BUG: a skipped fill does not trap");
        assert!(
            renderer.rects.is_empty(),
            "the hook's fill reached the renderer"
        );

        render_once(&mut runtime).expect("BUG: an empty render renders");
        assert!(
            matches!(
                runtime.last_repaint(),
                bmc_render::repaint::FrameRepaint::NoTree
            ),
            "got {:?}",
            runtime.last_repaint()
        );
    }

    #[test]
    fn repeating_an_eviction_outside_a_render_scope_does_not_grow_the_queue() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_evict_prefix" (func $evict (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "photo")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func (export "evict_three_times") (result i32)
            (drop (call $evict (i32.const 0) (i32.const 5)))
            (drop (call $evict (i32.const 0) (i32.const 5)))
            (call $evict (i32.const 0) (i32.const 5))))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));

        runtime.call_export_i32("evict_three_times");

        assert_eq!(
            runtime.store.data().deferred_evictions.len(),
            1,
            "a widget evicting in a loop between scopes must not grow host memory with each call"
        );
    }

    #[test]
    fn evicting_everything_between_render_scopes_replaces_the_queued_prefixes() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_evict_prefix" (func $evict (param i32 i32) (result i32)))
          (import "env" "host_evict_all" (func $evict_all (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "photo")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func (export "evict_then_evict_all") (result i32)
            (drop (call $evict (i32.const 0) (i32.const 5)))
            (call $evict_all)))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));

        runtime.call_export_i32("evict_then_evict_all");

        assert_eq!(
            runtime.store.data().deferred_evictions,
            BTreeSet::from([DeferredEviction::All]),
            "evicting the whole namespace covers every prefix, so the queue keeps only that"
        );
    }

    #[test]
    fn a_sound_set_between_render_scopes_survives_the_next_scope() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_evict_prefix" (func $evict (param i32 i32) (result i32)))
          (import "env" "host_register_audio"
            (func $register_audio (param i32 i32 i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "chime")
          (data (i32.const 16) "RIFF")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func (export "set_chime") (result i32)
            (drop (call $evict (i32.const 0) (i32.const 5)))
            (call $register_audio (i32.const 16) (i32.const 4) (i32.const 0) (i32.const 5))))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        runtime.call_export_i32("set_chime");

        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        runtime.with_renderer(renderer_ptr(&mut renderer), |_| ());

        let chime = runtime.store.data().namespaced_tag("chime");
        assert!(
            runtime.store.data().audio.get_by_tag(&chime).is_some(),
            "AudioSlot::set evicts then registers; the scope must not evict the new sample"
        );
    }

    #[test]
    fn evicting_a_sound_frees_it_without_waiting_for_a_render_scope() {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_evict_prefix" (func $evict (param i32 i32) (result i32)))
          (import "env" "host_register_audio"
            (func $register_audio (param i32 i32 i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "chime")
          (data (i32.const 16) "RIFF")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {})
          (func (export "render") (param i32))
          (func (export "register_chime") (result i32)
            (call $register_audio (i32.const 16) (i32.const 4) (i32.const 0) (i32.const 5)))
          (func (export "evict_chime") (result i32)
            (call $evict (i32.const 0) (i32.const 5))))
        "#,
            bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        runtime.call_export_i32("register_chime");

        assert_eq!(
            runtime.call_export_i32("evict_chime"),
            Some(1),
            "the count covers the audio evicted at once"
        );
        let chime = runtime.store.data().namespaced_tag("chime");
        assert!(
            runtime.store.data().audio.get_by_tag(&chime).is_none(),
            "a sound needs no renderer to go, so its eviction must not wait for one"
        );
    }

    #[test]
    fn a_tag_evicted_between_render_scopes_is_free_for_another_kind() {
        const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_evict_prefix" (func $evict (param i32 i32) (result i32)))
          (import "env" "host_register_svg"
            (func $register_svg (param i32 i32 i32 i32) (result i32)))
          (import "env" "host_register_bitmap_fit"
            (func $register_bitmap_fit
              (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "art")
          (data (i32.const 16) "{svg}")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {version})
          (func (export "render") (param i32))
          (func (export "register_svg") (result i32)
            (call $register_svg (i32.const 0) (i32.const 3) (i32.const 16) (i32.const {svg_len})))
          (func (export "evict_then_fit_a_bitmap") (result i32)
            (drop (call $evict (i32.const 0) (i32.const 3)))
            (call $register_bitmap_fit
              (i32.const 0) (i32.const 3) (i32.const 16) (i32.const {svg_len})
              (i32.const 8) (i32.const 8) (i32.const 0) (i32.const 0) (i32.const 0))))
        "#,
            svg = SVG.replace('"', "\\\""),
            svg_len = SVG.len(),
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        let svg = runtime.with_renderer(renderer_ptr(&mut renderer), |runtime| {
            runtime.call_export_i32("register_svg")
        });
        assert!(
            svg.is_some_and(|id| id > 0),
            "the fixture must register the SVG; got {svg:?}"
        );

        let bitmap = runtime.call_export_i32("evict_then_fit_a_bitmap");
        assert!(
            bitmap.is_some_and(|id| id > 0),
            "an evicted tag must not refuse a new registration while its eviction waits for a scope, and evicting must not trap; got {bitmap:?}"
        );
    }

    #[test]
    fn a_trapped_widget_is_not_entered_again_to_unload() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        runtime.run_unload_with_fresh_fuel();
        assert_eq!(
            runtime.exported_global_i32("entries"),
            Some(1),
            "the fixture must count the unload of a live widget"
        );

        runtime.guest_trap = Some(anyhow::anyhow!("a trap"));
        runtime.run_unload_with_fresh_fuel();

        assert_eq!(
            runtime.exported_global_i32("entries"),
            Some(1),
            "the trap may have left the instance mid-update, so `unload` must not run on it"
        );
    }

    #[test]
    fn a_trapped_hook_ends_the_widget_at_the_next_frame_without_entering_it() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        assert!(!runtime.deliver_params_update(BTreeMap::new()));

        let status = render_once(&mut runtime).expect("BUG: a dead widget's frame cannot fail");

        assert_eq!(
            status,
            crate::RenderStatus::Dead,
            "a widget whose hook trapped must not draw a normal frame again"
        );
        assert_eq!(
            runtime.exported_global_i32("entries"),
            Some(0),
            "the guest stack is unsafe to reuse after a trap"
        );
    }

    #[test]
    fn a_trapped_hook_makes_an_idle_widget_report_work_to_the_host() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        runtime.stage_deliveries();
        assert!(
            !runtime.has_staged_renderer_delivery(),
            "the fixture must start with nothing staged"
        );

        assert!(!runtime.deliver_params_update(BTreeMap::new()));
        runtime.stage_deliveries();

        assert!(
            runtime.has_staged_renderer_delivery(),
            "the host polls only a slot with work, and a trapped idle slot off screen would stay up"
        );
        runtime
            .poll_deliveries()
            .expect_err("the pass the host runs reports the trap that tears the slot down");
    }

    #[test]
    fn a_trapped_widget_is_not_entered_by_a_later_hook() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        assert!(!runtime.deliver_params_update(BTreeMap::new()));

        assert!(
            !runtime.deliver_touch(),
            "the hook must report it did not run"
        );

        assert_eq!(runtime.exported_global_i32("entries"), Some(0));
    }

    #[test]
    fn a_trap_rejects_every_delivery_pass_not_only_the_first() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        assert!(!runtime.deliver_params_update(BTreeMap::new()));

        runtime
            .poll_deliveries()
            .expect_err("the first pass reports the trap");

        runtime
            .poll_deliveries()
            .expect_err("a host that keeps polling must not reach the guest either");
    }

    #[test]
    fn a_widget_trapped_before_going_dormant_leaves_its_assets_alone() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        assert!(!runtime.deliver_params_update(BTreeMap::new()));
        runtime.notify_dormant();

        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        runtime
            .poll_deliveries_with_renderer(renderer_ptr(&mut renderer))
            .expect_err("the pass reports the trap");

        assert!(
            runtime.last_asset_suspension_for_test().is_none(),
            "suspending a slot about to be torn down is wasted GPU work"
        );
    }

    #[test]
    fn a_widget_that_traps_going_dormant_leaves_its_assets_alone() {
        let mut runtime = trap_fixture("", RuntimeConfig::default());
        runtime.notify_dormant();

        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(320.0, 240.0);
        runtime
            .poll_deliveries_with_renderer(renderer_ptr(&mut renderer))
            .expect_err("the fixture's on_sleep traps");

        assert!(
            runtime.last_asset_suspension_for_test().is_none(),
            "suspending a slot about to be torn down is wasted GPU work"
        );
    }

    #[test]
    fn a_render_that_traps_is_entered_neither_by_the_next_frame_nor_to_unload() {
        let mut runtime = trap_fixture("unreachable", RuntimeConfig::default());
        render_once(&mut runtime).expect_err("the fixture's render traps");
        assert_eq!(runtime.exported_global_i32("entries"), Some(1));

        render_once(&mut runtime).expect("BUG: a dead widget's frame cannot fail");
        runtime.run_unload_with_fresh_fuel();

        assert_eq!(runtime.exported_global_i32("entries"), Some(1));
    }

    #[test]
    fn the_first_frame_out_of_fuel_ends_the_widget() {
        let mut runtime = trap_fixture(
            "(loop $forever br $forever)",
            RuntimeConfig {
                fuel_per_frame: 1_000,
                ..RuntimeConfig::default()
            },
        );

        let status = render_once(&mut runtime).expect("BUG: a fuel trap is a status, not an error");
        assert_eq!(
            status,
            crate::RenderStatus::Dead,
            "a trap cuts the guest stack, so no retry may follow"
        );

        render_once(&mut runtime).expect("BUG: a dead widget's frame cannot fail");
        runtime.run_unload_with_fresh_fuel();

        assert_eq!(
            runtime.exported_global_i32("entries"),
            Some(1),
            "neither the next frame nor `unload` may enter the guest the overrun cut short"
        );
    }

    /// Held by a test that installs translations or compares formatters:
    /// an install renews every cached formatter.
    static TRANSLATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_system_delivery_reports_the_hosts_text_stale_only_for_a_new_language() {
        let _translations = TRANSLATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        #[cfg(feature = "fixtures")]
        std::sync::LazyLock::force(&crate::fixture_languages::FIXTURE_LANGUAGES);
        let mut runtime = minimal_runtime();
        let mut deliver = |language| {
            let mut snapshot = SystemSnapshot::default();
            snapshot.settings.language = language;
            runtime.deliver_system_update(snapshot).host_text_stale
        };

        assert!(
            deliver(bmc_intl::Language::ZH),
            "a new language rewords the host's text"
        );
        assert!(
            !deliver(bmc_intl::Language::ZH),
            "the same language again leaves it as drawn"
        );
    }

    /// A still widget with a cached tree; `render` counts its entries,
    /// and `on_system_update` runs `hook_body`.
    fn language_fixture(hook_body: &str) -> WasmWidgetRuntime {
        let mut runtime = runtime_from_wat(&format!(
            r#"
        (module
          (import "env" "host_request_frame" (func $request_frame))
          (memory (export "memory") 1)
          (global $entries (export "entries") (mut i32) (i32.const 0))
          (func (export "__bmc_sdk_init") (result i64) i64.const {version})
          (func (export "render") (param i32)
            (global.set $entries (i32.add (global.get $entries) (i32.const 1))))
          (func (export "on_system_update")
            {hook_body}))
        "#,
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION)
        ));
        runtime.store.data_mut().cached_tree = Some(crate::host_api::CachedTree::keyed(
            bmc_render::tree::Node::Spacer { flex: 1.0 },
            480.0,
            480.0,
        ));
        runtime
    }

    fn renders_after_a_new_language(mut runtime: WasmWidgetRuntime) -> Option<i32> {
        let _translations = TRANSLATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        #[cfg(feature = "fixtures")]
        std::sync::LazyLock::force(&crate::fixture_languages::FIXTURE_LANGUAGES);
        let mut snapshot = SystemSnapshot::default();
        snapshot.settings.language = bmc_intl::Language::ZH;
        assert!(runtime.deliver_system_update(snapshot).host_text_stale);
        let status = render_once(&mut runtime).expect("BUG: the language fixture renders");
        assert!(matches!(status, crate::RenderStatus::Ok), "{status:?}");
        runtime.exported_global_i32("entries")
    }

    #[test]
    fn a_new_language_rewords_a_still_widget_without_running_it() {
        assert_eq!(
            renders_after_a_new_language(language_fixture("")),
            Some(0),
            "the host's own text re-words in a replay of the cached tree"
        );
    }

    #[test]
    fn a_widget_asking_to_render_on_a_new_language_runs() {
        assert_eq!(
            renders_after_a_new_language(language_fixture("call $request_frame")),
            Some(1),
            "the widget's own text is the widget's to re-word"
        );
    }

    #[test]
    fn a_stopped_widget_is_announced_in_the_language_it_was_handed() {
        let _translations = TRANSLATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../assets/intl/profile-languages");
        bmc_intl::Translations::install(bmc_intl::Translations::load(&[profile]).0);
        let drawn_in = |language| {
            let mut runtime = minimal_runtime();
            let mut snapshot = SystemSnapshot::default();
            snapshot.settings.language = language;
            runtime.deliver_system_update(snapshot);
            runtime.guest_trap = Some(anyhow::anyhow!("a trap"));
            let mut renderer =
                bmc_render::renderer::test_support::ShapingRecorder::new(480.0, 480.0);
            runtime
                .with_renderer(renderer_ptr(&mut renderer), |runtime| {
                    runtime.render(16, crate::TargetContents::Cleared)
                })
                .expect("BUG: the minimal fixture renders");
            renderer
        };
        let english = drawn_in(bmc_intl::Language::EN_GB);
        let english = english.drawn_texts();
        let chinese = drawn_in(bmc_intl::Language::ZH);
        let chinese = chinese.drawn_texts();

        let title = "This widget has been stopped";
        assert!(english.contains(&title), "{english:?}");
        assert!(
            !chinese.contains(&title) && chinese.len() == english.len(),
            "the banner must speak the language it was handed: {chinese:?}"
        );
    }

    #[test]
    fn only_reserved_svg_ids_bypass_widget_ownership() {
        let widget_svg = SvgId::from_wire(SVG_RESERVED_MIN - 1)
            .expect("BUG: highest widget SVG ID must be non-zero");
        let host_svg =
            SvgId::from_wire(SVG_RESERVED_MIN).expect("BUG: first host SVG ID must be non-zero");

        assert!(!is_host_renderer_asset(RendererAssetId::Svg(widget_svg)));
        assert!(is_host_renderer_asset(RendererAssetId::Svg(host_svg)));
    }

    fn renderer_ptr(
        renderer: &mut bmc_render::renderer::test_support::ShapingRecorder,
    ) -> std::ptr::NonNull<dyn bmc_render::renderer::Renderer> {
        let raw: *mut dyn bmc_render::renderer::Renderer = core::ptr::addr_of_mut!(*renderer);
        std::ptr::NonNull::new(raw).expect("BUG: addr_of_mut! cannot produce null")
    }

    /// A frame that paints no tree must not keep reporting the last one's repaint,
    /// nor the regions an older walk moved.
    #[test]
    fn a_frame_painting_no_tree_reports_none() {
        let mut runtime = minimal_runtime();
        runtime.store.data_mut().last_repaint = bmc_render::repaint::FrameRepaint::Damage {
            blitted: vec![Rect::new(0.0, 0.0, 1.0, 1.0)],
        };
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(480.0, 480.0);
        runtime
            .with_renderer(renderer_ptr(&mut renderer), |runtime| {
                runtime.render(16, crate::TargetContents::Cleared)
            })
            .expect("BUG: the minimal fixture renders");

        assert!(
            matches!(
                runtime.last_repaint(),
                bmc_render::repaint::FrameRepaint::NoTree
            ),
            "got {:?}",
            runtime.last_repaint()
        );
        assert!(runtime.last_dynamic_rects().is_none());
    }

    #[test]
    fn a_render_over_a_kept_target_without_a_renderer_is_refused() {
        let mut runtime = minimal_runtime();
        let error = runtime
            .render(16, TargetContents::Preserved)
            .expect_err("nothing could clear the kept target if no draw took it");
        assert!(error.to_string().contains("with_renderer"), "{error}");
    }

    /// The dead banner paints outside any walk's damage,
    /// so a frame carrying it must not hand the host the walk's regions.
    #[test]
    fn the_dead_banner_over_a_damage_repaint_reports_a_full_one() {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(480.0, 480.0);
        runtime.with_renderer(renderer_ptr(&mut renderer), |runtime| {
            let state = runtime.store.data_mut();
            state.frame_extras.trees_walked = 1;
            state.last_repaint = bmc_render::repaint::FrameRepaint::Damage {
                blitted: vec![Rect::new(0.0, 0.0, 1.0, 1.0)],
            };
            WasmWidgetRuntime::draw_dead_overlay(
                state,
                super::DeadOverlayBackground::PreserveFrame,
            );
            WasmWidgetRuntime::finish_render(state);
        });

        assert!(
            matches!(
                runtime.last_repaint(),
                bmc_render::repaint::FrameRepaint::Full
            ),
            "got {:?}",
            runtime.last_repaint()
        );
    }

    /// A dead widget with no tree to replay paints only the banner, outside any tree,
    /// so it hands the testbed no dynamic rects of an earlier tree.
    #[test]
    fn the_dead_banner_alone_repaints_outside_any_tree() {
        let mut runtime = trap_fixture("unreachable", RuntimeConfig::default());
        assert!(render_once(&mut runtime).is_err(), "the guest traps");
        assert_eq!(
            render_once(&mut runtime).expect("BUG: a dead widget renders its banner"),
            crate::RenderStatus::Dead
        );
        assert!(
            matches!(
                runtime.last_repaint(),
                bmc_render::repaint::FrameRepaint::OutsideTree
            ),
            "got {:?}",
            runtime.last_repaint()
        );
        assert_eq!(runtime.last_dynamic_rects(), None);
    }

    /// The host exports the buffer anyway, so it holds nothing the damage history describes.
    #[test]
    fn a_frame_painting_no_tree_owes_every_buffer() {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(480.0, 480.0);
        runtime
            .with_renderer(renderer_ptr(&mut renderer), |runtime| {
                runtime.render(16, crate::TargetContents::Cleared)
            })
            .expect("BUG: the minimal fixture renders");

        assert_eq!(
            runtime.store.data().layered.damage().owed_full_repaints(),
            bmc_render::repaint::EXPORT_BUFFERS
        );
    }

    #[test]
    fn a_replay_after_a_failed_walk_captures_its_layer_again() {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = || {
            bmc_render::tree::Node::Column(
                bmc_ui::PropsData {
                    background: bmc_ui::Color::from_rgb(1, 2, 3),
                    ..bmc_ui::PropsData::default()
                },
                Vec::new(),
            )
        };
        runtime.store.data_mut().cached_tree =
            Some(crate::host_api::CachedTree::keyed(panel(), 100.0, 100.0));
        let replay = |runtime: &mut WasmWidgetRuntime,
                      renderer: &mut bmc_render::renderer::test_support::ShapingRecorder,
                      fail| {
            runtime.store.data_mut().fail_next_walk = fail;
            assert!(runtime.replay_cached_tree_for_test(
                renderer_ptr(renderer),
                16,
                crate::TargetContents::Cleared
            ));
        };
        replay(&mut runtime, &mut renderer, false);
        assert!(
            !renderer.static_layer_owners().is_empty(),
            "the first replay captures the layer"
        );
        replay(&mut runtime, &mut renderer, true);
        let state = runtime.store.data_mut();
        assert_eq!(
            state.layered.damage().owed_full_repaints(),
            bmc_render::repaint::EXPORT_BUFFERS,
            "a walk that failed may have left its target half painted"
        );
        let bytes = state
            .cached_tree
            .as_ref()
            .expect("BUG: the replays keep the tree")
            .hashes
            .static_bytes;
        let frame = state.layer_frame(&panel(), bytes, false, state.system_time.timestamp());
        assert!(matches!(
            state.layered.static_layer_mut().plan(&mut renderer, frame),
            bmc_render::partition::static_layer::LayerPlan::Capture(_)
        ));
    }

    /// A replay whose blit missed paints the tree in full over a cleared target
    /// and keeps its static half, so the other buffers owe it nothing new.
    #[test]
    fn a_replay_missing_its_layer_owes_no_other_buffer() {
        use bmc_render::renderer::prelude::*;
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = bmc_render::tree::Node::Column(
            bmc_ui::PropsData {
                background: bmc_ui::Color::from_rgb(1, 2, 3),
                ..bmc_ui::PropsData::default()
            },
            Vec::new(),
        );
        runtime.store.data_mut().cached_tree =
            Some(crate::host_api::CachedTree::keyed(panel, 100.0, 100.0));
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));
        *runtime.store.data_mut().layered.damage_mut() =
            bmc_render::repaint::DamageHistory::settled(&[]);

        renderer.invalidate_static_layer(&runtime.static_layer_owner_for_test());
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));
        assert_eq!(
            runtime.store.data().layered.damage().owed_full_repaints(),
            0
        );
    }

    /// The next guest frame patches what a replay captured, from the nodes the replay recorded.
    #[test]
    fn a_replay_that_captures_the_layer_leaves_it_patchable() {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = bmc_render::tree::Node::Column(
            bmc_ui::PropsData {
                background: bmc_ui::Color::from_rgb(1, 2, 3),
                ..bmc_ui::PropsData::default()
            },
            Vec::new(),
        );
        runtime.store.data_mut().cached_tree =
            Some(crate::host_api::CachedTree::keyed(panel, 100.0, 100.0));
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));
        let state = runtime.store.data();
        assert!(matches!(
            state.last_layer.map(|layer| layer.static_layer),
            Some(bmc_render::tree::StaticLayer::Captured { .. })
        ));
        assert!(
            state
                .layered
                .static_layer()
                .can_patch((state.widget_width, state.widget_height))
        );
    }

    /// A replay planned to reuse its layer, whose walk captured it again
    /// because the frame cleared to another background, owes the other buffers.
    #[test]
    fn a_replay_recapturing_a_stale_layer_owes_the_other_buffers() {
        use bmc_render::renderer::prelude::*;
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = bmc_render::tree::Node::Column(
            bmc_ui::PropsData {
                background: bmc_ui::Color::from_rgb(1, 2, 3),
                ..bmc_ui::PropsData::default()
            },
            Vec::new(),
        );
        runtime.store.data_mut().cached_tree =
            Some(crate::host_api::CachedTree::keyed(panel, 100.0, 100.0));
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));
        *runtime.store.data_mut().layered.damage_mut() =
            bmc_render::repaint::DamageHistory::default();

        renderer.begin_frame_with_clear(
            100,
            100,
            1.0,
            bmc_render::renderer::FrameBackground::TransparentBlack,
            bmc_render::renderer::FrameClear::Clear,
        );
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));
        assert_eq!(
            runtime.store.data().layered.damage().owed_full_repaints(),
            bmc_render::repaint::EXPORT_BUFFERS - 1,
            "the other buffers still show the layer captured over the old background"
        );
    }

    /// A replay that blits its layer back under the damage reports those regions.
    /// A runtime whose last frame replayed a static panel over a preserved target,
    /// with `moved` as what both earlier walks moved.
    fn runtime_after_a_damage_replay(moved: Rect) -> WasmWidgetRuntime {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = bmc_render::tree::Node::Column(
            bmc_ui::PropsData {
                background: bmc_ui::Color::from_rgb(1, 2, 3),
                ..bmc_ui::PropsData::default()
            },
            Vec::new(),
        );
        let state = runtime.store.data_mut();
        // Keyed, with nothing captured yet, so the first replay captures the layer.
        state.cached_tree = Some(crate::host_api::CachedTree::keyed(panel, 100.0, 100.0));
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Cleared
        ));

        let state = runtime.store.data_mut();
        *state.layered.damage_mut() = bmc_render::repaint::DamageHistory::settled(&[moved]);
        assert!(runtime.replay_cached_tree_for_test(
            renderer_ptr(&mut renderer),
            16,
            crate::TargetContents::Preserved
        ));
        runtime
    }

    #[test]
    fn a_replay_blitting_under_damage_reports_the_regions_it_blitted() {
        let runtime = runtime_after_a_damage_replay(Rect::new(10.0, 10.0, 10.0, 10.0));

        let bmc_render::repaint::FrameRepaint::Damage { blitted } = runtime.last_repaint() else {
            panic!(
                "BUG: a preserved target with damage must blit under it, got {:?}",
                runtime.last_repaint()
            );
        };
        assert_eq!(
            blitted
                .iter()
                .map(|r| (r.x, r.y, r.w, r.h))
                .collect::<Vec<_>>(),
            [(10.0, 10.0, 10.0, 10.0)]
        );
    }

    /// The panel moves nothing, so the last walk alone would report no change,
    /// though the walk before it moved `moved` away from what the previous buffer shows.
    #[test]
    fn a_damage_replay_commits_what_the_last_two_walks_moved() {
        let moved = Rect::new(10.0, 10.0, 10.0, 10.0);
        let runtime = runtime_after_a_damage_replay(moved);

        assert_eq!(runtime.committed_damage(), Some(vec![moved]));
    }

    #[test]
    fn a_full_repaint_commits_the_whole_buffer() {
        let mut runtime = minimal_runtime();
        runtime.store.data_mut().last_repaint = bmc_render::repaint::FrameRepaint::Full;

        assert_eq!(runtime.committed_damage(), None);
    }

    /// What one damage-tracked frame showed: how it repainted, what moved,
    /// and the rects it drew and stroked into the target.
    type FrameSeen = (
        String,
        Vec<(f32, f32, f32, f32)>,
        Vec<bmc_render::renderer::test_support::DrawnRect>,
        Vec<bmc_render::renderer::test_support::DrawnRect>,
    );

    /// Replay a static panel over a capture frame and then preserved frames,
    /// switching outline collection to `outlines[i]` before frame `i`.
    fn replay_damage_tracked(outlines: [bool; 3]) -> (Vec<FrameSeen>, WasmWidgetRuntime) {
        let mut runtime = minimal_runtime();
        let mut renderer = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 100.0)
            .with_static_layers();
        let panel = bmc_render::tree::Node::Column(
            bmc_ui::PropsData {
                background: bmc_ui::Color::from_rgb(1, 2, 3),
                ..bmc_ui::PropsData::default()
            },
            Vec::new(),
        );
        let state = runtime.store.data_mut();
        // Keyed, with nothing captured yet, so the first replay captures the layer.
        state.cached_tree = Some(crate::host_api::CachedTree::keyed(panel, 100.0, 100.0));

        let mut seen = Vec::new();
        for (frame, collect) in outlines.into_iter().enumerate() {
            runtime.set_layout_outlines(collect);
            let target = if frame == 0 {
                crate::TargetContents::Cleared
            } else {
                crate::TargetContents::Preserved
            };
            assert!(runtime.replay_cached_tree_for_test(renderer_ptr(&mut renderer), 16, target));
            if frame == 0 {
                let moved = Rect::new(10.0, 10.0, 10.0, 10.0);
                let state = runtime.store.data_mut();
                *state.layered.damage_mut() = bmc_render::repaint::DamageHistory::settled(&[moved]);
            }
            let moving = runtime
                .last_dynamic_rects()
                .unwrap_or_default()
                .iter()
                .map(|r| (r.x, r.y, r.w, r.h))
                .collect();
            seen.push((
                format!("{:?}", runtime.last_repaint()),
                moving,
                std::mem::take(&mut renderer.rects),
                std::mem::take(&mut renderer.strokes),
            ));
        }
        (seen, runtime)
    }

    /// Collecting outlines changes nothing a damage-tracked view paints, on, off
    /// or switched off between frames: a flag the static layer's key ignores
    /// would leave strokes in the buffers damage tracking reuses,
    /// and switching it off would blink between them.
    #[test]
    fn collecting_outlines_leaves_the_target_as_it_was() {
        let (plain, _) = replay_damage_tracked([false; 3]);
        let (collecting, runtime) = replay_damage_tracked([true; 3]);
        let (switched_off, switched) = replay_damage_tracked([true, true, false]);

        assert!(
            plain[1].0.starts_with("Damage"),
            "the preserved frames blit under damage, got {}",
            plain[1].0
        );
        assert_eq!(collecting, plain);
        assert_eq!(switched_off, plain);
        let outlines = runtime
            .layout_outlines()
            .expect("BUG: collecting stays on")
            .iter()
            .map(|o| (o.rect.x, o.rect.y, o.rect.w, o.rect.h))
            .collect::<Vec<_>>();
        assert_eq!(outlines, [(0.0, 0.0, 100.0, 100.0)]);
        assert!(switched.layout_outlines().is_none());
    }

    fn installed_system() -> SystemSnapshot {
        SystemSnapshot {
            settings: SystemSettings {
                timezone: "Europe/Bratislava".into(),
                language: bmc_intl::Language::ZH,
                ..SystemSettings::default()
            },
            ..SystemSnapshot::default()
        }
    }

    fn wat_data(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut data, byte| {
            write!(data, "\\{byte:02x}").expect("BUG: writing to a String cannot fail");
            data
        })
    }

    /// A test binary in miniature: no `render`, an `init` that traps if it runs,
    /// and one export per behaviour of the test entry.
    fn test_module_wat() -> String {
        let system = crate::system::encode(&installed_system());
        let system_data = wat_data(&system);
        let lowercase = bmc_wasm_protocol::system::SnapshotBuilder::new()
            .language("en-gb")
            .build_bytes();
        let lowercase_data = wat_data(&lowercase);
        format!(
            r#"
        (module
          (import "env" "host_test_panic" (func $panic (param i32 i32 i32 i32 i32)))
          (import "env" "host_test_install_system" (func $install (param i32 i32)))
          (import "env" "host_log" (func $log (param i32 i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 16) "boom")
          (data (i32.const 32) "src/lib.rs")
          (data (i32.const 64) "careful")
          (data (i32.const 512) "{lowercase_data}")
          (data (i32.const 1024) "{system_data}")
          (func (export "__bmc_sdk_init") (result i64)
            i64.const {version})
          (func (export "init")
            unreachable)
          (func (export "passes"))
          (func (export "panics")
            i32.const 16
            i32.const 4
            i32.const 32
            i32.const 10
            i32.const 7
            call $panic
            unreachable)
          (func (export "loops")
            (loop $forever
              br $forever))
          (func (export "logs")
            i32.const 64
            i32.const 7
            i32.const 2
            call $log)
          (func (export "installs_system")
            i32.const 1024
            i32.const {system_len}
            call $install)
          (func (export "installs_a_lowercase_language")
            i32.const 512
            i32.const {lowercase_len}
            call $install))
        "#,
            version = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
            system_len = system.len(),
            lowercase_len = lowercase.len(),
        )
    }

    fn enter_test_module(
        entry: EntryPolicy,
        config: RuntimeConfig,
    ) -> anyhow::Result<WasmWidgetRuntime> {
        let wasm = wat::parse_str(test_module_wat()).expect("BUG: the test-module WAT must parse");
        let module =
            WasmWidgetModule::compile(&wasm).expect("BUG: the test-module WAT must compile");
        WasmWidgetRuntime::from_module_with_entry(
            &module,
            320,
            240,
            ViewportShape::Rectangular,
            DisplayInfo {
                width: 320,
                height: 240,
                shape: DisplayShape::Rectangular,
                dpi: 1,
            },
            chrono::Local::now().fixed_offset(),
            config,
            entry,
        )
    }

    fn test_module(config: RuntimeConfig) -> WasmWidgetRuntime {
        enter_test_module(EntryPolicy::TestModule, config)
            .expect("BUG: a test module enters without `render` and without running `init`")
    }

    #[test]
    fn a_widget_is_not_offered_the_test_imports() {
        let Err(error) = enter_test_module(EntryPolicy::Widget, RuntimeConfig::default()) else {
            panic!("BUG: a widget entry must refuse a module importing the test imports");
        };

        assert!(
            format!("{error:#}").contains("host_test_panic"),
            "the refusal must name the test import: {error:#}"
        );
    }

    #[test]
    fn a_passing_test_returns_normally() {
        let outcome = test_module(RuntimeConfig::default()).call_test_export("passes");

        assert!(outcome.is_ok(), "{outcome:?}");
    }

    #[test]
    fn a_missing_test_export_is_named() {
        let outcome = test_module(RuntimeConfig::default()).call_test_export("absent");

        assert!(
            matches!(&outcome, Err(TestExportError::Missing(name)) if name == "absent"),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_panicking_test_leaves_its_message_and_location() {
        let mut runtime = test_module(RuntimeConfig::default());
        let outcome = runtime.call_test_export("panics");
        assert!(
            matches!(outcome, Err(TestExportError::Trap(_))),
            "{outcome:?}"
        );

        assert_eq!(
            runtime.take_guest_panic(),
            Some(GuestPanic {
                message: "boom".into(),
                file: "src/lib.rs".into(),
                line: 7,
            })
        );
    }

    #[test]
    fn a_looping_test_runs_out_of_its_fuel() {
        let outcome = test_module(RuntimeConfig {
            fuel_per_frame: 10_000,
            ..RuntimeConfig::default()
        })
        .call_test_export("loops");

        assert!(
            matches!(outcome, Err(TestExportError::OutOfFuel(10_000))),
            "{outcome:?}"
        );
    }

    #[test]
    fn guest_log_lines_reach_the_sink() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink_lines = Arc::clone(&lines);
        let mut runtime = test_module(RuntimeConfig {
            guest_log_sink: Some(Box::new(move |level, message: &str| {
                sink_lines
                    .lock()
                    .expect("BUG: the log lines lock is never poisoned")
                    .push((level, message.to_owned()));
            })),
            ..RuntimeConfig::default()
        });
        runtime
            .call_test_export("logs")
            .expect("BUG: logging returns normally");

        assert_eq!(
            *lines
                .lock()
                .expect("BUG: the log lines lock is never poisoned"),
            [(tracing::Level::WARN, "careful".to_owned())]
        );
    }

    #[test]
    fn a_test_replaces_the_system_snapshot() {
        let mut runtime = test_module(RuntimeConfig::default());
        runtime
            .call_test_export("installs_system")
            .expect("BUG: installing a snapshot returns normally");

        assert_eq!(runtime.store.data().system.snapshot(), &installed_system());
    }

    #[test]
    fn a_test_installs_the_language_with_the_system_snapshot() {
        let mut runtime = test_module(RuntimeConfig::default());
        runtime
            .call_test_export("installs_system")
            .expect("BUG: installing a canonical tag returns normally");

        assert_eq!(
            runtime.store.data().host_intl.language(),
            bmc_intl::Language::ZH
        );
    }

    #[test]
    fn a_test_cannot_install_a_tag_that_is_not_canonical() {
        let outcome =
            test_module(RuntimeConfig::default()).call_test_export("installs_a_lowercase_language");

        assert!(
            matches!(&outcome, Err(TestExportError::Trap(error))
                if error.to_string().contains(r#"install "en-GB""#)),
            "the refusal must name the canonical form: {outcome:?}"
        );
    }

    #[test]
    fn a_test_module_refuses_to_render() {
        let mut runtime = test_module(RuntimeConfig::default());

        assert!(runtime.render(16, TargetContents::Cleared).is_err());
    }
}
