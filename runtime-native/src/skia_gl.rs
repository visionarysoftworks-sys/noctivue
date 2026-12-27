//! Skia rendering onto native OpenGL window surfaces.

use std::ffi::CString;
use std::num::NonZeroU32;

use glutin::config::ConfigTemplateBuilder;
#[cfg(not(target_os = "android"))]
use glutin::context::GlProfile;
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::prelude::{GlConfig, GlSurface, NotCurrentGlContext, PossiblyCurrentGlContext};
use glutin::surface::{Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use skia_safe::gpu;
use skia_safe::ColorType;

pub struct GpuSurface {
    _config: glutin::config::Config,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    direct_context: gpu::DirectContext,
    size: (u32, u32),
}

impl GpuSurface {
    #[cfg(windows)]
    pub fn from_win32(hwnd: isize, width: u32, height: u32) -> Result<Self, String> {
        use raw_window_handle::{Win32WindowHandle, WindowsDisplayHandle};
        use std::num::NonZeroIsize;

        let hwnd = NonZeroIsize::new(hwnd).ok_or("Win32 window handle is null")?;
        let hinstance = unsafe {
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
        };
        let hinstance =
            NonZeroIsize::new(hinstance as isize).ok_or("Win32 module handle is null")?;
        let mut window = Win32WindowHandle::new(hwnd);
        window.hinstance = Some(hinstance);
        Self::new(
            RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
            RawWindowHandle::Win32(window),
            DisplayApiPreference::Wgl(Some(RawWindowHandle::Win32(window))),
            width,
            height,
        )
    }

    pub fn new(
        raw_display: RawDisplayHandle,
        raw_window: RawWindowHandle,
        display_preference: DisplayApiPreference,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let width = NonZeroU32::new(width).ok_or("GPU surface width must be non-zero")?;
        let height = NonZeroU32::new(height).ok_or("GPU surface height must be non-zero")?;
        let display = unsafe { Display::new(raw_display, display_preference) }
            .map_err(|error| format!("OpenGL display initialization failed: {error}"))?;
        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_stencil_size(8)
            .build();
        let config = unsafe { display.find_configs(template) }
            .map_err(|error| format!("OpenGL config selection failed: {error}"))?
            .max_by_key(|config| config.hardware_accelerated())
            .ok_or("No OpenGL window configuration is available")?;
        if !config.hardware_accelerated() {
            return Err("The selected OpenGL configuration is software-rendered".to_string());
        }

        #[cfg(target_os = "android")]
        let context_api = ContextApi::Gles(Some(Version::new(3, 0)));
        #[cfg(not(target_os = "android"))]
        let context_api = ContextApi::OpenGl(Some(Version::new(3, 3)));
        let attributes = ContextAttributesBuilder::new().with_context_api(context_api);
        #[cfg(not(target_os = "android"))]
        let attributes = attributes.with_profile(GlProfile::Core);
        let attributes = attributes.build(Some(raw_window));
        let not_current = unsafe { display.create_context(&config, &attributes) }
            .map_err(|error| format!("OpenGL context creation failed: {error}"))?;
        let surface_attributes =
            SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_window, width, height);
        let surface = unsafe { display.create_window_surface(&config, &surface_attributes) }
            .map_err(|error| format!("OpenGL window surface creation failed: {error}"))?;
        let context = not_current
            .make_current(&surface)
            .map_err(|error| format!("OpenGL context activation failed: {error}"))?;
        surface
            .set_swap_interval(
                &context,
                SwapInterval::Wait(NonZeroU32::new(1).ok_or("invalid swap interval")?),
            )
            .map_err(|error| format!("OpenGL swap interval setup failed: {error}"))?;

        let interface = gpu::gl::Interface::new_load_with(|symbol| {
            let Ok(symbol) = CString::new(symbol) else {
                return std::ptr::null();
            };
            display.get_proc_address(&symbol)
        })
        .ok_or("Skia could not load the OpenGL interface")?;
        if !interface.validate() {
            return Err("Skia rejected the OpenGL interface".to_string());
        }
        let direct_context = gpu::direct_contexts::make_gl(interface, None)
            .ok_or("Skia could not create an OpenGL context")?;

        Ok(Self {
            _config: config,
            surface,
            context,
            direct_context,
            size: (width.get(), height.get()),
        })
    }

    #[cfg(any(target_os = "android", target_os = "linux"))]
    pub fn from_winit_window(window: &winit::window::Window) -> Result<Self, String> {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

        let display = window
            .display_handle()
            .map_err(|error| format!("Winit display handle unavailable: {error}"))?;
        let native_window = window
            .window_handle()
            .map_err(|error| format!("Winit window handle unavailable: {error}"))?;
        let size = window.inner_size();
        Self::new(
            display.as_raw(),
            native_window.as_raw(),
            DisplayApiPreference::Egl,
            size.width.max(1),
            size.height.max(1),
        )
    }

    pub fn render(
        &mut self,
        renderer: &mut crate::skia_backend::SkiaRenderer,
        ops: &[crate::skia_backend::Op<'_>],
        width: u32,
        height: u32,
        scale: f64,
        background: [u8; 3],
        offset: (f64, f64),
    ) -> Result<(), String> {
        let width = NonZeroU32::new(width).ok_or("GPU surface width must be non-zero")?;
        let height = NonZeroU32::new(height).ok_or("GPU surface height must be non-zero")?;
        self.context
            .make_current(&self.surface)
            .map_err(|error| format!("OpenGL context activation failed: {error}"))?;
        if self.size != (width.get(), height.get()) {
            self.surface.resize(&self.context, width, height);
            self.size = (width.get(), height.get());
        }

        let target_width =
            i32::try_from(width.get()).map_err(|_| "GPU surface width exceeds Skia limits")?;
        let target_height =
            i32::try_from(height.get()).map_err(|_| "GPU surface height exceeds Skia limits")?;
        let target = gpu::backend_render_targets::make_gl(
            (target_width, target_height),
            0,
            8,
            gpu::gl::FramebufferInfo {
                fboid: 0,
                format: gpu::gl::Format::RGBA8.into(),
                ..Default::default()
            },
        );
        {
            let mut surface = gpu::surfaces::wrap_backend_render_target(
                &mut self.direct_context,
                &target,
                gpu::SurfaceOrigin::BottomLeft,
                ColorType::RGBA8888,
                None,
                None,
            )
            .ok_or("Skia could not wrap the OpenGL framebuffer")?;
            renderer.draw_ops_with_offset(surface.canvas(), ops, scale, background, None, offset);
        }
        self.direct_context
            .flush_and_submit()
            .map_err(|error| format!("Skia GPU submission failed: {error:?}"))?;
        self.surface
            .swap_buffers(&self.context)
            .map_err(|error| format!("OpenGL buffer swap failed: {error}"))?;
        Ok(())
    }
}

impl Drop for GpuSurface {
    fn drop(&mut self) {
        self.direct_context.abandon();
        if let Err(error) = self.context.make_not_current_in_place() {
            eprintln!("Failed to release the OpenGL context: {error}");
        }
    }
}
