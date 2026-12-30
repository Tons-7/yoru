use anyhow::{Context as _, Result};
use wgpu::{
    BindGroup, BindGroupLayout, BindingType, Buffer, BufferBindingType, BufferUsages, CommandEncoder, ComputePipeline,
    ShaderModule, ShaderStages, TextureFormat,
};

use super::super::gpu::{DEEP, Gpu, LINEAR};
use super::super::light_math::{BINS, Bright, Meter, SIDE, Shine, Tone, meter, to_pq, tone};
use super::{Brush, PAPER, Reader, Stroke, UNIFORM, order, seats};

const CODE: &str = include_str!("light.wgsl");
const USUAL_PEAK: f64 = 1000.;
const LIST: BindingType = BindingType::Buffer {
    ty: BufferBindingType::Storage { read_only: false },
    has_dynamic_offset: false,
    min_binding_size: None,
};

struct Glare {
    glow: Brush,
    sums: Option<[ComputePipeline; 2]>,
}

pub struct Light {
    pub wide: Brush,
    finish: Brush,
    linear: Brush,
    pub lamp: BindGroup,
    lamp_seats: BindGroupLayout,
    list_seats: BindGroupLayout,
    glares: [Option<Glare>; 2],
    lists: Option<BindGroup>,
    tone: Buffer,
    meter: Buffer,
    aimed: Option<Tone>,
    last: Option<f64>,
}

pub fn can_measure(gpu: &Gpu) -> bool {
    let limits = gpu.device.limits();
    limits.max_compute_workgroups_per_dimension > 0 && limits.max_storage_buffers_per_shader_stage >= 2
}

fn code_for(gpu: &Gpu, exact: bool) -> ShaderModule {
    gpu.code(&[Reader::code(exact).concat().as_str(), CODE].concat())
}

impl Glare {
    fn new(gpu: &Gpu, code: &ShaderModule, reader: &Reader, lamp: &BindGroupLayout, lists: &BindGroupLayout) -> Self {
        let sum = |entry| {
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&order(gpu, &[&reader.layout, lists])),
                module: code,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    zero_initialize_workgroup_memory: false,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let glow = Brush::new(gpu, code, ("cover", "glow"), &[&reader.layout, lamp], Stroke::default());
        glow.ready(gpu, PAPER);
        Self { glow, sums: reader.measures.then(|| ["count", "judge"].map(sum)) }
    }
}

impl Light {
    pub fn new(gpu: &Gpu, reader: &Reader, picture: &BindGroupLayout) -> Result<Self> {
        let code = code_for(gpu, reader.exact);
        let lamp_seats = seats(gpu, ShaderStages::FRAGMENT, &[(0, UNIFORM), (1, UNIFORM)]);
        let given = [(0, UNIFORM), (2, UNIFORM), (3, LIST), (4, LIST)];
        let list_seats = seats(gpu, ShaderStages::COMPUTE, if reader.measures { &given } else { &[] });
        let brush =
            |entry, groups: &[&BindGroupLayout]| Brush::new(gpu, &code, ("cover", entry), groups, Stroke::default());
        let tone = gpu.buffer(size_of::<Tone>(), BufferUsages::UNIFORM);
        let meter = gpu.buffer(size_of::<Meter>(), BufferUsages::UNIFORM);
        let kept = if reader.measures { BufferUsages::STORAGE } else { BufferUsages::empty() };
        let gauge = gpu.buffer(size_of::<[f32; 4]>(), BufferUsages::UNIFORM | kept);
        let lists = reader.measures.then(|| {
            let bins = gpu.buffer(size_of::<u32>() * BINS, BufferUsages::STORAGE);
            let given = [
                (0, tone.as_entire_binding()),
                (2, meter.as_entire_binding()),
                (3, bins.as_entire_binding()),
                (4, gauge.as_entire_binding()),
            ];
            gpu.bind(&list_seats, &given)
        });
        if lists.is_none() {
            gpu.write(&gauge, &[to_pq(USUAL_PEAK) as f32; 4]);
        }
        let mut glares = [None, None];
        glares[reader.exact as usize] = Some(Glare::new(gpu, &code, reader, &lamp_seats, &list_seats));
        let made = Self {
            wide: brush("wide", &[picture]),
            finish: brush("finish", &[picture, &lamp_seats]),
            linear: brush("finish_linear", &[picture, &lamp_seats]),
            lamp: gpu.bind(&lamp_seats, &[(0, tone.as_entire_binding()), (1, gauge.as_entire_binding())]),
            lamp_seats,
            list_seats,
            glares,
            lists,
            tone,
            meter,
            aimed: None,
            last: None,
        };
        gpu.check().context("preparing the HDR picture")?;
        Ok(made)
    }

    pub fn learn(&mut self, gpu: &Gpu, reader: &Reader) {
        let glare = &mut self.glares[reader.exact as usize];
        if glare.is_none() {
            let code = code_for(gpu, reader.exact);
            *glare = Some(Glare::new(gpu, &code, reader, &self.lamp_seats, &self.list_seats));
        }
    }

    pub fn last_step(&self, format: TextureFormat) -> Option<&Brush> {
        match format {
            LINEAR => Some(&self.linear),
            DEEP => Some(&self.finish),
            _ => None,
        }
    }

    pub fn glow(&self, exact: bool) -> Option<&Brush> {
        self.glares[exact as usize].as_ref().map(|glare| &glare.glow)
    }

    pub fn aim(&mut self, gpu: &Gpu, shine: &Shine, screen: Option<Bright>) {
        let tone = tone(shine, screen);
        if self.aimed.replace(tone) != Some(tone) {
            gpu.write(&self.tone, &[tone]);
        }
    }

    pub fn measure(
        &mut self,
        gpu: &Gpu,
        orders: &mut CommandEncoder,
        shine: &Shine,
        (source, exact): (&BindGroup, bool),
        size: (u32, u32),
        at: f64,
    ) {
        let sums = self.glares[exact as usize].as_ref().and_then(|glare| glare.sums.as_ref());
        let (Some([count, judge]), Some(lists)) = (sums, &self.lists) else {
            return;
        };
        let meter = meter(shine, size, self.last.replace(at), at);
        let groups = meter.grid.map(|side| side.div_ceil(SIDE));
        gpu.write(&self.meter, &[meter]);
        let mut pass = orders.begin_compute_pass(&Default::default());
        pass.set_bind_group(0, source, &[]);
        pass.set_bind_group(1, lists, &[]);
        pass.set_pipeline(count);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
        pass.set_pipeline(judge);
        pass.dispatch_workgroups(1, 1, 1);
    }
}
