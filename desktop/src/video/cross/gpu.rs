use std::any::Any;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Error, Result, anyhow, bail};
use gpui::PlatformSurfaceAttachment;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, RawDisplayHandle};
use wgpu::{
    CurrentSurfaceTexture, SurfaceCapabilities, SurfaceColorSpace, SurfaceColorSpaces, SurfaceTargetUnsafe,
    TextureFormat, TextureUsages,
};

use super::sharp::guarded;

const PLAIN: [TextureFormat; 2] = [TextureFormat::Bgra8Unorm, TextureFormat::Rgba8Unorm];
pub const LINEAR: TextureFormat = TextureFormat::Rgba16Float;
pub const DEEP: TextureFormat = TextureFormat::Rgb10a2Unorm;
const BRIGHT: (TextureFormat, SurfaceColorSpace) = if cfg!(target_os = "macos") {
    (LINEAR, SurfaceColorSpace::ExtendedSrgbLinear)
} else {
    (DEEP, SurfaceColorSpace::Bt2100Pq)
};
const LONGEST_READ: Duration = Duration::from_secs(5);
#[cfg(windows)]
const LONGEST_WAIT: u32 = 100;
const NVIDIA: u32 = 0x10de;

pub type Device = Gpu;
pub type View = wgpu::TextureView;

#[derive(Clone)]
pub struct Target {
    pub view: wgpu::TextureView,
    pub format: TextureFormat,
    pub size: (u32, u32),
}

#[derive(Default)]
struct Health {
    lost: OnceLock<String>,
    refused: Mutex<Option<String>>,
}

#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub name: Arc<str>,
    health: Arc<Health>,
}

pub struct Content(());

fn layer_of(layer: &dyn PlatformSurfaceAttachment, display: Option<RawDisplayHandle>) -> Result<SurfaceTargetUnsafe> {
    let handle = layer.platform_handle()?;
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
        use windows::core::{IUnknown, Interface};
        let _ = display;
        let visual: IDCompositionVisual =
            handle.downcast::<IUnknown>().map_err(|_| anyhow!("the window gave no video layer"))?.cast()?;
        Ok(SurfaceTargetUnsafe::CompositionVisual(visual.into_raw()))
    }
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{AppKitWindowHandle, RawWindowHandle};
        let view = handle.downcast::<usize>().map_err(|_| anyhow!("the window gave no video layer"))?;
        let view = NonNull::new(*view as *mut c_void).context("the video layer is empty")?;
        let raw_window_handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(view));
        Ok(SurfaceTargetUnsafe::RawHandle { raw_display_handle: display, raw_window_handle })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let window = handle
            .downcast::<raw_window_handle::RawWindowHandle>()
            .map_err(|_| anyhow!("the window gave no video layer"))?;
        Ok(SurfaceTargetUnsafe::RawHandle { raw_display_handle: display, raw_window_handle: *window })
    }
}

#[derive(Debug)]
struct Display(RawDisplayHandle);

unsafe impl Send for Display {}
unsafe impl Sync for Display {}

impl HasDisplayHandle for Display {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(self.0) })
    }
}

fn instance(display: Option<RawDisplayHandle>) -> wgpu::Instance {
    let mut about = wgpu::InstanceDescriptor::new_without_display_handle();
    about.display = display.map(|display| Box::new(Display(display)) as _);
    about.backends = if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::PRIMARY | wgpu::Backends::GL };
    about.backend_options.dx12.latency_waitable_object = wgpu::Dx12UseFrameLatencyWaitableObject::DontWait;
    wgpu::Instance::new(about)
}

#[cfg(windows)]
fn wait_for_room(surface: &wgpu::Surface<'static>) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::WaitForSingleObject;
    unsafe {
        let Some(surface) = surface.as_hal::<wgpu::hal::api::Dx12>() else { return };
        if let Some(room) = surface.waitable_handle() {
            WaitForSingleObject(HANDLE(room.0), LONGEST_WAIT);
        }
    }
}

pub fn open(layer: &dyn PlatformSurfaceAttachment, display: Option<RawDisplayHandle>) -> Result<(Gpu, Chain, Content)> {
    let instance = instance(display);
    let surface = unsafe { instance.create_surface_unsafe(layer_of(layer, display)?) }?;
    let (gpu, adapter) = Gpu::on(&instance, Some(&surface))?;
    let chain = Chain::new(&gpu, &adapter, surface, (16, 9))?;
    Ok((gpu, chain, Content(())))
}

pub fn attach(_: Box<dyn Any>, _: &Content) -> Result<()> {
    Ok(())
}

pub fn decoding(_: &Device) -> *mut c_void {
    NonNull::dangling().as_ptr()
}

pub fn is_lost(gpu: &Gpu, _: &Error) -> bool {
    gpu.is_lost()
}

pub fn bytes_of<T: Copy>(value: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(value.as_ptr().cast(), size_of_val(value)) }
}

pub fn blacken(gpu: &Gpu, target: &Target) {
    let mut orders = gpu.orders();
    drop(paint(&mut orders, &target.view, wgpu::LoadOp::Clear(wgpu::Color::BLACK)));
    gpu.queue.submit([orders.finish()]);
}

pub fn paint<'a>(
    orders: &'a mut wgpu::CommandEncoder,
    view: &View,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    orders.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    })
}

fn real_card(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'static>>) -> Option<wgpu::Adapter> {
    let all = futures::executor::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    all.into_iter().find(|card| {
        let real = card.get_info().device_type != wgpu::DeviceType::Cpu;
        real && surface.is_none_or(|surface| card.is_surface_supported(surface))
    })
}

impl Gpu {
    fn on(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'static>>) -> Result<(Self, wgpu::Adapter)> {
        let wanted = wgpu::RequestAdapterOptions { compatible_surface: surface, ..Default::default() };
        let adapter = futures::executor::block_on(instance.request_adapter(&wanted))
            .context("no graphics card can show video here")?;
        let drawn = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        let adapter = if drawn { real_card(instance, surface).unwrap_or(adapter) } else { adapter };
        let useful = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::SHADER_F16
            | wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let card = adapter.get_info();
        let tensor_cores = card.vendor == NVIDIA && card.backend == wgpu::Backend::Vulkan;
        let (extra, experimental_features) = if tensor_cores {
            (wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX, unsafe { wgpu::ExperimentalFeatures::enabled() })
        } else {
            Default::default()
        };
        let about = wgpu::DeviceDescriptor {
            label: Some("yoru video"),
            required_features: adapter.features() & (useful | extra),
            required_limits: adapter.limits(),
            experimental_features,
            ..Default::default()
        };
        let (device, queue) = futures::executor::block_on(adapter.request_device(&about))
            .context("opening the graphics card for video")?;
        let health = Arc::new(Health::default());
        device.set_device_lost_callback({
            let health = health.clone();
            move |_, why| {
                let _ = health.lost.set(why);
            }
        });
        device.on_uncaptured_error(Arc::new({
            let health = health.clone();
            move |error: wgpu::Error| {
                eprintln!("the graphics card refused an order: {error}");
                let mut refused = health.refused.lock().unwrap_or_else(PoisonError::into_inner);
                refused.get_or_insert_with(|| error.to_string());
            }
        }));
        let name = card.name.into();
        Ok((Self { device, queue, instance: instance.clone(), adapter: adapter.clone(), name, health }, adapter))
    }

    pub fn is_lost(&self) -> bool {
        self.health.lost.get().is_some()
    }

    #[cfg(test)]
    pub fn open() -> Result<Self> {
        Ok(Self::on(&instance(None), None)?.0)
    }

    pub fn shared(&self) -> Device {
        self.clone()
    }

    pub fn check(&self) -> Result<()> {
        if let Some(why) = self.health.lost.get() {
            bail!("the graphics card was reset: {why}");
        }
        match self.health.refused.lock().unwrap_or_else(PoisonError::into_inner).take() {
            Some(why) => bail!("the graphics card refused an order: {why}"),
            None => Ok(()),
        }
    }

    pub fn poll(&self, how: wgpu::PollType) -> Result<()> {
        if let Some(why) = self.health.lost.get() {
            bail!("the graphics card was reset: {why}");
        }
        match catch_unwind(AssertUnwindSafe(|| self.device.poll(how))) {
            Ok(polled) => Ok(polled.map(drop)?),
            Err(_) => {
                let _ = self.health.lost.set("it stopped answering".into());
                bail!("the graphics card was reset")
            }
        }
    }

    pub fn can(&self, feature: wgpu::Features) -> bool {
        self.device.features().contains(feature)
    }

    pub fn orders(&self) -> wgpu::CommandEncoder {
        self.device.create_command_encoder(&Default::default())
    }

    pub fn code(&self, source: &str) -> wgpu::ShaderModule {
        let source = wgpu::ShaderSource::Wgsl(source.into());
        self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source })
    }

    pub fn drawing(
        &self,
        code: &wgpu::ShaderModule,
        (corner, color): (&str, &str),
        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        format: TextureFormat,
        blend: Option<wgpu::BlendState>,
    ) -> wgpu::RenderPipeline {
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(color),
            layout: None,
            vertex: wgpu::VertexState {
                module: code,
                entry_point: Some(corner),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: code,
                entry_point: Some(color),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    pub fn computing(&self, code: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: None,
            module: code,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    pub fn bind(&self, layout: &wgpu::BindGroupLayout, given: &[(u32, wgpu::BindingResource<'_>)]) -> wgpu::BindGroup {
        let entries: Vec<_> = given
            .iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
    }

    pub fn sampler(&self, filter: wgpu::FilterMode) -> wgpu::Sampler {
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: filter,
            min_filter: filter,
            ..Default::default()
        })
    }

    pub fn buffer(&self, size: usize, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let size = (size as u64).next_multiple_of(16);
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn write<T: Copy>(&self, buffer: &wgpu::Buffer, value: &[T]) {
        self.queue.write_buffer(buffer, 0, bytes_of(value));
    }

    pub fn texture(&self, size: (u32, u32), format: TextureFormat, usage: TextureUsages) -> Result<wgpu::Texture> {
        let most = self.device.limits().max_texture_dimension_2d;
        if size.0 == 0 || size.1 == 0 || size.0 > most || size.1 > most {
            bail!("the graphics card can't hold a picture of {}x{}", size.0, size.1);
        }
        Ok(self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            texture_binding_view_dimension: None,
            view_formats: &[],
        }))
    }

    pub fn target(&self, size: (u32, u32), format: TextureFormat) -> Result<Target> {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
        let view = self.texture(size, format, usage)?.create_view(&Default::default());
        Ok(Target { view, format, size })
    }

    pub fn fill(&self, texture: &wgpu::Texture, rows: &[u8], stride: u32) {
        self.queue.write_texture(
            texture.as_image_copy(),
            rows,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
            texture.size(),
        );
    }

    pub fn start_read(&self, texture: &wgpu::Texture) -> Result<Reading> {
        let (width, height) = (texture.width(), texture.height());
        let each = texture.format().block_copy_size(None).context("this picture can't be read back")?;
        let row = width * each;
        let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut orders = self.orders();
        orders.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
            },
            texture.size(),
        );
        self.queue.submit([orders.finish()]);
        Ok(Reading { gpu: self.clone(), buffer, row: row as usize, stride: stride as usize })
    }
}

pub struct Reading {
    gpu: Gpu,
    buffer: wgpu::Buffer,
    row: usize,
    stride: usize,
}

impl Reading {
    pub fn finish(self) -> Result<Vec<u8>> {
        let (tell, done) = channel();
        self.buffer.map_async(wgpu::MapMode::Read, .., move |read| {
            let _ = tell.send(read);
        });
        self.gpu.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(LONGEST_READ) })?;
        done.recv_timeout(LONGEST_READ).map_err(|_| anyhow!("the picture didn't arrive"))??;
        let held = self.buffer.get_mapped_range(..)?;
        Ok(held.chunks(self.stride).flat_map(|row| &row[..self.row]).copied().collect())
    }
}

pub struct Chain {
    adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    about: wgpu::SurfaceConfiguration,
    plain: (TextureFormat, SurfaceColorSpace),
    held: Option<(wgpu::SurfaceTexture, Target)>,
}

fn offers(can: &SurfaceCapabilities, (format, space): (TextureFormat, SurfaceColorSpace)) -> bool {
    can.color_spaces(format).contains(match space {
        SurfaceColorSpace::Bt2100Pq => SurfaceColorSpaces::BT2100_PQ,
        _ => SurfaceColorSpaces::EXTENDED_SRGB_LINEAR,
    })
}

#[cfg(target_os = "macos")]
fn at_once<T>(work: impl FnOnce() -> T) -> T {
    use objc2::runtime::Bool;
    use objc2::{class, msg_send};
    let changes = class!(CATransaction);
    unsafe {
        let _: () = msg_send![changes, begin];
        let _: () = msg_send![changes, setDisableActions: Bool::YES];
    }
    let done = work();
    unsafe {
        let _: () = msg_send![changes, commit];
        let _: () = msg_send![changes, flush];
    }
    done
}

#[cfg(not(target_os = "macos"))]
fn at_once<T>(work: impl FnOnce() -> T) -> T {
    work()
}

fn paced(can: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    if cfg!(target_os = "linux") && can.contains(&wgpu::PresentMode::Mailbox) {
        wgpu::PresentMode::Mailbox
    } else {
        wgpu::PresentMode::Fifo
    }
}

impl Chain {
    fn new(gpu: &Gpu, adapter: &wgpu::Adapter, surface: wgpu::Surface<'static>, size: (u32, u32)) -> Result<Self> {
        let can = surface.get_capabilities(adapter);
        let format = PLAIN.into_iter().find(|format| can.formats.contains(format));
        let about = wgpu::SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format: format.context("this screen takes no picture Yoru can draw")?,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.0,
            height: size.1,
            present_mode: paced(&can.present_modes),
            desired_maximum_frame_latency: if cfg!(windows) { 1 } else { 2 },
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
        };
        surface.configure(&gpu.device, &about);
        gpu.check()?;
        let plain = (about.format, about.color_space);
        Ok(Self { adapter: adapter.clone(), surface, about, plain, held: None })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.about.width, self.about.height)
    }

    fn is_bright(&self) -> bool {
        self.about.format == BRIGHT.0
    }

    fn lay(&mut self, gpu: &Gpu) {
        if self.is_bright() {
            let laid = guarded(gpu, "showing HDR", || {
                self.surface.configure(&gpu.device, &self.about);
                Ok(())
            });
            let Err(why) = laid else { return };
            eprintln!("showing this film without HDR: {why:#}");
            (self.about.format, self.about.color_space) = self.plain;
        }
        self.surface.configure(&gpu.device, &self.about);
    }

    fn hold(&mut self, gpu: &Gpu) -> bool {
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(page) | CurrentSurfaceTexture::Suboptimal(page) => {
                    let view = page.texture.create_view(&Default::default());
                    let target = Target { view, format: self.about.format, size: self.size() };
                    self.held = Some((page, target));
                    return true;
                }
                CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => self.lay(gpu),
                _ => return false,
            }
        }
        false
    }

    pub fn wait(&mut self, gpu: &Gpu) -> bool {
        #[cfg(windows)]
        {
            let _ = gpu;
            wait_for_room(&self.surface);
            true
        }
        #[cfg(not(windows))]
        {
            self.held.is_some() || self.hold(gpu)
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<()> {
        if size == self.size() || size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        self.held = None;
        (self.about.width, self.about.height) = size;
        self.lay(gpu);
        gpu.check()
    }

    pub fn set_bright(&mut self, gpu: &Gpu, bright: bool) -> Result<()> {
        if bright == self.is_bright() || bright && !offers(&self.surface.get_capabilities(&self.adapter), BRIGHT) {
            return Ok(());
        }
        self.held = None;
        (self.about.format, self.about.color_space) = if bright { BRIGHT } else { self.plain };
        at_once(|| self.lay(gpu));
        gpu.check()
    }

    pub fn target(&mut self, gpu: &Gpu) -> Result<Option<Target>> {
        if self.held.is_none() && !self.hold(gpu) {
            gpu.check()?;
            return Ok(None);
        }
        Ok(self.held.as_ref().map(|(_, target)| target.clone()))
    }

    pub fn show(&mut self, gpu: &Gpu) -> Result<()> {
        if let Some((page, _)) = self.held.take() {
            gpu.queue.present(page);
        }
        gpu.check()
    }
}

#[cfg(test)]
mod tests {
    use wgpu::SurfaceFormatCapabilities;

    use super::*;

    #[test]
    fn hdr_is_used_only_where_the_window_offers_it() {
        let can = |about: &[(TextureFormat, SurfaceColorSpaces)]| SurfaceCapabilities {
            format_capabilities: about
                .iter()
                .map(|(format, color_spaces)| SurfaceFormatCapabilities {
                    format: *format,
                    color_spaces: *color_spaces,
                })
                .collect(),
            ..Default::default()
        };
        let plain = (TextureFormat::Bgra8Unorm, SurfaceColorSpaces::SRGB);
        let (linear, pq) = ((LINEAR, SurfaceColorSpace::ExtendedSrgbLinear), (DEEP, SurfaceColorSpace::Bt2100Pq));
        let mac = can(&[plain, (LINEAR, SurfaceColorSpaces::EXTENDED_SRGB_LINEAR | SurfaceColorSpaces::DISPLAY_P3)]);
        let linux = can(&[plain, (DEEP, SurfaceColorSpaces::SRGB), (DEEP, SurfaceColorSpaces::BT2100_PQ)]);
        assert!(offers(&mac, linear) && !offers(&mac, pq));
        assert!(offers(&linux, pq) && !offers(&linux, linear));
        for poor in [can(&[]), can(&[plain]), can(&[plain, (DEEP, SurfaceColorSpaces::SRGB)])] {
            assert!(!offers(&poor, linear) && !offers(&poor, pq));
        }
        assert!(offers(if cfg!(target_os = "macos") { &mac } else { &linux }, BRIGHT));
    }

    #[cfg(windows)]
    mod unseen {
        use windows::Win32::Graphics::DirectComposition::{
            DCompositionCreateDevice, IDCompositionDevice, IDCompositionVisual,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
        };
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;
        use windows::core::Interface;

        use super::super::super::film::{Bright, Film};
        use super::super::super::film_cases::cases;
        use super::super::super::flow::{Kept, Shot};
        use super::*;

        fn layer() -> Result<(Gpu, Chain, IDCompositionDevice, IDCompositionVisual)> {
            let instance = instance(None);
            let device: IDCompositionDevice = unsafe { DCompositionCreateDevice(None::<&IDXGIDevice>) }?;
            let visual = unsafe { device.CreateVisual() }?;
            let target = SurfaceTargetUnsafe::CompositionVisual(visual.clone().into_raw());
            let surface = unsafe { instance.create_surface_unsafe(target) }?;
            let (gpu, adapter) = Gpu::on(&instance, Some(&surface))?;
            let chain = Chain::new(&gpu, &adapter, surface, (16, 9))?;
            Ok((gpu, chain, device, visual))
        }

        fn real(chain: &Chain) -> (DXGI_FORMAT, (u32, u32)) {
            let surface = unsafe { chain.surface.as_hal::<wgpu::hal::api::Dx12>() }.unwrap();
            let about = unsafe { surface.swap_chain().unwrap().GetDesc1() }.unwrap();
            (about.Format, (about.Width, about.Height))
        }

        #[test]
        fn a_film_goes_to_hdr_and_back_while_it_plays() {
            let Ok((gpu, mut chain, _device, _visual)) = layer() else { return };
            let case = cases().into_iter().find(|case| case.name == "film-hdr10-on-hdr").unwrap();
            let mut film = Film::new(&gpu).unwrap();
            film.load(&gpu, &Shot::new(Kept::Planes(Default::default()), case.look(&case.frames[0]))).unwrap();
            let bright = Some(Bright { white: 203., peak: 812. });
            let brighter = Some(Bright { white: 240., peak: 1000. });
            let steps = [
                (None, (320, 180)),
                (bright, (320, 180)),
                (bright, (500, 300)),
                (brighter, (500, 300)),
                (None, (500, 300)),
                (None, (200, 100)),
                (bright, (640, 360)),
                (None, (320, 180)),
                (bright, (320, 180)),
            ];
            for (screen, size) in steps {
                film.set_screen(&gpu, screen);
                for _ in 0..3 {
                    chain.wait(&gpu);
                    chain.resize(&gpu, size).unwrap();
                    chain.set_bright(&gpu, film.is_bright()).unwrap();
                    let target = chain.target(&gpu).unwrap().unwrap();
                    let paper = film.paper(&gpu, &target, size).unwrap();
                    film.draw(&gpu, &paper, size);
                    film.finish(&gpu, &target);
                    chain.show(&gpu).unwrap();
                    assert_eq!(film.is_bright(), screen.is_some());
                    let format =
                        if screen.is_some() { DXGI_FORMAT_R10G10B10A2_UNORM } else { DXGI_FORMAT_B8G8R8A8_UNORM };
                    assert_eq!((real(&chain), target.size), ((format, size), size));
                }
            }
        }

        #[test]
        fn a_window_that_breaks_its_promise_of_hdr_goes_on_plain() {
            let Ok((gpu, mut chain, _device, _visual)) = layer() else { return };
            chain.set_bright(&gpu, true).unwrap();
            assert!(chain.is_bright());
            chain.about.color_space = SurfaceColorSpace::Bt2100Hlg;
            chain.resize(&gpu, (300, 200)).unwrap();
            assert!(!chain.is_bright());
            assert_eq!(real(&chain), (DXGI_FORMAT_B8G8R8A8_UNORM, (300, 200)));
            let target = chain.target(&gpu).unwrap().unwrap();
            assert_eq!(target.format, chain.plain.0);
            blacken(&gpu, &target);
            chain.show(&gpu).unwrap();
        }
    }
}
