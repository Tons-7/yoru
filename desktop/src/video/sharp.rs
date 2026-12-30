use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_UNORDERED_ACCESS, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER, D3D11_FILTER,
    D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_QUERY,
    D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11ComputeShader, ID3D11Query, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

use super::gpu::Gpu;
use super::shade::made;
use super::sharp_plan::{CLOCKS, Frame, Shader, Size, Times, WEIGHTS};
pub use super::sharp_plan::{Level, Mode, Plan, plan};

struct Page {
    view: ID3D11ShaderResourceView,
    target: ID3D11UnorderedAccessView,
}

struct Pass {
    shader: ID3D11ComputeShader,
    buffers: [Option<ID3D11Buffer>; 2],
    reads: Vec<Option<ID3D11ShaderResourceView>>,
    targets: [Option<ID3D11UnorderedAccessView>; 2],
    groups: Size,
}

struct Clock {
    whole: ID3D11Query,
    from: ID3D11Query,
    to: ID3D11Query,
    waiting: bool,
}

pub struct Sharp {
    plan: Plan,
    passes: Vec<Pass>,
    samplers: [Option<ID3D11SamplerState>; 2],
    output: Option<ID3D11ShaderResourceView>,
    size: Size,
    clocks: Vec<Clock>,
    times: Times,
}

fn code(shader: &Shader) -> Result<&'static [u8]> {
    let Shader { entry, wide, layers, weights, calm } = shader;
    made(&format!("sharp/{entry}/{wide}/{layers}/{weights}/{}", *calm as u8))
}

fn buffer(gpu: &Gpu, bytes: &[u8]) -> Result<Option<ID3D11Buffer>> {
    let description = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: bytes.as_ptr().cast(), ..Default::default() };
    let mut buffer = None;
    unsafe { gpu.device.CreateBuffer(&description, Some(&data), Some(&mut buffer))? };
    Ok(buffer)
}

fn frame(gpu: &Gpu, frame: &Frame) -> Result<Option<ID3D11Buffer>> {
    buffer(gpu, unsafe { std::slice::from_raw_parts((&raw const *frame).cast::<u8>(), size_of::<Frame>()) })
}

fn sampler(gpu: &Gpu, filter: D3D11_FILTER) -> Result<Option<ID3D11SamplerState>> {
    let description = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler = None;
    unsafe { gpu.device.CreateSamplerState(&description, Some(&mut sampler))? };
    Ok(sampler)
}

impl Page {
    fn new(gpu: &Gpu, size: Size, format: DXGI_FORMAT) -> Result<Self> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut view, mut target): (Option<ID3D11Texture2D>, _, _) = (None, None, None);
        unsafe {
            gpu.device.CreateTexture2D(&description, None, Some(&mut texture))?;
            let texture = texture.context("no picture memory")?;
            gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            gpu.device.CreateUnorderedAccessView(&texture, None, Some(&mut target))?;
        }
        Ok(Self { view: view.context("no picture view")?, target: target.context("no picture target")? })
    }
}

impl Clock {
    fn new(gpu: &Gpu) -> Result<Self> {
        let query = |kind: D3D11_QUERY| -> Result<ID3D11Query> {
            let mut query = None;
            let description = D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 };
            unsafe { gpu.device.CreateQuery(&description, Some(&mut query))? };
            query.context("no graphics clock")
        };
        Ok(Self {
            whole: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            from: query(D3D11_QUERY_TIMESTAMP)?,
            to: query(D3D11_QUERY_TIMESTAMP)?,
            waiting: false,
        })
    }

    fn read(&mut self, gpu: &Gpu) -> Option<Duration> {
        let mut about = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let (mut from, mut to) = (0u64, 0u64);
        let quiet = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
        let context = &gpu.context;
        let asked = unsafe {
            context
                .GetData(&self.whole, Some((&raw mut about).cast()), size_of_val(&about) as u32, quiet)
                .and_then(|_| context.GetData(&self.from, Some((&raw mut from).cast()), 8, quiet))
                .and_then(|_| context.GetData(&self.to, Some((&raw mut to).cast()), 8, quiet))
        };
        if asked.is_ok() && (about.Frequency == 0 || from == 0 || to == 0) {
            return None;
        }
        self.waiting = false;
        let sound = asked.is_ok() && !about.Disjoint.as_bool() && to >= from;
        sound.then(|| Duration::from_secs_f64((to - from) as f64 / about.Frequency as f64))
    }
}

fn prepare(gpu: &Gpu, plan: &Plan) -> Result<HashMap<Shader, ID3D11ComputeShader>> {
    let mut ready = HashMap::new();
    for shader in plan.shaders() {
        let mut held = None;
        unsafe { gpu.device.CreateComputeShader(code(&shader)?, None, Some(&mut held))? };
        ready.insert(shader, held.context("no sharpening shader")?);
    }
    Ok(ready)
}

impl Sharp {
    pub fn new(gpu: &Gpu, mode: Mode, level: Level, source: Size, shown: Size) -> Result<Self> {
        if source.0 == 0 || source.1 == 0 || shown.0 == 0 || shown.1 == 0 {
            bail!("the picture has no size");
        }
        let plan = plan(mode, level, source, shown);
        let shaders = prepare(gpu, &plan)?;
        let script = plan.script(source);
        let format = |gray: bool| if gray { DXGI_FORMAT_R16_FLOAT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
        let pages =
            script.pages.iter().map(|page| Page::new(gpu, page.size, format(page.gray))).collect::<Result<Vec<_>>>()?;
        let view = |at: usize| pages[at].view.clone();
        let mut passes = Vec::with_capacity(script.passes.len());
        for pass in script.passes {
            let mut reads = vec![pass.picture.map(view), pass.peaks.map(view)];
            reads.extend(pass.layers.iter().map(|at| Some(view(*at))));
            let weights = match pass.weights {
                Some(from) => buffer(gpu, &WEIGHTS[from])?,
                None => None,
            };
            passes.push(Pass {
                shader: shaders[&pass.shader].clone(),
                buffers: [frame(gpu, &pass.frame)?, weights],
                reads,
                targets: [0, 1].map(|at| pass.targets.get(at).map(|page| pages[*page].target.clone())),
                groups: pass.groups,
            });
        }
        Ok(Self {
            passes,
            samplers: [
                sampler(gpu, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
                sampler(gpu, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT)?,
            ],
            output: script.output.map(view),
            size: script.size,
            clocks: (0..CLOCKS).map(|_| Clock::new(gpu)).collect::<Result<_>>()?,
            times: Times::default(),
            plan,
        })
    }

    pub fn fits(&self, plan: &Plan) -> bool {
        self.plan == *plan
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn cost(&self) -> Option<Duration> {
        self.times.middle()
    }

    fn note(&mut self, gpu: &Gpu) {
        for clock in self.clocks.iter_mut().filter(|clock| clock.waiting) {
            if let Some(time) = clock.read(gpu) {
                self.times.add(time);
            }
        }
    }

    pub fn run(&mut self, gpu: &Gpu, input: &ID3D11ShaderResourceView) -> Result<ID3D11ShaderResourceView> {
        let Some(output) = self.output.clone() else {
            return Ok(input.clone());
        };
        self.note(gpu);
        let clock = self.clocks.iter_mut().find(|clock| !clock.waiting);
        let context = &gpu.context;
        unsafe {
            if let Some(clock) = &clock {
                context.Begin(&clock.whole);
                context.End(&clock.from);
            }
            context.CSSetSamplers(0, Some(&self.samplers));
            for pass in &self.passes {
                let mut reads = pass.reads.clone();
                reads[0].get_or_insert_with(|| input.clone());
                context.CSSetShader(&pass.shader, None);
                context.CSSetConstantBuffers(0, Some(&pass.buffers));
                context.CSSetShaderResources(0, Some(&reads));
                context.CSSetUnorderedAccessViews(0, 2, Some(pass.targets.as_ptr()), None);
                context.Dispatch(pass.groups.0, pass.groups.1, 1);
                context.CSSetUnorderedAccessViews(0, 2, Some([const { None }; 2].as_ptr()), None);
                context.CSSetShaderResources(0, Some(&vec![None; reads.len()]));
            }
            context.CSSetShader(None, None);
            if let Some(clock) = clock {
                context.End(&clock.to);
                context.End(&clock.whole);
                clock.waiting = true;
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_sharpening_has_its_shaders_ready() {
        for mode in [Mode::A, Mode::B, Mode::C, Mode::AA, Mode::BB, Mode::CA] {
            for level in [Level::Light, Level::Balanced, Level::Full] {
                for source in [(640, 480), (1280, 720), (1920, 1080), (3840, 2160)] {
                    for shown in [(960, 540), (1920, 1080), (2560, 1600), (3840, 2160), (7680, 4320)] {
                        for shader in plan(mode, level, source, shown).shaders() {
                            code(&shader).unwrap();
                        }
                    }
                }
            }
        }
    }
}
