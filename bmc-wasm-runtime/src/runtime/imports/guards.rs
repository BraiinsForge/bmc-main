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

//! Lifecycle-phase guards for guest imports.
//!
//! Most host imports are only meaningful inside specific guest-call phases
//! (`init` / `render` / `on_params_update` / `on_system_update` / `unload`).
//! The runtime tracks the active phase in [`HostState::current_lifecycle`].
//! This module checks the matrix at each import call site and surfaces violations as:
//!
//! * [`require_render`] — trap with a clear message naming the rule.
//!   Used for imports that can only produce a meaningful side effect during `render`
//!   (tree submission), where a violation indicates a structural
//!   widget bug we want to surface loudly rather than paper over.
//! * [`render_or_warn`] — return without effect after a warning, once per widget per import.
//!   Used for render-only imports a widget may reasonably call elsewhere
//!   (touch readback, immediate drawing).
//! * [`forbid_unload`] — return without effect after a warning, once per widget per import.
//!   Used for imports that are *meaningful* in most phases but pointless during
//!   teardown (frame requests after `unload` would be acted on by a runtime that's
//!   about to be dropped).

use wasmi::Caller;

use crate::host_api::{HostState, Lifecycle};
use crate::log_once::warn_once;

/// Trap the guest call with a clear message naming the rule that was violated.
///
/// Returns the trap as an `Err` so the caller can propagate it; this is intended to be
/// used at the very top of an import body with `?` (when the import returns `Result`)
/// or with an early return when the import returns a sentinel.
fn lifecycle_trap(
    import_name: &'static str,
    allowed: &'static str,
    actual: Lifecycle,
) -> wasmi::Error {
    wasmi::Error::new(format!(
        "host import `{import_name}` is only legal inside {allowed}, \
         but the guest called it from {actual:?} — see the lifecycle guard \
         matrix in `bmc_wasm_sdk` crate docs for the documented rules"
    ))
}

/// Require [`Lifecycle::Render`] for an import; trap otherwise.
///
/// Use for imports whose effects are only meaningful in a render frame
/// (`host_submit_tree`). A violation is a widget bug — calling render-only
/// imports from `on_params_update` / `on_system_update` would, e.g., race the next real
/// render or stash a stale tree, so trapping is the only honest behaviour.
pub(super) fn require_render(
    caller: &Caller<'_, HostState>,
    import_name: &'static str,
) -> Result<(), wasmi::Error> {
    let actual = caller.data().current_lifecycle;
    if actual == Lifecycle::Render {
        Ok(())
    } else {
        Err(lifecycle_trap(import_name, "`render`", actual))
    }
}

/// Require [`Lifecycle::Render`] for an import; return `false` after a warn-once otherwise.
///
/// Use for imports whose effects are only meaningful in a render frame but where a violation
/// is reasonable to soft-fail rather than trap: touch readback (`host_get_touch_click`,
/// `host_get_touch_drag`) and immediate drawing (`host_fill_rect`, `host_draw_text`, …).
///
/// A widget that reads a touch outside `render` gets `None` back, the same shape it would see
/// for a no-touch frame, so callers compose naturally; trapping here would punish a widget
/// for reading defensively.
/// A draw outside `render` would land in whichever frame the host paints next,
/// so it is dropped rather than drawn.
///
/// Returns `true` if the import body should run,
/// `false` if it should return its "nothing-here" sentinel (typically `0`).
pub(super) fn render_or_warn(
    caller: &mut Caller<'_, HostState>,
    import_name: &'static str,
) -> bool {
    let actual = caller.data().current_lifecycle;
    if actual == Lifecycle::Render {
        return true;
    }
    let state = caller.data_mut();
    warn_once!(
        state.logged_sites,
        key: import_name;
        instance_id = %state.instance_id,
        "host import `{import_name}` called outside `render` (was {actual:?}) — \
         doing nothing. See the lifecycle guard matrix in `bmc_wasm_sdk` crate docs."
    );
    false
}

/// Forbid [`Lifecycle::Unload`] for an import; return `false` after a warn-once otherwise.
///
/// Use for imports that are valid in most phases but pointless during teardown
/// (`host_request_frame{,_after}` after `unload` would queue work on a runtime
/// that's about to be dropped).
///
/// The runtime never traps here — a widget legitimately might `request_frame`
/// from a teardown path on a control flow it doesn't fully own, and trapping
/// would obscure the real failure.
///
/// Returns `true` if the call should proceed,
/// `false` if the runtime should silently no-op.
pub(super) fn forbid_unload(caller: &mut Caller<'_, HostState>, import_name: &'static str) -> bool {
    if caller.data().current_lifecycle != Lifecycle::Unload {
        return true;
    }
    let state = caller.data_mut();
    warn_once!(
        state.logged_sites,
        key: import_name;
        instance_id = %state.instance_id,
        "host import `{import_name}` called during `unload` — ignored. \
         Unload is a synchronous teardown phase; frame requests cannot be honoured."
    );
    false
}
