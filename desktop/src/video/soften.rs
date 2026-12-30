use std::collections::VecDeque;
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
use windows::core::{Interface, s};

use super::av::Look;
use super::film::{Film, compile, constants};
use super::flow::{Kept, Shot};
use super::gpu::Gpu;
use super::smooth::Pen;

const CODE: &str = include_str!("soften.hlsl");
const SIDE: usize = 8;
const CELLS: usize = SIDE * SIDE;
const WINDOW: usize = 30;
const PER_FRAME: i32 = (CELLS * 4 * 256 / 128) as i32;
const LOOKS: u32 = 1000;
const LOOK_AGAIN: Duration = Duration::from_micros(300);

type Grid = [[i32; 3]; CELLS];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub on: bool,
    pub softened: u64,
    pub trouble: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Keep,
    Blend(f64),
    Repeat,
}

#[derive(Default)]
struct Judge {
    history: VecDeque<i32>,
    last: Option<Grid>,
}

fn change(one: &Grid, other: &Grid) -> i32 {
    one.iter().flatten().zip(other.iter().flatten()).map(|(one, other)| (one - other).abs()).sum()
}

impl Judge {
    fn recent(&self) -> i32 {
        let weighed = self.history.iter().enumerate().map(|(at, change)| at as i32 * change);
        weighed.sum::<i32>() / self.history.len().max(1) as i32
    }

    fn limit(&self) -> i32 {
        PER_FRAME * self.history.len() as i32
    }

    fn judge(&self, grid: &Grid) -> Verdict {
        let Some(last) = &self.last else { return Verdict::Keep };
        let (limit, recent, change) = (self.limit(), self.recent(), change(grid, last));
        if recent + change < limit {
            Verdict::Keep
        } else if recent >= limit {
            Verdict::Repeat
        } else {
            Verdict::Blend((limit - recent) as f64 / change as f64)
        }
    }

    fn showed(&mut self, grid: Option<Grid>) {
        let change = match (&grid, &self.last) {
            (Some(grid), Some(last)) => change(grid, last),
            _ => 0,
        };
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(change);
        self.last = grid.or(self.last.take());
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Recipe {
    size: [f32; 2],
    share: f32,
    unused: f32,
}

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

fn size_of_plane(look: &Look, at: usize) -> (usize, usize) {
    let halved = |size: i32, shift: i32| {
        let size = size.max(0) as usize;
        if at == 0 { size } else { (size + (1 << shift) - 1) >> shift }
    };
    (halved(look.width, look.chroma_x), halved(look.height, look.chroma_y))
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
        let (width, height) = size_of_plane(new, at);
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

fn alike(one: &Look, other: &Look) -> bool {
    let about = |look: &Look| {
        let size = (look.width, look.height, look.left, look.top, look.shown_width, look.shown_height);
        let kind = (look.depth, look.chroma_x, look.chroma_y, look.matrix, look.transfer, look.full_range);
        (size, kind, look.texture.is_null())
    };
    about(one) == about(other)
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
    judge: Judge,
    last: Option<Shot>,
}

impl Softener {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let context = unsafe { device.GetImmediateContext()? };
        let screen = Gpu { device: device.clone(), context };
        let pen = Pen::new(&screen)?;
        let film = Film::new(&pen.gpu)?;
        let cover = compile(CODE, s!("cover"), s!("vs_5_0"))?;
        let average = compile(CODE, s!("average"), s!("ps_5_0"))?;
        let blend = compile(CODE, s!("blend"), s!("ps_5_0"))?;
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
            device.CreateVertexShader(&cover, None, Some(&mut vertex))?;
            device.CreatePixelShader(&average, None, Some(&mut first))?;
            device.CreatePixelShader(&blend, None, Some(&mut second))?;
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
            judge: Judge::default(),
            last: None,
            pen,
            screen,
        })
    }

    pub fn clear(&mut self) {
        self.judge = Judge::default();
        self.last = None;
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
        for (at, cell) in grid.iter_mut().enumerate() {
            let (x, y) = (at % SIDE, at / SIDE);
            let color = unsafe {
                mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize).cast::<[f32; 4]>().add(x).read_unaligned()
            };
            *cell = std::array::from_fn(|at| (color[at] * 255. + 0.01) as i32);
        }
        unsafe { self.screen.context.Unmap(&self.read, 0) };
        Ok(grid)
    }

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

    pub fn soften(&mut self, shot: Shot) -> Result<(Shot, bool)> {
        if self.last.as_ref().is_some_and(|last| !alike(&last.look, &shot.look)) {
            self.clear();
        }
        let grid = self.measure(&shot)?;
        let verdict = self.judge.judge(&grid);
        let (shown, grid) = match (verdict, self.last.take()) {
            (Verdict::Blend(share), Some(last)) => {
                let made = self.mix(&last, &shot, share)?;
                let grid = self.measure(&made)?;
                (made, Some(grid))
            }
            (Verdict::Repeat, Some(last)) => {
                let mut again = last.again();
                (again.look.at, again.look.lasts) = (shot.look.at, shot.look.lasts);
                (again, None)
            }
            _ => {
                self.last = Some(self.owned(&shot)?);
                self.judge.showed(Some(grid));
                return Ok((shot, false));
            }
        };
        self.last = Some(shown.again());
        self.judge.showed(grid);
        Ok((shown, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(light: i32) -> Grid {
        [[light; 3]; CELLS]
    }

    fn run(lights: impl IntoIterator<Item = i32>) -> (Vec<Verdict>, Vec<f64>) {
        let mut judge = Judge::default();
        let (mut said, mut shown, mut last) = (Vec::new(), Vec::new(), 0.);
        for light in lights {
            let verdict = judge.judge(&plain(light));
            last = match verdict {
                Verdict::Keep => light as f64,
                Verdict::Blend(share) => last + (light as f64 - last) * share,
                Verdict::Repeat => last,
            };
            judge.showed((verdict != Verdict::Repeat).then(|| plain(last as i32)));
            said.push(verdict);
            shown.push(last);
        }
        (said, shown)
    }

    fn swing(shown: &[f64]) -> f64 {
        shown.windows(2).map(|pair| (pair[1] - pair[0]).abs()).sum::<f64>() / (shown.len() - 1) as f64
    }

    #[test]
    fn the_limit_grows_like_the_filters_own() {
        let mut judge = Judge::default();
        let limits: Vec<i32> = (0..40)
            .map(|_| {
                judge.showed(Some(plain(9)));
                judge.limit()
            })
            .collect();
        assert_eq!((limits[0], limits[1], limits[29], limits[39]), (512, 1024, 15360, 15360));
    }

    #[test]
    fn late_changes_weigh_most() {
        let mut judge = Judge { last: Some(plain(0)), ..Judge::default() };
        judge.history = VecDeque::from([900, 90, 30]);
        assert_eq!(judge.recent(), (90 + 2 * 30) / 3);
        assert_eq!(judge.judge(&plain(7)), Verdict::Keep);
        assert_eq!(judge.judge(&plain(10)), Verdict::Blend((3. * 512. - 50.) / 1920.));
    }

    #[test]
    fn calm_pictures_pass_untouched() {
        let still = run([120; 90]).0;
        let fade = run((0..120).map(|at| at * 2)).0;
        let cuts = run((0..240).map(|at| if at / 48 % 2 == 0 { 60 } else { 120 })).0;
        for said in [still, fade, cuts] {
            assert!(said.iter().all(|said| *said == Verdict::Keep), "{said:?}");
        }
    }

    #[test]
    fn a_strobe_is_held_down() {
        let (said, shown) = run((0..96).map(|at| if at % 2 == 0 { 10 } else { 240 }));
        assert_eq!(said[0], Verdict::Keep);
        assert!(matches!(said[1], Verdict::Blend(share) if share < 0.05));
        assert!(shown.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 20.), "{shown:?}");
        assert!(swing(&shown) < 6., "{}", swing(&shown));
    }

    #[test]
    fn the_first_flash_is_dimmed_and_the_next_ones_nearly_stand_still() {
        let (said, _) = run([20; 40].into_iter().chain([220, 20]));
        let Verdict::Blend(first) = said[40] else { panic!("{said:?}") };
        let Verdict::Blend(second) = said[41] else { panic!("{said:?}") };
        assert!((first - 15360. / (200. * 192.)).abs() < 1e-9);
        assert!(second < 0.1, "{second}");
    }

    #[test]
    fn small_flicker_is_left_alone() {
        let flicker = (0..90).map(|at| if at % 2 == 0 { 100 } else { 104 });
        let (said, _) = run([100; 30].into_iter().chain(flicker));
        assert!(said.iter().all(|said| *said == Verdict::Keep), "{said:?}");
    }

    #[test]
    fn calm_returns_after_the_flashing() {
        let strobe = (0..48).map(|at| if at % 2 == 0 { 10 } else { 240 });
        let (said, shown) = run(strobe.chain([128; 60]));
        assert_eq!(shown.last(), Some(&128.));
        assert_eq!(said.last(), Some(&Verdict::Keep));
    }

    #[test]
    fn a_jump_starts_afresh() {
        let mut judge = Judge::default();
        for at in 0..40 {
            judge.showed(Some(plain(if at % 2 == 0 { 0 } else { 250 })));
        }
        assert_eq!(judge.judge(&plain(0)), Verdict::Repeat);
        judge = Judge::default();
        assert_eq!(judge.judge(&plain(250)), Verdict::Keep);
        judge.showed(Some(plain(250)));
        assert_eq!(judge.history, [0]);
    }

    #[test]
    fn mixing_meets_in_the_middle_at_every_depth() {
        let mut both = [Vec::new(), Vec::new()];
        mix_plane::<1>([&[0, 255, 16], &[255, 255, 235]], 128, &mut both[0]);
        let wide = |values: [u16; 2]| values.map(u16::to_le_bytes).concat();
        mix_plane::<2>([&wide([64, 1023]), &wide([940, 1023])], 128, &mut both[1]);
        assert_eq!(both, [vec![128, 255, 126], wide([502, 1023])]);
    }
}
