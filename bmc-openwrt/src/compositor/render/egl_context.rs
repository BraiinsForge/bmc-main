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

//! EGL/OpenGL ES context and rendering.

use anyhow::{Context, Result};
use smithay::{
    backend::{
        drm::DrmDeviceFd,
        egl::{EGLContext, EGLDisplay},
        renderer::gles::{GlesRenderer, ffi},
    },
    reexports::gbm::Device as GbmDevice,
};
use std::{ffi::CStr, fs::OpenOptions, os::unix::io::OwnedFd, path::Path};

pub struct EglContext {
    // Kept alive for EGL display lifetime
    _gpu_gbm: GbmDevice<DrmDeviceFd>,
    renderer: GlesRenderer,
}

impl EglContext {
    pub fn new(gpu_path: &Path) -> Result<Self> {
        tracing::info!("Opening GPU device: {:?}", gpu_path);

        let gpu_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(gpu_path)
            .context("Failed to open GPU device")?;

        let gpu_fd = DrmDeviceFd::new(OwnedFd::from(gpu_file).into());
        let gpu_gbm = GbmDevice::new(gpu_fd).context("Failed to create GBM device")?;

        let egl_display =
            unsafe { EGLDisplay::new(gpu_gbm.clone()) }.context("Failed to create EGL display")?;

        let egl_context = EGLContext::new(&egl_display).context("Failed to create EGL context")?;

        let mut renderer =
            unsafe { GlesRenderer::new(egl_context) }.context("Failed to create GLES renderer")?;
        log_gl_capabilities(&mut renderer, &egl_display)?;

        tracing::info!("EGL context initialized");

        Ok(Self {
            _gpu_gbm: gpu_gbm,
            renderer,
        })
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        &mut self.renderer
    }
}

/// Log the GL and EGL capabilities in full,
/// so a device log shows the driver's real ceiling when evaluating renderer backends.
fn log_gl_capabilities(renderer: &mut GlesRenderer, egl_display: &EGLDisplay) -> Result<()> {
    let (version, gl_extensions) = unsafe {
        renderer.with_context(|gl| {
            let version = gl.GetString(ffi::VERSION);
            let extensions = gl.GetString(ffi::EXTENSIONS);
            (
                gl_string(version).unwrap_or_else(|| "<unavailable>".to_owned()),
                gl_string(extensions).unwrap_or_default(),
            )
        })?
    };
    tracing::info!(
        gl_version = %version,
        gl_extensions = %gl_extensions,
        egl_extensions = ?egl_display.extensions(),
        "GL/EGL capability probe"
    );
    Ok(())
}

fn gl_string(value: *const ffi::types::GLubyte) -> Option<String> {
    if value.is_null() {
        None
    } else {
        Some(
            unsafe { CStr::from_ptr(value.cast()) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}
