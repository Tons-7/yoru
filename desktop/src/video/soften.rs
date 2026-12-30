use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RENDER_TARGET_VIEW_DESC_0, D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_SAMPLER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_TEX2D_RTV, D3D11_TEX2D_SRV,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
    ID3D11Buffer, ID3D11Device, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::Interface;

use super::av::Look;
use super::film::{Film, constants};
use super::flow::{Kept, Shot};
use super::gpu::Gpu;
use super::shade::made;
use super::smooth::Pen;
pub use super::soften_judge::Status;
use super::soften_judge::{CELLS, Eye, Grid, Hands, Recipe, SIDE, cell, plane_size};

const LOOKS: u32 = 1000;
const LOOK_AGAIN: Duration = Duration::from_micros(300);

pub struct Card {
    texture: ID3D11Texture2D,
    views: [ID3D11ShaderResourceView; 2],
    targets: [ID3D11RenderTargetView; 2],
    size: (u32, u32),
    format: DXGI_FORMAT,
}

fn texture(
    gpu: &Gpu,
    size: (u32, u32),
    format: DXGI_FORMAT,
    usage: (windows::Win32::Graphics::Direct3D11::D3D11_USAGE, i32, i32),
) -> Result<ID3D11Texture2D> {
    let about = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage.0,
        BindFlags: usage.1 as u32,
        CPUAccessFlags: usage.2 as u32,
        ..Default::default()
    };
    let mut made = None;
    unsafe { gpu.device.CreateTexture2D(&about, None, Some(&mut made))? };
    made.context("no picture memory")
}

impl Card {
    fn new(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT) -> Result<Self> {
        let bind = (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0;
        let texture = texture(gpu, size, format, (D3D11_USAGE_DEFAULT, bind, 0))?;
        let planes = match format {
            DXGI_FORMAT_NV12 => [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM],
            DXGI_FORMAT_P010 => [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM],
            _ => bail!("the graphics card gave an unknown picture format"),
        };
        let view = |format| -> Result<ID3D11ShaderResourceView> {
            let about = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
                },
            };
            let mut view = None;
            unsafe { gpu.device.CreateShaderResourceView(&texture, Some(&about), Some(&mut view))? };
            view.context("no picture view")
        };
        let target = |format| -> Result<ID3D11RenderTargetView> {
            let about = D3D11_RENDER_TARGET_VIEW_DESC {
                Format: format,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } },
            };
            let mut target = None;
            unsafe { gpu.device.CreateRenderTargetView(&texture, Some(&about), Some(&mut target))? };
            target.context("no picture target")
        };
        let views = [view(planes[0])?, view(planes[1])?];
        let targets = [target(planes[0])?, target(planes[1])?];
        Ok(Self { texture, views, targets, size, format })
    }
}

fn mix_plane<const BYTES: usize>(rows: [&[u8]; 2], share: u32, into: &mut Vec<u8>) {
    let value = |bytes: &[u8; BYTES]| bytes.iter().rev().fold(0u32, |sum, byte| (sum << 8) | *byte as u32);
    let (old, new) = (rows[0].as_chunks::<BYTES>().0, rows[1].as_chunks::<BYTES>().0);
    for (old, new) in old.iter().zip(new) {
        let mixed = (value(old) * (256 - share) + value(new) * share + 128) >> 8;
        into.extend_from_slice(&mixed.to_le_bytes()[..BYTES]);
    }
}

fn mix_planes(old: &Look, new: &Look, share: f64) -> Result<([Vec<u8>; 3], Look)> {
    let share = (share.clamp(0., 1.) * 256.).round() as u32;
    let bytes = if new.depth > 8 { 2 } else { 1 };
    let mut made: [Vec<u8>; 3] = Default::default();
    let mut look = *new;
    for (at, into) in made.iter_mut().enumerate() {
        let (width, height) = plane_size(new, at);
        let wide = width * bytes;
        for side in [old, new] {
            if side.planes[at].is_null() || (side.strides[at].max(0) as usize) < wide {
                bail!("the picture is incomplete");
            }
        }
        into.reserve_exact(wide * height);
        for row in 0..height {
            let rows = [old, new].map(|side| unsafe {
                std::slice::from_raw_parts(side.planes[at].add(row * side.strides[at] as usize), wide)
            });
            if bytes == 2 { mix_plane::<2>(rows, share, into) } else { mix_plane::<1>(rows, share, into) }
        }
        look.planes[at] = into.as_ptr();
        look.strides[at] = wide as i32;
    }
    Ok((made, look))
}

struct Kit {
    cover: ID3D11VertexShader,
    average: ID3D11PixelShader,
    blend: ID3D11PixelShader,
    even: ID3D11SamplerState,
    recipe: ID3D11Buffer,
}

pub struct Softener {
    pen: Pen,
    screen: Gpu,
    film: Film,
    kit: Kit,
    small: (ID3D11Texture2D, ID3D11RenderTargetView),
    read: ID3D11Texture2D,
    cards: Vec<Arc<Card>>,
    eye: Eye,
}

impl Softener {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let context = unsafe { device.GetImmediateContext()? };
        let screen = Gpu { device: device.clone(), context };
        let pen = Pen::new(&screen)?;
        let film = Film::new(&pen.gpu)?;
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let side = (SIDE as u32, SIDE as u32);
        let format = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let small = texture(&screen, side, format, (D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0, 0))?;
        let read = texture(&screen, side, format, (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0))?;
        let (mut vertex, mut first, mut second, mut even, mut target) = (None, None, None, None, None);
        unsafe {
            device.CreateVertexShader(made("soften/cover")?, None, Some(&mut vertex))?;
            device.CreatePixelShader(made("soften/average")?, None, Some(&mut first))?;
            device.CreatePixelShader(made("soften/blend")?, None, Some(&mut second))?;
            device.CreateSamplerState(&sampler, Some(&mut even))?;
            device.CreateRenderTargetView(&small, None, Some(&mut target))?;
        }
        let kit = Kit {
            cover: vertex.context("no shader")?,
            average: first.context("no shader")?,
            blend: second.context("no shader")?,
            even: even.context("no sampler")?,
            recipe: constants(&screen, size_of::<Recipe>())?,
        };
        Ok(Self {
            film,
            kit,
            small: (small, target.context("no target")?),
            read,
            cards: Vec::new(),
            eye: Eye::default(),
            pen,
            screen,
        })
    }

    pub fn clear(&mut self) {
        self.eye = Eye::default();
    }

    pub fn soften(&mut self, shot: Shot) -> Result<(Shot, bool)> {
        let mut eye = std::mem::take(&mut self.eye);
        let done = eye.soften(self, shot);
        self.eye = eye;
        done
    }
}

impl Kit {
    fn pass(
        &self,
        gpu: &Gpu,
        shader: &ID3D11PixelShader,
        views: [&ID3D11ShaderResourceView; 2],
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        recipe: Recipe,
    ) {
        let viewport =
            D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1., ..Default::default() };
        unsafe {
            let context = &gpu.context;
            context.UpdateSubresource(&self.recipe, 0, None, (&raw const recipe).cast(), 0, 0);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.cover, None);
            context.PSSetShader(shader, None);
            context.PSSetSamplers(0, Some(&[Some(self.even.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.recipe.clone())]));
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.RSSetViewports(Some(&[viewport]));
            context.PSSetShaderResources(0, Some(&views.map(|view| Some(view.clone()))));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[None, None]));
            context.OMSetRenderTargets(None, None);
        }
    }
}

impl Softener {
    fn read(&self) -> Result<Grid> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut looks = 0;
        loop {
            let flag = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match unsafe { self.screen.context.Map(&self.read, 0, D3D11_MAP_READ, flag, Some(&mut mapped)) } {
                Ok(()) => break,
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING && looks < LOOKS => looks += 1,
                Err(error) => return Err(error.into()),
            }
            std::thread::sleep(LOOK_AGAIN);
        }
        let mut grid = [[0; 3]; CELLS];
        for (at, seen) in grid.iter_mut().enumerate() {
            let (x, y) = (at % SIDE, at / SIDE);
            let color = unsafe {
                mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize).cast::<[f32; 4]>().add(x).read_unaligned()
            };
            *seen = cell(color);
        }
        unsafe { self.screen.context.Unmap(&self.read, 0) };
        Ok(grid)
    }

    fn card(&mut self, size: (u32, u32), format: DXGI_FORMAT) -> Result<Arc<Card>> {
        self.cards.retain(|card| card.size == size && card.format == format);
        let free = |card: &mut Arc<Card>| Arc::get_mut(card).is_some().then(|| card.clone());
        if let Some(free) = self.cards.iter_mut().find_map(free) {
            return Ok(free);
        }
        let card = Arc::new(Card::new(&self.screen, size, format)?);
        self.cards.push(card.clone());
        Ok(card)
    }

    fn copy(&mut self, shot: &Shot) -> Result<Arc<Card>> {
        if let Kept::Card(card) = &*shot.kept {
            return Ok(card.clone());
        }
        let source = unsafe { ID3D11Texture2D::from_raw_borrowed(&shot.look.texture) }.context("no decoded picture")?;
        let mut about = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut about) };
        let card = self.card((about.Width, about.Height), about.Format)?;
        self.pen.draw(|gpu| {
            unsafe {
                gpu.context.CopySubresourceRegion(&card.texture, 0, 0, 0, 0, source, shot.look.slice as u32, None);
            }
            Ok(())
        })?;
        Ok(card)
    }
}

impl Hands for Softener {
    fn measure(&mut self, shot: &Shot) -> Result<Grid> {
        let Self { pen, film, kit, small, read, .. } = self;
        pen.draw(|gpu| {
            film.load(gpu, shot)?;
            let (view, size) = film.picture().context("no picture to look at")?;
            let recipe = Recipe { size: [size.0 as f32, size.1 as f32], share: 0., unused: 0. };
            kit.pass(gpu, &kit.average, [view, view], &small.1, (SIDE as u32, SIDE as u32), recipe);
            unsafe { gpu.context.CopyResource(&*read, &small.0) };
            Ok(())
        })?;
        unsafe { self.screen.context.Flush() };
        self.read()
    }

    fn owned(&mut self, shot: &Shot) -> Result<Shot> {
        if shot.look.texture.is_null() {
            return Ok(shot.again());
        }
        let card = self.copy(shot)?;
        let look = Look { texture: card.texture.as_raw(), slice: 0, ..shot.look };
        Ok(Shot::new(Kept::Card(card), look))
    }

    fn mix(&mut self, last: &Shot, shot: &Shot, share: f64) -> Result<Shot> {
        if shot.look.texture.is_null() {
            let (planes, look) = mix_planes(&last.look, &shot.look, share)?;
            return Ok(Shot::new(Kept::Planes(planes), look));
        }
        let (old, new) = (self.copy(last)?, self.copy(shot)?);
        let made = self.card(new.size, new.format)?;
        self.pen.draw(|gpu| {
            let sizes = [new.size, (new.size.0 / 2, new.size.1 / 2)];
            for (at, size) in sizes.into_iter().enumerate() {
                let recipe = Recipe { size: [0.; 2], share: share as f32, unused: 0. };
                let views = [&new.views[at], &old.views[at]];
                self.kit.pass(gpu, &self.kit.blend, views, &made.targets[at], size, recipe);
            }
            Ok(())
        })?;
        let look = Look { texture: made.texture.as_raw(), slice: 0, ..shot.look };
        Ok(Shot::new(Kept::Card(made), look))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixing_meets_in_the_middle_at_every_depth() {
        let mut both = [Vec::new(), Vec::new()];
        mix_plane::<1>([&[0, 255, 16], &[255, 255, 235]], 128, &mut both[0]);
        let wide = |values: [u16; 2]| values.map(u16::to_le_bytes).concat();
        mix_plane::<2>([&wide([64, 1023]), &wide([940, 1023])], 128, &mut both[1]);
        assert_eq!(both, [vec![128, 255, 126], wide([502, 1023])]);
    }
}
