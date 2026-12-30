use anyhow::{Context as _, Result};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_BUFFER;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BUFFER_DESC,
    D3D11_BUFFER_SRV, D3D11_BUFFER_SRV_0, D3D11_BUFFER_SRV_1, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DEFAULT,
    ID3D11Buffer, ID3D11ComputeShader, ID3D11PixelShader, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_UNKNOWN};

use super::super::gpu::Gpu;
use super::super::light_math::{BINS, Bright, Meter, SIDE, Shine, Tone, meter, tone};
use super::{Page, constants, made, texture, view};

pub struct Light {
    pub glow: ID3D11PixelShader,
    pub wide: ID3D11PixelShader,
    pub finish: ID3D11PixelShader,
    count: ID3D11ComputeShader,
    judge: ID3D11ComputeShader,
    tone: ID3D11Buffer,
    meter: ID3D11Buffer,
    bins: ID3D11UnorderedAccessView,
    gauge: ID3D11UnorderedAccessView,
    pub level: ID3D11ShaderResourceView,
    last: Option<f64>,
    board: Option<Page>,
}

fn list(gpu: &Gpu, each: usize, count: usize) -> Result<ID3D11Buffer> {
    let description = D3D11_BUFFER_DESC {
        ByteWidth: (each * count) as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: each as u32,
        ..Default::default()
    };
    let zeros = vec![0u8; each * count];
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: zeros.as_ptr().cast(), ..Default::default() };
    let mut buffer = None;
    unsafe { gpu.device.CreateBuffer(&description, Some(&data), Some(&mut buffer))? };
    buffer.context("no list")
}

fn writable(gpu: &Gpu, buffer: &ID3D11Buffer) -> Result<ID3D11UnorderedAccessView> {
    let mut made = None;
    unsafe { gpu.device.CreateUnorderedAccessView(buffer, None, Some(&mut made))? };
    made.context("no list to write")
}

fn readable(gpu: &Gpu, buffer: &ID3D11Buffer) -> Result<ID3D11ShaderResourceView> {
    let description = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D11_BUFFER_SRV {
                Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 1 },
            },
        },
    };
    let mut made = None;
    unsafe { gpu.device.CreateShaderResourceView(buffer, Some(&description), Some(&mut made))? };
    made.context("no list to read")
}

impl Light {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let picture = |name| -> Result<ID3D11PixelShader> {
            let mut shader = None;
            unsafe { gpu.device.CreatePixelShader(made(name)?, None, Some(&mut shader))? };
            shader.context("no shader")
        };
        let sum = |name| -> Result<ID3D11ComputeShader> {
            let mut shader = None;
            unsafe { gpu.device.CreateComputeShader(made(name)?, None, Some(&mut shader))? };
            shader.context("no shader")
        };
        let gauge = list(gpu, size_of::<[f32; 4]>(), 1)?;
        Ok(Self {
            glow: picture("light/glow")?,
            wide: picture("light/wide")?,
            finish: picture("light/finish")?,
            count: sum("light/count")?,
            judge: sum("light/judge")?,
            tone: constants(gpu, size_of::<Tone>())?,
            meter: constants(gpu, size_of::<Meter>())?,
            bins: writable(gpu, &list(gpu, size_of::<u32>(), BINS)?)?,
            level: readable(gpu, &gauge)?,
            gauge: writable(gpu, &gauge)?,
            last: None,
            board: None,
        })
    }

    pub fn aim(&self, gpu: &Gpu, shine: &Shine, screen: Option<Bright>) {
        let tone = tone(shine, screen);
        unsafe { gpu.context.UpdateSubresource(&self.tone, 0, None, (&raw const tone).cast(), 0, 0) };
    }

    pub fn measure(
        &mut self,
        gpu: &Gpu,
        shine: &Shine,
        sheets: &[Option<ID3D11ShaderResourceView>],
        colors: &ID3D11Buffer,
        even: &ID3D11SamplerState,
        size: (u32, u32),
        at: f64,
    ) {
        let meter = meter(shine, size, self.last.replace(at), at);
        let groups = meter.grid.map(|side| side.div_ceil(SIDE));
        let lists = [Some(self.bins.clone()), Some(self.gauge.clone())];
        unsafe {
            let context = &gpu.context;
            context.UpdateSubresource(&self.meter, 0, None, (&raw const meter).cast(), 0, 0);
            context.CSSetConstantBuffers(0, Some(&[Some(colors.clone())]));
            context.CSSetConstantBuffers(2, Some(&[Some(self.tone.clone()), Some(self.meter.clone())]));
            context.CSSetSamplers(0, Some(&[Some(even.clone())]));
            context.CSSetShaderResources(0, Some(sheets));
            context.CSSetUnorderedAccessViews(0, 2, Some(lists.as_ptr()), None);
            context.CSSetShader(&self.count, None);
            context.Dispatch(groups[0], groups[1], 1);
            context.CSSetShader(&self.judge, None);
            context.Dispatch(1, 1, 1);
            context.CSSetUnorderedAccessViews(0, 2, Some([const { None }; 2].as_ptr()), None);
            context.CSSetShaderResources(0, Some(&[None, None, None]));
            context.CSSetShader(None, None);
        }
    }

    pub fn lay(&self, gpu: &Gpu) {
        unsafe {
            gpu.context.PSSetConstantBuffers(2, Some(&[Some(self.tone.clone())]));
            gpu.context.PSSetShaderResources(3, Some(&[Some(self.level.clone())]));
        }
    }

    pub fn lift(&self, gpu: &Gpu) {
        unsafe { gpu.context.PSSetShaderResources(3, Some(&[None])) };
    }

    pub fn board(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<&Page> {
        if self.board.as_ref().is_none_or(|board| board.size != size) {
            self.board = None;
            self.board = Some(Page::new(gpu, size)?);
        }
        self.board.as_ref().context("no board")
    }

    pub fn drawn(&self) -> Option<&Page> {
        self.board.as_ref()
    }

    pub fn drop_board(&mut self) {
        self.board = None;
    }
}

impl Page {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let texture = texture(gpu, size, format, D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)?;
        let mut target = None;
        unsafe { gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target))? };
        Ok(Self { target: target.context("no page")?, view: view(gpu, &texture, format)?, size })
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::av::Look;
    use super::super::super::film_cases::{check_greys, check_woven};
    use super::super::Film;
    use super::super::tests::drawn as finished;
    use super::*;

    fn drawn(gpu: &Gpu, look: &Look, screen: Option<Bright>) -> Vec<u32> {
        let size = (look.width as u32, look.height as u32);
        let mut film = Film::new(gpu).unwrap();
        film.set_screen(gpu, screen);
        film.take(gpu, look).unwrap();
        finished(gpu, &mut film, size, screen, |film, paper| film.draw(gpu, paper, size))
    }

    #[test]
    fn woven_rows_are_smoothed_only_where_they_comb() {
        let Ok(gpu) = Gpu::open() else { return };
        check_woven(|look| drawn(&gpu, look, None));
    }

    #[test]
    fn greys_follow_the_published_curve_on_every_screen() {
        let Ok(gpu) = Gpu::open() else { return };
        check_greys(|look, screen| drawn(&gpu, look, screen));
    }
}
