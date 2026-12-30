use std::cmp::Reverse;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA,
    D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BOX, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_COLOR_WRITE_ENABLE_GREEN, D3D11_COLOR_WRITE_ENABLE_RED,
    D3D11_CPU_ACCESS_WRITE, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_TEXTURE2D_DESC, D3D11_USAGE, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11Resource,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::core::{PCSTR, s};

use super::gpu::Gpu;
use super::piece::{Picture, Piece};

const CODE: &str = include_str!("caption.hlsl");
const LARGEST: u32 = 16384;
const SMALLEST: u32 = 1024;
const MOST_PAGES: usize = 4;
const MOST_PIECES: usize = 1 << 20;
const MOST_PICTURES: usize = 1024;
const MOST_PIXELS: usize = 1 << 26;
const WIDEST_CANVAS: u32 = 65535;
const REACH: u32 = 4;
const SPARE: u64 = 8;
const PATIENCE: Duration = Duration::from_secs(5);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    area: [f32; 2],
    origin: [f32; 2],
    canvas: [f32; 2],
    ratio: [f32; 2],
    corner: [f32; 2],
    size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stamp {
    at: [i32; 2],
    size: [u32; 2],
    from: [u32; 2],
    page: u32,
    color: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cut {
    at: (u32, u32),
    skip: (u32, u32),
    size: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    page: u32,
    at: (u32, u32),
}

struct Packed {
    spots: Vec<Option<Spot>>,
    pages: Vec<(u32, u32)>,
}

struct Page {
    upload: ID3D11Texture2D,
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

struct Stamps {
    buffer: ID3D11Buffer,
    view: ID3D11ShaderResourceView,
    room: usize,
}

struct Group<'a> {
    canvas: (u32, u32),
    from: (u32, u32),
    to: (u32, u32),
    members: Vec<(usize, &'a Picture, Cut)>,
}

struct Layer {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
    at: (u32, u32),
    canvas: (u32, u32),
}

pub struct Captions {
    stamp: ID3D11VertexShader,
    ink: ID3D11PixelShader,
    lay: ID3D11VertexShader,
    stretch: ID3D11PixelShader,
    plain: ID3D11BlendState,
    ready: ID3D11BlendState,
    place: ID3D11Buffer,
    pages: Vec<Page>,
    stamps: Option<Stamps>,
    count: u32,
    layers: Vec<Layer>,
    largest: u32,
    loose: Option<Instant>,
}

fn cut_side(at: i32, size: u32, room: u32) -> Option<(u32, u32, u32)> {
    let first = (at as i64).max(0);
    let last = (at as i64 + size as i64).min(room as i64);
    (last > first).then(|| (first as u32, (first - at as i64) as u32, (last - first) as u32))
}

fn cut(at: (i32, i32), size: (u32, u32), room: (u32, u32)) -> Option<Cut> {
    let (x, left, width) = cut_side(at.0, size.0, room.0)?;
    let (y, top, height) = cut_side(at.1, size.1, room.1)?;
    Some(Cut { at: (x, y), skip: (left, top), size: (width, height) })
}

fn whole(size: (u32, u32), depth: usize, length: usize) -> bool {
    let bytes = (size.0 as usize).checked_mul(size.1 as usize).and_then(|all| all.checked_mul(depth));
    length > 0 && bytes == Some(length)
}

fn shelve(order: &[usize], sizes: &[(u32, u32)], side: u32) -> Packed {
    let mut spots = vec![None; sizes.len()];
    let mut pages = vec![(0, 0)];
    let (mut left, mut top, mut tall) = (0, 0, 0);
    for &at in order {
        let (width, height) = sizes[at];
        if left + width > side {
            (left, top, tall) = (0, top + tall, 0);
        }
        if top + height > side {
            if pages.len() == MOST_PAGES {
                break;
            }
            pages.push((0, 0));
            (left, top, tall) = (0, 0, 0);
        }
        let page = pages.len() - 1;
        spots[at] = Some(Spot { page: page as u32, at: (left, top) });
        left += width;
        tall = tall.max(height);
        pages[page] = (pages[page].0.max(left), pages[page].1.max(top + height));
    }
    Packed { spots, pages }
}

fn pack(sizes: &[(u32, u32)], largest: u32) -> Packed {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_unstable_by_key(|&at| (Reverse(sizes[at].1), at));
    let total: u64 = sizes.iter().map(|size| size.0 as u64 * size.1 as u64).sum();
    let widest = sizes.iter().map(|size| size.0.max(size.1)).max().unwrap_or(0);
    let square = (total as f64).sqrt().ceil().min(largest as f64) as u32;
    let mut side = widest.max(square).max(SMALLEST).next_power_of_two().min(largest);
    loop {
        let packed = shelve(&order, sizes, side);
        if packed.pages.len() == 1 || side == largest {
            return packed;
        }
        side = (side * 2).min(largest);
    }
}

fn room(area: (f32, f32, f32, f32)) -> Option<[f32; 4]> {
    let (left, top) = (area.0.round(), area.1.round());
    let (width, height) = ((area.0 + area.2).round() - left, (area.1 + area.3).round() - top);
    let sane = [left, top, width, height].iter().all(|side| side.abs() <= LARGEST as f32);
    (sane && width >= 1. && height >= 1.).then_some([left, top, width, height])
}

impl Group<'_> {
    fn near(&self, other: &Self) -> bool {
        self.canvas == other.canvas
            && self.from.0 <= other.to.0 + REACH
            && other.from.0 <= self.to.0 + REACH
            && self.from.1 <= other.to.1 + REACH
            && other.from.1 <= self.to.1 + REACH
    }

    fn join(&mut self, other: Self) {
        self.from = (self.from.0.min(other.from.0), self.from.1.min(other.from.1));
        self.to = (self.to.0.max(other.to.0), self.to.1.max(other.to.1));
        self.members.extend(other.members);
    }

    fn size(&self) -> (u32, u32) {
        (self.to.0 - self.from.0, self.to.1 - self.from.1)
    }

    fn pixels(&self) -> usize {
        self.size().0 as usize * self.size().1 as usize
    }

    fn blend(&self) -> Vec<u8> {
        let row = self.size().0 as usize * 4;
        let mut sheet = vec![0; self.pixels() * 4];
        for (_, picture, cut) in &self.members {
            let left = (cut.at.0 - self.from.0) as usize * 4;
            let top = (cut.at.1 - self.from.1) as usize;
            let wide = cut.size.0 as usize * 4;
            for y in 0..cut.size.1 as usize {
                let start = first_byte(picture, cut) + y * picture.width as usize * 4;
                let into = (top + y) * row + left;
                over(&mut sheet[into..into + wide], &picture.pixels[start..start + wide]);
            }
        }
        sheet
    }
}

fn first_byte(picture: &Picture, cut: &Cut) -> usize {
    (cut.skip.1 as usize * picture.width as usize + cut.skip.0 as usize) * 4
}

fn over(below: &mut [u8], above: &[u8]) {
    for (below, above) in below.as_chunks_mut::<4>().0.iter_mut().zip(above.as_chunks::<4>().0) {
        let rest = 255 - above[3] as u32;
        for (old, new) in below.iter_mut().zip(above) {
            *old = (*new as u32 + (*old as u32 * rest + 127) / 255).min(255) as u8;
        }
    }
}

fn groups(pictures: &[Picture]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group> = Vec::new();
    for (index, picture) in pictures.iter().take(MOST_PICTURES).enumerate() {
        let size = (picture.width, picture.height);
        let sound = whole(size, 4, picture.pixels.len()) && picture.canvas.0.max(picture.canvas.1) <= WIDEST_CANVAS;
        let Some(cut) = cut((picture.x, picture.y), size, picture.canvas).filter(|_| sound) else {
            continue;
        };
        let to = (cut.at.0 + cut.size.0, cut.at.1 + cut.size.1);
        let mut now = Group { canvas: picture.canvas, from: cut.at, to, members: vec![(index, picture, cut)] };
        while let Some(at) = groups.iter().position(|group| group.near(&now)) {
            now.join(groups.swap_remove(at));
        }
        now.members.sort_unstable_by_key(|member| member.0);
        groups.push(now);
    }
    let mut left = MOST_PIXELS;
    groups.sort_unstable_by_key(|group| group.members[0].0);
    groups.retain(|group| {
        let fits = group.pixels() <= left && group.size().0.max(group.size().1) <= LARGEST;
        left -= if fits { group.pixels() } else { 0 };
        fits
    });
    groups
}

fn compile(entry: PCSTR, model: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut trouble): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let bytes = |blob: &ID3DBlob| unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
    };
    let made = unsafe {
        D3DCompile(
            CODE.as_ptr().cast(),
            CODE.len(),
            None,
            None,
            None,
            entry,
            model,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut trouble),
        )
    };
    if let Err(error) = made {
        let why = trouble.as_ref().map(bytes).unwrap_or_default();
        bail!("preparing the subtitles: {error} {}", String::from_utf8_lossy(&why));
    }
    Ok(bytes(&code.context("no subtitle code")?))
}

fn blending(gpu: &Gpu, source: D3D11_BLEND) -> Result<ID3D11BlendState> {
    let colors = D3D11_COLOR_WRITE_ENABLE_RED.0 | D3D11_COLOR_WRITE_ENABLE_GREEN.0 | D3D11_COLOR_WRITE_ENABLE_BLUE.0;
    let mut description = D3D11_BLEND_DESC::default();
    description.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: source,
        DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: colors as u8,
    };
    let mut state = None;
    unsafe { gpu.device.CreateBlendState(&description, Some(&mut state))? };
    state.context("no blending")
}

fn constants(gpu: &Gpu, size: usize) -> Result<ID3D11Buffer> {
    let description = D3D11_BUFFER_DESC {
        ByteWidth: size as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let mut buffer = None;
    unsafe { gpu.device.CreateBuffer(&description, None, Some(&mut buffer))? };
    buffer.context("no constants")
}

fn texture(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT, usage: D3D11_USAGE) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: if usage == D3D11_USAGE_DYNAMIC { D3D11_CPU_ACCESS_WRITE.0 as u32 } else { 0 },
        ..Default::default()
    };
    let mut texture = None;
    unsafe { gpu.device.CreateTexture2D(&description, None, Some(&mut texture))? };
    texture.context("no subtitle memory")
}

fn view(gpu: &Gpu, of: &ID3D11Resource) -> Result<ID3D11ShaderResourceView> {
    let mut view = None;
    unsafe { gpu.device.CreateShaderResourceView(of, None, Some(&mut view))? };
    view.context("no subtitle view")
}

fn fill(gpu: &Gpu, resource: &ID3D11Resource, write: impl FnOnce(*mut u8, usize)) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        gpu.context.Map(resource, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        if !mapped.pData.is_null() {
            write(mapped.pData.cast(), mapped.RowPitch as usize);
        }
        gpu.context.Unmap(resource, 0);
    }
    Ok(())
}

impl Page {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let upload = texture(gpu, size, DXGI_FORMAT_R8_UNORM, D3D11_USAGE_DYNAMIC)?;
        let texture = texture(gpu, size, DXGI_FORMAT_R8_UNORM, D3D11_USAGE_DEFAULT)?;
        let view = view(gpu, &texture)?;
        Ok(Self { upload, texture, view, size })
    }

    fn write(&self, gpu: &Gpu, used: (u32, u32), covers: &[(Spot, Cut, &Piece)]) -> Result<()> {
        fill(gpu, &self.upload, |sheet, pitch| {
            for (spot, cut, piece) in covers {
                let (width, height) = (cut.size.0 as usize, cut.size.1 as usize);
                let rows = piece.cover.chunks_exact(piece.width as usize).skip(cut.skip.1 as usize).take(height);
                for (y, row) in rows.enumerate() {
                    let row = &row[cut.skip.0 as usize..][..width];
                    let into = (spot.at.1 as usize + y) * pitch + spot.at.0 as usize;
                    unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), sheet.add(into), width) };
                }
            }
        })?;
        let part = D3D11_BOX { left: 0, top: 0, front: 0, right: used.0, bottom: used.1, back: 1 };
        unsafe { gpu.context.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, &self.upload, 0, Some(&part)) };
        Ok(())
    }
}

impl Stamps {
    fn new(gpu: &Gpu, room: usize) -> Result<Self> {
        let description = D3D11_BUFFER_DESC {
            ByteWidth: (room * size_of::<Stamp>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<Stamp>() as u32,
        };
        let mut buffer = None;
        unsafe { gpu.device.CreateBuffer(&description, None, Some(&mut buffer))? };
        let buffer: ID3D11Buffer = buffer.context("no subtitle list")?;
        let view = view(gpu, &buffer)?;
        Ok(Self { buffer, view, room })
    }
}

impl Layer {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let texture = texture(gpu, size, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_DEFAULT)?;
        let view = view(gpu, &texture)?;
        Ok(Self { texture, view, size, at: (0, 0), canvas: (1, 1) })
    }

    fn write(&mut self, gpu: &Gpu, group: &Group) {
        let send = |pixels: &[u8], row: u32| unsafe {
            gpu.context.UpdateSubresource(&self.texture, 0, None, pixels.as_ptr().cast(), row * 4, 0);
        };
        match group.members.as_slice() {
            [(_, picture, cut)] => send(&picture.pixels[first_byte(picture, cut)..], picture.width),
            _ => send(&group.blend(), self.size.0),
        }
        self.at = group.from;
        self.canvas = group.canvas;
    }
}

impl Captions {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (mut stamp, mut ink, mut lay, mut stretch) = (None, None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(&compile(s!("stamp"), s!("vs_5_0"))?, None, Some(&mut stamp))?;
            gpu.device.CreatePixelShader(&compile(s!("ink"), s!("ps_5_0"))?, None, Some(&mut ink))?;
            gpu.device.CreateVertexShader(&compile(s!("lay"), s!("vs_5_0"))?, None, Some(&mut lay))?;
            gpu.device.CreatePixelShader(&compile(s!("stretch"), s!("ps_5_0"))?, None, Some(&mut stretch))?;
        }
        Ok(Self {
            stamp: stamp.context("no shader")?,
            ink: ink.context("no shader")?,
            lay: lay.context("no shader")?,
            stretch: stretch.context("no shader")?,
            plain: blending(gpu, D3D11_BLEND_SRC_ALPHA)?,
            ready: blending(gpu, D3D11_BLEND_ONE)?,
            place: constants(gpu, size_of::<Place>())?,
            pages: Vec::new(),
            stamps: None,
            count: 0,
            layers: Vec::new(),
            largest: LARGEST,
            loose: None,
        })
    }

    pub fn set_pieces(&mut self, gpu: &Gpu, pieces: &[Piece]) -> Result<()> {
        self.count = 0;
        self.layers.clear();
        let room = (self.largest, self.largest);
        let shown: Vec<(Cut, &Piece)> = pieces
            .iter()
            .filter(|piece| piece.color[3] > 0 && whole((piece.width, piece.height), 1, piece.cover.len()))
            .filter_map(|piece| Some((cut((piece.x, piece.y), (piece.width, piece.height), room)?, piece)))
            .take(MOST_PIECES)
            .collect();
        let sizes: Vec<_> = shown.iter().map(|(cut, _)| cut.size).collect();
        let packed = pack(&sizes, self.largest);
        self.loosen(&packed.pages, Instant::now());
        if shown.is_empty() {
            return Ok(());
        }
        let ready: Vec<(Spot, Cut, &Piece)> =
            packed.spots.iter().zip(&shown).filter_map(|(spot, (cut, piece))| Some(((*spot)?, *cut, *piece))).collect();
        for (at, used) in packed.pages.iter().enumerate() {
            self.make_page(gpu, at, *used)?;
            if packed.pages.len() == 1 {
                self.pages[at].write(gpu, *used, &ready)?;
            } else {
                let here: Vec<_> = ready.iter().filter(|(spot, ..)| spot.page as usize == at).copied().collect();
                self.pages[at].write(gpu, *used, &here)?;
            }
        }
        self.list(gpu, &ready)?;
        self.count = ready.len() as u32;
        Ok(())
    }

    fn make_page(&mut self, gpu: &Gpu, at: usize, used: (u32, u32)) -> Result<()> {
        let held = self.pages.get(at).map_or((0, 0), |page| page.size);
        if held.0 >= used.0 && held.1 >= used.1 {
            return Ok(());
        }
        let grown = |held: u32, used: u32| used.max(SMALLEST).next_power_of_two().min(self.largest).max(held);
        let page = Page::new(gpu, (grown(held.0, used.0), grown(held.1, used.1)))?;
        match self.pages.get_mut(at) {
            Some(old) => *old = page,
            None => self.pages.push(page),
        }
        Ok(())
    }

    fn list(&mut self, gpu: &Gpu, ready: &[(Spot, Cut, &Piece)]) -> Result<()> {
        if self.stamps.as_ref().is_none_or(|stamps| stamps.room < ready.len()) {
            self.stamps = Some(Stamps::new(gpu, ready.len().next_power_of_two().max(64))?);
        }
        let stamps = self.stamps.as_ref().context("no subtitle list")?;
        fill(gpu, &stamps.buffer, |list, _| {
            for (at, (spot, cut, piece)) in ready.iter().enumerate() {
                let stamp = Stamp {
                    at: [cut.at.0 as i32, cut.at.1 as i32],
                    size: [cut.size.0, cut.size.1],
                    from: [spot.at.0, spot.at.1],
                    page: spot.page,
                    color: piece.color,
                };
                unsafe { list.cast::<Stamp>().add(at).write(stamp) };
            }
        })
    }

    fn loosen(&mut self, used: &[(u32, u32)], now: Instant) {
        let area = |size: (u32, u32)| size.0 as u64 * size.1 as u64;
        let used: u64 = used.iter().copied().map(area).sum();
        let held: u64 = self.pages.iter().map(|page| area(page.size)).sum();
        if held <= used.max((SMALLEST as u64).pow(2)) * SPARE {
            self.loose = None;
        } else if now.duration_since(*self.loose.get_or_insert(now)) >= PATIENCE {
            self.loose = None;
            self.pages.clear();
            self.stamps = None;
        }
    }

    pub fn set_pictures(&mut self, gpu: &Gpu, pictures: &[Picture]) -> Result<()> {
        self.count = 0;
        self.loosen(&[], Instant::now());
        let mut old = std::mem::take(&mut self.layers);
        let mut layers = Vec::new();
        for group in groups(pictures) {
            let mut layer = match old.iter().position(|layer| layer.size == group.size()) {
                Some(at) => old.swap_remove(at),
                None => Layer::new(gpu, group.size())?,
            };
            layer.write(gpu, &group);
            layers.push(layer);
        }
        self.layers = layers;
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0 && self.layers.is_empty()
    }

    pub fn draw(&self, gpu: &Gpu, target: &ID3D11RenderTargetView, area: (f32, f32, f32, f32)) {
        let Some([left, top, width, height]) = room(area).filter(|_| !self.is_empty()) else {
            return;
        };
        let viewport =
            D3D11_VIEWPORT { TopLeftX: left, TopLeftY: top, Width: width, Height: height, MinDepth: 0., MaxDepth: 1. };
        let place = Place { area: [width, height], origin: [left, top], ..Default::default() };
        let context = &gpu.context;
        unsafe {
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetConstantBuffers(0, Some(&[Some(self.place.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.place.clone())]));
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.RSSetViewports(Some(&[viewport]));
        }
        self.draw_pieces(gpu, &place);
        self.draw_layers(gpu, &place);
        unsafe {
            context.VSSetShaderResources(0, Some(&[None]));
            context.PSSetShaderResources(0, Some(&[const { None }; MOST_PAGES]));
            context.VSSetConstantBuffers(0, Some(&[None]));
            context.PSSetConstantBuffers(0, Some(&[None]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetRenderTargets(None, None);
        }
    }

    fn put(&self, gpu: &Gpu, place: &Place) {
        unsafe { gpu.context.UpdateSubresource(&self.place, 0, None, (&raw const *place).cast(), 0, 0) };
    }

    fn draw_pieces(&self, gpu: &Gpu, place: &Place) {
        let Some(stamps) = self.stamps.as_ref().filter(|_| self.count > 0) else {
            return;
        };
        let views: Vec<_> = self.pages.iter().map(|page| Some(page.view.clone())).collect();
        self.put(gpu, place);
        unsafe {
            let context = &gpu.context;
            context.VSSetShader(&self.stamp, None);
            context.PSSetShader(&self.ink, None);
            context.OMSetBlendState(&self.plain, None, u32::MAX);
            context.VSSetShaderResources(0, Some(&[Some(stamps.view.clone())]));
            context.PSSetShaderResources(0, Some(&views));
            context.DrawInstanced(4, self.count, 0, 0);
        }
    }

    fn draw_layers(&self, gpu: &Gpu, place: &Place) {
        for layer in &self.layers {
            let canvas = [layer.canvas.0 as f32, layer.canvas.1 as f32];
            self.put(
                gpu,
                &Place {
                    canvas,
                    ratio: [canvas[0] / place.area[0], canvas[1] / place.area[1]],
                    corner: [layer.at.0 as f32, layer.at.1 as f32],
                    size: [layer.size.0 as f32, layer.size.1 as f32],
                    ..*place
                },
            );
            unsafe {
                let context = &gpu.context;
                context.VSSetShader(&self.lay, None);
                context.PSSetShader(&self.stretch, None);
                context.OMSetBlendState(&self.ready, None, u32::MAX);
                context.PSSetShaderResources(0, Some(&[Some(layer.view.clone())]));
                context.Draw(4, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
        D3D11_USAGE_STAGING, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    use super::*;

    type Area = (f32, f32, f32, f32);

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as u32 % sides.max(1)
        }

        fn between(&mut self, low: i32, high: i32) -> i32 {
            low + self.roll((high - low) as u32) as i32
        }

        fn color(&mut self) -> [u8; 4] {
            [0; 4].map(|_: u8| self.roll(256) as u8)
        }

        fn piece(&mut self, x: (i32, i32), y: (i32, i32), size: (u32, u32)) -> Piece {
            let (width, height) = (1 + self.roll(size.0), 1 + self.roll(size.1));
            let cover = (0..width * height).map(|_| self.cover()).collect();
            Piece { x: self.between(x.0, x.1), y: self.between(y.0, y.1), width, height, color: self.color(), cover }
        }

        fn cover(&mut self) -> u8 {
            match self.roll(4) {
                0 => 0,
                1 => 255,
                _ => self.roll(256) as u8,
            }
        }

        fn picture(&mut self, at: (i32, i32), size: (u32, u32), canvas: (u32, u32)) -> Picture {
            let mut pixels = Vec::new();
            for _ in 0..size.0 * size.1 {
                let alpha = self.cover();
                pixels.extend([0; 3].map(|_: u8| self.roll(alpha as u32 + 1) as u8));
                pixels.push(alpha);
            }
            Picture { x: at.0, y: at.1, width: size.0, height: size.1, canvas, pixels }
        }
    }

    fn software() -> Gpu {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .expect("software graphics");
        Gpu { device: device.expect("device"), context: context.expect("context") }
    }

    fn cards() -> Vec<Gpu> {
        std::iter::once(software()).chain(Gpu::open().ok()).collect()
    }

    fn backdrop(size: (u32, u32)) -> Vec<u8> {
        let pixel = |x: u32, y: u32| [(x * 3 + y) as u8, (x + y * 5) as u8, (x / 2 + 90) as u8, 255];
        (0..size.1).flat_map(|y| (0..size.0).flat_map(move |x| pixel(x, y))).collect()
    }

    fn board(gpu: &Gpu, size: (u32, u32)) -> (ID3D11Texture2D, ID3D11RenderTargetView) {
        let pixels = backdrop(size);
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let data =
            D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: size.0 * 4, SysMemSlicePitch: 0 };
        let (mut texture, mut target) = (None, None);
        unsafe {
            gpu.device.CreateTexture2D(&description, Some(&data), Some(&mut texture)).expect("board");
            let texture = texture.as_ref().expect("board");
            gpu.device.CreateRenderTargetView(texture, None, Some(&mut target)).expect("target");
        }
        (texture.expect("board"), target.expect("target"))
    }

    fn read(gpu: &Gpu, texture: &ID3D11Texture2D) -> Vec<u8> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut about) };
        about.Usage = D3D11_USAGE_STAGING;
        about.BindFlags = 0;
        about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let row = about.Width as usize * 4;
        unsafe {
            gpu.device.CreateTexture2D(&about, None, Some(&mut copy)).expect("copy");
            let copy = copy.expect("copy");
            gpu.context.CopyResource(&copy, texture);
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).expect("map");
            let line = |y| std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize), row);
            let pixels = (0..about.Height as usize).flat_map(|y| line(y).to_vec()).collect();
            gpu.context.Unmap(&copy, 0);
            pixels
        }
    }

    fn drawn(gpu: &Gpu, captions: &Captions, size: (u32, u32), area: Area) -> Vec<u8> {
        let (texture, target) = board(gpu, size);
        captions.draw(gpu, &target, area);
        read(gpu, &texture)
    }

    fn mix(pixel: &mut [u8], color: [f64; 3], alpha: f64) {
        for (old, new) in pixel.iter_mut().zip([color[2], color[1], color[0]]) {
            *old = (new + *old as f64 * (1. - alpha)).round().clamp(0., 255.) as u8;
        }
    }

    fn inside(at: (i64, i64), size: (u32, u32), area: Area) -> Option<usize> {
        let (x, y) = (at.0 + area.0.round() as i64, at.1 + area.1.round() as i64);
        let within = at.0 >= 0 && at.1 >= 0 && at.0 < area.2 as i64 && at.1 < area.3 as i64;
        let shown = x >= 0 && y >= 0 && x < size.0 as i64 && y < size.1 as i64;
        (within && shown).then(|| (y as usize * size.0 as usize + x as usize) * 4)
    }

    fn slow_pieces(pieces: &[Piece], size: (u32, u32), area: Area) -> Vec<u8> {
        let mut pixels = backdrop(size);
        for piece in pieces {
            for (at, cover) in piece.cover.iter().enumerate() {
                let (x, y) = (at as i64 % piece.width as i64, at as i64 / piece.width as i64);
                if let Some(at) = inside((piece.x as i64 + x, piece.y as i64 + y), size, area) {
                    let alpha = piece.color[3] as f64 / 255. * *cover as f64 / 255.;
                    let color = [0, 1, 2].map(|at| piece.color[at] as f64 * alpha);
                    mix(&mut pixels[at..at + 3], color, alpha);
                }
            }
        }
        pixels
    }

    fn cubic(far: f64) -> f64 {
        match far.abs() {
            far if far < 1. => 1.5 * far.powi(3) - 2.5 * far.powi(2) + 1.,
            far if far < 2. => -0.5 * far.powi(3) + 2.5 * far.powi(2) - 4. * far + 2.,
            _ => 0.,
        }
    }

    fn pulls(at: usize, canvas: u32, shown: f32) -> Vec<(usize, f64)> {
        let ratio = canvas as f64 / shown as f64;
        let place = (at as f64 + 0.5) * ratio - 0.5;
        let pulls: Vec<_> = (0..canvas as usize).map(|at| (at, cubic((at as f64 - place) / ratio.max(1.)))).collect();
        let total: f64 = pulls.iter().map(|pull| pull.1).sum();
        pulls.into_iter().filter(|pull| pull.1 != 0.).map(|(at, pull)| (at, pull / total)).collect()
    }

    fn slow_pictures(pictures: &[Picture], size: (u32, u32), area: Area) -> Vec<u8> {
        let canvas = pictures[0].canvas;
        let mut sheet = vec![[0f64; 4]; (canvas.0 * canvas.1) as usize];
        for picture in pictures {
            for (at, pixel) in picture.pixels.as_chunks::<4>().0.iter().enumerate() {
                let x = picture.x as i64 + at as i64 % picture.width as i64;
                let y = picture.y as i64 + at as i64 / picture.width as i64;
                if x >= 0 && y >= 0 && x < canvas.0 as i64 && y < canvas.1 as i64 {
                    let below = &mut sheet[(y * canvas.0 as i64 + x) as usize];
                    let rest = 1. - pixel[3] as f64 / 255.;
                    *below = [0, 1, 2, 3].map(|at| (pixel[at] as f64 + below[at] * rest).round());
                }
            }
        }
        let mut pixels = backdrop(size);
        let across: Vec<_> = (0..area.2 as usize).map(|x| pulls(x, canvas.0, area.2)).collect();
        for y in 0..area.3 as usize {
            let down = pulls(y, canvas.1, area.3);
            for (x, across) in across.iter().enumerate() {
                let Some(into) = inside((x as i64, y as i64), size, area) else {
                    continue;
                };
                let mut sum = [0f64; 4];
                for (row, high) in &down {
                    for (column, wide) in across {
                        let pixel = sheet[row * canvas.0 as usize + column];
                        (0..4).for_each(|at| sum[at] += pixel[at] * high * wide);
                    }
                }
                let alpha = sum[3].clamp(0., 255.);
                mix(&mut pixels[into..into + 3], [0, 1, 2].map(|at| sum[at].clamp(0., alpha)), alpha / 255.);
            }
        }
        pixels
    }

    fn same(got: &[u8], want: &[u8], width: u32) {
        assert_eq!(got.len(), want.len());
        let far = got.iter().zip(want).enumerate().max_by_key(|(_, (got, want))| got.abs_diff(**want));
        let (at, (got, want)) = far.expect("pixels");
        let (x, y) = (at as u32 / 4 % width, at as u32 / 4 / width);
        assert!(got.abs_diff(*want) <= 1, "{got} instead of {want} at {x},{y} channel {}", at % 4);
    }

    fn rounds_every_blend(gpu: &Gpu) -> bool {
        unsafe { gpu.device.GetCreationFlags() & D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0 != 0 }
    }

    fn nearly_same(got: &[u8], want: &[u8]) {
        assert_eq!(got.len(), want.len());
        let far = |most: u8| got.iter().zip(want).filter(|(got, want)| got.abs_diff(**want) > most).count();
        assert_eq!(far(4), 0);
        assert!(far(1) < got.len() / 1000, "{} of {} values are off", far(1), got.len());
    }

    fn check(captions: &mut Captions, gpu: &Gpu, pieces: &[Piece], size: (u32, u32), area: Area) {
        captions.set_pieces(gpu, pieces).expect("pieces");
        assert!(!captions.is_empty());
        let (got, want) = (drawn(gpu, captions, size, area), slow_pieces(pieces, size, area));
        if pieces.len() > 5 && rounds_every_blend(gpu) {
            nearly_same(&got, &want);
        } else {
            same(&got, &want, size.0);
        }
    }

    fn check_pictures(captions: &mut Captions, gpu: &Gpu, pictures: &[Picture], size: (u32, u32), area: Area) {
        captions.set_pictures(gpu, pictures).expect("pictures");
        assert!(!captions.is_empty());
        same(&drawn(gpu, captions, size, area), &slow_pictures(pictures, size, area), size.0);
    }

    fn solid(x: i32, y: i32, size: (u32, u32), color: [u8; 4]) -> Piece {
        Piece { x, y, width: size.0, height: size.1, color, cover: vec![255; (size.0 * size.1) as usize] }
    }

    #[test]
    fn packed_covers_never_touch_each_other() {
        let mut dice = Dice(7);
        for (count, most, largest) in [(1, 9, 64), (300, 90, 4096), (900, 60, 1024), (200, 256, 512)] {
            let sizes: Vec<_> = (0..count).map(|_| (1 + dice.roll(most), 1 + dice.roll(most))).collect();
            let packed = pack(&sizes, largest);
            assert!(packed.pages.len() <= MOST_PAGES);
            let mut taken = vec![vec![false; (largest * largest) as usize]; packed.pages.len()];
            for (spot, size) in packed.spots.iter().zip(&sizes) {
                let Some(spot) = spot else {
                    assert_eq!(packed.pages.len(), MOST_PAGES);
                    continue;
                };
                let page = packed.pages[spot.page as usize];
                assert!(spot.at.0 + size.0 <= page.0 && spot.at.1 + size.1 <= page.1);
                assert!(page.0 <= largest && page.1 <= largest);
                for y in spot.at.1..spot.at.1 + size.1 {
                    for x in spot.at.0..spot.at.0 + size.0 {
                        let seat = &mut taken[spot.page as usize][(y * largest + x) as usize];
                        assert!(!*seat);
                        *seat = true;
                    }
                }
            }
        }
    }

    #[test]
    fn a_page_grows_before_a_second_one_starts() {
        assert_eq!(pack(&[(1000, 1000); 4], LARGEST).pages, [(2000, 2000)]);
        assert_eq!(pack(&[(3840, 2160); 28], LARGEST).pages.len(), 1);
        assert_eq!(pack(&[(9000, 9000); 2], LARGEST).pages.len(), 2);
        let crowded = pack(&[(9000, 9000); 6], LARGEST);
        assert_eq!(crowded.pages.len(), MOST_PAGES);
        assert_eq!(crowded.spots.iter().flatten().count(), MOST_PAGES);
    }

    #[test]
    fn cutting_keeps_only_what_can_be_seen() {
        let room = (100, 50);
        let kept = |x, y, width, height| cut((x, y), (width, height), room);
        assert_eq!(kept(-3, 2, 10, 5), Some(Cut { at: (0, 2), skip: (3, 0), size: (7, 5) }));
        assert_eq!(kept(95, 48, 10, 5), Some(Cut { at: (95, 48), skip: (0, 0), size: (5, 2) }));
        assert_eq!(kept(-10, 0, 10, 5), None);
        assert_eq!(kept(100, 0, 10, 5), None);
        assert_eq!(kept(5, 5, 0, 5), None);
        assert_eq!(kept(i32::MAX, i32::MAX, u32::MAX, u32::MAX), None);
        assert_eq!(kept(i32::MIN, i32::MIN, u32::MAX, u32::MAX).map(|cut| cut.size), Some(room));
        assert!(!whole((u32::MAX, u32::MAX), 4, 4));
        assert!(!whole((0, 10), 1, 0));
    }

    #[test]
    fn broken_places_are_refused() {
        assert_eq!(room((10.4, 0.6, 100., 50.)), Some([10., 1., 100., 50.]));
        for area in [(0., 0., 0., 9.), (0., 0., -5., 9.), (f32::NAN, 0., 9., 9.), (0., 0., f32::INFINITY, 9.)] {
            assert_eq!(room(area), None);
        }
    }

    #[test]
    fn pieces_match_a_slow_exact_blend() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            let mut dice = Dice(11);
            let half = [
                solid(20, 20, (100, 80), [255, 0, 0, 255]),
                solid(60, 50, (100, 80), [0, 255, 0, 128]),
                solid(100, 80, (100, 80), [0, 0, 255, 77]),
                solid(120, 20, (1, 200), [255, 255, 255, 200]),
                solid(121, 20, (1, 200), [0, 0, 0, 200]),
            ];
            let size = (400, 260);
            check(&mut captions, &gpu, &half, size, (0., 0., 400., 260.));
            let turned: Vec<_> = half.iter().rev().cloned().collect();
            check(&mut captions, &gpu, &turned, size, (0., 0., 400., 260.));
            let edges: Vec<_> = (0..80).map(|_| dice.piece((-60, 340), (-60, 230), (120, 90))).collect();
            check(&mut captions, &gpu, &edges, size, (0., 0., 400., 260.));
            check(&mut captions, &gpu, &edges, size, (37., 21., 300., 200.));
            check(&mut captions, &gpu, &edges, size, (36.7, 21.2, 300., 200.));
            check(&mut captions, &gpu, &edges, size, (-25., -13., 500., 330.));
            let many: Vec<_> = (0..1000).map(|_| dice.piece((-20, 400), (-20, 260), (40, 30))).collect();
            check(&mut captions, &gpu, &many, size, (0., 0., 400., 260.));
        }
    }

    #[test]
    fn a_very_wide_piece_is_drawn_whole() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            let mut dice = Dice(5);
            let cover = (0..9000 * 40).map(|_| dice.cover()).collect();
            let wide = Piece { x: -700, y: 3, width: 9000, height: 40, color: [250, 200, 20, 210], cover };
            let pieces = [wide, dice.piece((0, 9), (0, 9), (90, 40))];
            check(&mut captions, &gpu, &pieces, (8400, 50), (0., 0., 8400., 50.));
            let endless = solid(-5, 0, (20000, 2), [9, 200, 90, 255]);
            check(&mut captions, &gpu, &[endless], (16384, 4), (0., 0., 16384., 4.));
        }
    }

    #[test]
    fn order_holds_across_pages() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            captions.largest = 512;
            let mut dice = Dice(23);
            let pieces: Vec<_> = (0..60).map(|_| dice.piece((0, 300), (0, 180), (200, 200))).collect();
            check(&mut captions, &gpu, &pieces, (480, 360), (0., 0., 480., 360.));
            assert!(captions.pages.len() > 1);
        }
    }

    #[test]
    fn broken_pieces_are_skipped() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            let good = solid(5, 5, (30, 10), [10, 220, 30, 180]);
            let broken = [
                Piece { width: 0, ..good.clone() },
                Piece { height: 11, ..good.clone() },
                Piece { width: u32::MAX, height: u32::MAX, ..good.clone() },
                Piece { cover: Vec::new(), ..good.clone() },
                Piece { x: i32::MIN, ..good.clone() },
                Piece { y: i32::MAX, ..good.clone() },
            ];
            captions.set_pieces(&gpu, &broken).expect("broken pieces");
            assert!(captions.is_empty());
            let mut mixed = broken.to_vec();
            mixed.insert(3, good.clone());
            captions.set_pieces(&gpu, &mixed).expect("mixed pieces");
            let area = (0., 0., 64., 32.);
            same(&drawn(&gpu, &captions, (64, 32), area), &slow_pieces(&[good], (64, 32), area), 64);
            captions.set_pieces(&gpu, &[]).expect("nothing");
            assert!(captions.is_empty());
            assert_eq!(drawn(&gpu, &captions, (64, 32), area), backdrop((64, 32)));
        }
    }

    #[test]
    fn pictures_match_a_slow_exact_stretch() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            let mut dice = Dice(41);
            let canvas = (160, 90);
            let pictures = [
                dice.picture((10, 60), (60, 20), canvas),
                dice.picture((70, 60), (50, 20), canvas),
                dice.picture((40, 5), (30, 12), canvas),
                dice.picture((60, 10), (30, 60), canvas),
                dice.picture((150, 80), (40, 40), canvas),
                dice.picture((-6, -4), (20, 12), canvas),
            ];
            check_pictures(&mut captions, &gpu, &pictures, (160, 90), (0., 0., 160., 90.));
            check_pictures(&mut captions, &gpu, &pictures, (480, 300), (0., 15., 480., 270.));
            check_pictures(&mut captions, &gpu, &pictures, (250, 160), (11., 7., 213., 131.));
            check_pictures(&mut captions, &gpu, &pictures, (100, 60), (3., 2., 71., 40.));
            check_pictures(&mut captions, &gpu, &pictures[..1], (160, 90), (0., 0., 160., 90.));
            let mut broken = dice.picture((0, 0), (8, 8), canvas);
            broken.pixels.pop();
            let nowhere = dice.picture((0, 0), (8, 8), (0, 0));
            captions.set_pictures(&gpu, &[broken, nowhere]).expect("broken pictures");
            assert!(captions.is_empty());
        }
    }

    #[test]
    fn pictures_apart_are_drawn_apart() {
        let mut dice = Dice(3);
        let canvas = (400, 400);
        let first = dice.picture((0, 0), (10, 10), canvas);
        let far = dice.picture((300, 300), (10, 10), canvas);
        let touching = dice.picture((10, 0), (10, 10), canvas);
        let pictures = [first, far, touching];
        let groups = groups(&pictures);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].size(), (20, 10));
        assert_eq!(groups[1].size(), (10, 10));
    }

    #[test]
    fn unused_memory_is_given_back_after_a_while() {
        let gpu = software();
        let mut captions = Captions::new(&gpu).expect("captions");
        captions.set_pieces(&gpu, &[solid(0, 0, (4000, 3000), [255; 4])]).expect("large");
        assert_eq!(captions.pages[0].size, (4096, 4096));
        let start = Instant::now();
        captions.loosen(&[(200, 50)], start);
        captions.loosen(&[(200, 50)], start + PATIENCE / 2);
        assert_eq!(captions.pages.len(), 1);
        captions.loosen(&[(4000, 3000)], start + PATIENCE / 2);
        captions.loosen(&[(200, 50)], start + PATIENCE);
        assert_eq!(captions.pages.len(), 1);
        captions.loosen(&[(200, 50)], start + PATIENCE * 2);
        assert!(captions.pages.is_empty());
        check(&mut captions, &gpu, &[solid(3, 3, (20, 20), [9, 8, 7, 200])], (64, 32), (0., 0., 64., 32.));
    }

    #[test]
    fn the_card_is_left_as_it_was_found() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            captions.set_pieces(&gpu, &[solid(0, 0, (20, 20), [255; 4])]).expect("piece");
            drawn(&gpu, &captions, (64, 32), (0., 0., 64., 32.));
            let (mut blend, mut views, mut target) = (None, [const { None }; MOST_PAGES], [None]);
            unsafe {
                gpu.context.OMGetBlendState(Some(&mut blend), None, None);
                gpu.context.PSGetShaderResources(0, Some(&mut views));
                gpu.context.OMGetRenderTargets(Some(&mut target), None);
            }
            assert!(blend.is_none() && target[0].is_none());
            assert!(views.iter().all(|view: &Option<ID3D11ShaderResourceView>| view.is_none()));
        }
    }
}
