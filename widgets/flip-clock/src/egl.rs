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

//! EGL rendering pipeline for flip-clock (direct FBO, no staging).
//!
//! Thin wrapper around [`bmc_widget::egl`] that provides the flip-clock's
//! direct-FBO pipeline: render straight to an EGLImage-backed export buffer,
//! flush, then export as DMA-BUF.

use anyhow::Result;
use glow::HasContext;

pub use bmc_widget::egl::DmaBufInfo;
use bmc_widget::egl::{Attachment, DoubleBufferedEglState, SlotReleaseState};

/// EGL state for the flip-clock's direct-FBO rendering pipeline.
///
/// Double-buffers two export buffers via [`DoubleBufferedEglState`]. Each
/// frame: bind the back buffer's FBO, render, flush, export DMA-BUF, swap.
pub struct EglState {
    egl: DoubleBufferedEglState,
    release_state: SlotReleaseState,
}

impl EglState {
    /// Create EGL context and prepare for rendering at the given dimensions.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            // No stencil: this pipeline renders 3D meshes into the export FBO
            // directly, with no femtovg, so nothing here needs one — and GLES 2.0
            // has no portable way to carry a separate depth and a separate
            // stencil at once. The GC400 rejects that pair outright.
            egl: DoubleBufferedEglState::new(width, height, Attachment::Depth)?,
            release_state: SlotReleaseState::new(),
        })
    }

    #[must_use]
    pub fn current_buffer_available(&self) -> bool {
        self.release_state.is_available(self.egl.current_slot())
    }

    pub fn mark_released_slots(&mut self, slots: impl IntoIterator<Item = usize>) {
        for slot in slots {
            self.release_state.mark_released(slot);
        }
    }

    pub fn destroy_released_buffers(&mut self) -> Vec<usize> {
        let slots: Vec<usize> = self
            .release_state
            .destroyable_slots(self.egl.allocated_slots())
            .collect();
        for slot in &slots {
            self.egl.destroy_slot(*slot);
        }
        slots
    }

    /// Begin a frame -- allocate the back buffer if needed, bind its FBO.
    #[expect(clippy::cast_possible_wrap, reason = "dimensions fit in i32")]
    pub fn begin_frame(&mut self) -> Result<()> {
        let buf = self.egl.ensure_current()?;
        let fbo = buf.fbo;
        let (w, h) = (self.egl.width(), self.egl.height());

        unsafe {
            self.egl.gl().bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            self.egl.gl().viewport(0, 0, w as i32, h as i32);
        }
        Ok(())
    }

    /// Clear the screen with a color (and depth buffer for 3D rendering).
    pub fn clear(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe {
            self.egl.gl().clear_color(r, g, b, a);
            self.egl
                .gl()
                .clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        }
    }

    /// Submit the current frame's GL commands.
    /// The kernel fences the exported buffer, and the compositor's reads wait on it.
    pub fn flush(&self) {
        unsafe {
            self.egl.gl().flush();
        }
    }

    /// Export the rendered frame as DMA-BUF and swap buffers.
    ///
    /// Returns the DMA-BUF info and the slot index of the exported buffer.
    pub fn export_frame(&mut self) -> Result<(DmaBufInfo, usize)> {
        let (info, slot) = self.egl.export_and_swap()?;
        self.release_state.mark_presented(slot);
        Ok((info, slot))
    }

    /// Get the glow OpenGL ES context.
    pub fn gl(&self) -> &glow::Context {
        self.egl.gl()
    }
}
