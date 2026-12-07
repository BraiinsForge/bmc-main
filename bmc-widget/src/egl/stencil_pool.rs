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
/// and the cross-process GPU lock serialises renders, so one per size serves them all.
///
/// Keyed by size because GLES 2.0 requires every attachment on a framebuffer to share dimensions,
/// which makes a mismatch impossible by construction.
///
/// An entry lives while any lease does, so [`Self::trim`] never deletes a renderbuffer
/// a framebuffer still attaches.
#[derive(Debug, Default)]
pub(super) struct StencilPool {
    entries: RefCell<HashMap<(u32, u32), Rc<Pooled>>>,
}

#[derive(Debug)]
struct Pooled {
    rbo: glow::Renderbuffer,
}

/// A framebuffer's claim on the pooled stencil of its size,
/// held for as long as the framebuffer attaches it.
#[derive(Debug, Clone)]
pub struct StencilLease(Rc<Pooled>);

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
        if let Some(pooled) = self.entries.borrow().get(&(width, height)) {
            return Ok(StencilLease(Rc::clone(pooled)));
        }
        let rbo = make_renderbuffer(gl, glow::STENCIL_INDEX8, width, height)?;
        let pooled = Rc::new(Pooled { rbo });
        self.entries
            .borrow_mut()
            .insert((width, height), Rc::clone(&pooled));
        tracing::debug!("Allocated shared {width}x{height} stencil renderbuffer");
        Ok(StencilLease(pooled))
    }

    /// Delete the renderbuffer of every size nothing leases any more.
    ///
    /// The pool's context must be current.
    pub(super) fn trim(&self, gl: &glow::Context) {
        self.entries
            .borrow_mut()
            .retain(|&(width, height), pooled| {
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
        let mut sizes: Vec<_> = self.entries.borrow().keys().copied().collect();
        sizes.sort_unstable();
        sizes
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use bmc_render::test_harness::GlHarness;
    use glow::HasContext;

    use super::StencilPool;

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
