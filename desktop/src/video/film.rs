#[path = "light.rs"]
mod light;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D};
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
use windows::core::Interface;

pub use light::Light;

use super::av::Look;
use super::film_math::{Colors, colors, covering, luma_weights, placed, taps};
use super::flow::Shot;
use super::gpu::{Gpu, blacken};
use super::light_math::{self, Shine};
pub use super::light_math::{Bright, is_hdr};
use super::shade::made;
use super::tones::Tones;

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

pub struct Page {
    pub target: ID3D11RenderTargetView,
    pub view: ID3D11ShaderResourceView,
    pub size: (u32, u32),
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

pub fn texture(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT, bind: i32) -> Result<ID3D11Texture2D> {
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

pub fn view(gpu: &Gpu, texture: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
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
            gpu.device.CreateVertexShader(made("film/cover")?, None, Some(&mut vertex))?;
            gpu.device.CreatePixelShader(made("film/color")?, None, Some(&mut first))?;
            gpu.device.CreatePixelShader(made("film/fit")?, None, Some(&mut second))?;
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

    pub fn pass(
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
        let look = &Look { matrix: light_math::matrix(look), ..*look };
        if look.shown_width <= 0 || look.shown_height <= 0 {
            bail!("the picture has no size");
        }
        if let Some(why) = light_math::refusal(look) {
            bail!(why);
        }
        let sheet = self.copy(gpu, look)?;
        let size = (look.shown_width as u32, look.shown_height as u32);
        self.page(gpu, size)?;
        self.size = size;
        self.shape = look.shown_width as f64 * look.shape / look.shown_height as f64;
        let colors = colors(look, sheet, look.texture.is_null());
        unsafe { gpu.context.UpdateSubresource(&self.colors, 0, None, (&raw const colors).cast(), 0, 0) };
        self.shine = light_math::shine(look);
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

    pub fn is_hdr(&self) -> bool {
        self.shine.is_some()
    }

    pub fn is_bright(&self) -> bool {
        self.shine.is_some() && self.screen.is_some()
    }

    pub fn screen(&self) -> Option<Bright> {
        self.screen
    }

    fn plainly(&self) -> &ID3D11PixelShader {
        self.light.as_ref().filter(|_| self.is_bright()).map_or(&self.fit, |light| &light.wide)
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
            self.lay_out(gpu, self.plainly(), (&page.view, page.size), target, self.spread(room));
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
        self.draw_through(gpu, self.plainly(), target, room, other);
    }

    pub fn draw_through(
        &self,
        gpu: &Gpu,
        shader: &ID3D11PixelShader,
        target: &ID3D11RenderTargetView,
        room: (u32, u32),
        other: (&ID3D11ShaderResourceView, (u32, u32)),
    ) {
        blacken(gpu, target);
        self.lay_out(gpu, shader, other, target, self.spread(room));
    }

    pub fn write(&self, gpu: &Gpu, target: &ID3D11RenderTargetView) {
        if let Some(page) = &self.page {
            let area = (0., 0., page.size.0 as f32, page.size.1 as f32);
            self.lay_out(gpu, self.plainly(), (&page.view, page.size), target, area);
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

    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SUBRESOURCE_DATA, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM};

    use super::super::caption::Captions;
    use super::super::film_cases::{Case, Said, Way, cases};
    use super::super::pairs;

    fn read(gpu: &Gpu, texture: &ID3D11Texture2D) -> Vec<u32> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut copy = None;
        unsafe {
            texture.GetDesc(&mut about);
            about.Usage = D3D11_USAGE_STAGING;
            about.BindFlags = 0;
            about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device.CreateTexture2D(&about, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            gpu.context.CopyResource(&copy, texture);
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let row = |at| mapped.pData.cast::<u32>().add(at * mapped.RowPitch as usize / 4);
            let row = |at| std::slice::from_raw_parts(row(at), about.Width as usize);
            (0..about.Height as usize).flat_map(row).copied().collect()
        }
    }

    pub fn drawn(
        gpu: &Gpu,
        film: &mut Film,
        room: (u32, u32),
        screen: Option<Bright>,
        draw: impl FnOnce(&Film, &ID3D11RenderTargetView),
    ) -> Vec<u32> {
        let format = if screen.is_some() { DXGI_FORMAT_R10G10B10A2_UNORM } else { DXGI_FORMAT_R8G8B8A8_UNORM };
        let texture = texture(gpu, room, format, D3D11_BIND_RENDER_TARGET.0).unwrap();
        let mut target = None;
        unsafe { gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target)).unwrap() };
        let target = target.unwrap();
        let paper = film.paper(gpu, &target, room).unwrap();
        draw(film, &paper);
        film.finish(gpu, &target);
        read(gpu, &texture)
    }

    fn on_card(gpu: &Gpu, look: &Look, both: &[u8]) -> ID3D11Texture2D {
        let description = D3D11_TEXTURE2D_DESC {
            Width: look.width as u32,
            Height: look.height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: if look.depth > 8 { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: both.as_ptr().cast(),
            SysMemPitch: look.strides[0] as u32,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        unsafe { gpu.device.CreateTexture2D(&description, Some(&data), Some(&mut texture)).unwrap() };
        texture.unwrap()
    }

    fn shown(gpu: &Gpu, case: &Case) -> Vec<u32> {
        let mut film = Film::new(gpu).unwrap();
        let mut captions = Captions::new(gpu).unwrap();
        film.set_fill(case.fill);
        film.set_screen(gpu, case.screen);
        for frame in &case.frames {
            let mut look = case.look(frame);
            let card = look.planes[2].is_null().then(|| on_card(gpu, &look, &frame.planes.concat()));
            if let Some(card) = &card {
                look.texture = card.as_raw();
            }
            film.take(gpu, &look).unwrap();
        }
        match &case.said {
            Said::Nothing => {}
            Said::Shapes(pieces) => captions.set_pieces(gpu, pieces).unwrap(),
            Said::Pictures(pictures) => captions.set_pictures(gpu, pictures).unwrap(),
        }
        drawn(gpu, &mut film, case.room, case.screen, |film, paper| {
            match case.way {
                Way::Draw => film.draw(gpu, paper, case.room),
                Way::Other => film.draw_other(gpu, paper, case.room, film.picture().unwrap()),
                Way::Write => film.write(gpu, paper),
            }
            captions.draw(gpu, paper, film.area(case.room));
        })
    }

    #[test]
    fn every_kind_of_film_is_kept_for_comparing() {
        let Ok(gpu) = Gpu::open() else { return };
        for case in cases() {
            let bytes: Vec<u8> = shown(&gpu, &case).into_iter().flat_map(u32::to_le_bytes).collect();
            assert!(bytes.iter().any(|byte| *byte != bytes[0]), "{}", case.name);
            pairs::keep(case.name, case.room, &bytes);
        }
    }
}
