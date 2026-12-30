use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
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
use windows::core::PCSTR;

use super::gpu::Gpu;

const CODE: &str = include_str!("sharp.hlsl");
const WEIGHTS: &[u8] = include_bytes!("sharp.weights");
const WORTH_GROWING: f64 = 1.2;
const WORTH_SHRINKING: f64 = 0.85;
const LAYERS: usize = 7;
const GROUP: u32 = 8;
const MOST_TAPS: u32 = 8;
const CLOCKS: usize = 4;
const TIMES: usize = 24;
const ENOUGH_TIMES: usize = 8;

type Size = (u32, u32);

static COMPILED: Mutex<Option<HashMap<Shader, Vec<u8>>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    A,
    B,
    C,
    AA,
    BB,
    CA,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Light,
    Balanced,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Net {
    Restore,
    RestoreSoft,
    RestoreSmall,
    RestoreSoftSmall,
    Grow,
    GrowClean,
    GrowSmall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Shrink(Size),
    Resize(Size),
    Lines,
    Net(Net),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    steps: Vec<Step>,
    calm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Shader {
    entry: &'static str,
    wide: usize,
    layers: usize,
    weights: usize,
    calm: bool,
}

#[repr(C)]
struct Frame {
    source: [f32; 2],
    made: [f32; 2],
    taps: [u32; 2],
    unused: [u32; 2],
}

#[derive(Clone)]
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

struct Work<'a> {
    gpu: &'a Gpu,
    shaders: HashMap<Shader, ID3D11ComputeShader>,
    layers: Vec<(Size, Vec<Page>)>,
    peaks: Option<Page>,
    passes: Vec<Pass>,
}

pub struct Sharp {
    plan: Plan,
    passes: Vec<Pass>,
    samplers: [Option<ID3D11SamplerState>; 2],
    output: Option<ID3D11ShaderResourceView>,
    size: Size,
    clocks: Vec<Clock>,
    times: Vec<Duration>,
    next_time: usize,
}

impl Net {
    fn wide(self) -> usize {
        match self {
            Net::RestoreSmall | Net::RestoreSoftSmall | Net::GrowSmall => 1,
            _ => 2,
        }
    }

    fn grows(self) -> bool {
        matches!(self, Net::Grow | Net::GrowClean | Net::GrowSmall)
    }

    fn colors(self) -> usize {
        if self.grows() && self.wide() == 2 { 3 } else { 1 }
    }

    fn thinking(self) -> usize {
        if !self.grows() && self.wide() == 2 { LAYERS } else { LAYERS - 1 }
    }

    fn weights(self) -> [usize; 3] {
        let (wide, colors) = (self.wide(), self.colors());
        [28 * wide, 72 * wide * wide + wide, LAYERS * wide * colors * 8 + colors]
    }

    fn total(self) -> usize {
        let [begin, think, end] = self.weights();
        begin + think * self.thinking() + end
    }

    fn start(self) -> usize {
        let order = [
            Net::Restore,
            Net::RestoreSoft,
            Net::RestoreSmall,
            Net::RestoreSoftSmall,
            Net::Grow,
            Net::GrowClean,
            Net::GrowSmall,
        ];
        order.into_iter().take_while(|net| *net != self).map(Net::total).sum()
    }
}

fn grows(size: Size, shown: Size) -> bool {
    shown.0 as f64 > size.0 as f64 * WORTH_GROWING && shown.1 as f64 > size.1 as f64 * WORTH_GROWING
}

fn within(size: Size, shown: Size, most: u32) -> bool {
    shown.0 < size.0 * most && shown.1 < size.1 * most
}

fn doubled(size: Size) -> Size {
    (size.0 * 2, size.1 * 2)
}

pub fn plan(mode: Mode, level: Level, source: Size, shown: Size) -> Plan {
    let mut steps = Vec::new();
    let mut start = source;
    if (shown.0 as f64) < source.0 as f64 * WORTH_SHRINKING {
        steps.push(Step::Shrink(shown));
        start = shown;
    }
    let (first, again) = restores(mode, level);
    if level == Level::Light {
        steps.push(Step::Lines);
    }
    steps.extend(first.map(Step::Net));
    let mut size = start;
    let mut fitted = None;
    if grows(start, shown) {
        steps.push(Step::Net(match (level, mode) {
            (Level::Full, Mode::C | Mode::CA) => Net::GrowClean,
            (Level::Full, _) => Net::Grow,
            _ => Net::GrowSmall,
        }));
        size = doubled(start);
        let half = (shown.0.div_ceil(2), shown.1.div_ceil(2));
        if within(start, shown, 2) {
            fitted = Some(shown);
        } else if grows(size, shown) && within(size, shown, 2) {
            fitted = Some(half);
        }
    }
    let early = level == Level::Full && mode == Mode::AA;
    if early {
        steps.extend(again.map(Step::Net));
    }
    if let Some(fitted) = fitted {
        steps.push(Step::Resize(fitted));
        size = fitted;
    }
    if !early {
        steps.extend(again.map(Step::Net));
    }
    if grows(size, shown) {
        steps.push(Step::Net(Net::GrowSmall));
    }
    while matches!(steps.last(), Some(Step::Shrink(_) | Step::Resize(_))) {
        steps.pop();
    }
    Plan { calm: level != Level::Light && !steps.is_empty(), steps }
}

fn restores(mode: Mode, level: Level) -> (Option<Net>, Option<Net>) {
    let full = level == Level::Full;
    let (hard, soft) = if full { (Net::Restore, Net::RestoreSoft) } else { (Net::RestoreSmall, Net::RestoreSoftSmall) };
    match mode {
        _ if level == Level::Light => (None, None),
        Mode::A => (Some(hard), None),
        Mode::B => (Some(soft), None),
        Mode::C => (None, None),
        Mode::AA => (Some(hard), Some(Net::RestoreSmall)),
        Mode::BB => (Some(soft), Some(Net::RestoreSoftSmall)),
        Mode::CA => (None, Some(Net::RestoreSmall)),
    }
}

fn taps(source: u32, made: u32) -> u32 {
    (source * 2).div_ceil(made).clamp(1, MOST_TAPS)
}

fn compile(shader: Shader) -> Result<Vec<u8>> {
    let (mut code, mut trouble): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let bytes = |blob: &ID3DBlob| unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
    };
    let colors = if shader.wide == 2 { 3 } else { 1 };
    let settings = [
        ("WIDE", shader.wide),
        ("LAYERS", shader.layers),
        ("WEIGHTS", shader.weights),
        ("COLORS", colors),
        ("CALM", shader.calm as usize),
    ];
    let text = settings.map(|(name, value)| format!("#define {name} {value}\n")).concat() + CODE;
    let entry = format!("{}\0", shader.entry);
    let made = unsafe {
        D3DCompile(
            text.as_ptr().cast(),
            text.len(),
            None,
            None,
            None,
            PCSTR(entry.as_ptr()),
            windows::core::s!("cs_5_0"),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut trouble),
        )
    };
    if let Err(error) = made {
        let why = trouble.as_ref().map(bytes).unwrap_or_default();
        bail!("preparing the sharper picture: {error} {}", String::from_utf8_lossy(&why));
    }
    Ok(bytes(&code.context("no sharpening code")?))
}

fn compiled(wanted: &[Shader]) -> Result<Vec<Vec<u8>>> {
    let mut held = COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
    let held = held.get_or_insert_default();
    let missing: Vec<_> = wanted.iter().copied().filter(|shader| !held.contains_key(shader)).collect();
    let fresh = std::thread::scope(|scope| {
        let running: Vec<_> = missing.iter().map(|shader| scope.spawn(|| compile(*shader))).collect();
        running
            .into_iter()
            .map(|one| one.join().unwrap_or_else(|_| bail!("preparing the sharper picture stopped")))
            .collect::<Result<Vec<_>>>()
    })?;
    held.extend(missing.into_iter().zip(fresh));
    Ok(wanted.iter().map(|shader| held[shader].clone()).collect())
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

impl Shader {
    fn plain(entry: &'static str) -> Self {
        Self { entry, wide: 1, layers: 1, weights: 1, calm: false }
    }

    fn net(net: Net, calm: bool) -> [Self; 3] {
        let (wide, [begin, think, end]) = (net.wide(), net.weights());
        let last = if net.grows() { "grow" } else { "restore" };
        [
            Self { entry: "begin", wide, layers: 1, weights: begin, calm: false },
            Self { entry: "think", wide, layers: wide, weights: think, calm: false },
            Self { entry: last, wide, layers: LAYERS * wide, weights: end, calm },
        ]
    }
}

impl Plan {
    fn calms(&self, at: usize) -> bool {
        self.calm && at + 1 == self.steps.len()
    }

    fn shaders(&self) -> Vec<Shader> {
        let mut all = Vec::new();
        if self.calm {
            all.extend(["brightest_across", "brightest_down"].map(Shader::plain));
        }
        for (at, step) in self.steps.iter().enumerate() {
            match step {
                Step::Shrink(_) => all.push(Shader::plain("shrink")),
                Step::Resize(_) => all.push(Shader::plain("resize")),
                Step::Lines => all.extend(["lines_across", "lines_down"].map(Shader::plain)),
                Step::Net(net) => all.extend(Shader::net(*net, self.calms(at))),
            }
        }
        let mut seen = HashSet::new();
        all.retain(|shader| seen.insert(*shader));
        all
    }
}

impl Work<'_> {
    fn prepare(&mut self, plan: &Plan) -> Result<()> {
        let wanted = plan.shaders();
        for (shader, code) in wanted.iter().zip(compiled(&wanted)?) {
            let mut made = None;
            unsafe { self.gpu.device.CreateComputeShader(&code, None, Some(&mut made))? };
            self.shaders.insert(*shader, made.context("no sharpening shader")?);
        }
        Ok(())
    }

    fn layers(&mut self, size: Size, count: usize) -> Result<Vec<Page>> {
        let at = match self.layers.iter().position(|(held, _)| *held == size) {
            Some(at) => at,
            None => {
                self.layers.push((size, Vec::new()));
                self.layers.len() - 1
            }
        };
        let pages = &mut self.layers[at].1;
        while pages.len() < count {
            pages.push(Page::new(self.gpu, size, DXGI_FORMAT_R16G16B16A16_FLOAT)?);
        }
        Ok(pages[..count].to_vec())
    }

    fn page(&self, size: Size) -> Result<Page> {
        Page::new(self.gpu, size, DXGI_FORMAT_R16G16B16A16_FLOAT)
    }

    fn pass(
        &mut self,
        shader: Shader,
        weights: Option<ID3D11Buffer>,
        sizes: (Size, Size),
        picture: Option<&Page>,
        layers: &[Page],
        targets: &[Page],
    ) -> Result<()> {
        let (source, made) = sizes;
        let frame = Frame {
            source: [1. / source.0 as f32, 1. / source.1 as f32],
            made: [1. / made.0 as f32, 1. / made.1 as f32],
            taps: [taps(source.0, made.0), taps(source.1, made.1)],
            unused: [0; 2],
        };
        let bytes = unsafe { std::slice::from_raw_parts((&raw const frame).cast::<u8>(), size_of::<Frame>()) };
        let peaks = if shader.calm { self.peaks.as_ref() } else { None };
        let mut reads = vec![picture.map(|page| page.view.clone()), peaks.map(|page| page.view.clone())];
        reads.extend(layers.iter().map(|page| Some(page.view.clone())));
        let area = if shader.entry == "grow" { source } else { made };
        self.passes.push(Pass {
            shader: self.shaders[&shader].clone(),
            buffers: [buffer(self.gpu, bytes)?, weights],
            reads,
            targets: [0, 1].map(|at| targets.get(at).map(|page| page.target.clone())),
            groups: (area.0.div_ceil(GROUP), area.1.div_ceil(GROUP)),
        });
        Ok(())
    }

    fn two(&mut self, entries: [&'static str; 2], picture: Option<&Page>, size: Size, target: &Page) -> Result<()> {
        let between = self.layers(size, 1)?;
        self.pass(Shader::plain(entries[0]), None, (size, size), picture, &[], &between)?;
        self.pass(Shader::plain(entries[1]), None, (size, size), picture, &between, std::slice::from_ref(target))
    }

    fn net(&mut self, net: Net, calm: bool, picture: Option<&Page>, size: Size) -> Result<(Page, Size)> {
        let (wide, [begin, think, end]) = (net.wide(), net.weights());
        let shaders = Shader::net(net, calm);
        let layers = self.layers(size, LAYERS * wide)?;
        let slot = |at: usize| &layers[at % LAYERS * wide..][..wide];
        let mut from = net.start() * 16;
        let mut weights = |rows: usize| {
            from += rows * 16;
            buffer(self.gpu, &WEIGHTS[from - rows * 16..from])
        };
        let first = weights(begin)?;
        let middle = (0..net.thinking()).map(|_| weights(think)).collect::<Result<Vec<_>>>()?;
        let last = weights(end)?;
        self.pass(shaders[0], first, (size, size), picture, &[], slot(0))?;
        for (at, weights) in middle.into_iter().enumerate() {
            self.pass(shaders[1], weights, (size, size), None, slot(at), slot(at + 1))?;
        }
        let read: Vec<_> = (0..LAYERS).flat_map(|at| slot(at + net.thinking() + 1 - LAYERS)).cloned().collect();
        let made = if net.grows() { doubled(size) } else { size };
        let page = self.page(made)?;
        self.pass(shaders[2], last, (size, made), picture, &read, std::slice::from_ref(&page))?;
        Ok((page, made))
    }

    fn build(&mut self, plan: &Plan, source: Size) -> Result<(Option<Page>, Size)> {
        let (mut picture, mut size): (Option<Page>, Size) = (None, source);
        let mut calm = plan.calm;
        for (at, step) in plan.steps.iter().enumerate() {
            if calm && !matches!(step, Step::Shrink(_)) {
                calm = false;
                let peaks = Page::new(self.gpu, size, DXGI_FORMAT_R16_FLOAT)?;
                self.two(["brightest_across", "brightest_down"], picture.as_ref(), size, &peaks)?;
                self.peaks = Some(peaks);
            }
            let page = match *step {
                Step::Shrink(made) | Step::Resize(made) => {
                    let page = self.page(made)?;
                    let entry = if matches!(step, Step::Shrink(_)) { "shrink" } else { "resize" };
                    let sizes = (size, made);
                    self.pass(Shader::plain(entry), None, sizes, picture.as_ref(), &[], std::slice::from_ref(&page))?;
                    size = made;
                    page
                }
                Step::Lines => {
                    let page = self.page(size)?;
                    self.two(["lines_across", "lines_down"], picture.as_ref(), size, &page)?;
                    page
                }
                Step::Net(net) => {
                    let (page, made) = self.net(net, plan.calms(at), picture.as_ref(), size)?;
                    size = made;
                    page
                }
            };
            picture = Some(page);
        }
        Ok((picture, size))
    }
}

impl Sharp {
    pub fn new(gpu: &Gpu, mode: Mode, level: Level, source: Size, shown: Size) -> Result<Self> {
        if source.0 == 0 || source.1 == 0 || shown.0 == 0 || shown.1 == 0 {
            bail!("the picture has no size");
        }
        let plan = plan(mode, level, source, shown);
        let mut work = Work { gpu, shaders: HashMap::new(), layers: Vec::new(), peaks: None, passes: Vec::new() };
        work.prepare(&plan)?;
        let (output, size) = work.build(&plan, source)?;
        Ok(Self {
            passes: work.passes,
            samplers: [
                sampler(gpu, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
                sampler(gpu, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT)?,
            ],
            output: output.map(|page| page.view),
            size,
            clocks: (0..CLOCKS).map(|_| Clock::new(gpu)).collect::<Result<_>>()?,
            times: Vec::new(),
            next_time: 0,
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
        if self.times.len() < ENOUGH_TIMES {
            return None;
        }
        let mut times = self.times.clone();
        times.sort();
        Some(times[times.len() / 2])
    }

    fn note(&mut self, gpu: &Gpu) {
        for clock in self.clocks.iter_mut().filter(|clock| clock.waiting) {
            let Some(time) = clock.read(gpu) else {
                continue;
            };
            if self.times.len() < TIMES {
                self.times.push(time);
            } else {
                self.times[self.next_time] = time;
            }
            self.next_time = (self.next_time + 1) % TIMES;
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

    const HD: Size = (1920, 1080);

    fn steps(mode: Mode, level: Level, source: Size, shown: Size) -> Vec<Step> {
        plan(mode, level, source, shown).steps
    }

    #[test]
    fn the_weights_are_all_there() {
        assert_eq!(WEIGHTS.len(), (Net::GrowSmall.start() + Net::GrowSmall.total()) * 16);
    }

    #[test]
    fn a_bigger_screen_doubles_once() {
        let full = |mode, shown| steps(mode, Level::Full, HD, shown);
        let (restore, grow) = (Step::Net(Net::Restore), Step::Net(Net::Grow));
        assert_eq!(full(Mode::A, (2560, 1440)), [restore, grow]);
        assert_eq!(full(Mode::A, (3840, 2160)), [restore, grow]);
        assert_eq!(full(Mode::C, (3840, 2160)), [Step::Net(Net::GrowClean)]);
        assert_eq!(full(Mode::AA, (2560, 1440)), [restore, grow, Step::Net(Net::RestoreSmall)]);
        assert_eq!(
            full(Mode::BB, (2560, 1440)),
            [Step::Net(Net::RestoreSoft), grow, Step::Resize((2560, 1440)), Step::Net(Net::RestoreSoftSmall),]
        );
    }

    #[test]
    fn a_small_video_doubles_twice() {
        assert_eq!(
            steps(Mode::A, Level::Full, (640, 480), (1920, 1440)),
            [Step::Net(Net::Restore), Step::Net(Net::Grow), Step::Resize((960, 720)), Step::Net(Net::GrowSmall),]
        );
        assert_eq!(
            steps(Mode::C, Level::Full, (640, 480), (2880, 2160)),
            [Step::Net(Net::GrowClean), Step::Net(Net::GrowSmall)]
        );
        assert_eq!(steps(Mode::C, Level::Full, (1280, 720), (2816, 1584)), [Step::Net(Net::GrowClean)]);
    }

    #[test]
    fn the_same_size_only_restores() {
        assert_eq!(steps(Mode::A, Level::Full, HD, HD), [Step::Net(Net::Restore)]);
        assert_eq!(steps(Mode::B, Level::Balanced, HD, HD), [Step::Net(Net::RestoreSoftSmall)]);
        assert_eq!(steps(Mode::A, Level::Light, HD, HD), [Step::Lines]);
        assert!(steps(Mode::C, Level::Full, HD, HD).is_empty());
    }

    #[test]
    fn a_small_window_shrinks_first() {
        let small = (1280, 720);
        assert_eq!(steps(Mode::A, Level::Full, HD, small), [Step::Shrink(small), Step::Net(Net::Restore)]);
        assert!(steps(Mode::C, Level::Balanced, HD, small).is_empty());
    }

    #[test]
    fn shrinking_a_lot_averages() {
        assert_eq!(taps(1920, 1280), 3);
        assert_eq!(taps(3840, 1280), 6);
        assert_eq!(taps(3840, 1), MOST_TAPS);
    }
}
