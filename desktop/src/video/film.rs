#[path = "light.rs"]
mod light;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_TEX2D_SRV, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_SAMPLE_DESC,
};
use windows::core::{Interface, PCSTR, s};

pub use light::Bright;
use light::{Light, Shine};

use super::av::Look;
use super::flow::Shot;
use super::gpu::{Gpu, blacken};
use super::tones::Tones;

const CODE: &str = include_str!("film.hlsl");
const BT709: i32 = 1;
const FCC: i32 = 4;
const BT470BG: i32 = 5;
const SMPTE170M: i32 = 6;
const SMPTE240M: i32 = 7;
const BT2020: [i32; 2] = [9, 10];
const TOP_LEFT: i32 = 3;
const CENTER: i32 = 2;
const MOST_TAPS: f32 = 8.;
const WIDEST: f64 = 16384.;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Colors {
    frame: [f32; 4],
    rows: [[f32; 4]; 3],
    shift: [f32; 2],
    edge: [f32; 2],
    gain: f32,
    planar: f32,
    woven: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sizes {
    source: [f32; 2],
    taps: [f32; 2],
}

struct Sheet {
    texture: ID3D11Texture2D,
    views: Vec<ID3D11ShaderResourceView>,
    size: (u32, u32),
    format: DXGI_FORMAT,
}

struct Page {
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

pub struct Film {
    cover: ID3D11VertexShader,
    color: ID3D11PixelShader,
    fit: ID3D11PixelShader,
    even: ID3D11SamplerState,
    colors: ID3D11Buffer,
    sizes: ID3D11Buffer,
    sheets: Vec<Sheet>,
    page: Option<Page>,
    size: (u32, u32),
    shape: f64,
    fill: bool,
    tones: Tones,
    light: Option<Light>,
    shine: Option<Shine>,
    screen: Option<Bright>,
}

pub fn is_hdr(look: &Look) -> bool {
    light::shine(look).is_some()
}

fn luma_weights(look: &Look) -> (f64, f64) {
    match look.matrix {
        BT709 => (0.2126, 0.0722),
        FCC => (0.30, 0.11),
        BT470BG | SMPTE170M => (0.299, 0.114),
        SMPTE240M => (0.212, 0.087),
        matrix if BT2020.contains(&matrix) => (0.2627, 0.0593),
        _ if look.shown_height > 576 || look.shown_width > 1024 => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    }
}

fn rows(look: &Look) -> [[f32; 4]; 3] {
    let (red, blue) = luma_weights(look);
    let green = 1. - red - blue;
    let top = ((1u32 << look.depth) - 1) as f64;
    let unit = (1u32 << (look.depth - 8)) as f64;
    let (light, black, tint) =
        if look.full_range != 0 { (1., 0., 1.) } else { (top / (219. * unit), 16. / 219., top / (224. * unit)) };
    let middle = 128. * unit / top;
    let row = |u: f64, v: f64| {
        let (u, v) = (u * tint, v * tint);
        [light as f32, u as f32, v as f32, (-black - (u + v) * middle) as f32]
    };
    let to_red = 2. * (1. - red);
    let to_blue = 2. * (1. - blue);
    [row(0., to_red), row(-to_blue * blue / green, -to_red * red / green), row(to_blue, 0.)]
}

fn colors(look: &Look, sheet: (u32, u32)) -> Colors {
    let (width, height) = (sheet.0 as f32, sheet.1 as f32);
    let planar = look.texture.is_null();
    let halved = |shift: i32| shift > 0;
    let side = halved(look.chroma_x) && look.siting != CENTER;
    let up = halved(look.chroma_y) && look.siting == TOP_LEFT;
    let right = (look.left + look.shown_width) as f32 - 0.5 * (1 << look.chroma_x) as f32;
    let bottom = (look.top + look.shown_height) as f32 - 0.5 * (1 << look.chroma_y) as f32;
    Colors {
        frame: [
            look.left as f32 / width,
            look.top as f32 / height,
            look.shown_width as f32 / width,
            look.shown_height as f32 / height,
        ],
        rows: rows(look),
        shift: [if side { 0.5 / width } else { 0. }, if up { 0.5 / height } else { 0. }],
        edge: [right / width, bottom / height],
        gain: match (planar, look.depth) {
            (_, 8) => 1.,
            (true, depth) => 65535. / ((1u32 << depth) - 1) as f32,
            (false, depth) => 65535. / ((((1u32 << depth) - 1) << (16 - depth)) as f32),
        },
        planar: planar as u8 as f32,
        woven: match look.interlaced {
            0 => [0.; 2],
            _ => [1. / height, 1. / (sheet.1.div_ceil(1 << look.chroma_y)) as f32],
        },
    }
}

fn placed(shape: f64, room: (u32, u32)) -> (f32, f32, f32, f32) {
    let (width, height) = (room.0 as f64, room.1 as f64);
    let (wide, high) = if width / height > shape { (height * shape, height) } else { (width, width / shape) };
    let (wide, high) = (wide.round().max(1.), high.round().max(1.));
    (((width - wide) / 2.).floor() as f32, ((height - high) / 2.).floor() as f32, wide as f32, high as f32)
}

fn covering(shape: f64, room: (u32, u32)) -> (f32, f32, f32, f32) {
    let (width, height) = (room.0 as f64, room.1 as f64);
    let (wide, high) = if width / height > shape { (width, width / shape) } else { (height * shape, height) };
    let (wide, high) = (wide.round().max(1.), high.round().max(1.));
    if !wide.max(high).is_finite() || wide.max(high) > WIDEST {
        return placed(shape, room);
    }
    (((width - wide) / 2.).floor() as f32, ((height - high) / 2.).floor() as f32, wide as f32, high as f32)
}

fn taps(source: u32, shown: f32) -> f32 {
    let ratio = source as f32 / shown;
    if ratio <= 1.05 { 1. } else { (ratio * 2.).ceil().min(MOST_TAPS) }
}

pub fn compile(source: &str, entry: PCSTR, model: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut trouble): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let bytes = |blob: &ID3DBlob| unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
    };
    let made = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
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
        bail!("preparing the picture: {error} {}", String::from_utf8_lossy(&why));
    }
    Ok(bytes(&code.context("no picture code")?))
}

pub fn constants(gpu: &Gpu, size: usize) -> Result<ID3D11Buffer> {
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

fn texture(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT, bind: i32) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind as u32,
        ..Default::default()
    };
    let mut texture = None;
    unsafe { gpu.device.CreateTexture2D(&description, None, Some(&mut texture))? };
    texture.context("no picture memory")
}

fn view(gpu: &Gpu, texture: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
    let description = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
        },
    };
    let mut view = None;
    unsafe { gpu.device.CreateShaderResourceView(texture, Some(&description), Some(&mut view))? };
    view.context("no picture view")
}

impl Sheet {
    fn new(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT) -> Result<Self> {
        let texture = texture(gpu, size, format, D3D11_BIND_SHADER_RESOURCE.0)?;
        let formats = match format {
            DXGI_FORMAT_NV12 => vec![DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM],
            DXGI_FORMAT_P010 => vec![DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM],
            other => vec![other],
        };
        let views = formats.into_iter().map(|format| view(gpu, &texture, format)).collect::<Result<_>>()?;
        Ok(Self { texture, views, size, format })
    }
}

impl Film {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let cover = compile(CODE, s!("cover"), s!("vs_5_0"))?;
        let color = compile(CODE, s!("color"), s!("ps_5_0"))?;
        let fit = compile(CODE, s!("fit"), s!("ps_5_0"))?;
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let (mut vertex, mut first, mut second, mut even) = (None, None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(&cover, None, Some(&mut vertex))?;
            gpu.device.CreatePixelShader(&color, None, Some(&mut first))?;
            gpu.device.CreatePixelShader(&fit, None, Some(&mut second))?;
            gpu.device.CreateSamplerState(&sampler, Some(&mut even))?;
        }
        Ok(Self {
            cover: vertex.context("no shader")?,
            color: first.context("no shader")?,
            fit: second.context("no shader")?,
            even: even.context("no sampler")?,
            colors: constants(gpu, size_of::<Colors>())?,
            sizes: constants(gpu, size_of::<Sizes>())?,
            sheets: Vec::new(),
            page: None,
            size: (0, 0),
            shape: 16. / 9.,
            fill: false,
            tones: Tones::hd(),
            light: None,
            shine: None,
            screen: None,
        })
    }

    fn sheet(&mut self, gpu: &Gpu, at: usize, size: (u32, u32), format: DXGI_FORMAT) -> Result<&Sheet> {
        let fits = self.sheets.get(at).is_some_and(|sheet| sheet.size == size && sheet.format == format);
        if !fits {
            self.sheets.truncate(at);
            self.sheets.push(Sheet::new(gpu, size, format)?);
        }
        Ok(&self.sheets[at])
    }

    fn copy(&mut self, gpu: &Gpu, look: &Look) -> Result<(u32, u32)> {
        if !look.texture.is_null() {
            let source = unsafe { ID3D11Texture2D::from_raw_borrowed(&look.texture) }.context("no decoded picture")?;
            let mut about = D3D11_TEXTURE2D_DESC::default();
            unsafe { source.GetDesc(&mut about) };
            if about.Format != DXGI_FORMAT_NV12 && about.Format != DXGI_FORMAT_P010 {
                bail!("the graphics card gave an unknown picture format");
            }
            let sheet = self.sheet(gpu, 0, (about.Width, about.Height), about.Format)?;
            unsafe {
                gpu.context.CopySubresourceRegion(&sheet.texture, 0, 0, 0, 0, source, look.slice as u32, None);
            }
            self.sheets.truncate(1);
            return Ok((about.Width, about.Height));
        }
        let whole = (look.width as u32, look.height as u32);
        let format = if look.depth > 8 { DXGI_FORMAT_R16_UNORM } else { DXGI_FORMAT_R8_UNORM };
        for at in 0..3 {
            let halved = |size: u32, shift: i32| if at == 0 { size } else { (size + (1 << shift) - 1) >> shift };
            let size = (halved(whole.0, look.chroma_x), halved(whole.1, look.chroma_y));
            if look.planes[at].is_null() || look.strides[at] <= 0 {
                bail!("the picture is incomplete");
            }
            let sheet = self.sheet(gpu, at, size, format)?;
            unsafe {
                gpu.context.UpdateSubresource(
                    &sheet.texture,
                    0,
                    None,
                    look.planes[at].cast(),
                    look.strides[at] as u32,
                    0,
                );
            }
        }
        Ok(whole)
    }

    fn page(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<()> {
        if self.page.as_ref().is_none_or(|page| page.size != size) {
            self.page = Some(Page::new(gpu, size)?);
        }
        Ok(())
    }

    fn pass(
        &self,
        gpu: &Gpu,
        shader: &ID3D11PixelShader,
        views: &[Option<ID3D11ShaderResourceView>],
        target: &ID3D11RenderTargetView,
        area: (f32, f32, f32, f32),
    ) {
        let viewport = D3D11_VIEWPORT {
            TopLeftX: area.0,
            TopLeftY: area.1,
            Width: area.2,
            Height: area.3,
            MinDepth: 0.,
            MaxDepth: 1.,
        };
        unsafe {
            let context = &gpu.context;
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.cover, None);
            context.PSSetShader(shader, None);
            context.PSSetSamplers(0, Some(&[Some(self.even.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.colors.clone()), Some(self.sizes.clone())]));
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.RSSetViewports(Some(&[viewport]));
            context.PSSetShaderResources(0, Some(views));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[None, None, None]));
            context.OMSetRenderTargets(None, None);
        }
    }

    pub fn load(&mut self, gpu: &Gpu, shot: &Shot) -> Result<()> {
        self.take(gpu, &shot.look)
    }

    fn take(&mut self, gpu: &Gpu, look: &Look) -> Result<()> {
        let look = &Look { matrix: light::matrix(look), ..*look };
        if look.shown_width <= 0 || look.shown_height <= 0 {
            bail!("the picture has no size");
        }
        if let Some(why) = light::refusal(look) {
            bail!(why);
        }
        let sheet = self.copy(gpu, look)?;
        let size = (look.shown_width as u32, look.shown_height as u32);
        self.page(gpu, size)?;
        self.size = size;
        self.shape = look.shown_width as f64 * look.shape / look.shown_height as f64;
        let colors = colors(look, sheet);
        unsafe { gpu.context.UpdateSubresource(&self.colors, 0, None, (&raw const colors).cast(), 0, 0) };
        self.shine = light::shine(look);
        self.tones = match &self.shine {
            Some(_) => Tones::hd(),
            None => Tones::new(luma_weights(look), look.full_range != 0),
        };
        let views = self.views();
        if let Some(shine) = &self.shine {
            let light = match &mut self.light {
                Some(light) => light,
                missing => missing.insert(Light::new(gpu)?),
            };
            light.aim(gpu, shine, self.screen);
            light.measure(gpu, shine, &views, &self.colors, &self.even, size, look.at);
        }
        self.develop(gpu, &views);
        Ok(())
    }

    fn views(&self) -> Vec<Option<ID3D11ShaderResourceView>> {
        self.sheets.iter().flat_map(|sheet| &sheet.views).cloned().map(Some).collect()
    }

    fn develop(&self, gpu: &Gpu, views: &[Option<ID3D11ShaderResourceView>]) {
        let Some(page) = &self.page else {
            return;
        };
        let area = (0., 0., page.size.0 as f32, page.size.1 as f32);
        match &self.light {
            Some(light) if self.shine.is_some() => {
                light.lay(gpu);
                self.pass(gpu, &light.glow, views, &page.target, area);
                light.lift(gpu);
            }
            _ => self.pass(gpu, &self.color, views, &page.target, area),
        }
    }

    pub fn set_screen(&mut self, gpu: &Gpu, screen: Option<Bright>) -> bool {
        if self.screen == screen {
            return false;
        }
        self.screen = screen;
        let (Some(shine), Some(light)) = (&self.shine, &mut self.light) else {
            return false;
        };
        if screen.is_none() {
            light.drop_board();
        }
        light.aim(gpu, shine, screen);
        self.develop(gpu, &self.views());
        true
    }

    pub fn is_bright(&self) -> bool {
        self.shine.is_some() && self.screen.is_some()
    }

    pub fn paper(
        &mut self,
        gpu: &Gpu,
        target: &ID3D11RenderTargetView,
        room: (u32, u32),
    ) -> Result<ID3D11RenderTargetView> {
        match &mut self.light {
            Some(light) if self.shine.is_some() && self.screen.is_some() => Ok(light.board(gpu, room)?.target.clone()),
            _ => Ok(target.clone()),
        }
    }

    pub fn finish(&self, gpu: &Gpu, target: &ID3D11RenderTargetView) {
        let Some(light) = self.light.as_ref().filter(|_| self.is_bright()) else {
            return;
        };
        let Some(board) = light.drawn() else {
            return;
        };
        light.lay(gpu);
        let area = (0., 0., board.size.0 as f32, board.size.1 as f32);
        self.pass(gpu, &light.finish, &[Some(board.view.clone())], target, area);
        light.lift(gpu);
    }

    pub fn area(&self, room: (u32, u32)) -> (f32, f32, f32, f32) {
        placed(self.shape, room)
    }

    pub fn spread(&self, room: (u32, u32)) -> (f32, f32, f32, f32) {
        if self.fill { covering(self.shape, room) } else { self.area(room) }
    }

    pub fn set_fill(&mut self, fill: bool) -> bool {
        std::mem::replace(&mut self.fill, fill) != fill
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn shape(&self) -> f64 {
        self.shape
    }

    pub fn tones(&self) -> Tones {
        self.tones
    }

    pub fn draw(&self, gpu: &Gpu, target: &ID3D11RenderTargetView, room: (u32, u32)) {
        blacken(gpu, target);
        if let Some(page) = &self.page {
            let shader = self.light.as_ref().filter(|_| self.is_bright()).map_or(&self.fit, |light| &light.wide);
            self.lay_out(gpu, shader, (&page.view, page.size), target, self.spread(room));
        }
    }

    pub fn picture(&self) -> Option<(&ID3D11ShaderResourceView, (u32, u32))> {
        self.page.as_ref().map(|page| (&page.view, page.size))
    }

    pub fn become_made(&mut self, size: (u32, u32), shape: f64) {
        (self.size, self.shape) = (size, shape);
    }

    pub fn draw_other(
        &self,
        gpu: &Gpu,
        target: &ID3D11RenderTargetView,
        room: (u32, u32),
        other: (&ID3D11ShaderResourceView, (u32, u32)),
    ) {
        blacken(gpu, target);
        self.lay_out(gpu, &self.fit, other, target, self.spread(room));
    }

    pub fn write(&self, gpu: &Gpu, target: &ID3D11RenderTargetView) {
        if let Some(page) = &self.page {
            let area = (0., 0., page.size.0 as f32, page.size.1 as f32);
            self.lay_out(gpu, &self.fit, (&page.view, page.size), target, area);
        }
    }

    fn lay_out(
        &self,
        gpu: &Gpu,
        shader: &ID3D11PixelShader,
        (view, size): (&ID3D11ShaderResourceView, (u32, u32)),
        target: &ID3D11RenderTargetView,
        area: (f32, f32, f32, f32),
    ) {
        let sizes =
            Sizes { source: [size.0 as f32, size.1 as f32], taps: [taps(size.0, area.2), taps(size.1, area.3)] };
        unsafe { gpu.context.UpdateSubresource(&self.sizes, 0, None, (&raw const sizes).cast(), 0, 0) };
        self.pass(gpu, shader, &[Some(view.clone())], target, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(depth: i32, full: bool) -> Look {
        Look {
            at: 0.,
            lasts: 0.04,
            texture: std::ptr::null_mut(),
            slice: 0,
            width: 1920,
            height: 1080,
            left: 0,
            top: 0,
            shown_width: 1920,
            shown_height: 1080,
            shape: 1.,
            depth,
            chroma_x: 1,
            chroma_y: 1,
            matrix: BT709,
            primaries: 1,
            transfer: 1,
            full_range: full as i32,
            siting: 0,
            planes: [std::ptr::null(); 3],
            strides: [0; 3],
            dolby_only: 0,
            interlaced: 0,
            brightest: 0,
            average: 0,
            master_peak: 0.,
            master_black: 0.,
        }
    }

    fn shown(look: &Look, yuv: [f64; 3]) -> [f64; 3] {
        let top = ((1u32 << look.depth) - 1) as f64;
        rows(look).map(|row| (0..3).map(|at| row[at] as f64 * yuv[at] / top).sum::<f64>() + row[3] as f64)
    }

    fn near(got: [f64; 3], want: [f64; 3]) {
        for at in 0..3 {
            assert!((got[at] - want[at]).abs() < 0.004, "{got:?} is not {want:?}");
        }
    }

    #[test]
    fn black_white_and_red_come_out_right() {
        near(shown(&look(8, false), [16., 128., 128.]), [0.; 3]);
        near(shown(&look(8, false), [235., 128., 128.]), [1.; 3]);
        near(shown(&look(10, false), [64., 512., 512.]), [0.; 3]);
        near(shown(&look(10, false), [940., 512., 512.]), [1.; 3]);
        near(shown(&look(8, true), [0., 128., 128.]), [0.; 3]);
        near(shown(&look(8, true), [255., 128., 128.]), [1.; 3]);
        near(shown(&look(8, false), [63., 102., 240.]), [1., 0., 0.]);
    }

    #[test]
    fn every_bit_depth_reaches_full_brightness() {
        let mut card = look(10, false);
        card.texture = std::ptr::dangling_mut::<std::ffi::c_void>();
        assert!((colors(&card, (1920, 1088)).gain * (1023 << 6) as f32 / 65535. - 1.).abs() < 1e-5);
        assert!((colors(&look(10, false), (1920, 1080)).gain * 1023. / 65535. - 1.).abs() < 1e-5);
    }

    #[test]
    fn hidden_rows_below_the_picture_are_left_out() {
        let colors = colors(&look(8, false), (1920, 1088));
        assert!((colors.frame[3] - 1080. / 1088.).abs() < 1e-6);
        assert!((colors.edge[1] - 1079. / 1088.).abs() < 1e-6);
    }

    #[test]
    fn the_picture_keeps_its_shape() {
        assert_eq!(placed(16. / 9., (1920, 1080)), (0., 0., 1920., 1080.));
        assert_eq!(placed(16. / 9., (2560, 1600)), (0., 80., 2560., 1440.));
        assert_eq!(placed(4. / 3., (1920, 1080)), (240., 0., 1440., 1080.));
    }

    #[test]
    fn a_filled_screen_has_no_bars_and_crops_around_the_middle() {
        assert_eq!(covering(16. / 9., (1920, 1080)), (0., 0., 1920., 1080.));
        assert_eq!(covering(16. / 9., (2560, 1600)), (-142., 0., 2844., 1600.));
        assert_eq!(covering(4. / 3., (1920, 1080)), (0., -180., 1920., 1440.));
        assert_eq!(covering(1920. / 816., (1920, 1080)), (-311., 0., 2541., 1080.));
        for room in [(1, 1), (333, 777), (3840, 1600)] {
            for shape in [0.5, 4. / 3., 16. / 9., 2.39] {
                let (left, top, wide, high) = covering(shape, room);
                assert!(left <= 0. && top <= 0.);
                assert!(left + wide >= room.0 as f32 && top + high >= room.1 as f32);
            }
        }
        assert_eq!(covering(200., (1920, 1080)), placed(200., (1920, 1080)));
    }

    #[test]
    fn only_shrinking_averages() {
        assert_eq!(taps(1920, 2560.), 1.);
        assert_eq!(taps(1920, 1920.), 1.);
        assert_eq!(taps(3840, 1920.), 4.);
    }
}
