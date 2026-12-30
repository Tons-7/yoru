use std::time::Instant;

use anyhow::{Context as _, Result};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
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

use super::caption_math::{
    Group, LARGEST, MOST_PAGES, Ready, Spare, Stamp, groups, grown, packed, room, rows, stamp, visible,
};
use super::gpu::Gpu;
use super::piece::{Picture, Piece};
use super::shade::made;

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
    spare: Spare,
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

    fn write(&self, gpu: &Gpu, used: (u32, u32), covers: &[Ready]) -> Result<()> {
        fill(gpu, &self.upload, |sheet, pitch| {
            for ((left, top), row) in covers.iter().flat_map(rows) {
                unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), sheet.add(top * pitch + left), row.len()) };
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
        group.send(|pixels, row| unsafe {
            gpu.context.UpdateSubresource(&self.texture, 0, None, pixels.as_ptr().cast(), row, 0);
        });
        self.at = group.from;
        self.canvas = group.canvas;
    }
}

impl Captions {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (mut stamp, mut ink, mut lay, mut stretch) = (None, None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(made("caption/stamp")?, None, Some(&mut stamp))?;
            gpu.device.CreatePixelShader(made("caption/ink")?, None, Some(&mut ink))?;
            gpu.device.CreateVertexShader(made("caption/lay")?, None, Some(&mut lay))?;
            gpu.device.CreatePixelShader(made("caption/stretch")?, None, Some(&mut stretch))?;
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
            spare: Spare::default(),
        })
    }

    pub fn set_pieces(&mut self, gpu: &Gpu, pieces: &[Piece]) -> Result<()> {
        self.count = 0;
        self.layers.clear();
        let shown = visible(pieces, self.largest);
        let packed = packed(&shown, self.largest);
        self.loosen(&packed.pages, Instant::now());
        if shown.is_empty() {
            return Ok(());
        }
        let ready = packed.ready(&shown);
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
        let Some(size) = grown(held, used, self.largest) else {
            return Ok(());
        };
        let page = Page::new(gpu, size)?;
        match self.pages.get_mut(at) {
            Some(old) => *old = page,
            None => self.pages.push(page),
        }
        Ok(())
    }

    fn list(&mut self, gpu: &Gpu, ready: &[Ready]) -> Result<()> {
        if self.stamps.as_ref().is_none_or(|stamps| stamps.room < ready.len()) {
            self.stamps = Some(Stamps::new(gpu, ready.len().next_power_of_two().max(64))?);
        }
        let stamps = self.stamps.as_ref().context("no subtitle list")?;
        fill(gpu, &stamps.buffer, |list, _| {
            for (at, ready) in ready.iter().enumerate() {
                unsafe { list.cast::<Stamp>().add(at).write(stamp(ready)) };
            }
        })
    }

    fn loosen(&mut self, used: &[(u32, u32)], now: Instant) {
        if self.spare.is_old(self.pages.iter().map(|page| page.size), used.iter().copied(), now) {
            self.pages.clear();
            self.stamps = None;
        }
    }

    pub fn set_pictures(&mut self, gpu: &Gpu, pictures: &[Picture]) -> Result<()> {
        self.count = 0;
        self.loosen(&[], Instant::now());
        let mut old = std::mem::take(&mut self.layers);
        let mut layers = Vec::new();
        for group in groups(pictures, LARGEST) {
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
    use std::time::Duration;

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
        D3D11_USAGE_STAGING, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    use super::super::caption_math::slow::{
        Area, backdrop, broken_pictures, broken_pieces, crowded_scene, picture_scenes, piece_scenes, rounded, same,
        slow_pictures, slow_pieces, solid, wide_scenes,
    };
    use super::*;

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

    fn rounds_every_blend(gpu: &Gpu) -> bool {
        unsafe { gpu.device.GetCreationFlags() & D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0 != 0 }
    }

    fn check(captions: &mut Captions, gpu: &Gpu, pieces: &[Piece], size: (u32, u32), area: Area) {
        captions.set_pieces(gpu, pieces).expect("pieces");
        assert!(!captions.is_empty());
        let got = drawn(gpu, captions, size, area);
        if pieces.len() > 5 && rounds_every_blend(gpu) {
            rounded(&got, (pieces, size, area), 1000);
        } else {
            same(&got, &slow_pieces(pieces, size, area), size.0);
        }
    }

    #[test]
    fn pieces_match_a_slow_exact_blend() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            for (pieces, size, area) in piece_scenes() {
                check(&mut captions, &gpu, &pieces, size, area);
            }
        }
    }

    #[test]
    fn a_very_wide_piece_is_drawn_whole() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            for (pieces, size, area) in wide_scenes() {
                check(&mut captions, &gpu, &pieces, size, area);
            }
        }
    }

    #[test]
    fn order_holds_across_pages() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            captions.largest = 512;
            let (pieces, size, area) = crowded_scene();
            check(&mut captions, &gpu, &pieces, size, area);
            assert!(captions.pages.len() > 1);
        }
    }

    #[test]
    fn broken_pieces_are_skipped() {
        for gpu in cards() {
            let mut captions = Captions::new(&gpu).expect("captions");
            let good = solid(5, 5, (30, 10), [10, 220, 30, 180]);
            let mut mixed = broken_pieces(&good);
            captions.set_pieces(&gpu, &mixed).expect("broken pieces");
            assert!(captions.is_empty());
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
            for (pictures, size, area) in picture_scenes() {
                captions.set_pictures(&gpu, &pictures).expect("pictures");
                assert!(!captions.is_empty());
                same(&drawn(&gpu, &captions, size, area), &slow_pictures(&pictures, size, area), size.0);
            }
            captions.set_pictures(&gpu, &broken_pictures()).expect("broken pictures");
            assert!(captions.is_empty());
        }
    }

    #[test]
    fn unused_memory_is_given_back_after_a_while() {
        let gpu = software();
        let mut captions = Captions::new(&gpu).expect("captions");
        captions.set_pieces(&gpu, &[solid(0, 0, (4000, 3000), [255; 4])]).expect("large");
        assert_eq!(captions.pages[0].size, (4096, 4096));
        let start = Instant::now();
        captions.loosen(&[(200, 50)], start);
        assert_eq!(captions.pages.len(), 1);
        captions.loosen(&[(200, 50)], start + Duration::from_secs(9));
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
