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

//! GBM/EGL rendering backend for DMA-BUF widget surfaces.
//!
//! Provides the common GPU infrastructure shared by all GPU-rendering widgets:
//! GPU device setup, EGL context creation, and DMA-BUF-exportable buffer
//! management. Widgets compose their own rendering pipeline on top — direct
//! FBO rendering (flip-clock) or a shared femtovg FBO retargeted at each
//! export buffer (wasm).

use std::cell::RefCell;
use std::ffi::c_void;
use std::fmt;
use std::fs::OpenOptions;
use std::os::fd::OwnedFd;
use std::ptr;
use std::rc::Rc;

use anyhow::{Context, Result};
use drm_fourcc::{DrmFourcc, DrmModifier};
use glow::HasContext;
use smithay::{
    backend::{
        drm::DrmDeviceFd,
        egl::{EGLContext, EGLDisplay, fence::EGLFence},
    },
    reexports::gbm::{
        AsRaw, BufferObject, BufferObjectFlags, Device as GbmDevice, Format as GbmFormat,
    },
};

mod stencil_pool;

use stencil_pool::StencilPool;
pub use stencil_pool::{StencilLease, StencilLender};

/// Default GPU render node.
const GPU_PATH: &str = "/dev/dri/renderD128";

// EGL constants
const EGL_NATIVE_PIXMAP_KHR: u32 = 0x30B0;
const EGL_NONE: i32 = 0x3038;
const EGL_NO_IMAGE: *mut c_void = ptr::null_mut();
const EGL_CONTEXT_LOST: i32 = 0x300E;

// GL_OES_EGL_image extension
const GL_TEXTURE_2D: u32 = 0x0DE1;

// EGL/GL extension function pointer types
type EglGetError = unsafe extern "C" fn() -> i32;

type EglCreateImageKhr = unsafe extern "C" fn(
    dpy: *mut c_void,
    ctx: *mut c_void,
    target: u32,
    buffer: *mut c_void,
    attrib_list: *const i32,
) -> *mut c_void;

type EglDestroyImageKhr = unsafe extern "C" fn(dpy: *mut c_void, image: *mut c_void) -> i32;

type GlEglImageTargetTexture2DOes = unsafe extern "C" fn(target: u32, image: *mut c_void);

/// The non-colour attachment an export FBO carries, if any.
///
/// One choice rather than two flags, because GLES 2.0 lets a driver reject a
/// framebuffer holding a separate depth *and* a separate stencil renderbuffer —
/// and the GC400 does, with `GL_FRAMEBUFFER_UNSUPPORTED` (0x8CDD). Carrying
/// both would need `GL_OES_packed_depth_stencil`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attachment {
    /// `DEPTH_COMPONENT16`, for a widget using `GL_DEPTH_TEST`.
    Depth,
    /// `STENCIL_INDEX8`, which femtovg's fills need. Borrowed from the
    /// context's size pool rather than allocated per buffer.
    Stencil,
    /// Colour only, for a target used as a blit source or destination: this
    /// driver backs an `STENCIL_INDEX8` request with far more than the one byte
    /// a pixel it asks for.
    None,
}

/// What a frame bound to an export buffer finds in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportContents {
    /// The frame it last held, for a frame that repaints only its damage.
    Preserved,
    /// Nothing: the bind clears it.
    Cleared,
}

/// Pixel format used for DMA-BUF export buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Opaque RGB buffer. This is the default for widgets.
    Opaque,
    /// ARGB buffer preserving per-pixel alpha for composited overlays.
    Alpha,
}

impl ExportFormat {
    #[must_use]
    pub const fn drm_fourcc(self) -> DrmFourcc {
        match self {
            Self::Opaque => DrmFourcc::Xrgb8888,
            Self::Alpha => DrmFourcc::Argb8888,
        }
    }

    #[must_use]
    const fn gbm_format(self) -> GbmFormat {
        match self {
            Self::Opaque => GbmFormat::Xrgb8888,
            Self::Alpha => GbmFormat::Argb8888,
        }
    }
}

/// DMA-BUF export metadata for a rendered frame.
#[derive(Debug)]
pub struct DmaBufInfo {
    /// DMA-BUF file descriptor (owned — caller receives ownership).
    pub fd: OwnedFd,
    /// Buffer width in pixels.
    pub width: u32,
    /// Buffer height in pixels.
    pub height: u32,
    /// Buffer stride in bytes.
    pub stride: u32,
    /// Pixel format (DRM fourcc).
    pub format: DrmFourcc,
    /// Buffer modifier.
    pub modifier: DrmModifier,
}

/// Core EGL state — GPU device, EGL context, glow, extension function pointers.
///
/// Shared by all GPU widgets regardless of pipeline type. Widgets obtain an
/// `EglContext`, allocate [`ExportBuffer`]s for DMA-BUF output, and build
/// their own rendering pipeline on top (direct FBO, or femtovg retargeted at
/// export buffers).
pub struct EglContext {
    /// GBM device for buffer allocation.
    gbm: GbmDevice<DrmDeviceFd>,
    /// Raw EGL display handle for extension calls.
    egl_display_raw: *mut c_void,
    /// EGL display (smithay wrapper, kept for lifetime).
    egl_display: EGLDisplay,
    /// EGL context (kept alive for GL operations).
    #[expect(dead_code, reason = "kept alive for GL operations")]
    context: EGLContext,
    /// OpenGL ES context via glow.
    gl: glow::Context,
    /// `eglGetError` for context-loss probing.
    egl_get_error: EglGetError,
    /// `eglCreateImageKHR` extension.
    egl_create_image: EglCreateImageKhr,
    /// `eglDestroyImageKHR` extension.
    egl_destroy_image: EglDestroyImageKhr,
    /// `glEGLImageTargetTexture2DOES` extension.
    gl_image_target_texture: GlEglImageTargetTexture2DOes,
    /// Stencils the export buffers lease by size.
    stencil_pool: Rc<StencilPool>,
}

impl fmt::Debug for EglContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EglContext")
            .field("egl_display_raw", &self.egl_display_raw)
            .finish_non_exhaustive()
    }
}

impl EglContext {
    /// Create a new EGL context backed by a GBM device.
    pub fn new() -> Result<Self> {
        tracing::info!("Initializing GBM-based EGL context");

        // Open GPU device
        let gpu_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(GPU_PATH)
            .context("Failed to open GPU device")?;

        let gpu_fd = DrmDeviceFd::new(OwnedFd::from(gpu_file).into());
        tracing::debug!("Opened GPU device: {GPU_PATH}");

        // Create GBM device
        let gbm = GbmDevice::new(gpu_fd).context("Failed to create GBM device")?;

        // Create EGL display from GBM
        let egl_display = unsafe { EGLDisplay::new(gbm.clone()) }.context(
            "Failed to create EGL display — check Mesa/etnaviv drivers and GBM_BACKENDS_PATH",
        )?;

        let egl_display_raw = egl_display.get_display_handle().handle.cast_mut();
        tracing::info!("EGL display created: {egl_display_raw:?}");

        // Create EGL context
        let egl_context = EGLContext::new(&egl_display).context("Failed to create EGL context")?;
        tracing::info!("EGL context created");

        // Make context current (surfaceless)
        unsafe { egl_context.make_current() }
            .context("Failed to make EGL context current (surfaceless)")?;

        // Load EGL/GL extensions
        let egl_get_error: EglGetError = load_egl_proc("eglGetError")?;
        let egl_create_image: EglCreateImageKhr = load_egl_proc("eglCreateImageKHR")?;
        let egl_destroy_image: EglDestroyImageKhr = load_egl_proc("eglDestroyImageKHR")?;
        let gl_image_target_texture: GlEglImageTargetTexture2DOes =
            load_egl_proc("glEGLImageTargetTexture2DOES")?;

        // Create glow context
        let gl = unsafe {
            glow::Context::from_loader_function(|symbol| {
                smithay::backend::egl::get_proc_address(symbol)
            })
        };

        // Log GPU info
        let version = unsafe { gl.get_parameter_string(glow::VERSION) };
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        tracing::info!("OpenGL ES: {version} ({renderer})");

        Ok(Self {
            gbm,
            egl_display_raw,
            egl_display,
            context: egl_context,
            gl,
            egl_get_error,
            egl_create_image,
            egl_destroy_image,
            gl_image_target_texture,
            stencil_pool: Rc::default(),
        })
    }

    /// Lends the export buffers' stencils to framebuffers of the same size.
    #[must_use]
    pub fn stencil_lender(&self) -> StencilLender {
        StencilLender::new(Rc::clone(&self.stencil_pool))
    }

    /// Free the pooled stencil of every size no framebuffer leases any more.
    ///
    /// Destroying a buffer trims on its own;
    /// a caller that drops a lease some other way calls this once it is gone,
    /// with this context current.
    pub fn trim_stencil_pool(&self) {
        self.stencil_pool.trim(&self.gl);
    }

    /// Get the glow OpenGL ES context.
    #[must_use]
    pub fn gl(&self) -> &glow::Context {
        &self.gl
    }

    /// Return the EGL extension list reported by the display.
    #[must_use]
    pub fn egl_extensions(&self) -> &[String] {
        self.egl_display.extensions()
    }

    /// Submit pending GL commands and wait for completion with an EGL fence.
    pub fn wait_for_egl_fence(&self) -> Result<()> {
        let fence = EGLFence::create(&self.egl_display).context("Failed to create EGL fence")?;
        let completed = fence
            .client_wait(None, true)
            .context("Failed to wait for EGL fence")?;
        anyhow::ensure!(completed, "EGL fence wait returned before completion");
        Ok(())
    }

    /// Allocate an export buffer (GBM BO + EGLImage + GL texture + FBO).
    ///
    /// The returned [`ExportBuffer`] can be used as a render target and then
    /// exported as a DMA-BUF via [`Self::export_dmabuf`].
    pub fn allocate_export_buffer(
        &self,
        width: u32,
        height: u32,
        attachment: Attachment,
    ) -> Result<ExportBuffer> {
        self.allocate_export_buffer_with_format(width, height, attachment, ExportFormat::Opaque)
    }

    /// Allocate an export buffer using an explicit DMA-BUF pixel format.
    #[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
    #[expect(clippy::too_many_lines, reason = "linear GL resource setup")]
    pub fn allocate_export_buffer_with_format(
        &self,
        width: u32,
        height: u32,
        attachment: Attachment,
        format: ExportFormat,
    ) -> Result<ExportBuffer> {
        anyhow::ensure!(
            width > 0 && height > 0,
            "buffer dimensions must be non-zero"
        );

        tracing::debug!("Allocating {width}x{height} {format:?} GBM export buffer");

        // Prefer a Vivante-tiled buffer: the GC400 texture unit cannot sample
        // linear, so a linear export forces the compositor's driver to keep
        // a full-size tiled shadow copy per imported buffer.
        //
        // Vivante_tiled specifically, not a wider list: super-tiled's 64-row
        // supertiles pad the buffer height for no gain in frame time, where a
        // 4x4 tile divides it exactly.
        let bo = self
            .gbm
            .create_buffer_object_with_modifiers2::<()>(
                width,
                height,
                format.gbm_format(),
                [DrmModifier::Vivante_tiled].into_iter(),
                BufferObjectFlags::RENDERING,
            )
            .or_else(|err| {
                tracing::debug!("Tiled allocation unavailable ({err}); using linear");
                self.gbm.create_buffer_object::<()>(
                    width,
                    height,
                    format.gbm_format(),
                    BufferObjectFlags::RENDERING | BufferObjectFlags::LINEAR,
                )
            })
            .context("Failed to create GBM buffer object")?;

        // Legacy (non-modifier) allocations may report Invalid; they are
        // linear by construction.
        let modifier = bo.modifier();
        let modifier = if modifier == DrmModifier::Invalid {
            DrmModifier::Linear
        } else {
            modifier
        };

        tracing::debug!(
            "GBM BO created: {}x{}, stride={}, modifier={:?}",
            bo.width(),
            bo.height(),
            bo.stride(),
            modifier
        );

        // Create EGLImage from GBM BO
        let attribs = [EGL_NONE];
        let egl_image = unsafe {
            (self.egl_create_image)(
                self.egl_display_raw,
                ptr::null_mut(), // EGL_NO_CONTEXT
                EGL_NATIVE_PIXMAP_KHR,
                bo.as_raw() as *mut c_void,
                attribs.as_ptr(),
            )
        };
        if egl_image == EGL_NO_IMAGE {
            anyhow::bail!("Failed to create EGLImage from GBM BO");
        }

        // Create GL texture backed by the EGLImage
        let texture = unsafe {
            let tex = match self.gl.create_texture() {
                Ok(tex) => tex,
                Err(e) => {
                    (self.egl_destroy_image)(self.egl_display_raw, egl_image);
                    anyhow::bail!("Failed to create texture: {e}");
                }
            };
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            (self.gl_image_target_texture)(GL_TEXTURE_2D, egl_image);

            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            tex
        };

        // A failure from here on has to give back the EGLImage and texture
        // above: leaking them makes the next attempt likelier to fail the same
        // way.
        let (fbo, depth_rb, stencil) =
            match self.make_export_fbo(texture, width, height, attachment) {
                Ok(attachments) => attachments,
                Err(error) => {
                    unsafe { self.release_image_texture(egl_image, texture) };
                    return Err(error);
                }
            };

        let cached_stride = bo.stride();

        tracing::debug!("Export buffer allocated: {width}x{height}, stride={cached_stride}");

        Ok(ExportBuffer {
            bo,
            egl_image,
            texture,
            fbo,
            depth_rb,
            stencil,
            width,
            height,
            cached_fd: None,
            cached_stride,
            format,
            modifier,
        })
    }

    /// Create this buffer's framebuffer and attach colour, the pooled stencil
    /// and an optional depth renderbuffer.
    ///
    /// Owns what it creates: on failure the framebuffer and any depth renderbuffer
    /// are destroyed before returning.
    fn make_export_fbo(
        &self,
        texture: glow::Texture,
        width: u32,
        height: u32,
        attachment: Attachment,
    ) -> Result<(
        glow::Framebuffer,
        Option<glow::Renderbuffer>,
        Option<StencilLease>,
    )> {
        unsafe {
            let fbo = self
                .gl
                .create_framebuffer()
                .map_err(|e| anyhow::anyhow!("Failed to create framebuffer: {e}"))?;
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );

            let stencil = if attachment == Attachment::Stencil {
                let lease = match self.stencil_pool.acquire(&self.gl, width, height) {
                    Ok(lease) => lease,
                    Err(error) => {
                        self.gl.delete_framebuffer(fbo);
                        return Err(error);
                    }
                };
                self.gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(lease.rbo()),
                );
                Some(lease)
            } else {
                None
            };

            let depth_rb = if attachment == Attachment::Depth {
                match make_renderbuffer(&self.gl, glow::DEPTH_COMPONENT16, width, height) {
                    Ok(rb) => {
                        self.gl.framebuffer_renderbuffer(
                            glow::FRAMEBUFFER,
                            glow::DEPTH_ATTACHMENT,
                            glow::RENDERBUFFER,
                            Some(rb),
                        );
                        Some(rb)
                    }
                    Err(error) => {
                        self.gl.delete_framebuffer(fbo);
                        return Err(error);
                    }
                }
            } else {
                None
            };

            let status = self.gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                self.gl.delete_framebuffer(fbo);
                if let Some(rb) = depth_rb {
                    self.gl.delete_renderbuffer(rb);
                }
                anyhow::bail!("Export framebuffer incomplete: 0x{status:x}");
            }
            Ok((fbo, depth_rb, stencil))
        }
    }

    /// Give back an EGLImage and the texture bound to it, for an allocation
    /// abandoned partway.
    unsafe fn release_image_texture(&self, egl_image: *mut c_void, texture: glow::Texture) {
        unsafe {
            self.gl.delete_texture(texture);
            (self.egl_destroy_image)(self.egl_display_raw, egl_image);
        }
    }

    /// Allocate a per-widget staging render target.
    ///
    /// Returns a [`WidgetExportBuffer`] usable as a femtovg target: GL color
    /// texture + shared stencil RBO (+ optional depth RBO) attached to a
    /// complete FBO. Caller renders into the FBO, then blits to a separate
    /// [`ExportBuffer`] for DMA-BUF export.
    /// Pass [`Stencil::Disabled`] for a target femtovg never paints into.
    ///
    /// Must be released via [`Self::destroy_widget_export_buffer`] while this
    /// context is alive and current — GL deletion needs a current context.
    pub fn allocate_widget_export_buffer(
        &self,
        width: u32,
        height: u32,
        attachment: Attachment,
    ) -> Result<WidgetExportBuffer> {
        anyhow::ensure!(
            width > 0 && height > 0,
            "widget export buffer dimensions must be non-zero"
        );

        tracing::debug!("Allocating {width}x{height} widget export buffer ({attachment:?})");

        let texture = self.make_staging_texture(width, height)?;
        let stencil = if attachment == Attachment::Stencil {
            match self.stencil_pool.acquire(&self.gl, width, height) {
                Ok(lease) => Some(lease),
                Err(e) => {
                    unsafe { self.gl.delete_texture(texture) };
                    return Err(e.context("Failed to create stencil RBO"));
                }
            }
        } else {
            None
        };
        let depth_rbo = if attachment == Attachment::Depth {
            match make_renderbuffer(&self.gl, glow::DEPTH_COMPONENT16, width, height) {
                Ok(rbo) => Some(rbo),
                Err(e) => {
                    unsafe { self.gl.delete_texture(texture) };
                    return Err(e.context("Failed to create depth RBO"));
                }
            }
        } else {
            None
        };
        let fbo = match self.make_widget_export_fbo(
            texture,
            stencil.as_ref().map(StencilLease::rbo),
            depth_rbo,
        ) {
            Ok(fbo) => fbo,
            Err(e) => {
                unsafe {
                    if let Some(rbo) = depth_rbo {
                        self.gl.delete_renderbuffer(rbo);
                    }
                    self.gl.delete_texture(texture);
                }
                return Err(e);
            }
        };

        Ok(WidgetExportBuffer {
            texture,
            fbo,
            stencil,
            depth_rbo,
            width,
            height,
        })
    }

    #[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
    fn make_staging_texture(&self, width: u32, height: u32) -> Result<glow::Texture> {
        unsafe {
            let tex = self
                .gl
                .create_texture()
                .map_err(|e| anyhow::anyhow!("Failed to create staging texture: {e}"))?;
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                width as i32,
                height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                self.gl
                    .tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            Ok(tex)
        }
    }

    /// Build the per-widget staging FBO, attach color (+ optional stencil and
    /// depth), and validate completeness. On failure (incomplete FBO) the
    /// freshly allocated framebuffer is deleted before returning; the
    /// caller still owns the texture and renderbuffers.
    fn make_widget_export_fbo(
        &self,
        texture: glow::Texture,
        stencil_rbo: Option<glow::Renderbuffer>,
        depth_rbo: Option<glow::Renderbuffer>,
    ) -> Result<glow::Framebuffer> {
        unsafe {
            let fbo = self
                .gl
                .create_framebuffer()
                .map_err(|e| anyhow::anyhow!("Failed to create staging FBO: {e}"))?;
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            if let Some(rbo) = stencil_rbo {
                self.gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(rbo),
                );
            }
            if let Some(rbo) = depth_rbo {
                self.gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(rbo),
                );
            }

            let status = self.gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                self.gl.delete_framebuffer(fbo);
                anyhow::bail!("Widget export framebuffer incomplete: 0x{status:x}");
            }
            Ok(fbo)
        }
    }

    /// Destroy a [`WidgetExportBuffer`], freeing all GL resources.
    ///
    /// Required: callers must invoke this while `self` is the current EGL
    /// context on this thread. Dropping a [`WidgetExportBuffer`] without
    /// going through this method leaks GL handles.
    pub fn destroy_widget_export_buffer(&self, buf: WidgetExportBuffer) {
        unsafe {
            self.gl.delete_framebuffer(buf.fbo);
            if let Some(rbo) = buf.depth_rbo {
                self.gl.delete_renderbuffer(rbo);
            }
            self.gl.delete_texture(buf.texture);
        }
        tracing::debug!(
            "Destroyed widget export buffer ({}x{})",
            buf.width,
            buf.height
        );
        drop(buf);
        self.stencil_pool.trim(&self.gl);
    }

    /// Destroy an export buffer, freeing all GPU resources.
    pub fn destroy_export_buffer(&self, buf: ExportBuffer) {
        unsafe {
            self.gl.delete_framebuffer(buf.fbo);
            if let Some(depth_rb) = buf.depth_rb {
                self.gl.delete_renderbuffer(depth_rb);
            }
            self.gl.delete_texture(buf.texture);
            (self.egl_destroy_image)(self.egl_display_raw, buf.egl_image);
        }
        tracing::debug!("Destroyed export buffer (EGLImage {:?})", buf.egl_image);
        drop(buf);
        self.stencil_pool.trim(&self.gl);
    }

    /// Export a rendered buffer as a DMA-BUF.
    ///
    /// On first call per buffer, obtains the DMA-BUF fd from the kernel and
    /// caches it. Subsequent calls duplicate the cached fd (cheap `dup` syscall
    /// instead of `drmPrimeHandleToFD`).
    pub fn export_dmabuf(buf: &mut ExportBuffer) -> Result<DmaBufInfo> {
        use std::os::fd::AsFd;

        // Cache fd on first use
        if buf.cached_fd.is_none() {
            let fd = buf
                .bo
                .fd()
                .context("Failed to get DMA-BUF fd from GBM BO")?;
            buf.cached_fd = Some(fd);
        }

        // Duplicate the cached fd
        let fd = buf
            .cached_fd
            .as_ref()
            .expect("BUG: cached_fd should exist after caching above")
            .as_fd()
            .try_clone_to_owned()
            .context("Failed to dup DMA-BUF fd")?;

        Ok(DmaBufInfo {
            fd,
            width: buf.width,
            height: buf.height,
            stride: buf.cached_stride,
            format: buf.format.drm_fourcc(),
            modifier: buf.modifier,
        })
    }

    /// Re-export of `smithay::backend::egl::get_proc_address` for GL loaders.
    ///
    /// Widgets that need to pass a GL function loader to external libraries
    /// (e.g. `bmc-wasm-runtime`) can use this without depending on smithay
    /// directly.
    #[must_use]
    pub fn get_proc_address(symbol: &str) -> *const c_void {
        // SAFETY: querying an EGL function pointer is safe; the returned pointer
        // is only dangerous if called with the wrong signature, which is the
        // caller's responsibility.
        unsafe { smithay::backend::egl::get_proc_address(symbol) }
    }

    /// Probe whether the EGL context has been lost.
    ///
    /// Reads the thread-local EGL error state. The host's main thread is the
    /// only thread that calls EGL, so the global last-error read is safe.
    #[must_use]
    pub fn is_context_lost(&self) -> bool {
        // SAFETY: eglGetError reads thread-local EGL state; no mutable aliasing.
        unsafe { (self.egl_get_error)() == EGL_CONTEXT_LOST }
    }
}

/// Allocate a renderbuffer, failing if the driver could not back it.
///
/// `glRenderbufferStorage` reports `GL_OUT_OF_MEMORY` rather than failing the handle,
/// so an unchecked allocation returns a name with no storage,
/// and every framebuffer it attaches to comes back incomplete.
#[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
fn make_renderbuffer(
    gl: &glow::Context,
    format: u32,
    width: u32,
    height: u32,
) -> Result<glow::Renderbuffer> {
    unsafe {
        let rbo = gl
            .create_renderbuffer()
            .map_err(|e| anyhow::anyhow!("create_renderbuffer failed: {e}"))?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rbo));
        drain_gl_errors(gl);
        gl.renderbuffer_storage(glow::RENDERBUFFER, format, width as i32, height as i32);
        let error = gl.get_error();
        if error != glow::NO_ERROR {
            gl.delete_renderbuffer(rbo);
            anyhow::bail!(
                "renderbuffer_storage({format:#x}) for {width}x{height} failed: 0x{error:x}"
            );
        }
        Ok(rbo)
    }
}

/// Discard errors an earlier call left queued, so the next check reports only its own.
/// Bounded because a lost context reports the same error forever.
unsafe fn drain_gl_errors(gl: &glow::Context) {
    const MAX_DRAIN: usize = 8;
    for _ in 0..MAX_DRAIN {
        if unsafe { gl.get_error() } == glow::NO_ERROR {
            return;
        }
    }
}

/// A DMA-BUF-exportable render buffer: GBM BO + EGLImage + GL texture + FBO.
///
/// Created via [`EglContext::allocate_export_buffer`]. Bind `fbo` as the GL
/// render target, render into it, then call [`EglContext::export_dmabuf`]
/// to get a DMA-BUF fd for Wayland buffer creation.
pub struct ExportBuffer {
    /// GBM buffer object.
    bo: BufferObject<()>,
    /// EGLImage handle (freed via `eglDestroyImageKHR` in
    /// [`EglContext::destroy_export_buffer`]).
    egl_image: *mut c_void,
    /// GL texture (color attachment, backed by the EGLImage).
    texture: glow::Texture,
    /// GL framebuffer object — bind this as the render target.
    pub fbo: glow::Framebuffer,
    /// GL depth renderbuffer (only allocated when [`Depth::Enabled`]).
    depth_rb: Option<glow::Renderbuffer>,
    /// Pooled stencil (`STENCIL_INDEX8`), when the caller asked for one:
    /// femtovg's fills need it, a widget rendering its own 3D does not.
    stencil: Option<StencilLease>,
    /// Buffer width in pixels.
    pub width: u32,
    /// Buffer height in pixels.
    pub height: u32,
    /// Cached DMA-BUF fd (avoids kernel call per frame).
    cached_fd: Option<OwnedFd>,
    /// Cached stride in bytes.
    cached_stride: u32,
    /// Pixel format used when this buffer is advertised as DMA-BUF.
    format: ExportFormat,
    /// Layout the BO was actually allocated with (tiled or linear fallback).
    modifier: DrmModifier,
}

impl fmt::Debug for ExportBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportBuffer")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl ExportBuffer {
    /// Get the raw GL framebuffer name (for `set_screen_target` etc.).
    #[must_use]
    pub fn fbo_id(&self) -> u32 {
        self.fbo.0.get()
    }

    /// GL colour texture backing this buffer, for attaching it as another
    /// framebuffer's colour target.
    #[must_use]
    pub fn texture(&self) -> glow::Texture {
        self.texture
    }
}

/// Per-widget render target: a GL color texture, stencil RBO, and FBO.
///
/// femtovg needs an 8-bit stencil for its painting algorithms.
/// [`SharedRenderScratch`] keeps one as its staging pair, which a frame paints
/// into unless it is retargeted at a DMA-BUF-backed [`ExportBuffer`]. Depth
/// attachment is optional (matches [`ExportBuffer`] policy); most femtovg
/// widgets do not need it.
///
/// Must be released via [`EglContext::destroy_widget_export_buffer`] before
/// dropping — GL deletion requires the EGL context current on this thread,
/// which only the owning [`EglContext`] can guarantee.
pub struct WidgetExportBuffer {
    /// GL color texture (regular `glTexImage2D` storage, not EGLImage).
    texture: glow::Texture,
    fbo: glow::Framebuffer,
    /// Lease on the pooled stencil the framebuffer attaches,
    /// present when allocated with [`Attachment::Stencil`].
    stencil: Option<StencilLease>,
    /// Optional depth renderbuffer (`DEPTH_COMPONENT16`). Allocated only when
    /// constructed with [`Depth::Enabled`].
    depth_rbo: Option<glow::Renderbuffer>,
    /// Buffer width in pixels.
    pub width: u32,
    /// Buffer height in pixels.
    pub height: u32,
}

impl fmt::Debug for WidgetExportBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WidgetExportBuffer")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("depth", &self.depth_rbo.is_some())
            .finish_non_exhaustive()
    }
}

impl WidgetExportBuffer {
    /// GL framebuffer handle (for `bind_framebuffer` etc.).
    #[must_use]
    pub fn fbo(&self) -> glow::Framebuffer {
        self.fbo
    }

    /// Raw GL framebuffer name (for femtovg `set_screen_target` etc.).
    #[must_use]
    pub fn fbo_id(&self) -> u32 {
        self.fbo.0.get()
    }

    /// GL color texture backing the staging FBO.
    #[must_use]
    pub fn texture(&self) -> glow::Texture {
        self.texture
    }
}

/// Compositor-release bookkeeping for the two export slots.
///
/// A slot submitted to the compositor is pinned until the compositor sends
/// `wl_buffer.release`; only an unpinned slot may be destroyed. Tracks one
/// availability bit per slot, paired with the slot's allocation state held by
/// [`DoubleBufferState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotReleaseState {
    available: [bool; 2],
}

impl SlotReleaseState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            available: [true, true],
        }
    }

    #[must_use]
    pub fn is_available(&self, slot: usize) -> bool {
        self.available.get(slot).copied().unwrap_or(false)
    }

    pub fn mark_presented(&mut self, slot: usize) {
        if let Some(available) = self.available.get_mut(slot) {
            *available = false;
        }
    }

    pub fn mark_released(&mut self, slot: usize) {
        if let Some(available) = self.available.get_mut(slot) {
            *available = true;
        }
    }

    pub fn destroyable_slots(
        &self,
        allocated_slots: [bool; 2],
    ) -> impl Iterator<Item = usize> + '_ {
        (0..allocated_slots.len())
            .filter(move |&slot| allocated_slots[slot] && self.is_available(slot))
    }
}

impl Default for SlotReleaseState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug)]
pub struct TwoSlotBufferCache<B> {
    buffers: [Option<B>; 2],
    release: SlotReleaseState,
}

impl<B> TwoSlotBufferCache<B> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buffers: [None, None],
            release: SlotReleaseState::new(),
        }
    }

    #[must_use]
    pub fn cached_count(&self) -> usize {
        self.buffers
            .iter()
            .filter(|buffer| buffer.is_some())
            .count()
    }

    #[must_use]
    pub fn is_available(&self, slot: usize) -> bool {
        self.release.is_available(slot)
    }

    pub fn mark_presented(&mut self, slot: usize) {
        self.release.mark_presented(slot);
    }

    pub fn mark_released(&mut self, slot: usize) {
        self.release.mark_released(slot);
    }

    #[must_use]
    pub const fn release_state(&self) -> SlotReleaseState {
        self.release
    }

    pub fn reset_release_state(&mut self) {
        self.release = SlotReleaseState::new();
    }

    pub fn get_or_try_insert_with<E>(
        &mut self,
        slot: usize,
        make_buffer: impl FnOnce() -> Result<B, E>,
    ) -> Result<Option<&B>, E> {
        let Some(buffer) = self.buffers.get_mut(slot) else {
            return Ok(None);
        };
        if buffer.is_none() {
            *buffer = Some(make_buffer()?);
        }
        Ok(buffer.as_ref())
    }

    pub fn mark_released_matching(&mut self, mut matches: impl FnMut(&B) -> bool) -> bool {
        let Some(slot) = self
            .buffers
            .iter()
            .position(|buffer| buffer.as_ref().is_some_and(&mut matches))
        else {
            return false;
        };
        self.release.mark_released(slot);
        true
    }

    pub fn take_slot(&mut self, slot: usize) -> Option<B> {
        self.buffers.get_mut(slot)?.take()
    }

    pub fn take_all(&mut self) -> [Option<B>; 2] {
        std::mem::take(&mut self.buffers)
    }
}

impl<B> Default for TwoSlotBufferCache<B> {
    fn default() -> Self {
        Self::new()
    }
}

/// Double-buffered DMA-BUF export state.
///
/// Manages two lazily-allocated [`ExportBuffer`]s with ping-pong swap.
/// Widgets compose this with [`EglContext`] and their own rendering pipeline
/// (direct FBO, or femtovg retargeted at export buffers).
/// Export buffers a slot rotates through.
///
/// The compositor samples one while the widget paints the other, so a frame
/// that must reach every buffer — seeding a fresh one, repainting after a
/// wake — repeats this many times. `bmc_render::repaint::EXPORT_BUFFERS`
/// mirrors it for its damage bookkeeping; `bmc-system-overlay` asserts the two agree.
pub const EXPORT_BUFFER_SLOTS: usize = 2;

pub struct DoubleBufferState {
    buffers: [Option<ExportBuffer>; EXPORT_BUFFER_SLOTS],
    current_buffer: usize,
    width: u32,
    height: u32,
    attachment: Attachment,
    format: ExportFormat,
}

impl fmt::Debug for DoubleBufferState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DoubleBufferState")
            .field("current_buffer", &self.current_buffer)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("attachment", &self.attachment)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

impl DoubleBufferState {
    /// Create empty state at the given dimensions. Buffers are allocated lazily
    /// on the first call to [`Self::ensure_current`].
    #[must_use]
    pub fn new(width: u32, height: u32, attachment: Attachment) -> Self {
        Self::new_with_format(width, height, attachment, ExportFormat::Opaque)
    }

    /// Create empty state at the given dimensions with an explicit export
    /// format. Buffers are allocated lazily on first use.
    #[must_use]
    pub fn new_with_format(
        width: u32,
        height: u32,
        attachment: Attachment,
        format: ExportFormat,
    ) -> Self {
        Self {
            buffers: [const { None }; EXPORT_BUFFER_SLOTS],
            current_buffer: 0,
            width,
            height,
            attachment,
            format,
        }
    }

    /// Buffer width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Buffer height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel format used by newly allocated export buffers.
    #[must_use]
    pub const fn export_format(&self) -> ExportFormat {
        self.format
    }

    /// Current back-buffer slot index.
    #[must_use]
    pub fn current_slot(&self) -> usize {
        self.current_buffer
    }

    /// Ensure the current back buffer is allocated, return a reference to it.
    pub fn ensure_current(&mut self, ctx: &EglContext) -> Result<&ExportBuffer> {
        self.ensure_current_seeded(ctx).map(|(buffer, _)| buffer)
    }

    /// Ensure the current slot holds a buffer, reporting the sibling's texture
    /// when this call had to allocate it.
    ///
    /// A fresh export buffer holds undefined pixels, and a damage-scissored
    /// frame paints only what moved — so the caller must seed it from the
    /// sibling before painting, or the untouched part of the surface shows
    /// whatever the driver handed back. `None` when the buffer already existed,
    /// or when there is no sibling to copy from.
    pub fn ensure_current_seeded(
        &mut self,
        ctx: &EglContext,
    ) -> Result<(&ExportBuffer, Option<glow::Texture>)> {
        let idx = self.current_buffer;
        let mut seed = None;
        if self.buffers[idx].is_none() {
            self.buffers[idx] = Some(ctx.allocate_export_buffer_with_format(
                self.width,
                self.height,
                self.attachment,
                self.format,
            )?);
            seed = self.buffers[1 - idx].as_ref().map(ExportBuffer::texture);
        }
        Ok((
            self.buffers[idx]
                .as_ref()
                .expect("BUG: buffer should exist after allocation"),
            seed,
        ))
    }

    /// Get a reference to the current back buffer (`None` if not yet allocated).
    #[must_use]
    pub fn current_ref(&self) -> Option<&ExportBuffer> {
        self.buffers[self.current_buffer].as_ref()
    }

    #[must_use]
    pub fn allocated_slots(&self) -> [bool; EXPORT_BUFFER_SLOTS] {
        std::array::from_fn(|slot| self.buffers[slot].is_some())
    }

    #[must_use]
    fn next_slot(current_buffer: usize) -> usize {
        debug_assert!(
            current_buffer < 2,
            "BUG: double-buffer slot index out of range"
        );
        1 - current_buffer
    }

    /// Export the current buffer as DMA-BUF and swap to the next buffer.
    ///
    /// Returns the DMA-BUF info and the slot index of the exported buffer
    /// (for use with [`crate::surface::WidgetSurface::submit_buffer`]).
    pub fn export_and_swap(&mut self) -> Result<(DmaBufInfo, usize)> {
        let slot = self.current_buffer;
        let buf = self.buffers[slot]
            .as_mut()
            .expect("BUG: buffer should exist after ensure_current");
        let info = EglContext::export_dmabuf(buf)?;
        self.current_buffer = Self::next_slot(slot);
        Ok((info, slot))
    }

    /// Resize -- deallocate all buffers so they are reallocated at the new size.
    ///
    /// No-op if dimensions are unchanged.
    pub fn resize(&mut self, ctx: &EglContext, width: u32, height: u32) {
        if self.width == width && self.height == height {
            return;
        }
        tracing::debug!(
            "DoubleBufferState: resizing from {}x{} to {}x{}",
            self.width,
            self.height,
            width,
            height,
        );
        self.destroy_all(ctx);
        self.width = width;
        self.height = height;
    }

    /// Destroy all allocated buffers, freeing GPU resources.
    ///
    /// Low-level helper for owners that manage the associated [`EglContext`]
    /// themselves. Prefer [`DoubleBufferedEglState`] when possible so this
    /// cleanup happens automatically in `Drop`.
    pub fn destroy_all(&mut self, ctx: &EglContext) {
        for buffer in &mut self.buffers {
            if let Some(buf) = buffer.take() {
                ctx.destroy_export_buffer(buf);
            }
        }
    }

    pub fn destroy_slot(&mut self, ctx: &EglContext, slot: usize) -> bool {
        let Some(buffer) = self.buffers.get_mut(slot) else {
            return false;
        };
        if let Some(buf) = buffer.take() {
            ctx.destroy_export_buffer(buf);
            true
        } else {
            false
        }
    }
}

/// Owning EGL + double-buffer helper with automatic buffer cleanup.
///
/// This pairs [`EglContext`] with the internal double-buffer state so their
/// destruction order is always correct: allocated export buffers are destroyed
/// first, while the EGL/GL context is still alive, and only then is the
/// context dropped. Widgets with direct-FBO double-buffer pipelines can use
/// this instead of managing manual export-buffer cleanup in `Drop`.
pub struct DoubleBufferedEglState {
    ctx: EglContext,
    buffers: DoubleBufferState,
}

impl fmt::Debug for DoubleBufferedEglState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DoubleBufferedEglState")
            .field("ctx", &self.ctx)
            .field("buffers", &self.buffers)
            .finish()
    }
}

impl DoubleBufferedEglState {
    /// Create EGL context and empty double-buffer state at the given size.
    pub fn new(width: u32, height: u32, attachment: Attachment) -> Result<Self> {
        Ok(Self {
            ctx: EglContext::new()?,
            buffers: DoubleBufferState::new(width, height, attachment),
        })
    }

    /// Get the glow OpenGL ES context.
    pub fn gl(&self) -> &glow::Context {
        self.ctx.gl()
    }

    /// Borrow the underlying [`EglContext`].
    ///
    /// Useful for callers that need to allocate sibling resources
    /// (e.g. [`WidgetExportBuffer`]) against the same context.
    #[must_use]
    pub fn ctx(&self) -> &EglContext {
        &self.ctx
    }

    /// Ensure the current back buffer is allocated, return a reference to it.
    pub fn ensure_current(&mut self) -> Result<&ExportBuffer> {
        self.buffers.ensure_current(&self.ctx)
    }

    /// Get a reference to the current back buffer (`None` if not yet allocated).
    #[must_use]
    pub fn current_ref(&self) -> Option<&ExportBuffer> {
        self.buffers.current_ref()
    }

    #[must_use]
    pub fn current_slot(&self) -> usize {
        self.buffers.current_slot()
    }

    #[must_use]
    pub fn allocated_slots(&self) -> [bool; EXPORT_BUFFER_SLOTS] {
        self.buffers.allocated_slots()
    }

    /// Buffer width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.buffers.width()
    }

    /// Buffer height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.buffers.height()
    }

    /// Export the current buffer as DMA-BUF and swap to the next buffer.
    ///
    /// Returns the DMA-BUF info and the slot index of the exported buffer.
    pub fn export_and_swap(&mut self) -> Result<(DmaBufInfo, usize)> {
        self.buffers.export_and_swap()
    }

    /// Resize and drop any existing export buffers.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.buffers.resize(&self.ctx, width, height);
    }

    pub fn destroy_slot(&mut self, slot: usize) -> bool {
        self.buffers.destroy_slot(&self.ctx, slot)
    }

    /// Destroy all allocated export buffers, freeing the underlying CMA
    /// memory immediately. Buffers will be lazily reallocated on the
    /// next call to [`Self::ensure_current`] (and therefore on the next
    /// frame).
    ///
    /// Used by lifecycle-aware widgets to release render-target memory
    /// while the surface is in the `dormant` lifecycle state.
    pub fn destroy_buffers(&mut self) {
        self.buffers.destroy_all(&self.ctx);
    }
}

impl Drop for DoubleBufferedEglState {
    fn drop(&mut self) {
        self.buffers.destroy_all(&self.ctx);
    }
}

/// Resources for the blit pass that seeds a freshly allocated export buffer
/// from its sibling. Lives in [`SharedRenderScratch`] so the host can share one
/// program + VBO across all slots.
struct BlitResources {
    program: glow::Program,
    vbo: glow::Buffer,
    pos_loc: u32,
    uv_loc: u32,
}

impl BlitResources {
    fn new(gl: &glow::Context) -> Result<Self> {
        let vert_src = r"#version 100
attribute vec2 a_pos;
attribute vec2 a_uv;
varying vec2 v_uv;
void main() {
    v_uv = a_uv;
    gl_Position = vec4(a_pos, 0.0, 1.0);
}
";
        let frag_src = r"#version 100
precision mediump float;
varying vec2 v_uv;
uniform sampler2D u_tex;
void main() {
    gl_FragColor = texture2D(u_tex, v_uv);
}
";
        let program = unsafe {
            let vs = gl
                .create_shader(glow::VERTEX_SHADER)
                .map_err(|e| anyhow::anyhow!("Blit VS create: {e}"))?;
            gl.shader_source(vs, vert_src);
            gl.compile_shader(vs);
            if !gl.get_shader_compile_status(vs) {
                let log = gl.get_shader_info_log(vs);
                gl.delete_shader(vs);
                anyhow::bail!("Blit VS compile: {log}");
            }

            let fs = gl.create_shader(glow::FRAGMENT_SHADER).map_err(|e| {
                gl.delete_shader(vs);
                anyhow::anyhow!("Blit FS create: {e}")
            })?;
            gl.shader_source(fs, frag_src);
            gl.compile_shader(fs);
            if !gl.get_shader_compile_status(fs) {
                let log = gl.get_shader_info_log(fs);
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                anyhow::bail!("Blit FS compile: {log}");
            }

            let prog = gl.create_program().map_err(|e| {
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                anyhow::anyhow!("Blit program create: {e}")
            })?;
            gl.attach_shader(prog, vs);
            gl.attach_shader(prog, fs);
            gl.link_program(prog);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            if !gl.get_program_link_status(prog) {
                let log = gl.get_program_info_log(prog);
                gl.delete_program(prog);
                anyhow::bail!("Blit program link: {log}");
            }
            prog
        };

        let vbo = Self::upload_quad(gl, program)?;

        let pos_loc = unsafe {
            gl.get_attrib_location(program, "a_pos")
                .expect("BUG: a_pos not found in blit shader")
        };
        let uv_loc = unsafe {
            gl.get_attrib_location(program, "a_uv")
                .expect("BUG: a_uv not found in blit shader")
        };
        Ok(Self {
            program,
            vbo,
            pos_loc,
            uv_loc,
        })
    }

    /// Upload the full-screen quad, each vertex pairing its NDC position with the UV
    /// at the same corner, so a copy keeps its source's row order.
    fn upload_quad(gl: &glow::Context, program: glow::Program) -> Result<glow::Buffer> {
        #[rustfmt::skip]
        let vertices: [f32; 24] = [
            -1.0, -1.0,  0.0, 0.0,
             1.0, -1.0,  1.0, 0.0,
             1.0,  1.0,  1.0, 1.0,
            -1.0, -1.0,  0.0, 0.0,
             1.0,  1.0,  1.0, 1.0,
            -1.0,  1.0,  0.0, 1.0,
        ];

        unsafe {
            let buf = gl.create_buffer().map_err(|e| {
                gl.delete_program(program);
                anyhow::anyhow!("Blit VBO create: {e}")
            })?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buf));
            let bytes: &[u8] = std::slice::from_raw_parts(
                vertices.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&vertices),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
            Ok(buf)
        }
    }

    /// Copy `src` wholesale into `dest_fbo`, both being the same size, rows in their order.
    #[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
    fn seed(
        &self,
        gl: &glow::Context,
        src: glow::Texture,
        dest_fbo: glow::Framebuffer,
        w: u32,
        h: u32,
    ) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dest_fbo));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);

            gl.use_program(Some(self.program));

            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(src));

            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.enable_vertex_attrib_array(self.pos_loc);
            gl.vertex_attrib_pointer_f32(self.pos_loc, 2, glow::FLOAT, false, 16, 0);
            gl.enable_vertex_attrib_array(self.uv_loc);
            gl.vertex_attrib_pointer_f32(self.uv_loc, 2, glow::FLOAT, false, 16, 8);

            gl.draw_arrays(glow::TRIANGLES, 0, 6);

            gl.disable_vertex_attrib_array(self.pos_loc);
            gl.disable_vertex_attrib_array(self.uv_loc);
        }
    }

    fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_buffer(self.vbo);
        }
    }
}

/// Per-render-thread scratch resources for femtovg-rendering widgets.
///
/// femtovg needs an 8-bit stencil for its painting algorithms and holds one
/// framebuffer id as its screen target; this scratch holds:
///
/// - a staging [`WidgetExportBuffer`] (color texture + stencil RBO + FBO),
///   whose FBO is that screen target and whose pair a frame paints into
///   unless [`Self::bind_export_buffer`] points it at an export buffer, and
/// - a blit program that seeds a freshly allocated export buffer.
///
/// Construct once per render thread against a shared [`EglContext`]; in the
/// standalone-widget process there is one of each. In the multi-widget host
/// (BDK-469 Stage 5) the host owns one `SharedRenderScratch` and one
/// `EglContext`; each slot owns its own [`DoubleBufferState`] and reuses the
/// shared scratch every frame. Smaller targets set viewport to their own
/// dimensions on [`Self::begin_frame`]; sizing the staging to the display
/// maximum is the caller's responsibility.
///
/// Single-threaded: callers must serialize their frames. Two slots cannot
/// render concurrently against the same scratch.
///
/// Release via [`Self::destroy`] while the [`EglContext`] is current on this
/// thread — GL deletion requires a current context.
pub struct SharedRenderScratch {
    staging: WidgetExportBuffer,
    /// The staging stencil, resolved once so no retarget path can be written
    /// against a staging buffer that has none.
    staging_stencil: StencilLease,
    /// The stencil the frame FBO attaches.
    /// The attachment outlives the export buffer it came from until the next retarget,
    /// so the lease has to as well.
    attached_stencil: RefCell<StencilLease>,
    blit: BlitResources,
    staging_fbo_id_at_construction: u32,
}

impl fmt::Debug for SharedRenderScratch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedRenderScratch")
            .field("staging", &self.staging)
            .finish_non_exhaustive()
    }
}

impl SharedRenderScratch {
    /// Allocate a staging FBO sized to `(max_width, max_height)` and the
    /// program that seeds a fresh export buffer from its sibling, against
    /// `ctx`. Per-frame consumers may render at any size up to this maximum;
    /// [`Self::begin_frame`] sets viewport to the per-frame size.
    pub fn new(ctx: &EglContext, max_width: u32, max_height: u32) -> Result<Self> {
        let staging = ctx
            .allocate_widget_export_buffer(max_width, max_height, Attachment::Stencil)
            .context("Failed to allocate SharedRenderScratch staging")?;
        let staging_stencil = staging
            .stencil
            .clone()
            .expect("BUG: staging allocated with Stencil::Enabled must carry a stencil");
        let blit = match BlitResources::new(ctx.gl()) {
            Ok(blit) => blit,
            Err(e) => {
                drop(staging_stencil);
                ctx.destroy_widget_export_buffer(staging);
                return Err(e);
            }
        };
        let staging_fbo_id_at_construction = staging.fbo_id();
        Ok(Self {
            attached_stencil: RefCell::new(staging_stencil.clone()),
            staging,
            staging_stencil,
            blit,
            staging_fbo_id_at_construction,
        })
    }

    /// The raw GL framebuffer id of the shared staging FBO.
    ///
    /// The id is stable for the host's lifetime: `SharedRenderScratch::new` allocates
    /// the FBO once and `begin_frame` only re-binds the existing handle (sets the
    /// viewport / clears attachments). The host's `FemtoVgRenderer` is constructed
    /// against this id at startup, so any future change that rebinds the staging FBO
    /// to a fresh id would silently corrupt every slot's render. The
    /// `debug_assert_eq!` in `begin_frame` catches regressions in debug builds.
    #[must_use]
    pub fn staging_fbo_id(&self) -> u32 {
        self.staging.fbo_id()
    }

    #[must_use]
    pub fn max_size(&self) -> (u32, u32) {
        (self.staging.width, self.staging.height)
    }

    #[must_use]
    pub fn supports_size(&self, w: u32, h: u32) -> bool {
        w <= self.staging.width && h <= self.staging.height
    }

    /// Bind the staging FBO, set viewport to `(w, h)`, and clear color +
    /// stencil. Returns the raw GL framebuffer name for femtovg's
    /// `set_screen_target`.
    ///
    /// `w` and `h` must be ≤ the maximum dimensions passed to [`Self::new`];
    /// callers exceeding the maximum render outside the staging and produce
    /// black borders or clipped output.
    #[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
    #[must_use]
    pub fn begin_frame(&self, ctx: &EglContext, w: u32, h: u32) -> u32 {
        // Reclaim the FBO: a widget frame may have pointed it at its own
        // export buffer, and femtovg binds this FBO by id on every flush.
        self.attach(ctx, self.staging.texture(), &self.staging_stencil);
        debug_assert_eq!(
            self.staging.fbo_id(),
            self.staging_fbo_id_at_construction,
            "BUG: SharedRenderScratch::begin_frame rebound the staging FBO to a fresh id; \
             the host's FemtoVgRenderer was constructed against the original id and will \
             silently write to the wrong target. If a future change legitimately needs to \
             re-create the FBO, update SharedHost::init to re-bake the renderer's target.",
        );
        let gl = ctx.gl();
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.staging.fbo()));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
        self.staging.fbo_id()
    }

    /// Point the shared frame FBO at `buffers`' current export buffer, so
    /// femtovg paints straight into it instead of into the staging pair.
    ///
    /// femtovg renders bottom-up to a framebuffer,
    /// so the compositor flips these buffers via its scanout transform.
    ///
    /// Only an [`ExportContents::Preserved`] buffer is seeded when freshly allocated:
    /// any other is cleared.
    /// Fails, leaving the staging pair attached, so nothing paints into the buffer,
    /// when it cannot be allocated, carries no stencil, or leaves the framebuffer incomplete.
    pub fn bind_export_buffer(
        &self,
        ctx: &EglContext,
        buffers: &mut DoubleBufferState,
        w: u32,
        h: u32,
        contents: ExportContents,
    ) -> Result<()> {
        let bound = self.retarget_to_export(ctx, buffers, w, h, contents);
        if bound.is_err() {
            // The frame FBO may point at a buffer since freed, or one it cannot paint into.
            self.attach(ctx, self.staging.texture(), &self.staging_stencil);
        }
        bound
    }

    fn retarget_to_export(
        &self,
        ctx: &EglContext,
        buffers: &mut DoubleBufferState,
        w: u32,
        h: u32,
        contents: ExportContents,
    ) -> Result<()> {
        let preserve = match contents {
            ExportContents::Preserved => true,
            ExportContents::Cleared => false,
        };
        refuse_stencilless(buffers.attachment)?;
        refuse_unseedable(contents, buffers.allocated_slots())?;
        let (export, seed) = buffers.ensure_current_seeded(ctx)?;
        let stencil = export
            .stencil
            .as_ref()
            .context("export buffer allocated without the stencil femtovg's fills need")?;
        if preserve && let Some(src) = seed {
            self.seed_export_buffer(ctx, src, export.fbo, w, h);
        }
        anyhow::ensure!(
            self.retarget_to(ctx, export.texture(), stencil, w, h, !preserve),
            "frame framebuffer incomplete after retargeting to the export buffer"
        );
        Ok(())
    }

    /// Point the shared frame FBO at `texture`/`stencil` instead of the staging
    /// pair, so femtovg paints straight into a caller's buffer.
    ///
    /// femtovg holds this FBO's *id* as its screen target and rebinds it on
    /// every flush, so retargeting has to move the attachments rather than the
    /// framebuffer. Returns `false` if the result is not framebuffer-complete.
    #[expect(clippy::cast_possible_wrap, reason = "GL dimensions fit in i32")]
    fn retarget_to(
        &self,
        ctx: &EglContext,
        texture: glow::Texture,
        stencil: &StencilLease,
        w: u32,
        h: u32,
        clear: bool,
    ) -> bool {
        let gl = ctx.gl();
        self.attach(ctx, texture, stencil);
        unsafe {
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return false;
            }
            gl.viewport(0, 0, w as i32, h as i32);
            if clear {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            }
        }
        true
    }

    /// Bind the shared frame FBO and point it at `texture` + `stencil`.
    fn attach(&self, ctx: &EglContext, texture: glow::Texture, stencil: &StencilLease) {
        let gl = ctx.gl();
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.staging.fbo()));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(stencil.rbo()),
            );
        }
        self.attached_stencil.replace(stencil.clone());
    }

    /// Point the shared frame FBO back at the staging pair,
    /// so it no longer holds the last export buffer's stencil
    /// and [`EglContext::trim_stencil_pool`] can free that size.
    pub fn release_export(&self, ctx: &EglContext) {
        self.attach(ctx, self.staging.texture(), &self.staging_stencil);
    }

    /// Seed a freshly allocated export buffer, `dest_fbo`, from its sibling's `src`:
    /// it holds undefined pixels, and a damage-scissored frame paints only the regions that moved.
    fn seed_export_buffer(
        &self,
        ctx: &EglContext,
        src: glow::Texture,
        dest_fbo: glow::Framebuffer,
        w: u32,
        h: u32,
    ) {
        self.blit.seed(ctx.gl(), src, dest_fbo, w, h);
    }

    /// Release all GL resources. Callers must invoke this while `ctx` is
    /// current on this thread; dropping the value without calling `destroy`
    /// leaks the staging FBO, color texture, stencil RBO, blit program, and VBO.
    pub fn destroy(self, ctx: &EglContext) {
        let Self {
            staging,
            staging_stencil,
            attached_stencil,
            blit,
            ..
        } = self;
        // Dropped first: destroying the staging trims the pool, which keeps a leased stencil.
        drop((staging_stencil, attached_stencil));
        blit.destroy(ctx.gl());
        ctx.destroy_widget_export_buffer(staging);
    }
}

/// Refuse buffers femtovg cannot fill into before any is allocated.
fn refuse_stencilless(attachment: Attachment) -> Result<()> {
    anyhow::ensure!(
        attachment == Attachment::Stencil,
        "export buffer with {attachment:?} attachment lacks the stencil femtovg's fills need"
    );
    Ok(())
}

/// Refuse a frame that keeps its buffer while no slot holds a frame to seed it from.
fn refuse_unseedable(
    contents: ExportContents,
    allocated: [bool; EXPORT_BUFFER_SLOTS],
) -> Result<()> {
    anyhow::ensure!(
        contents == ExportContents::Cleared || allocated.contains(&true),
        "BUG: a frame kept a buffer never painted, with no sibling to seed it from"
    );
    Ok(())
}

/// Load an EGL/GL extension function pointer by name.
fn load_egl_proc<T>(name: &str) -> Result<T> {
    // SAFETY: querying an EGL function pointer is safe; the returned pointer
    // is only dangerous if called with the wrong signature (handled below via
    // a size-checked transmute_copy with caller-specified T).
    let proc = unsafe { smithay::backend::egl::get_proc_address(name) };
    if proc.is_null() {
        anyhow::bail!("{name} not available");
    }
    // `transmute::<*const c_void, T>` would provide the size check directly,
    // but rustc rejects that for generic `T` (E0512). Keep `transmute_copy`
    // and restore the same robustness with a compile-time size assertion.
    const {
        assert!(std::mem::size_of::<T>() == std::mem::size_of::<*const c_void>());
    }
    // SAFETY: smithay returns a valid function pointer matching the EGL spec
    // for the given extension name; the caller ensures T matches the signature,
    // and the const assertion above enforces pointer-sized T.
    Ok(unsafe { std::mem::transmute_copy(&proc) })
}

#[cfg(test)]
mod tests {
    use super::{
        Attachment, BlitResources, DoubleBufferState, EglContext, ExportContents, ExportFormat,
        SharedRenderScratch, SlotReleaseState, TwoSlotBufferCache, WidgetExportBuffer,
        refuse_stencilless, refuse_unseedable,
    };
    use drm_fourcc::DrmFourcc;

    #[test]
    fn release_state_blocks_presented_slot_until_release() {
        let mut state = SlotReleaseState::new();

        assert!(state.is_available(0));

        state.mark_presented(0);
        assert!(!state.is_available(0));
        assert_eq!(
            state.destroyable_slots([true, true]).collect::<Vec<_>>(),
            vec![1]
        );

        state.mark_released(0);
        assert!(state.is_available(0));
        assert_eq!(
            state.destroyable_slots([true, true]).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    #[test]
    fn release_state_ignores_stale_out_of_range_slot_ids() {
        let mut state = SlotReleaseState::new();

        state.mark_presented(2);
        state.mark_presented(1);

        assert!(state.is_available(0));
        assert!(!state.is_available(1));
    }

    #[test]
    fn two_slot_buffer_cache_reuses_buffers_and_marks_matching_release() {
        let mut cache = TwoSlotBufferCache::new();

        let first = cache
            .get_or_try_insert_with(0, || Ok::<_, std::convert::Infallible>(42_u32))
            .expect("BUG: infallible creation")
            .expect("BUG: slot 0 exists");
        assert_eq!(*first, 42);
        let second = cache
            .get_or_try_insert_with(0, || Ok::<_, std::convert::Infallible>(7_u32))
            .expect("BUG: infallible creation")
            .expect("BUG: slot 0 exists");
        assert_eq!(*second, 42);

        cache.mark_presented(0);
        assert!(!cache.is_available(0));
        assert!(cache.mark_released_matching(|value| *value == 42));

        assert!(cache.is_available(0));
        assert!(!cache.mark_released_matching(|value| *value == 99));
    }

    #[test]
    fn two_slot_buffer_cache_reports_invalid_slots_without_allocating() {
        let mut cache = TwoSlotBufferCache::new();

        let value = cache
            .get_or_try_insert_with(2, || Ok::<_, std::convert::Infallible>(42_u32))
            .expect("BUG: infallible creation");

        assert!(value.is_none());
        assert_eq!(cache.cached_count(), 0);
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn two_widget_export_buffers_share_one_egl_context() {
        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");

        let a: WidgetExportBuffer = ctx
            .allocate_widget_export_buffer(640, 480, Attachment::Stencil)
            .expect("BUG: first WidgetExportBuffer should allocate");
        let b: WidgetExportBuffer = ctx
            .allocate_widget_export_buffer(320, 240, Attachment::Stencil)
            .expect("BUG: second WidgetExportBuffer should allocate");

        assert_eq!(a.width, 640);
        assert_eq!(a.height, 480);
        assert_eq!(b.width, 320);
        assert_eq!(b.height, 240);
        assert_ne!(a.fbo_id(), b.fbo_id(), "FBOs must be distinct GL names");

        ctx.destroy_widget_export_buffer(a);
        ctx.destroy_widget_export_buffer(b);
    }

    #[test]
    fn double_buffer_state_starts_empty_on_slot_zero() {
        let state = DoubleBufferState::new(640, 480, Attachment::Stencil);

        assert_eq!(state.width(), 640);
        assert_eq!(state.height(), 480);
        assert_eq!(state.current_slot(), 0);
        assert_eq!(state.current_buffer, 0);
        assert!(state.buffers.iter().all(Option::is_none));
        assert!(state.current_ref().is_none());
    }

    #[test]
    fn double_buffer_state_keeps_alpha_export_format_explicit() {
        let opaque = DoubleBufferState::new(640, 480, Attachment::Stencil);
        let alpha =
            DoubleBufferState::new_with_format(640, 480, Attachment::Stencil, ExportFormat::Alpha);

        assert_eq!(opaque.export_format().drm_fourcc(), DrmFourcc::Xrgb8888);
        assert_eq!(alpha.export_format().drm_fourcc(), DrmFourcc::Argb8888);
    }

    #[test]
    fn next_slot_ping_pongs_between_two_slots() {
        assert_eq!(DoubleBufferState::next_slot(0), 1);
        assert_eq!(DoubleBufferState::next_slot(1), 0);
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn shared_scratch_supports_two_independent_double_buffers() {
        use glow::HasContext;

        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 480, 480)
            .expect("BUG: SharedRenderScratch should allocate at display max");

        let mut slot_a = DoubleBufferState::new(320, 240, Attachment::Stencil);
        let mut slot_b = DoubleBufferState::new(480, 480, Attachment::Stencil);

        // Each slot paints through the shared frame framebuffer into its own
        // export buffer: red into slot A, green into slot B.
        scratch
            .bind_export_buffer(&ctx, &mut slot_a, 320, 240, ExportContents::Cleared)
            .expect("BUG: slot A export buffer should bind");
        unsafe {
            ctx.gl().clear_color(1.0, 0.0, 0.0, 1.0);
            ctx.gl().clear(glow::COLOR_BUFFER_BIT);
        }
        scratch
            .bind_export_buffer(&ctx, &mut slot_b, 480, 480, ExportContents::Cleared)
            .expect("BUG: slot B export buffer should bind");
        unsafe {
            ctx.gl().clear_color(0.0, 1.0, 0.0, 1.0);
            ctx.gl().clear(glow::COLOR_BUFFER_BIT);
        }
        let fbo_a_handle = slot_a.current_ref().expect("BUG: slot A was bound").fbo;
        let fbo_b_handle = slot_b.current_ref().expect("BUG: slot B was bound").fbo;
        assert_ne!(
            fbo_a_handle, fbo_b_handle,
            "slot FBOs must be distinct GL names"
        );

        unsafe {
            let err = ctx.gl().get_error();
            assert_eq!(
                err,
                glow::NO_ERROR,
                "GL error after cross-slot frames: 0x{err:x}"
            );
        }

        // Read one pixel back from each export FBO. The color attachment is
        // the EGLImage-backed texture (== the DMA-BUF the compositor will
        // sample), so `glReadPixels` returns the exact bytes the compositor
        // would see. Buffer format is XRGB8888 with stride-padded rows; we
        // only need one pixel from the centre so stride does not matter.
        #[expect(
            clippy::integer_division,
            reason = "center pixel via floor-division is intentional"
        )]
        let read_centre_rgba = |fbo: glow::Framebuffer, w: i32, h: i32| -> [u8; 4] {
            let mut px = [0_u8; 4];
            unsafe {
                ctx.gl().bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                ctx.gl().read_pixels(
                    w / 2,
                    h / 2,
                    1,
                    1,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut px)),
                );
                let err = ctx.gl().get_error();
                assert_eq!(err, glow::NO_ERROR, "glReadPixels error: 0x{err:x}");
            }
            px
        };

        let px_a = read_centre_rgba(fbo_a_handle, 320, 240);
        let px_b = read_centre_rgba(fbo_b_handle, 480, 480);

        // Slot A should be (red) ≈ 255,0,0; slot B (green) ≈ 0,255,0. Allow
        // 1 LSB tolerance for sampler/format conversion. Crucially the two
        // pixels must differ, proving cross-slot independence.
        assert!(
            px_a[0] > 250 && px_a[1] < 5,
            "slot A centre pixel should be red, got {px_a:?}"
        );
        assert!(
            px_b[1] > 250 && px_b[0] < 5,
            "slot B centre pixel should be green, got {px_b:?}"
        );
        assert_ne!(px_a, px_b, "cross-slot frames must produce distinct pixels");

        // Each slot exports its own DMA-BUF independently.
        let (info_a, _) = slot_a.export_and_swap().expect("BUG: slot A export");
        let (info_b, _) = slot_b.export_and_swap().expect("BUG: slot B export");
        assert_eq!(info_a.width, 320);
        assert_eq!(info_b.width, 480);

        slot_a.destroy_all(&ctx);
        slot_b.destroy_all(&ctx);
        scratch.destroy(&ctx);
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn the_frame_stencil_outlives_its_buffer_until_the_scratch_lets_go() {
        use glow::HasContext;

        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 480, 480)
            .expect("BUG: SharedRenderScratch should allocate at display max");
        let mut slot = DoubleBufferState::new(320, 240, Attachment::Stencil);
        scratch
            .bind_export_buffer(&ctx, &mut slot, 320, 240, ExportContents::Cleared)
            .expect("BUG: the export buffer should bind");
        let stencil = slot
            .current_ref()
            .and_then(|export| export.stencil.as_ref())
            .expect("BUG: a bound buffer carries a stencil")
            .rbo();

        slot.destroy_all(&ctx);
        assert!(
            unsafe { ctx.gl().is_renderbuffer(stencil) },
            "the frame framebuffer still attaches it"
        );

        scratch.release_export(&ctx);
        ctx.trim_stencil_pool();
        assert!(!unsafe { ctx.gl().is_renderbuffer(stencil) });
        scratch.destroy(&ctx);
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn destroying_the_last_holder_of_a_stencil_frees_it() {
        use glow::HasContext;

        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 480, 480)
            .expect("BUG: SharedRenderScratch should allocate at display max");
        let staging = scratch.staging_stencil.rbo();
        let mut slot = DoubleBufferState::new(320, 240, Attachment::Stencil);
        scratch
            .bind_export_buffer(&ctx, &mut slot, 320, 240, ExportContents::Cleared)
            .expect("BUG: the export buffer should bind");
        let stencil = slot
            .current_ref()
            .and_then(|export| export.stencil.as_ref())
            .expect("BUG: a bound buffer carries a stencil")
            .rbo();
        scratch.release_export(&ctx);

        slot.destroy_all(&ctx);
        assert!(
            !unsafe { ctx.gl().is_renderbuffer(stencil) },
            "destroying a size's last buffer frees its stencil"
        );

        scratch.destroy(&ctx);
        assert!(
            !unsafe { ctx.gl().is_renderbuffer(staging) },
            "destroying the scratch frees the staging stencil"
        );
    }

    /// A seed copies its source's rows where they were, whatever context it runs on,
    /// so this runs on headless GL rather than only on a device's render node.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_seed_keeps_its_sources_row_order() {
        use bmc_render::test_harness::{GlHarness, RotatingTarget};
        use glow::HasContext;

        let Some(harness) = GlHarness::new_or_skip() else {
            return;
        };
        let gl = &harness.gl;
        let target = RotatingTarget::new(gl, 64, 64);
        // The source: red, with a green band along the rows GL draws first.
        target.attach(gl, 0);
        unsafe {
            gl.clear_color(1.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, 0, 64, 16);
            gl.clear_color(0.0, 1.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::SCISSOR_TEST);
        }
        target.attach(gl, 1);
        let blit = BlitResources::new(gl).expect("BUG: the blit program builds on headless GL");
        blit.seed(gl, target.texture(0), target.fbo(), 64, 64);

        let pixels = target.read(gl);
        let at = |row_from_top: usize| pixels[row_from_top * 64 + 32];
        assert_eq!(
            (at(64 - 8), at(64 - 56)),
            ([0, 255, 0, 255], [255, 0, 0, 255]),
            "the green band must stay along the rows GL draws first"
        );
        blit.destroy(gl);
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn a_buffer_without_a_stencil_is_refused() {
        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 64, 64)
            .expect("BUG: SharedRenderScratch should allocate");
        for attachment in [Attachment::None, Attachment::Depth] {
            let mut buffers = DoubleBufferState::new(64, 64, attachment);
            let refusal = scratch
                .bind_export_buffer(&ctx, &mut buffers, 64, 64, ExportContents::Cleared)
                .expect_err("femtovg cannot fill into a buffer without a stencil");
            assert!(
                format!("{refusal:#}").contains("stencil"),
                "{attachment:?} was refused for another reason: {refusal:#}"
            );
            assert_eq!(
                buffers.allocated_slots(),
                [false; 2],
                "{attachment:?} is refused before a buffer is allocated"
            );
        }
        scratch.destroy(&ctx);
    }

    #[test]
    fn only_a_buffer_with_a_stencil_is_bound() {
        for (attachment, refused) in [
            (Attachment::Stencil, false),
            (Attachment::Depth, true),
            (Attachment::None, true),
        ] {
            assert_eq!(
                refuse_stencilless(attachment).is_err(),
                refused,
                "{attachment:?}: femtovg's fills need a stencil"
            );
        }
    }

    #[test]
    fn only_a_kept_frame_with_nothing_to_seed_from_is_refused() {
        for (contents, allocated, refused) in [
            (ExportContents::Preserved, [false, false], true),
            (ExportContents::Preserved, [true, false], false),
            (ExportContents::Preserved, [false, true], false),
            (ExportContents::Cleared, [false, false], false),
        ] {
            assert_eq!(
                refuse_unseedable(contents, allocated).is_err(),
                refused,
                "{contents:?} with slots {allocated:?}"
            );
        }
    }

    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn a_kept_frame_with_no_buffer_to_seed_from_is_refused() {
        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 64, 64)
            .expect("BUG: SharedRenderScratch should allocate");
        let mut buffers = DoubleBufferState::new(64, 64, Attachment::Stencil);
        let refusal = scratch
            .bind_export_buffer(&ctx, &mut buffers, 64, 64, ExportContents::Preserved)
            .expect_err("nothing holds the frame this one would keep");
        assert!(
            format!("{refusal:#}").contains("no sibling"),
            "refused for another reason: {refusal:#}"
        );
        assert_eq!(
            buffers.allocated_slots(),
            [false; 2],
            "a refused frame leaves no unseeded buffer behind"
        );
        scratch.destroy(&ctx);
    }

    /// A frame that keeps a freshly allocated buffer finds its sibling's frame there;
    /// one that does not finds it cleared.
    #[test]
    #[ignore = "EglContext::new() opens /dev/dri/renderD128; the CI sandbox surfaceless EGL has no DRM render node"]
    fn a_kept_fresh_buffer_is_seeded_from_its_sibling() {
        use glow::HasContext;

        let ctx = EglContext::new().expect("BUG: EGL context creation should succeed in test env");
        let scratch = SharedRenderScratch::new(&ctx, 64, 64)
            .expect("BUG: SharedRenderScratch should allocate");
        let pixel_at = |buffers: &DoubleBufferState, y: i32| -> [u8; 4] {
            let fbo = buffers
                .current_ref()
                .expect("BUG: the buffer was bound")
                .fbo;
            let mut px = [0_u8; 4];
            unsafe {
                ctx.gl().bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                ctx.gl().read_pixels(
                    32,
                    y,
                    1,
                    1,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut px)),
                );
            }
            px
        };
        let (red, green, black) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 255]);

        // A kept buffer starts from its sibling's rows in their own order; a cleared one is wiped.
        for (contents, low, high) in [
            (ExportContents::Preserved, green, red),
            (ExportContents::Cleared, black, black),
        ] {
            let mut buffers = DoubleBufferState::new(64, 64, Attachment::Stencil);
            scratch
                .bind_export_buffer(&ctx, &mut buffers, 64, 64, ExportContents::Cleared)
                .expect("BUG: the first buffer should bind");
            unsafe {
                ctx.gl().clear_color(1.0, 0.0, 0.0, 1.0);
                ctx.gl().clear(glow::COLOR_BUFFER_BIT);
                ctx.gl().enable(glow::SCISSOR_TEST);
                ctx.gl().scissor(0, 0, 64, 16);
                ctx.gl().clear_color(0.0, 1.0, 0.0, 1.0);
                ctx.gl().clear(glow::COLOR_BUFFER_BIT);
                ctx.gl().disable(glow::SCISSOR_TEST);
            }
            buffers
                .export_and_swap()
                .expect("BUG: the first buffer exports");
            scratch
                .bind_export_buffer(&ctx, &mut buffers, 64, 64, contents)
                .expect("BUG: the second buffer should bind");
            assert_eq!(
                (pixel_at(&buffers, 8), pixel_at(&buffers, 56)),
                (low, high),
                "{contents:?}"
            );
            buffers.destroy_all(&ctx);
        }
        scratch.destroy(&ctx);
    }
}
