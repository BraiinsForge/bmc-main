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

use bmc_render::gpu::{FemtoVgRenderer, LentStencil, RenderTargetProbe, StencilSource};
use bmc_wasm_runtime::FetchAgent;
use bmc_widget::egl::{EglContext, SharedRenderScratch};
use glow::HasContext;

use crate::module_cache::ModuleCache;

/// State shared across all widget slots within a host.
///
/// Aliasing invariant: `SharedHost` does NOT own the `Renderer`. The
/// renderer is owned by `main_loop::run` and parked behind a `NonNull` for
/// host imports to reborrow. Adding a `Renderer` (or anything containing
/// one) here would alias the parked pointer when the main loop passes
/// `&mut shared` and the parked `NonNull<dyn Renderer>` to the same call,
/// producing UB.
#[expect(missing_debug_implementations)]
pub struct SharedHost {
    pub egl: EglContext,
    pub scratch: SharedRenderScratch,
    pub font_cache: FontCache,
    pub(crate) module_cache: ModuleCache,
    /// Process-wide HTTP connection pool for widget fetches.
    pub(crate) fetch_agent: FetchAgent,
    /// Path to the device-wide image decode lock.
    pub image_decode_lock_path: std::path::PathBuf,
}

#[derive(Debug, Default)]
pub struct FontCache;

impl SharedHost {
    pub fn init(
        display_max_w: u32,
        display_max_h: u32,
        image_decode_lock_path: std::path::PathBuf,
    ) -> anyhow::Result<(Self, FemtoVgRenderer)> {
        tracing::info!(
            display_max_w,
            display_max_h,
            "initializing shared wasm host renderer"
        );
        let egl = EglContext::new()?;
        let scratch = SharedRenderScratch::new(&egl, display_max_w, display_max_h)?;
        // SAFETY: `EglContext::new` made its context current on this thread,
        // and `get_proc_address` resolves against it.
        // The staging stencil is leased by `scratch`, which outlives the renderer,
        // so it outlives every static-layer capture.
        let mut renderer = unsafe {
            FemtoVgRenderer::new(
                |sym: &str| EglContext::get_proc_address(sym),
                display_max_w,
                display_max_h,
                scratch.staging_fbo_id(),
                0,
            )?
        };
        // SAFETY: the pool holds only `STENCIL_INDEX8` renderbuffers of their key size
        // on this context, and frees one only once no lease of it is left.
        unsafe { renderer.set_stencil_source(stencil_source(&egl)) };
        // The renderer probes offscreen targets on construction and refuses
        // static layers unless they work; logged here because the degradation
        // is otherwise invisible — a driver that rejects them just renders
        // slower.
        let render_to_texture = renderer.render_to_texture();
        if render_to_texture == RenderTargetProbe::Working {
            tracing::info!("shared wasm host renderer initialized; static layers available");
        } else {
            tracing::warn!(
                ?render_to_texture,
                "offscreen render targets unusable; static-layer caching disabled"
            );
        }
        Ok((
            Self {
                egl,
                scratch,
                font_cache: FontCache,
                module_cache: ModuleCache::new(),
                fetch_agent: FetchAgent::default(),
                image_decode_lock_path,
            },
            renderer,
        ))
    }

    /// Submit pending GL commands before an exported buffer goes to the compositor.
    /// The kernel fences each submitted job on the buffers it touches,
    /// and the compositor's reads wait on those fences.
    ///
    /// Also frees the pooled stencils nothing leases any more.
    pub fn flush_gl(&self) {
        self.egl.trim_stencil_pool();
        // SAFETY: `EglContext::new` calls `make_current`,
        // and the context stays current on this thread for the lifetime of `SharedHost`.
        unsafe {
            self.egl.gl().flush();
        }
    }

    /// Run a GL mutation outside a frame, then end it.
    pub(crate) fn mutate_gl<T>(&mut self, operation: impl FnOnce(&mut Self) -> T) -> T {
        let result = operation(self);
        self.end_gl_mutation();
        result
    }

    /// End GL work done outside a frame:
    /// point the shared frame FBO back at its staging pair,
    /// and free the pooled stencils nothing leases any more.
    /// The next frame's flush submits the work.
    pub(crate) fn end_gl_mutation(&mut self) {
        self.scratch.release_export(&self.egl);
        self.egl.trim_stencil_pool();
    }

    /// Whether the EGL context has been reported lost (e.g., GPU reset).
    pub fn is_context_lost(&self) -> bool {
        self.egl.is_context_lost()
    }
}

/// Lends static layers the stencil an export buffer of their size already pools.
fn stencil_source(egl: &EglContext) -> StencilSource {
    let lender = egl.stencil_lender();
    Box::new(move |size| {
        let lease = lender.lend(size.width(), size.height())?;
        Some(LentStencil::new(lease.rbo(), lease))
    })
}
