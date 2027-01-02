use std::any::Any;
use std::ffi::c_void;

use anyhow::{Context as _, Error, Result, anyhow};
use gpui::PlatformSurfaceAttachment;
use raw_window_handle::RawDisplayHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory2, IDXGIFactory6,
    IDXGISwapChain2, IDXGISwapChain3,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{IUnknown, Interface};

const BUFFERS: u32 = 3;
const LONGEST_WAIT: u32 = 100;

pub type Device = ID3D11Device;
pub type Target = ID3D11RenderTargetView;
pub type View = ID3D11ShaderResourceView;

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

pub struct Content(IUnknown);

pub fn open(layer: &dyn PlatformSurfaceAttachment, _: Option<RawDisplayHandle>) -> Result<(Gpu, Chain, Content)> {
    let gpu = Gpu::open()?;
    let chain = Chain::new(&gpu, (16, 9))?;
    let content = Content(chain.chain.cast()?);
    attach(layer.platform_handle()?, &content)?;
    Ok((gpu, chain, content))
}

pub fn attach(handle: Box<dyn Any>, content: &Content) -> Result<()> {
    let visual: IDCompositionVisual =
        handle.downcast::<IUnknown>().map_err(|_| anyhow!("the window gave no video layer"))?.cast()?;
    unsafe { visual.SetContent(&content.0)? };
    Ok(())
}

pub fn decoding(device: &Device) -> *mut c_void {
    device.as_raw()
}

pub fn is_lost(gpu: &Gpu, error: &Error) -> bool {
    let code = error.downcast_ref::<windows::core::Error>().map(windows::core::Error::code);
    code == Some(DXGI_ERROR_DEVICE_REMOVED) || code == Some(DXGI_ERROR_DEVICE_RESET) || gpu.check().is_err()
}

fn strongest() -> Option<IDXGIAdapter> {
    let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }.ok()?;
    let card: IDXGIAdapter1 =
        unsafe { factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) }.ok()?;
    let drawn = unsafe { card.GetDesc1() }.ok()?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32;
    (drawn == 0).then(|| card.cast().ok())?
}

impl Gpu {
    pub fn check(&self) -> Result<()> {
        unsafe { self.device.GetDeviceRemovedReason()? };
        Ok(())
    }

    pub fn shared(&self) -> Device {
        self.device.clone()
    }

    pub fn open() -> Result<Self> {
        match strongest().map(|card| Self::on(Some(&card))) {
            Some(Ok(gpu)) => Ok(gpu),
            _ => Self::on(None),
        }
    }

    fn on(card: Option<&IDXGIAdapter>) -> Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                card,
                if card.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .context("opening the graphics card for video")?;
        let context: ID3D11DeviceContext = context.context("no graphics context")?;
        unsafe {
            let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        }
        Ok(Self { device: device.context("no graphics device")?, context })
    }
}

pub struct Chain {
    chain: IDXGISwapChain2,
    ready: HANDLE,
    size: (u32, u32),
    target: Option<ID3D11RenderTargetView>,
    bright: bool,
}

unsafe impl Send for Chain {}

impl Chain {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let size = (size.0.max(1), size.1.max(1));
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: BUFFERS,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        unsafe {
            let adapter = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let chain: IDXGISwapChain2 =
                factory.CreateSwapChainForComposition(&gpu.device, &description, None)?.cast()?;
            chain.SetMaximumFrameLatency(1)?;
            let ready = chain.GetFrameLatencyWaitableObject();
            Ok(Self { chain, ready, size, target: None, bright: false })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn wait(&mut self, _: &Gpu) -> bool {
        unsafe { WaitForSingleObject(self.ready, LONGEST_WAIT) == WAIT_OBJECT_0 }
    }

    pub fn resize(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<()> {
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        self.remake(gpu, size, DXGI_FORMAT_UNKNOWN)
    }

    fn remake(&mut self, gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT) -> Result<()> {
        self.target = None;
        unsafe {
            gpu.context.ClearState();
            gpu.context.Flush();
            self.chain.ResizeBuffers(
                0,
                size.0,
                size.1,
                format,
                DXGI_SWAP_CHAIN_FLAG(DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0),
            )?;
        }
        self.size = size;
        Ok(())
    }

    pub fn set_bright(&mut self, gpu: &Gpu, bright: bool) -> Result<()> {
        if bright == self.bright {
            return Ok(());
        }
        let (format, space) = if bright {
            (DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
        } else {
            (DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709)
        };
        self.remake(gpu, self.size, format)?;
        unsafe { self.chain.cast::<IDXGISwapChain3>()?.SetColorSpace1(space)? };
        self.bright = bright;
        Ok(())
    }

    pub fn target(&mut self, gpu: &Gpu) -> Result<Option<Target>> {
        if let Some(target) = &self.target {
            return Ok(Some(target.clone()));
        }
        let mut target = None;
        unsafe {
            let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            gpu.device.CreateRenderTargetView(&buffer, None, Some(&mut target))?;
        }
        let target = target.context("no picture to draw into")?;
        self.target = Some(target.clone());
        Ok(Some(target))
    }

    pub fn show(&mut self, _: &Gpu) -> Result<()> {
        unsafe { self.chain.Present(1, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }
}

impl Drop for Chain {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ready);
        }
    }
}

pub fn blacken(gpu: &Gpu, target: &ID3D11RenderTargetView) {
    unsafe { gpu.context.ClearRenderTargetView(target, &[0., 0., 0., 1.]) };
}
