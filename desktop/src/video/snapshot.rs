use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11DeviceContext,
    ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

use super::clipboard::copy;
use super::gpu::Gpu;
use super::snapshot_file::{Area, Snapshot, fits, lay_over, moved, save};
pub use super::snapshot_file::{Saved, full_size, name};

const LOOK_AGAIN: Duration = Duration::from_millis(2);
const LOOKS: usize = 1000;

pub struct Titles<'a> {
    pub film: Area,
    pub area: Area,
    pub any_size: bool,
    pub draw: &'a dyn Fn(&ID3D11RenderTargetView, Area),
}

struct Copied {
    texture: ID3D11Texture2D,
    size: (u32, u32),
}

pub struct Pending {
    context: ID3D11DeviceContext,
    film: Copied,
    titles: Option<[Copied; 2]>,
}

fn canvas(gpu: &Gpu, size: (u32, u32), staging: bool) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: if staging { 0 } else { D3D11_BIND_RENDER_TARGET.0 as u32 },
        CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        ..Default::default()
    };
    let mut texture = None;
    unsafe { gpu.device.CreateTexture2D(&description, None, Some(&mut texture))? };
    texture.context("no memory for the screenshot")
}

fn drawn(gpu: &Gpu, size: (u32, u32), draw: impl FnOnce(&ID3D11RenderTargetView)) -> Result<Copied> {
    let (picture, texture) = (canvas(gpu, size, false)?, canvas(gpu, size, true)?);
    let mut target = None;
    unsafe { gpu.device.CreateRenderTargetView(&picture, None, Some(&mut target))? };
    draw(&target.context("no memory for the screenshot")?);
    unsafe { gpu.context.CopyResource(&texture, &picture) };
    Ok(Copied { texture, size })
}

pub fn start(
    gpu: &Gpu,
    size: (u32, u32),
    film: impl FnOnce(&ID3D11RenderTargetView, (u32, u32)),
    titles: Option<Titles>,
) -> Result<Pending> {
    ensure!(fits(size), "no picture is shown yet");
    let own = titles.as_ref().map(|titles| (titles.film.2.round() as u32, titles.film.3.round() as u32));
    let direct = titles.as_ref().is_some_and(|titles| titles.any_size) || own == Some(size);
    let picture = drawn(gpu, size, |target| {
        film(target, size);
        if let Some(titles) = titles.as_ref().filter(|_| direct) {
            (titles.draw)(target, moved(titles.area, titles.film, size));
        }
    })?;
    let over = |titles: &Titles, own: (u32, u32), shade: f32| {
        drawn(gpu, own, |target| {
            unsafe { gpu.context.ClearRenderTargetView(target, &[shade, shade, shade, 1.]) };
            (titles.draw)(target, moved(titles.area, titles.film, own));
        })
    };
    let titles = match (titles, own) {
        (Some(titles), Some(own)) if !direct && fits(own) => Some([over(&titles, own, 0.)?, over(&titles, own, 1.)?]),
        _ => None,
    };
    unsafe { gpu.context.Flush() };
    Ok(Pending { context: gpu.context.clone(), film: picture, titles })
}

impl Pending {
    fn read(&self, from: &Copied) -> Result<Vec<u8>> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut looks = 0;
        loop {
            let flag = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match unsafe { self.context.Map(&from.texture, 0, D3D11_MAP_READ, flag, Some(&mut mapped)) } {
                Ok(()) => break,
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING && looks < LOOKS => looks += 1,
                Err(error) => return Err(error.into()),
            }
            std::thread::sleep(LOOK_AGAIN);
        }
        let (width, height) = (from.size.0 as usize, from.size.1 as usize);
        let mut pixels = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let row = unsafe {
                std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize), width * 4)
            };
            pixels.extend(row.as_chunks::<4>().0.iter().flat_map(|[blue, green, red, _]| [*red, *green, *blue]));
        }
        unsafe { self.context.Unmap(&from.texture, 0) };
        Ok(pixels)
    }

    pub fn finish(self) -> Result<Snapshot> {
        let mut pixels = self.read(&self.film)?;
        if let Some([black, white]) = &self.titles {
            let (on_black, on_white) = (self.read(black)?, self.read(white)?);
            lay_over(&mut pixels, self.film.size, &on_black, &on_white, black.size);
        }
        Ok(Snapshot { width: self.film.size.0, height: self.film.size.1, pixels })
    }
}

pub fn keep(snapshot: &Snapshot, folder: &Path, name: &str) -> Result<Saved> {
    save(snapshot, folder, name, copy)
}
