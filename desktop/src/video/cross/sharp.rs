use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use futures::executor::block_on;
use wgpu::{BufferUsages, ErrorFilter, TextureFormat, TextureUsages};

use super::gpu::{Gpu, View};
use super::sharp_plan::{CLOCKS, Pass, Shader, Size, Times, WEIGHTS, colors};
pub use super::sharp_plan::{Level, Mode, Plan, plan};

const CODE: &str = include_str!("sharp.wgsl");
const STEPS: &str = include_str!("sharp_steps.wgsl");
const FRAME: u32 = 0;
const WEIGHT: u32 = 1;
const PICTURE: u32 = 2;
const PEAKS: u32 = 3;
const EVEN: u32 = 4;
const INTO: u32 = 5;
const LAYER: u32 = 7;
const TWO_TIMES: u64 = 16;

const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

static MADE: Mutex<Weak<Kit>> = Mutex::new(Weak::new());

struct Kit {
    device: wgpu::Device,
    pipes: Mutex<HashMap<Shader, wgpu::ComputePipeline>>,
}

struct Order {
    pipe: wgpu::ComputePipeline,
    needs: Vec<(u32, Need)>,
    groups: Size,
}

enum Need {
    Input,
    Page(usize),
    Buffer(wgpu::Buffer),
    Even,
}

struct Clock {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

struct Clocks {
    marks: wgpu::QuerySet,
    solved: wgpu::Buffer,
    all: Vec<Clock>,
}

pub struct Sharp {
    plan: Plan,
    orders: Vec<Order>,
    pages: Vec<View>,
    even: wgpu::Sampler,
    output: Option<usize>,
    size: Size,
    bound: Option<(View, Vec<wgpu::BindGroup>)>,
    clocks: Option<Clocks>,
    times: Times,
    _kit: Arc<Kit>,
}

pub fn guarded<T>(gpu: &Gpu, what: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let guards = [ErrorFilter::OutOfMemory, ErrorFilter::Internal, ErrorFilter::Validation]
        .map(|filter| gpu.device.push_error_scope(filter));
    let done = work();
    let mut why = None;
    for guard in guards.into_iter().rev() {
        why = why.or(block_on(guard.pop()));
    }
    match why {
        Some(why) => Err(anyhow!("{what}: {why}")),
        None => done,
    }
}

fn measures(shader: &Shader) -> bool {
    shader.calm || matches!(shader.entry, "grow" | "resize" | "shrink")
}

fn is_net(shader: &Shader) -> bool {
    matches!(shader.entry, "begin" | "think" | "restore" | "grow")
}

fn reads_picture(shader: &Shader) -> bool {
    !matches!(shader.entry, "think" | "brightest_down")
}

fn near(text: &mut String, first: &str) {
    let _ = write!(
        text,
        "    let last = vec2i(textureDimensions({first})) - 1;
    let here = min(vec2i(id.xy), last);
    let low = max(here - 1, vec2i(0));
    let high = min(here + 1, last);
"
    );
}

fn spot(at: usize) -> String {
    let side = |at: usize, axis: &str| format!("{}.{axis}", ["low", "here", "high"][at]);
    format!("vec2i({}, {})", side(at / 3, "x"), side(at % 3, "y"))
}

fn body(shader: &Shader) -> String {
    let (wide, layers, colors) = (shader.wide, shader.layers, colors(shader.wide));
    let mut text = String::new();
    let sums = |text: &mut String, count: usize, from: usize| {
        for sum in 0..count {
            let _ = writeln!(text, "    var sum{sum} = weight[{}];", from + sum);
        }
    };
    let calm = |color: &str, uv: &str| if shader.calm { format!("calm({color}, {uv})") } else { color.to_string() };
    match shader.entry {
        "begin" => {
            near(&mut text, "picture");
            sums(&mut text, wide, 27 * wide);
            for at in 0..9 {
                let _ = writeln!(text, "    let c{at} = textureLoad(picture, {}, 0).rgb;", spot(at));
                for sum in 0..wide {
                    let _ = writeln!(text, "    sum{sum} += tint(c{at}, {}u);", (at * wide + sum) * 3);
                }
            }
        }
        "think" => {
            near(&mut text, "layer0");
            sums(&mut text, wide, 72 * wide * wide);
            for at in 0..9 {
                for layer in 0..wide {
                    let name = format!("v{at}_{layer}");
                    let _ = writeln!(text, "    let {name} = textureLoad(layer{layer}, {}, 0);", spot(at));
                    for sum in 0..wide {
                        let from = ((at * wide + layer) * wide + sum) * 8;
                        let _ = writeln!(text, "    sum{sum} += weigh({name}, {from}u);");
                    }
                }
            }
        }
        "restore" => {
            near(&mut text, "picture");
            sums(&mut text, 1, layers * 8);
            for layer in 0..layers {
                let _ = writeln!(text, "    sum0 += weigh(textureLoad(layer{layer}, here, 0), {}u);", layer * 8);
            }
            let _ = writeln!(text, "    let color = textureLoad(picture, here, 0).rgb + sum0.rgb;");
            let color = calm("color", "(vec2f(id.xy) + 0.5) * frame.source");
            let _ = writeln!(text, "    textureStore(into0, id.xy, vec4f({color}, 1.0));");
        }
        _ => {
            near(&mut text, "layer0");
            sums(&mut text, colors, layers * colors * 8);
            for layer in 0..layers {
                let _ = writeln!(text, "    let v{layer} = textureLoad(layer{layer}, here, 0);");
                for sum in 0..colors {
                    let _ = writeln!(text, "    sum{sum} += weigh(v{layer}, {}u);", (layer * colors + sum) * 8);
                }
            }
            for part in 0..4 {
                let more = [0, colors / 2, colors - 1].map(|sum| format!("sum{sum}[{part}]")).join(", ");
                let color = calm(&format!("(smoothed(uv{part}) + vec3f({more}))"), &format!("uv{part}"));
                let _ = write!(
                    text,
                    "    let to{part} = id.xy * 2 + vec2u({}, {});
    let uv{part} = (vec2f(to{part}) + 0.5) * frame.made;
    textureStore(into0, to{part}, vec4f({color}, 1.0));
",
                    part & 1,
                    part >> 1
                );
            }
        }
    }
    if matches!(shader.entry, "begin" | "think") {
        for sum in 0..wide {
            let _ = writeln!(text, "    textureStore(into{sum}, id.xy, sum{sum});");
        }
    }
    text
}

fn code(shader: &Shader) -> String {
    let mut text = format!("const WEIGHTS = {};\n{CODE}", shader.weights);
    for layer in 0..shader.layers {
        let binding = LAYER as usize + layer;
        let _ = writeln!(text, "@group(0) @binding({binding}) var layer{layer}: texture_2d<f32>;");
    }
    if is_net(shader) {
        let _ = write!(
            text,
            "@compute @workgroup_size(8, 8)
fn {}(@builtin(global_invocation_id) id: vec3u) {{
{}}}
",
            shader.entry,
            body(shader)
        );
    } else {
        text += STEPS;
    }
    text
}

fn kit(gpu: &Gpu) -> Arc<Kit> {
    let mut held = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kit) = held.upgrade().filter(|kit| kit.device == gpu.device) {
        return kit;
    }
    let kit = Arc::new(Kit { device: gpu.device.clone(), pipes: Mutex::new(HashMap::new()) });
    *held = Arc::downgrade(&kit);
    kit
}

impl Kit {
    fn prepare(&self, gpu: &Gpu, wanted: &[Shader]) -> Result<HashMap<Shader, wgpu::ComputePipeline>> {
        let mut held = self.pipes.lock().unwrap_or_else(PoisonError::into_inner);
        let missing: Vec<_> = wanted.iter().copied().filter(|shader| !held.contains_key(shader)).collect();
        let make = |shader: &Shader| {
            guarded(gpu, "preparing the sharper picture", || Ok(gpu.computing(&gpu.code(&code(shader)), shader.entry)))
        };
        let fresh = std::thread::scope(|scope| {
            let running: Vec<_> = missing.iter().map(|shader| scope.spawn(|| make(shader))).collect();
            running
                .into_iter()
                .map(|one| one.join().unwrap_or_else(|_| bail!("preparing the sharper picture stopped")))
                .collect::<Result<Vec<_>>>()
        })?;
        held.extend(missing.into_iter().zip(fresh));
        Ok(wanted.iter().map(|shader| (*shader, held[shader].clone())).collect())
    }
}

fn needs(gpu: &Gpu, pass: &Pass) -> Vec<(u32, Need)> {
    let shader = &pass.shader;
    let mut needs = Vec::new();
    if measures(shader) {
        let buffer = gpu.buffer(size_of_val(&pass.frame), BufferUsages::UNIFORM);
        gpu.write(&buffer, std::slice::from_ref(&pass.frame));
        needs.push((FRAME, Need::Buffer(buffer)));
        needs.push((EVEN, Need::Even));
    }
    if let Some(from) = &pass.weights {
        let buffer = gpu.buffer(from.len(), BufferUsages::UNIFORM);
        gpu.write(&buffer, &WEIGHTS[from.clone()]);
        needs.push((WEIGHT, Need::Buffer(buffer)));
    }
    if reads_picture(shader) {
        needs.push((PICTURE, pass.picture.map_or(Need::Input, Need::Page)));
    }
    needs.extend(pass.peaks.map(|page| (PEAKS, Need::Page(page))));
    needs.extend((INTO..).zip(pass.targets.iter().map(|page| Need::Page(*page))));
    needs.extend((LAYER..).zip(pass.layers.iter().map(|page| Need::Page(*page))));
    needs
}

impl Clocks {
    fn new(gpu: &Gpu) -> Self {
        let all = (0..CLOCKS).map(|_| Clock {
            buffer: gpu.buffer(TWO_TIMES as usize, BufferUsages::MAP_READ),
            state: Arc::new(AtomicU8::new(FREE)),
        });
        let about = wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Timestamp, count: 2 };
        Self {
            marks: gpu.device.create_query_set(&about),
            solved: gpu.buffer(TWO_TIMES as usize, BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC),
            all: all.collect(),
        }
    }

    fn collect(&self, gpu: &Gpu, times: &mut Times) {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        for clock in self.all.iter().filter(|clock| clock.state.load(Ordering::Acquire) == READY) {
            times_in(clock, gpu.queue.get_timestamp_period() as f64).into_iter().for_each(|time| times.add(time));
            clock.buffer.unmap();
            clock.state.store(FREE, Ordering::Release);
        }
    }
}

fn times_in(clock: &Clock, period: f64) -> Option<Duration> {
    let held = clock.buffer.get_mapped_range(..).ok()?;
    let [from, to] = *held.as_chunks::<8>().0.first_chunk::<2>()?;
    let (from, to) = (u64::from_ne_bytes(from), u64::from_ne_bytes(to));
    (from != 0 && to >= from).then(|| Duration::from_secs_f64((to - from) as f64 * period / 1e9))
}

impl Clock {
    fn ask(&self) {
        self.state.store(WAITING, Ordering::Release);
        let state = self.state.clone();
        self.buffer.map_async(wgpu::MapMode::Read, .., move |read| {
            state.store(if read.is_ok() { READY } else { FREE }, Ordering::Release);
        });
    }
}

impl Sharp {
    pub fn new(gpu: &Gpu, mode: Mode, level: Level, source: Size, shown: Size) -> Result<Self> {
        if source.0 == 0 || source.1 == 0 || shown.0 == 0 || shown.1 == 0 {
            bail!("the picture has no size");
        }
        let plan = plan(mode, level, source, shown);
        let kit = kit(gpu);
        let pipes = kit.prepare(gpu, &plan.shaders())?;
        let script = plan.script(source);
        guarded(gpu, "preparing the sharper picture", || {
            let page = |size| -> Result<View> {
                let usage = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
                Ok(gpu.texture(size, TextureFormat::Rgba16Float, usage)?.create_view(&Default::default()))
            };
            let order =
                |pass: &Pass| Order { pipe: pipes[&pass.shader].clone(), needs: needs(gpu, pass), groups: pass.groups };
            Ok(Self {
                orders: script.passes.iter().map(order).collect(),
                pages: script.pages.iter().map(|about| page(about.size)).collect::<Result<_>>()?,
                even: gpu.sampler(wgpu::FilterMode::Linear),
                output: script.output,
                size: script.size,
                bound: None,
                clocks: gpu.can(wgpu::Features::TIMESTAMP_QUERY).then(|| Clocks::new(gpu)),
                times: Times::default(),
                plan,
                _kit: kit,
            })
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

    fn bind(&mut self, gpu: &Gpu, input: &View) {
        if self.bound.as_ref().is_some_and(|(held, _)| held == input) {
            return;
        }
        let bind = |order: &Order| {
            let give = |need| match need {
                &Need::Input => wgpu::BindingResource::TextureView(input),
                &Need::Page(page) => wgpu::BindingResource::TextureView(&self.pages[page]),
                Need::Buffer(buffer) => buffer.as_entire_binding(),
                Need::Even => wgpu::BindingResource::Sampler(&self.even),
            };
            let given: Vec<_> = order.needs.iter().map(|(at, need)| (*at, give(need))).collect();
            gpu.bind(&order.pipe.get_bind_group_layout(0), &given)
        };
        let groups = self.orders.iter().map(bind).collect();
        self.bound = Some((input.clone(), groups));
    }

    pub fn run(&mut self, gpu: &Gpu, input: &View) -> Result<View> {
        let Some(output) = self.output.map(|page| self.pages[page].clone()) else {
            return Ok(input.clone());
        };
        let drawn = guarded(gpu, "drawing the sharper picture", || {
            if let Some(clocks) = &self.clocks {
                clocks.collect(gpu, &mut self.times);
            }
            self.bind(gpu, input);
            self.dispatch(gpu);
            Ok(output)
        });
        if drawn.is_err() {
            self.bound = None;
        }
        drawn
    }

    fn dispatch(&self, gpu: &Gpu) {
        let Some((_, groups)) = &self.bound else { return };
        let clock = self.clocks.as_ref().and_then(|clocks| {
            let free = clocks.all.iter().find(|clock| clock.state.load(Ordering::Acquire) == FREE)?;
            Some((clocks, free))
        });
        let mut orders = gpu.orders();
        let mut pass = orders.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("sharper picture"),
            timestamp_writes: clock.map(|(clocks, _)| wgpu::ComputePassTimestampWrites {
                query_set: &clocks.marks,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            }),
        });
        for (order, group) in self.orders.iter().zip(groups) {
            pass.set_pipeline(&order.pipe);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(order.groups.0, order.groups.1, 1);
        }
        drop(pass);
        if let Some((clocks, free)) = clock {
            orders.resolve_query_set(&clocks.marks, 0..2, &clocks.solved, 0);
            orders.copy_buffer_to_buffer(&clocks.solved, 0, &free.buffer, 0, TWO_TIMES);
        }
        gpu.queue.submit([orders.finish()]);
        if let Some((_, free)) = clock {
            free.ask();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::super::pairs;
    use super::*;

    #[test]
    fn every_sharpening_shader_is_kept_for_checking() {
        let modes = [Mode::A, Mode::B, Mode::C, Mode::AA, Mode::BB, Mode::CA];
        let levels = [Level::Light, Level::Balanced, Level::Full];
        let mut seen = HashSet::new();
        for (mode, level) in modes.into_iter().flat_map(|mode| levels.map(|level| (mode, level))) {
            for shown in [(640, 360), (1280, 720), (1920, 1080)] {
                seen.extend(plan(mode, level, (640, 360), shown).shaders());
            }
        }
        assert!(seen.len() > 8);
        for shader in seen {
            let name = format!("{}-{}-{}-{}.wgsl", shader.entry, shader.wide, shader.layers, shader.calm);
            pairs::note(&name, &code(&shader));
        }
    }
}
