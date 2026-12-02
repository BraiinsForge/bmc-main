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

use std::ptr::NonNull;
use std::time::Instant;

use bmc_render::renderer::Renderer;
use bmc_render::repaint::TargetContents;
use bmc_system_overlay::{HostedOverlay, SystemOverlay, begin_surface_frame};
use bmc_widget::egl::EglContext;

use crate::host::SharedHost;

/// Whether the overlay named `name` is enabled. Each overlay maps to an env var
/// `BMC_OVERLAY_<NAME>` (uppercased, `-`→`_`). Overlays are on by default; only
/// `0`/`false`/`off` (case-insensitive) disable one. Unknown values keep it
/// on. This is a development convenience, not product configuration.
#[must_use]
pub fn overlay_enabled(name: &str) -> bool {
    let var = format!("BMC_OVERLAY_{}", name.to_uppercase().replace('-', "_"));
    match std::env::var(var) {
        Ok(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        ),
        Err(_) => true,
    }
}

struct OverlaySpec {
    name: &'static str,
    make: fn() -> Box<dyn SystemOverlay>,
}

/// Add one compiled-in overlay entry to the ordered registry.
///
/// Each invocation is the single source of truth for a compiled-in overlay:
/// the Cargo feature gate, the runtime name (used for env-var lookup and
/// logging), and the constructor expression all live here and nowhere else.
/// Adding a new overlay = one new `register_overlay!` line.
macro_rules! register_overlay {
    ($specs:expr, $feature:literal, $name:literal, $make:expr) => {
        #[cfg(feature = $feature)]
        {
            $specs.push(OverlaySpec {
                name: $name,
                make: || $make,
            });
        }
    };
}

fn overlay_specs() -> Vec<OverlaySpec> {
    let mut specs = Vec::new();
    register_overlay!(
        specs,
        "overlay-upgrade",
        "upgrade-firmware",
        Box::new(bmc_overlay_upgrade::UpgradeOverlay::firmware())
    );
    register_overlay!(
        specs,
        "overlay-alarm",
        "alarm",
        Box::new(bmc_overlay_alarm::AlarmOverlay::default())
    );
    register_overlay!(
        specs,
        "overlay-upgrade",
        "upgrade-packages",
        Box::new(bmc_overlay_upgrade::UpgradeOverlay::packages())
    );
    register_overlay!(
        specs,
        "overlay-offline",
        "offline",
        Box::new(bmc_overlay_offline::OfflineOverlay::default())
    );
    register_overlay!(
        specs,
        "overlay-device-info",
        "device-info",
        Box::new(bmc_overlay_device_info::DeviceInfoOverlay::default())
    );
    register_overlay!(
        specs,
        "overlay-settings-tray",
        "settings-tray",
        Box::new(bmc_overlay_settings_tray::SettingsTrayOverlay::default())
    );
    specs
}

/// Build the compiled-in system overlays. Each opens its own Wayland
/// connection and allocates buffers from `egl`. A failure to start one overlay
/// is logged and skipped, never fatal to the host.
pub fn build_overlays(egl: &EglContext) -> Vec<HostedOverlay> {
    // Layer rank controls cross-layer stacking. Within Top, firmware registers
    // before alarm so a firing alarm is painted above the upgrade blocker; the
    // package card uses Bottom and therefore remains above the Background
    // offline indicator.
    let mut overlays = Vec::new();
    for spec in overlay_specs() {
        if overlay_enabled(spec.name) {
            match HostedOverlay::connect((spec.make)(), egl) {
                Ok(overlay) => overlays.push(overlay),
                Err(error) => tracing::error!("failed to start {} overlay: {}", spec.name, error),
            }
        } else {
            tracing::info!("overlay {} disabled via BMC_OVERLAY_* env var", spec.name);
        }
    }
    overlays
}

/// Pay each overlay's one-time renderer setup (SVG icon decode/upload, glyph
/// atlas) at startup so the first screen-edge reveal does not stall mid-swipe.
/// Draws into the host scratch rather than an export buffer,
/// and exports nothing — no overlay buffer is allocated or mapped.
pub fn prewarm_hosted_overlay(
    overlay: &mut HostedOverlay,
    ptr: NonNull<dyn Renderer>,
    shared: &mut SharedHost,
) -> anyhow::Result<()> {
    let viewport = overlay.viewport();
    let (w, h) = viewport.size();
    anyhow::ensure!(
        shared.scratch.supports_size(w, h),
        "host scratch FBO {:?} cannot prewarm overlay {:?}",
        shared.scratch.max_size(),
        (w, h),
    );
    crate::slot::stage_frame_under_gpu_lock(
        shared,
        crate::slot::FrameStaging::Shared,
        "host_overlay_prewarm",
        w,
        h,
        |_| {
            // SAFETY: same invariants as `render_hosted_overlay` — `ptr` is non-null
            // by construction and the renderer outlives this call; the prewarm pass
            // runs before the event loop, one overlay at a time, so no other `&mut
            // dyn Renderer` to this renderer is live.
            let renderer = unsafe { &mut *ptr.as_ptr() };
            begin_surface_frame(renderer, (w, h), TargetContents::Cleared);
            overlay.prewarm(renderer, viewport);
            renderer.flush();
            Ok(())
        },
        || {},
    )?;
    Ok(())
}

/// Free what a hidden overlay left in the shared renderer, under the GPU lock.
pub fn release_hidden_overlay(
    overlay: &mut HostedOverlay,
    ptr: NonNull<dyn Renderer>,
    shared: &mut SharedHost,
) -> anyhow::Result<()> {
    if !overlay.owes_renderer_release() {
        return Ok(());
    }
    shared.with_gpu_render_lock("host_overlay_release", |_shared| {
        // SAFETY: as in `render_hosted_overlay`, the renderer outlives this call
        // and the single-threaded host holds no other mutable reference to it.
        let renderer = unsafe { &mut *ptr.as_ptr() };
        overlay.release_renderer_resources(renderer);
        Ok(())
    })
}

/// Move a clean mapped slide frame through layer-shell placement;
/// otherwise paint and submit a fresh buffer through the shared renderer.
pub fn render_hosted_overlay(
    overlay: &mut HostedOverlay,
    ptr: NonNull<dyn Renderer>,
    shared: &mut SharedHost,
    now: Instant,
) -> anyhow::Result<()> {
    #[cfg(feature = "profiling")]
    let frame_start = Instant::now();
    overlay.prepare_for_render_with_target_resize(|target, client, width, height| {
        shared.with_gpu_render_lock("host_overlay_resize", |shared| {
            target.resize(&shared.egl, client, width, height)
        })
    })?;
    let viewport = overlay.viewport();
    let size = viewport.size();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "layer-shell margins are integer pixels"
    )]
    let layer_offset = overlay
        .overlay_mut()
        .layer_shell_offset(now, viewport)
        .map(|y| y.round() as i32);
    if let Some(offset) = layer_offset
        && overlay.overlay_mut().can_reuse_content(now)
        && !overlay.frame_due(now)
        && overlay.commit_position_if_mapped(offset)?
    {
        overlay.mark_moved(Instant::now());
        return Ok(());
    }
    let frame = overlay.frame_kind();
    let outcome = crate::slot::stage_frame_under_gpu_lock(
        shared,
        crate::slot::FrameStaging::Retargeted,
        "host_system_overlay",
        size.0,
        size.1,
        |shared| {
            // SAFETY: the renderer outlives this call and the single-threaded host
            // does not hold another mutable renderer reference during this pass.
            let renderer = unsafe { &mut *ptr.as_ptr() };
            let outcome = overlay.paint(&shared.egl, &shared.scratch, renderer, frame)?;
            let _ = overlay.overlay_mut().take_content_dirty();
            Ok(outcome)
        },
        || {},
    )?;
    if let Some(offset) = layer_offset {
        overlay.stage_vertical_offset(offset)?;
    }
    overlay.submit()?;
    #[cfg(feature = "profiling")]
    if let Some(report) = overlay.touch_latency_committed(monotonic_ms(), Instant::now()) {
        tracing::info!(target: bmc_render::profile::TARGET,
            overlay = overlay.namespace(), "touch to commit: {report}");
    }
    // The cadence counts from `now`, taken before this overlay's tick and render,
    // so a frame slower than the cadence leaves the next one due. The ramps anchor
    // at a fresh timestamp instead: anchoring them before the tick and render
    // would replay the delay this frame just paid.
    overlay.mark_rendered(now, Instant::now(), outcome);
    #[cfg(feature = "profiling")]
    if let Some(tree) = outcome.tree {
        tracing::info!(target: bmc_render::profile::TARGET,
            overlay = overlay.namespace(),
            frame = ?frame,
            static_layer = tree.repaint.static_layer_name(),
            repainted_px = tree.repaint.repainted_px,
            patched_px = tree.repaint.patched_px,
            static_key_us = tree.timings.deserialize_us,
            layout_us = tree.timings.layout_us,
            taffy_build_us = tree.timings.taffy_build_us,
            taffy_compute_us = tree.timings.taffy_compute_us,
            gpu_capture_us = tree.timings.gpu_capture_us,
            gpu_blit_us = tree.timings.gpu_blit_us,
            gpu_dynamic_us = tree.timings.gpu_dynamic_us,
            render_us = tree.timings.render_us,
            frame_us = frame_start.elapsed().as_micros(),
            "system overlay tree frame");
    }
    #[cfg(feature = "profiling")]
    if let Some(offset) = layer_offset {
        tracing::info!(target: bmc_render::profile::TARGET, offset_y = offset,
            frame_us = frame_start.elapsed().as_micros(),
            "system overlay buffer frame submitted");
    }
    Ok(())
}

/// Now on the clock a `wl_touch` event's time is read on,
/// wrapped to `u32` milliseconds the same way libinput wraps it.
#[cfg(feature = "profiling")]
#[expect(
    clippy::cast_possible_truncation,
    reason = "touch times wrap to u32 milliseconds, and the gap is taken with wrapping_sub"
)]
fn monotonic_ms() -> u32 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a live, writable timespec for the duration of the call.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
    assert_eq!(status, 0, "BUG: Linux always has CLOCK_MONOTONIC");
    let secs = u64::try_from(now.tv_sec).expect("BUG: CLOCK_MONOTONIC never reads negative");
    let nanos = u32::try_from(now.tv_nsec).expect("BUG: tv_nsec is always within 0..1e9");
    std::time::Duration::new(secs, nanos).as_millis() as u32
}

#[cfg(test)]
mod tests {
    use super::{overlay_enabled, overlay_specs};

    #[cfg(all(
        feature = "overlay-alarm",
        feature = "overlay-device-info",
        feature = "overlay-offline",
        feature = "overlay-settings-tray",
        feature = "overlay-upgrade"
    ))]
    #[test]
    fn default_registry_keeps_alarm_above_firmware() {
        let names: Vec<_> = overlay_specs().into_iter().map(|spec| spec.name).collect();

        assert_eq!(
            names,
            [
                "upgrade-firmware",
                "alarm",
                "upgrade-packages",
                "offline",
                "device-info",
                "settings-tray",
            ]
        );
    }

    fn with_var<R>(key: &str, val: Option<&str>, f: impl FnOnce() -> R) -> R {
        let prev = std::env::var_os(key);
        match val {
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
        let out = f();
        match prev {
            Some(p) => unsafe { std::env::set_var(key, p) },
            None => unsafe { std::env::remove_var(key) },
        }
        out
    }

    // Each test uses a DISTINCT overlay name: `cargo test`/nextest run tests in
    // parallel and the env is process-global, so two tests touching the same
    // BMC_OVERLAY_* var would race the set/restore.

    #[test]
    fn default_on_when_unset() {
        with_var("BMC_OVERLAY_ALARMS", None, || {
            assert!(overlay_enabled("alarms"));
        });
    }

    #[test]
    fn disabled_by_falsey_values() {
        for v in ["0", "false", "False", "OFF", "off"] {
            with_var("BMC_OVERLAY_DEVICE_INFO", Some(v), || {
                assert!(!overlay_enabled("device-info"), "{v} should disable");
            });
        }
    }

    #[test]
    fn enabled_by_truthy_or_unknown_values() {
        for v in ["1", "true", "on", "yes", "anything"] {
            with_var("BMC_OVERLAY_OFFLINE", Some(v), || {
                assert!(overlay_enabled("offline"), "{v} should keep enabled");
            });
        }
    }

    #[test]
    fn name_maps_to_uppercased_underscored_var() {
        with_var("BMC_OVERLAY_SETTINGS_TRAY", Some("0"), || {
            assert!(!overlay_enabled("settings-tray"));
        });
    }
}
