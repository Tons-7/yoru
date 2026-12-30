use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Result, anyhow, bail};
use gpui::{DevicePixels, size};
use gpui_renderer_wgpu::wgpu::{
    Backend, BackendOptions, Backends, CompositeAlphaMode, Instance, InstanceDescriptor, InstanceFlags,
    MemoryBudgetThresholds, PresentMode, Surface, SurfaceCapabilities, SurfaceTargetUnsafe,
};
use gpui_renderer_wgpu::{GpuContext, WgpuContext, WgpuRenderer, WgpuSurfaceConfig};
use ndk::hardware_buffer_format::HardwareBufferFormat;
use ndk::native_window::NativeWindow;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

#[derive(Clone, Debug, PartialEq)]
pub struct Glass(pub NativeWindow);

impl HasWindowHandle for Glass {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for Glass {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

pub fn config((width, height): (u32, u32)) -> WgpuSurfaceConfig {
    WgpuSurfaceConfig {
        size: size(DevicePixels(width as i32), DevicePixels(height as i32)),
        transparent: true,
        preferred_present_mode: Some(PresentMode::Fifo),
    }
}

fn surface(instance: &Instance, glass: &Glass) -> Result<Surface<'static>> {
    let raw_window_handle = glass.window_handle().map_err(|error| anyhow!("{error}"))?.as_raw();
    let target = SurfaceTargetUnsafe::RawHandle { raw_display_handle: None, raw_window_handle };
    Ok(unsafe { instance.create_surface_unsafe(target) }?)
}

fn seen_through(backend: Backend, offered: &SurfaceCapabilities) -> bool {
    let modes = [CompositeAlphaMode::PreMultiplied, CompositeAlphaMode::Inherit];
    backend == Backend::Gl || modes.iter().any(|mode| offered.alpha_modes.contains(mode))
}

fn is_solid(glass: &Glass) -> bool {
    use HardwareBufferFormat::{R8G8B8A8_UNORM, R10G10B10A2_UNORM, R16G16B16A16_FLOAT};
    !matches!(glass.0.format(), R8G8B8A8_UNORM | R10G10B10A2_UNORM | R16G16B16A16_FLOAT)
}

fn wants_opengl() -> bool {
    let mut value = [0u8; libc::PROP_VALUE_MAX as usize];
    let length = unsafe { libc::__system_property_get(c"debug.yoru.graphics".as_ptr(), value.as_mut_ptr().cast()) };
    value.get(..length.max(0) as usize) == Some(b"gl")
}

fn context(glass: &Glass, pixels: (u32, u32), backends: Backends) -> Result<(WgpuContext, String)> {
    let instance = Instance::new(InstanceDescriptor {
        backends,
        flags: InstanceFlags::empty(),
        memory_budget_thresholds: MemoryBudgetThresholds::default(),
        backend_options: BackendOptions::default(),
        display: Some(Box::new(glass.clone())),
    });
    let surface = surface(&instance, glass)?;
    let context = WgpuContext::new(instance, &surface, &config(pixels), None)?;
    let offered = surface.get_capabilities(&context.adapter);
    let info = context.adapter.get_info();
    log::info!(
        "controls: backend {:?}, alpha {:?}, {} {:?}, driver {} {}, formats {:?}, present {:?}",
        info.backend,
        offered.alpha_modes,
        info.name,
        info.device_type,
        info.driver,
        info.driver_info,
        offered.formats,
        offered.present_modes,
    );
    if !seen_through(info.backend, &offered) {
        bail!("the film would not show through this surface");
    }
    Ok((context, format!("{:?}", info.backend)))
}

pub struct Opened {
    pub context: GpuContext,
    pub renderer: WgpuRenderer,
    pub words: String,
    pub solid: bool,
}

fn open_with(glass: &Glass, pixels: (u32, u32), backends: Backends) -> Result<Opened> {
    let (context, words) = context(glass, pixels, backends)?;
    let context: GpuContext = Rc::new(RefCell::new(Some(context)));
    let renderer = WgpuRenderer::new(context.clone(), glass, config(pixels), None)?;
    let solid = is_solid(glass);
    if solid {
        log::warn!("controls: {:?} hides the film, the whole layer fades instead", glass.0.format());
    }
    Ok(Opened { context, renderer, words, solid })
}

pub fn open(glass: &Glass, pixels: (u32, u32)) -> Result<Opened> {
    if wants_opengl() {
        return open_with(glass, pixels, Backends::GL);
    }
    open_with(glass, pixels, Backends::VULKAN).or_else(|error| {
        log::warn!("controls: no Vulkan, trying OpenGL: {error:#}");
        open_with(glass, pixels, Backends::GL)
    })
}
