use std::cell::RefCell;
use std::collections::HashMap;

use anyhow::Result;
use wgpu::{BindingResource, LoadOp, TextureFormat};

use super::super::gpu::{Gpu, Target, View, paint};
use super::super::sharp::guarded;
use super::Size;

const CODE: &str = include_str!("letters.wgsl");
const EVEN: u32 = 3;
const SAMPLED: [&str; 4] = ["shrink", "heal", "lift", "put"];

pub struct Sheet {
    pub view: View,
    pub target: Target,
    pub size: Size,
    pub around: Size,
}

impl Sheet {
    pub fn new(gpu: &Gpu, size: Size, around: Size, deep: bool) -> Result<Self> {
        let format = if deep { TextureFormat::Rgba16Float } else { TextureFormat::Rgba8Unorm };
        let target = guarded(gpu, "picture memory for letters", || gpu.target(size, format))?;
        Ok(Self { view: target.view.clone(), target, size, around })
    }
}

pub struct Brush {
    code: wgpu::ShaderModule,
    pipes: RefCell<HashMap<(&'static str, TextureFormat), wgpu::RenderPipeline>>,
    even: wgpu::Sampler,
}

pub struct Work<'a> {
    gpu: &'a Gpu,
    brush: &'a Brush,
    orders: wgpu::CommandEncoder,
}

impl Brush {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        guarded(gpu, "preparing to keep letters still", || {
            Ok(Self { code: gpu.code(CODE), pipes: RefCell::default(), even: gpu.sampler(wgpu::FilterMode::Linear) })
        })
    }

    pub fn work(&self, gpu: &Gpu, work: impl FnOnce(&mut Work<'_>) -> Result<()>) -> Result<()> {
        let mut all = Work { gpu, brush: self, orders: gpu.orders() };
        work(&mut all)?;
        gpu.queue.submit([all.orders.finish()]);
        Ok(())
    }
}

impl Work<'_> {
    pub fn pass(&mut self, entry: &'static str, given: &[&View], target: &Target, _: Size) -> Result<()> {
        let (gpu, brush, over) = (self.gpu, self.brush, entry == "put");
        let blend = over.then_some(wgpu::BlendState {
            color: wgpu::BlendState::ALPHA_BLENDING.color,
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        });
        let mut pipes = brush.pipes.borrow_mut();
        let make = || gpu.drawing(&brush.code, ("cover", entry), &[], target.format, blend);
        let pipe = pipes.entry((entry, target.format)).or_insert_with(make);
        let views = given.iter().enumerate().map(|(at, view)| (at as u32, BindingResource::TextureView(view)));
        let mut all: Vec<_> = views.collect();
        if SAMPLED.contains(&entry) {
            all.push((EVEN, BindingResource::Sampler(&brush.even)));
        }
        let group = (!all.is_empty()).then(|| gpu.bind(&pipe.get_bind_group_layout(0), &all));
        let load = if over { LoadOp::Load } else { LoadOp::Clear(wgpu::Color::TRANSPARENT) };
        let mut pass = paint(&mut self.orders, &target.view, load);
        pass.set_pipeline(pipe);
        if let Some(group) = &group {
            pass.set_bind_group(0, group, &[]);
        }
        pass.draw(0..3, 0..1);
        Ok(())
    }
}
