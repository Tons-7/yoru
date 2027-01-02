use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_FENCE_FLAG_SHARED,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    ID3D11CommandList, ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, DXGI_SHARED_RESOURCE_READ,
    DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter3, IDXGIDevice, IDXGIResource1,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

use super::super::gpu::Gpu;

const SLICE: u32 = 50;
const SLICES: u32 = 200;

pub struct Canvas {
    pub texture: ID3D11Texture2D,
    pub view: ID3D11ShaderResourceView,
    pub target: ID3D11RenderTargetView,
    pub handle: HANDLE,
}

unsafe impl Send for Canvas {}
unsafe impl Sync for Canvas {}

impl Canvas {
    pub fn new(gpu: &Gpu, size: (u32, u32), deep: bool) -> Result<Self> {
        let about = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: if deep { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET | D3D11_BIND_UNORDERED_ACCESS).0 as u32,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32,
            ..Default::default()
        };
        let (mut texture, mut view, mut target) = (None, None, None);
        let access = (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0;
        unsafe {
            gpu.device.CreateTexture2D(&about, None, Some(&mut texture))?;
            let texture = texture.context("no picture memory")?;
            gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            let handle = texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, access, PCWSTR::null())?;
            Ok(Self { texture, view: view.context("no view")?, target: target.context("no target")?, handle })
        }
    }

    pub fn copy_from(&self, gpu: &Gpu, other: &Self) {
        unsafe { gpu.context.CopyResource(&self.texture, &other.texture) };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub struct Fence {
    fence: ID3D11Fence,
    context: ID3D11DeviceContext4,
    event: HANDLE,
    pub handle: HANDLE,
}

unsafe impl Send for Fence {}
unsafe impl Sync for Fence {}

impl Fence {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let context = gpu.context.cast()?;
        let mut fence: Option<ID3D11Fence> = None;
        unsafe {
            gpu.device.cast::<ID3D11Device5>()?.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)?;
            let fence = fence.context("no fence")?;
            let handle = fence.CreateSharedHandle(None, GENERIC_ALL.0, PCWSTR::null())?;
            let event = CreateEventW(None, false, false, None).inspect_err(|_| {
                let _ = CloseHandle(handle);
            })?;
            Ok(Self { fence, context, event, handle })
        }
    }

    pub fn mark(&self, value: u64) -> Result<()> {
        unsafe {
            self.context.Signal(&self.fence, value)?;
            self.context.Flush();
        }
        Ok(())
    }

    pub fn order_after(&self, value: u64) {
        unsafe {
            let _ = self.context.Wait(&self.fence, value);
        }
    }

    pub fn reached(&self) -> u64 {
        unsafe { self.fence.GetCompletedValue() }
    }

    pub fn wait(&self, value: u64, stopped: impl Fn() -> bool) -> Result<bool> {
        for _ in 0..SLICES {
            let reached = self.reached();
            if reached == u64::MAX {
                bail!("the graphics card was reset");
            }
            if reached >= value {
                return Ok(true);
            }
            if stopped() {
                return Ok(false);
            }
            unsafe {
                self.fence.SetEventOnCompletion(value, self.event)?;
                WaitForSingleObject(self.event, SLICE);
            }
        }
        bail!("the graphics card didn't answer in time")
    }
}

impl Drop for Fence {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
            let _ = CloseHandle(self.event);
        }
    }
}

pub struct Pen {
    pub gpu: Gpu,
    screen: Gpu,
}

impl Pen {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let mut context = None;
        unsafe { gpu.device.CreateDeferredContext(0, Some(&mut context))? };
        let context = context.context("no second drawing context")?;
        let screen = Gpu { device: gpu.device.clone(), context: gpu.context.clone() };
        Ok(Self { gpu: Gpu { device: gpu.device.clone(), context }, screen })
    }

    pub fn draw<T>(&self, draw: impl FnOnce(&Gpu) -> Result<T>) -> Result<T> {
        let drawn = draw(&self.gpu);
        let mut list: Option<ID3D11CommandList> = None;
        unsafe { self.gpu.context.FinishCommandList(false, Some(&mut list))? };
        let drawn = drawn?;
        unsafe { self.screen.context.ExecuteCommandList(&list.context("nothing was drawn")?, true) };
        Ok(drawn)
    }
}

pub fn card(gpu: &Gpu) -> Result<(String, String)> {
    let about = unsafe { gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    let name = String::from_utf16_lossy(&about.Description).trim_end_matches('\0').to_string();
    Ok((name, format!("{:04x}:{:04x}", about.VendorId, about.DeviceId)))
}

pub fn memory(gpu: &Gpu) -> Option<(u64, u64)> {
    let mut about = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe {
        let adapter: IDXGIAdapter3 = gpu.device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?.cast().ok()?;
        adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut about).ok()?;
    }
    Some((about.CurrentUsage, about.Budget))
}

pub fn is_lost(gpu: &Gpu) -> bool {
    unsafe { gpu.device.GetDeviceRemovedReason() }.is_err()
}
