use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Result, anyhow};
use gpui::{DevicePixels, size};
use gpui_renderer_wgpu::wgpu::{
    BackendOptions, Backends, CompositeAlphaMode, Instance, InstanceDescriptor, InstanceFlags, MemoryBudgetThresholds,
    PresentMode, Surface, SurfaceCapabilities, SurfaceTargetUnsafe,
};
use gpui_renderer_wgpu::{GpuContext, WgpuContext, WgpuRenderer, WgpuSurfaceConfig};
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

fn seen_through(offered: &SurfaceCapabilities) -> Option<CompositeAlphaMode> {
    [CompositeAlphaMode::PreMultiplied, CompositeAlphaMode::Inherit]
        .into_iter()
        .find(|mode| offered.alpha_modes.contains(mode))
        .or_else(|| offered.alpha_modes.first().copied())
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
    let alpha = seen_through(&offered);
    log::info!(
        "controls: backend {:?}, alpha {:?} of {:?}, {} {:?}, driver {} {}, formats {:?}, present {:?}",
        info.backend,
        alpha,
        offered.alpha_modes,
        info.name,
        info.device_type,
        info.driver,
        info.driver_info,
        offered.formats,
        offered.present_modes,
    );
    let mut words = format!("{:?}", info.backend);
    if !matches!(alpha, Some(CompositeAlphaMode::PreMultiplied | CompositeAlphaMode::Inherit)) {
        log::warn!("controls: this surface is opaque, the film below it will not show");
        words += " opaque";
    }
    Ok((context, words))
}

pub fn open(glass: &Glass, pixels: (u32, u32)) -> Result<(GpuContext, WgpuRenderer, String)> {
    let (context, words) = context(glass, pixels, Backends::VULKAN).or_else(|error| {
        log::warn!("controls: no Vulkan, trying OpenGL: {error:#}");
        context(glass, pixels, Backends::GL)
    })?;
    let context: GpuContext = Rc::new(RefCell::new(Some(context)));
    let renderer = WgpuRenderer::new(context.clone(), glass, config(pixels), None)?;
    Ok((context, renderer, words))
}
