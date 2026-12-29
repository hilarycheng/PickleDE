//! EGL composition for direct KMS and nested displays. Only captures read back pixels.
use crate::{ServerState, tabs, tree::Id, wallpaper};
use smithay::{
    backend::{
        allocator::{Fourcc, dmabuf::Dmabuf},
        egl::{
            EGLContext, EGLDevice, EGLDisplay, EGLError, EGLSurface,
            context::{GlAttributes, PixelFormatRequirements},
            display::EGLDisplayHandle,
            ffi::egl,
            native::{EGLNativeDisplay, EGLNativeSurface, EGLPlatform},
            wrap_egl_call_ptr,
        },
        renderer::{
            Bind, ExportMem, Frame, ImportDma, ImportMem, Offscreen, Renderer, Texture,
            gles::{GlesFrame, GlesRenderer, GlesTexture},
            pixman::{PixmanRenderer, PixmanTexture},
        },
    },
    delegate_dmabuf,
    utils::{Physical, Rectangle, Transform},
    wayland::dmabuf::{
        DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
    },
};
use std::{
    collections::HashMap,
    ffi::{CStr, c_void},
    ptr::NonNull,
    sync::Arc,
};
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
type Error = Box<dyn std::error::Error + Send + Sync>;
type Rect = Rectangle<i32, Physical>;

// libwayland-egl owns only the native wrapper. The host retains the wl_surface.
#[link(name = "wayland-egl")]
unsafe extern "C" {
    fn wl_egl_window_create(surface: *mut c_void, width: i32, height: i32) -> *mut c_void;
    fn wl_egl_window_resize(window: *mut c_void, width: i32, height: i32, dx: i32, dy: i32);
    fn wl_egl_window_destroy(window: *mut c_void);
}
struct Parent(Connection);
impl EGLNativeDisplay for Parent {
    fn supported_platforms(&self) -> Vec<EGLPlatform<'_>> {
        let ptr = self.0.backend().display_ptr().cast();
        vec![
            EGLPlatform::new(
                egl::PLATFORM_WAYLAND_KHR,
                "Wayland",
                ptr,
                vec![egl::NONE as i32],
                &["EGL_KHR_platform_wayland"],
            ),
            EGLPlatform::new(
                egl::PLATFORM_WAYLAND_EXT,
                "Wayland",
                ptr,
                vec![egl::NONE as i32],
                &["EGL_EXT_platform_wayland"],
            ),
        ]
    }
}
struct Window {
    ptr: NonNull<c_void>,
    _surface: WlSurface,
    _connection: Connection,
}
// SAFETY: The wrapper has one owner. All EGL use stays on the compositor event loop.
unsafe impl Send for Window {}
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: The owning EGLSurface has released the wrapper before this drop.
        unsafe { wl_egl_window_destroy(self.ptr.as_ptr()) }
    }
}
// SAFETY: The native objects share the same libwayland-client display and outlive EGL.
unsafe impl EGLNativeSurface for Window {
    unsafe fn create(
        &self,
        display: &Arc<EGLDisplayHandle>,
        config: egl::types::EGLConfig,
    ) -> Result<*const c_void, EGLError> {
        wrap_egl_call_ptr(|| unsafe {
            egl::CreatePlatformWindowSurfaceEXT(
                ***display,
                config,
                self.ptr.as_ptr(),
                std::ptr::null(),
            )
        })
    }
    fn resize(&self, width: i32, height: i32, dx: i32, dy: i32) -> bool {
        // SAFETY: The display and window are live during this call.
        unsafe { wl_egl_window_resize(self.ptr.as_ptr(), width, height, dx, dy) };
        true
    }
}

pub struct Gpu {
    pub screen: GlesTexture,
    window: Option<EGLSurface>,
    pub labels: HashMap<(usize, Id), Label>,
    pub background: Backdrop,
    pub renderer: GlesRenderer,
    pub driver: String,
    pub dmabuf: Option<DmabufGlobal>,
}
pub struct Label {
    pub texture: GlesTexture,
    pub bounds: Rect,
    pub buttons: Option<Image>,
}
pub struct Image {
    pub texture: GlesTexture,
    pub bounds: Rect,
}
#[derive(Default)]
pub struct Backdrop(Option<(wallpaper::Revision, GlesTexture)>);
impl Backdrop {
    pub fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        dst: Rect,
        damage: Rect,
        covered: &[Rect],
        screen: (i32, i32),
    ) -> Result<(), Error> {
        let Some((revision, texture)) = &self.0 else {
            return Ok(());
        };
        let (src, dst) = revision.placement(texture.size(), dst, screen);
        let Some(dirty) = dst.intersection(damage) else {
            return Ok(());
        };
        let mut visible = dirty.subtract_rects(covered.iter().copied());
        if visible.is_empty() {
            return Ok(());
        }
        for r in &mut visible {
            r.loc -= dst.loc;
        }
        Frame::render_texture_from_to(
            frame,
            texture,
            src,
            dst,
            &visible,
            &[],
            Transform::Normal,
            1.,
        )?;
        Ok(())
    }
}

impl Gpu {
    #[cfg(feature = "standalone")]
    pub fn direct(
        device: smithay::backend::allocator::gbm::GbmDevice<smithay::backend::drm::DrmDeviceFd>,
        size: (i32, i32),
        force: bool,
    ) -> Result<Self, Error> {
        // SAFETY: EGL owns the GBM device clone and all rendering stays on the main thread.
        let display = unsafe { EGLDisplay::new(device)? };
        let context = EGLContext::new(&display)?;
        // SAFETY: This new context belongs exclusively to the renderer.
        let mut renderer = unsafe { GlesRenderer::new(context)? };
        let driver = driver_name(&mut renderer, force)?;
        let mut screen: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, size.into())?;
        renderer.bind(&mut screen)?;
        Ok(Self {
            screen,
            window: None,
            renderer,
            driver,
            dmabuf: None,
            labels: HashMap::new(),
            background: Backdrop::default(),
        })
    }

    fn new(
        connection: &Connection,
        surface: &WlSurface,
        size: (i32, i32),
        force: bool,
    ) -> Result<Self, Error> {
        // SAFETY: The cloned Connection keeps the system display alive.
        let display = unsafe { EGLDisplay::new(Parent(connection.clone()))? };
        let context = EGLContext::new_with_config(
            &display,
            GlAttributes {
                version: (3, 0),
                profile: None,
                debug: false,
                vsync: false,
            },
            PixelFormatRequirements::_8_bit(),
        )?;
        let format = context.pixel_format().ok_or("missing EGL pixel format")?;
        let config = context.config_id();
        // SAFETY: The renderer is the sole owner of this unshared context.
        let mut renderer = unsafe { GlesRenderer::new(context)? };
        let driver = driver_name(&mut renderer, force)?;
        let mut screen: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, size.into())?;
        renderer.bind(&mut screen)?;
        // SAFETY: The parent surface belongs to the above display. Window owns the wrapper.
        let ptr = unsafe { wl_egl_window_create(surface.id().as_ptr().cast(), size.0, size.1) };
        let native = Window {
            ptr: NonNull::new(ptr).ok_or("cannot create Wayland EGL window")?,
            _surface: surface.clone(),
            _connection: connection.clone(),
        };
        let mut window = unsafe { EGLSurface::new(&display, format, config, native)? };
        {
            // Validate the native target before advertising DMA-BUF or accepting clients.
            let mut target = renderer.bind(&mut window)?;
            let frame = renderer.render(&mut target, size.into(), Transform::Normal)?;
            // FrameClock already paces clients. Do not block input on a second vblank.
            // SAFETY: The Wayland EGL surface is current on this thread.
            unsafe {
                egl::SwapInterval(egl::GetCurrentDisplay(), 0);
            }
            let _sync = frame.finish()?;
        }
        Ok(Self {
            screen,
            window: Some(window),
            renderer,
            driver,
            dmabuf: None,
            labels: HashMap::new(),
            background: Backdrop::default(),
        })
    }

    pub fn prepare(
        &mut self,
        cpu: &mut PixmanRenderer,
        size: (i32, i32),
        bg: &mut wallpaper::Background,
        labels: &tabs::Labels,
        changed: bool,
    ) -> Result<(), Error> {
        if self.screen.size() != size.into() {
            self.screen = self.renderer.create_buffer(Fourcc::Abgr8888, size.into())?;
            if let Some(window) = &self.window {
                window.resize(size.0, size.1, 0, 0);
            }
        }
        // Only upload decorations when their cached CPU artwork changes.
        let mut upload = |texture: &PixmanTexture| -> Result<GlesTexture, Error> {
            let size = texture.size();
            let copy = cpu.copy_texture(texture, Rectangle::from_size(size), Fourcc::Argb8888)?;
            Ok(self.renderer.import_memory(
                cpu.map_texture(&copy)?,
                Fourcc::Argb8888,
                size,
                false,
            )?)
        };
        if let Some((revision, texture)) = &bg.current {
            if self.background.0.as_ref().map(|p| p.0) != Some(*revision) {
                self.background.0 = Some((*revision, upload(texture)?));
            }
            bg.uploaded();
        } else if !bg.ready() {
            self.background.0 = None;
        }
        if changed || self.labels.len() != labels.len() {
            self.labels.clear();
            for (&key, label) in labels {
                let buttons = if let Some(b) = &label.buttons {
                    Some(Image {
                        texture: upload(&b.texture)?,
                        bounds: b.bounds,
                    })
                } else {
                    None
                };
                self.labels.insert(
                    key,
                    Label {
                        texture: upload(&label.texture)?,
                        bounds: label.bounds,
                        buttons,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn present(&mut self, size: (i32, i32), damage: &[Rect]) -> Result<(), Error> {
        let window = self.window.as_mut().ok_or("no nested EGL target")?;
        let mut target = self.renderer.bind(window)?;
        let mut frame = self
            .renderer
            .render(&mut target, size.into(), Transform::Normal)?;
        let full = [Rect::from_size(size.into())];
        // Only the nested EGL window needs this flip. Direct GBM scanout uses the scene's row order.
        frame.render_texture_at(
            &self.screen,
            (0, 0).into(),
            1,
            1.,
            Transform::Flipped180,
            &full,
            &full,
            1.,
        )?;
        let _sync = frame.finish()?;
        drop(target);
        // Report only changed pixels to the host. An empty list forces a full
        // update after a resize, a deferred frame or a lock transition.
        let mut flipped = crate::damage::Damage::default();
        for mut area in damage.iter().copied() {
            area.loc.y = size.1 - area.loc.y - area.size.h;
            flipped.add(area);
        }
        let dirty = flipped.as_mut_slice();
        crate::gpu_trace::mark(crate::gpu_trace::Op::SwapBegin);
        window.swap_buffers((!dirty.is_empty()).then_some(dirty))?;
        crate::gpu_trace::mark(crate::gpu_trace::Op::Swapped);
        Ok(())
    }

    pub fn snapshot(
        &mut self,
        area: crate::tree::Rect,
        size: (i32, i32),
        mut write: impl FnMut(usize, &[u8]),
    ) -> Result<(), Error> {
        if self.screen.size() != size.into() {
            return Err("output resize pending".into());
        }
        let mapping = self.renderer.copy_texture(
            &self.screen,
            Rectangle::new(
                (area.loc.x, area.loc.y).into(),
                (area.size.w, area.size.h).into(),
            ),
            Fourcc::Abgr8888,
        )?;
        let src = self.renderer.map_texture(&mapping)?;
        let stride = area.size.w as usize * 4;
        if src.len() != stride * area.size.h as usize {
            return Err("unexpected GPU capture stride".into());
        }
        let mut row = vec![0u8; stride];
        for (index, from) in src.chunks_exact(stride).enumerate() {
            for (rgba, bgra) in from.chunks_exact(4).zip(row.chunks_exact_mut(4)) {
                bgra.copy_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
            }
            write(index, &row);
        }
        Ok(())
    }
}

fn driver_name(renderer: &mut GlesRenderer, force: bool) -> Result<String, Error> {
    let driver = renderer.with_context(|gl| {
        // SAFETY: GL_RENDERER is a context-owned string valid until the context is released.
        let ptr = unsafe { gl.GetString(0x1f01) };
        if ptr.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(ptr.cast()) }
            .to_string_lossy()
            .into_owned()
    })?;
    let name = driver.to_lowercase();
    if !force
        && (name.is_empty()
            || [
                "llvmpipe",
                "softpipe",
                "swrast",
                "software rasterizer",
                "swiftshader",
            ]
            .iter()
            .any(|s| name.contains(s)))
    {
        return Err(format!("software driver {driver}").into());
    }
    Ok(driver)
}

impl ServerState {
    /// Give XWayland and Vulkan the device that actually imports their buffers.
    /// A format list alone cannot identify a render node on multi-GPU systems.
    pub fn enable_gpu(&mut self, mut gpu: Gpu, card: Option<u64>) {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let formats = gpu.renderer.dmabuf_formats();
        if formats.iter().next().is_some() {
            let device = EGLDevice::device_for_display(gpu.renderer.egl_context().display())
                .ok()
                .and_then(|d| d.render_device_path().or_else(|_| d.drm_device_path()).ok())
                .and_then(|path| path.metadata().ok())
                .filter(|meta| meta.file_type().is_char_device())
                .map(|meta| meta.rdev())
                .or(card);
            let feedback = device.and_then(|id| {
                DmabufFeedbackBuilder::new(id, formats.iter().copied())
                    .build()
                    .map_err(|e| eprintln!("PickleDE DMA-BUF feedback: {e}"))
                    .ok()
            });
            gpu.dmabuf = Some(if let Some(data) = feedback {
                self.dmabuf
                    .create_global_with_default_feedback::<Self>(&self.handle, &data)
            } else {
                self.dmabuf
                    .create_global::<Self>(&self.handle, formats.iter().copied())
            });
        }
        eprintln!(
            "PickleDE GLES: {}, DMA-BUF: {}",
            gpu.driver,
            gpu.dmabuf.is_some()
        );
        self.gpu = Some(gpu);
    }

    pub fn start_gpu(&mut self) {
        let choice = std::env::var("PICKLEDE_RENDERER").unwrap_or_default();
        let force = choice == "gles";
        if !force
            && (choice == "pixman"
                || (choice.is_empty() && self.config.software_renderer)
                || std::env::var("PICKLEDE_SESSION").as_deref() != Ok("1")
                || std::env::var("LIBGL_ALWAYS_SOFTWARE").as_deref() == Ok("1"))
        {
            return;
        }
        let Some(host) = &self.host else { return };
        match Gpu::new(&host.connection, &host.surface, self.desktop.size(), force) {
            Ok(gpu) => self.enable_gpu(gpu, None),
            Err(e) => eprintln!("PickleDE EGL unavailable: {e}. Using Pixman."),
        }
        if let Err(error) = self.host.as_ref().unwrap().flush_gpu(true) {
            eprintln!("PickleDE host wakeup: {error}");
        }
    }
}
impl DmabufHandler for ServerState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf
    }
    fn dmabuf_imported(&mut self, _: &DmabufGlobal, buffer: Dmabuf, notifier: ImportNotifier) {
        use crate::gpu_trace::{Op, mark};
        mark(Op::ImportStart);
        if self
            .gpu
            .as_mut()
            .is_some_and(|gpu| gpu.renderer.import_dmabuf(&buffer, None).is_ok())
        {
            mark(Op::Imported);
            let _ = notifier.successful::<Self>();
        } else {
            mark(Op::ImportFailed);
            notifier.failed();
        }
    }
}
delegate_dmabuf!(ServerState);
