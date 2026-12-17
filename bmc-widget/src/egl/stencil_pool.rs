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

//! Stencil renderbuffers shared by every framebuffer of a given size.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Result;
use glow::HasContext;

use super::make_renderbuffer;

/// One `STENCIL_INDEX8` renderbuffer per size,
/// leased to every framebuffer of that size that attaches it.
///
/// femtovg needs a stencil attachment but keeps nothing in it between draws,
/// and a context runs its renders in submission order, so one per size serves them all.
///
/// Keyed by size because GLES 2.0 requires every attachment on a framebuffer to share dimensions,
/// which makes a mismatch impossible by construction.
///
/// An entry lives while any lease does, so [`Self::trim`] never deletes a renderbuffer
/// a framebuffer still attaches.
#[derive(Debug, Default)]
pub(super) struct StencilPool {
    entries: RefCell<HashMap<StencilSize, Rc<Pooled>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StencilSize {
    width: u32,
    height: u32,
}

#[derive(Debug)]
struct Pooled {
    rbo: glow::Renderbuffer,
}

/// A framebuffer's claim on the pooled stencil of its size,
/// held for as long as the framebuffer attaches it.
#[derive(Debug, Clone)]
pub struct StencilLease(Rc<Pooled>);

/// Leases the pool's stencils out without allocating,
/// to a renderer whose layers share a size with the export buffers.
#[derive(Debug, Clone)]
pub struct StencilLender(Rc<StencilPool>);

impl StencilLender {
    pub(super) fn new(pool: Rc<StencilPool>) -> Self {
        Self(pool)
    }

    /// Lease the stencil of `width`x`height`, if an export buffer of that size pooled one.
    #[must_use]
    pub fn lend(&self, width: u32, height: u32) -> Option<StencilLease> {
        let entries = self.0.entries.borrow();
        let pooled = entries.get(&StencilSize { width, height })?;
        Some(StencilLease(Rc::clone(pooled)))
    }
}

impl StencilLease {
    #[must_use]
    pub fn rbo(&self) -> glow::Renderbuffer {
        self.0.rbo
    }
}

impl StencilPool {
    /// Lease the stencil of `width`x`height`, allocating it on first use.
    ///
    /// A failed allocation is not pooled,
    /// so a transient OOM does not leave every later buffer of that size unusable.
    pub(super) fn acquire(
        &self,
        gl: &glow::Context,
        width: u32,
        height: u32,
    ) -> Result<StencilLease> {
        let size = StencilSize { width, height };
        if let Some(pooled) = self.entries.borrow().get(&size) {
            return Ok(StencilLease(Rc::clone(pooled)));
        }
        let rbo = make_renderbuffer(gl, glow::STENCIL_INDEX8, width, height)?;
        let pooled = Rc::new(Pooled { rbo });
        self.entries.borrow_mut().insert(size, Rc::clone(&pooled));
        tracing::debug!("Allocated shared {width}x{height} stencil renderbuffer");
        Ok(StencilLease(pooled))
    }

    /// Delete the renderbuffer of every size nothing leases any more.
    ///
    /// The pool's context must be current.
    pub(super) fn trim(&self, gl: &glow::Context) {
        self.entries
            .borrow_mut()
            .retain(|&StencilSize { width, height }, pooled| {
                let leased = Rc::strong_count(pooled) > 1;
                if !leased {
                    // SAFETY: the caller keeps the pool's context current,
                    // and no lease is left to attach the renderbuffer.
                    unsafe { gl.delete_renderbuffer(pooled.rbo) };
                    tracing::debug!("Freed shared {width}x{height} stencil renderbuffer");
                }
                leased
            });
    }

    #[cfg(test)]
    fn pooled_sizes(&self) -> Vec<(u32, u32)> {
        let mut sizes: Vec<_> = self
            .entries
            .borrow()
            .keys()
            .map(|size| (size.width, size.height))
            .collect();
        sizes.sort_unstable();
        sizes
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use bmc_render::gpu::{FemtoVgRenderer, LentStencil, StencilSource};
    use bmc_render::renderer::{LayerOwner, RenderFrame, RenderOffscreen};
    use bmc_render::test_harness::{GlHarness, create_readback_fbo};
    use glow::HasContext;

    use super::{StencilLender, StencilPool};
    use std::rc::Rc;

    #[test]
    fn two_leases_of_one_size_share_a_renderbuffer() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = StencilPool::default();

        let first = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");
        let second = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");
        let other = pool
            .acquire(gl, 32, 64)
            .expect("BUG: a small stencil allocates");

        assert_eq!(first.rbo(), second.rbo());
        assert_ne!(first.rbo(), other.rbo());
        assert_eq!(pool.pooled_sizes(), [(32, 64), (64, 32)]);
    }

    #[test]
    fn the_last_lease_of_a_size_frees_its_stencil() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = StencilPool::default();
        let first = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");
        let second = first.clone();
        let rbo = first.rbo();

        drop(first);
        pool.trim(gl);
        assert_eq!(pool.pooled_sizes(), [(64, 32)], "a lease is still out");

        drop(second);
        pool.trim(gl);
        assert!(pool.pooled_sizes().is_empty());
        assert!(
            !unsafe { gl.is_renderbuffer(rbo) },
            "the freed size's renderbuffer is deleted"
        );
    }

    #[test]
    fn a_trim_keeps_every_size_still_leased() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = StencilPool::default();
        let kept = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");
        drop(
            pool.acquire(gl, 32, 64)
                .expect("BUG: a small stencil allocates"),
        );

        pool.trim(gl);

        assert_eq!(pool.pooled_sizes(), [(64, 32)]);
        assert!(unsafe { gl.is_renderbuffer(kept.rbo()) });
    }

    #[test]
    fn a_freed_size_is_allocated_afresh() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = StencilPool::default();
        drop(
            pool.acquire(gl, 64, 32)
                .expect("BUG: a small stencil allocates"),
        );
        pool.trim(gl);

        let lease = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");

        assert_eq!(pool.pooled_sizes(), [(64, 32)]);
        assert!(unsafe { gl.is_renderbuffer(lease.rbo()) });
    }

    #[test]
    fn a_lender_shares_only_sizes_already_pooled() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = Rc::new(StencilPool::default());
        let lender = StencilLender::new(Rc::clone(&pool));
        let owned = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");

        let lent = lender.lend(64, 32).expect("BUG: the pooled size is lent");

        assert_eq!(lent.rbo(), owned.rbo());
        assert!(lender.lend(32, 64).is_none());
        assert_eq!(pool.pooled_sizes(), [(64, 32)], "lending must not allocate");
    }

    #[test]
    fn a_lent_stencil_outlives_the_buffer_it_was_pooled_for() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = Rc::new(StencilPool::default());
        let lender = StencilLender::new(Rc::clone(&pool));
        let buffer = pool
            .acquire(gl, 64, 32)
            .expect("BUG: a small stencil allocates");
        let layer = lender.lend(64, 32).expect("BUG: the pooled size is lent");

        drop(buffer);
        pool.trim(gl);
        assert!(
            unsafe { gl.is_renderbuffer(layer.rbo()) },
            "a layer still attaches it"
        );

        drop(layer);
        pool.trim(gl);
        assert!(pool.pooled_sizes().is_empty());
    }

    /// Builds the host's stencil source inline,
    /// so the host's own glue around the lender is not covered.
    #[test]
    fn a_layer_on_a_lent_stencil_keeps_its_size_until_the_layer_goes() {
        const FRAME: u32 = 64;
        const LAYER: u32 = 32;
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = Rc::new(StencilPool::default());
        let lender = StencilLender::new(Rc::clone(&pool));
        let buffer = pool
            .acquire(gl, LAYER, LAYER)
            .expect("BUG: a small stencil allocates");
        let (_fbo, fbo_id) = create_readback_fbo(gl, FRAME, FRAME);
        let mut renderer =
            unsafe { FemtoVgRenderer::new(harness.load_fn(), FRAME, FRAME, fbo_id, 0) }
                .expect("BUG: renderer init failed");
        let source: StencilSource = Box::new(move |size| {
            let lease = lender.lend(size.width(), size.height())?;
            Some(LentStencil::new(lease.rbo(), lease))
        });
        // SAFETY: the pool holds only `STENCIL_INDEX8` renderbuffers of their key size,
        // and frees one only once no lease of it is left.
        unsafe { renderer.set_stencil_source(source) };
        let layer = LayerOwner::Widget("widget:small".to_owned());
        renderer.begin_frame(FRAME, FRAME, 1.0);
        assert!(
            renderer.begin_static_layer(&layer, LAYER, LAYER),
            "BUG: the layer must be allocatable on the test driver"
        );
        renderer.end_static_layer(&layer);
        renderer.flush();

        drop(buffer);
        pool.trim(gl);
        assert_eq!(
            pool.pooled_sizes(),
            [(LAYER, LAYER)],
            "the layer still leases it"
        );

        renderer.invalidate_static_layer(&layer);
        pool.trim(gl);
        assert!(pool.pooled_sizes().is_empty());
    }

    #[test]
    fn a_failed_allocation_is_not_pooled() {
        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let pool = StencilPool::default();
        let too_wide = u32::try_from(unsafe { gl.get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE) })
            .expect("BUG: GL reports a positive renderbuffer limit")
            + 1;

        assert!(pool.acquire(gl, too_wide, 1).is_err());
        assert!(pool.pooled_sizes().is_empty());
    }
}
