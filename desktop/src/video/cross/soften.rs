use std::collections::HashMap;
use std::ptr::null;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use wgpu::{BindingResource, BufferUsages, LoadOp, TextureFormat, TextureUsages};

use super::av::Look;
use super::film::Film;
use super::flow::{Kept, Shot};
use super::gpu::{Device, Gpu, View, paint};
use super::sharp::guarded;
pub use super::soften_judge::Status;
use super::soften_judge::{CELLS, Eye, Grid, Hands, Recipe, SIDE, cell, plane_size};

const CODE: &str = include_str!("soften.wgsl");
const LONGEST_READ: Duration = Duration::from_secs(1);
const LINE: usize = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
const RECIPE: u32 = 0;
const NOW: u32 = 1;
const BEFORE: u32 = 2;
const EVEN: u32 = 3;
const RAW: u32 = 4;

type Size = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    luma: Size,
    tint: Size,
    paired: bool,
    deep: bool,
}

pub struct Card {
    shape: Shape,
    views: Vec<View>,
}

struct Kit {
    code: wgpu::ShaderModule,
    pipes: HashMap<(&'static str, TextureFormat), wgpu::RenderPipeline>,
    even: wgpu::Sampler,
    recipe: wgpu::Buffer,
}

pub struct Softener {
    gpu: Gpu,
    film: Film,
    kit: Kit,
    small: View,
    cards: Vec<Arc<Card>>,
    trays: Option<(Shape, Vec<wgpu::Texture>)>,
    eye: Eye,
}

fn is_paired(shot: &Shot) -> bool {
    match &*shot.kept {
        Kept::Card(card) => card.shape.paired,
        _ => shot.look.planes[2].is_null(),
    }
}

impl Shape {
    fn of(shot: &Shot) -> Self {
        let sizes = [0, 1].map(|at| {
            let (width, height) = plane_size(&shot.look, at);
            (width as u32, height as u32)
        });
        Self { luma: sizes[0], tint: sizes[1], paired: is_paired(shot), deep: shot.look.depth > 8 }
    }

    fn planes(&self, one: TextureFormat, two: TextureFormat) -> Vec<(Size, TextureFormat)> {
        if self.paired {
            vec![(self.luma, one), (self.tint, two)]
        } else {
            vec![(self.luma, one), (self.tint, one), (self.tint, one)]
        }
    }

    fn drawn(&self) -> Vec<(Size, TextureFormat)> {
        if self.deep {
            self.planes(TextureFormat::R16Float, TextureFormat::Rg16Float)
        } else {
            self.planes(TextureFormat::R8Unorm, TextureFormat::Rg8Unorm)
        }
    }
}

impl Card {
    fn new(gpu: &Gpu, shape: Shape) -> Result<Self> {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        let view = |(size, format)| Ok(gpu.texture(size, format, usage)?.create_view(&Default::default()));
        Ok(Self { shape, views: shape.drawn().into_iter().map(view).collect::<Result<_>>()? })
    }

    pub fn views(&self) -> &[View] {
        &self.views
    }
}

fn rows_of(look: &Look, at: usize, texture: &wgpu::Texture) -> Result<&'static [u8]> {
    let each = texture.format().block_copy_size(None).unwrap_or(1) as usize;
    let (wide, stride) = (texture.width() as usize * each, look.strides[at].max(0) as usize);
    if look.planes[at].is_null() || stride < wide || !stride.is_multiple_of(each) {
        bail!("the picture is incomplete");
    }
    Ok(unsafe { std::slice::from_raw_parts(look.planes[at], stride * (texture.height() as usize - 1) + wide) })
}

impl Kit {
    fn new(gpu: &Gpu) -> Self {
        Self {
            code: gpu.code(CODE),
            pipes: HashMap::new(),
            even: gpu.sampler(wgpu::FilterMode::Linear),
            recipe: gpu.buffer(size_of::<Recipe>(), BufferUsages::UNIFORM),
        }
    }

    fn pass(
        &mut self,
        gpu: &Gpu,
        orders: &mut wgpu::CommandEncoder,
        entry: &'static str,
        given: &[(u32, &View)],
        target: &View,
    ) {
        let format = target.texture().format();
        let make = || gpu.drawing(&self.code, ("cover", entry), &[], format, None);
        let pipe = self.pipes.entry((entry, format)).or_insert_with(make);
        let mut all: Vec<_> = given.iter().map(|(at, view)| (*at, BindingResource::TextureView(view))).collect();
        if entry != "lift" {
            all.push((RECIPE, self.recipe.as_entire_binding()));
        }
        if entry == "average" {
            all.push((EVEN, BindingResource::Sampler(&self.even)));
        }
        let group = gpu.bind(&pipe.get_bind_group_layout(0), &all);
        let mut pass = paint(orders, target, LoadOp::Clear(wgpu::Color::BLACK));
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Softener {
    pub fn new(device: &Device) -> Result<Self> {
        let gpu = device.clone();
        guarded(&gpu, "preparing to soften flashes", || {
            let side = (SIDE as u32, SIDE as u32);
            Ok(Self {
                film: Film::new(&gpu)?,
                kit: Kit::new(&gpu),
                small: gpu.target(side, TextureFormat::Rgba32Float)?.view,
                cards: Vec::new(),
                trays: None,
                eye: Eye::default(),
                gpu: gpu.clone(),
            })
        })
    }

    pub fn clear(&mut self) {
        self.eye = Eye::default();
    }

    pub fn soften(&mut self, shot: Shot) -> Result<(Shot, bool)> {
        let gpu = self.gpu.clone();
        let mut eye = std::mem::take(&mut self.eye);
        let done = guarded(&gpu, "softening flashes", || eye.soften(self, shot));
        self.eye = eye;
        done
    }

    fn read(&self, mut orders: wgpu::CommandEncoder) -> Result<Grid> {
        let gpu = &self.gpu;
        let into = gpu.buffer(LINE * SIDE, BufferUsages::MAP_READ);
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(LINE as u32), rows_per_image: None };
        let small = self.small.texture();
        let place = wgpu::TexelCopyBufferInfo { buffer: &into, layout };
        orders.copy_texture_to_buffer(small.as_image_copy(), place, small.size());
        let sent = gpu.queue.submit([orders.finish()]);
        let (tell, done) = channel();
        into.map_async(wgpu::MapMode::Read, .., move |read| {
            let _ = tell.send(read);
        });
        gpu.device.poll(wgpu::PollType::Wait { submission_index: sent, timeout: Some(LONGEST_READ) })?;
        done.recv_timeout(LONGEST_READ).context("the light of the picture didn't arrive")??;
        let held = into.get_mapped_range(..)?;
        let mut grid = [[0; 3]; CELLS];
        for (at, seen) in grid.iter_mut().enumerate() {
            let color = &held[at / SIDE * LINE + at % SIDE * 16..][..16];
            *seen = cell(std::array::from_fn(|part| f32::from_ne_bytes(color.as_chunks::<4>().0[part])));
        }
        Ok(grid)
    }

    fn look_at(&mut self, view: &View, size: Size) -> Result<Grid> {
        let recipe = Recipe { size: [size.0 as f32, size.1 as f32], share: 0., unused: 0. };
        self.gpu.write(&self.kit.recipe, &[recipe]);
        let mut orders = self.gpu.orders();
        self.kit.pass(&self.gpu, &mut orders, "average", &[(NOW, view)], &self.small);
        self.read(orders)
    }

    fn card(&mut self, shape: Shape) -> Result<Arc<Card>> {
        self.cards.retain(|card| card.shape == shape);
        let free = |card: &mut Arc<Card>| Arc::get_mut(card).is_some().then(|| card.clone());
        if let Some(free) = self.cards.iter_mut().find_map(free) {
            return Ok(free);
        }
        let card = Arc::new(Card::new(&self.gpu, shape)?);
        self.cards.push(card.clone());
        Ok(card)
    }

    fn trays(&mut self, shape: Shape) -> Result<Vec<wgpu::Texture>> {
        if let Some((_, trays)) = self.trays.as_ref().filter(|(held, _)| *held == shape) {
            return Ok(trays.clone());
        }
        let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        let made = shape.planes(TextureFormat::R16Uint, TextureFormat::Rg16Uint).into_iter();
        let trays: Vec<_> = made.map(|(size, format)| self.gpu.texture(size, format, usage)).collect::<Result<_>>()?;
        self.trays = Some((shape, trays.clone()));
        Ok(trays)
    }

    fn copy(&mut self, shot: &Shot) -> Result<Arc<Card>> {
        if let Kept::Card(card) = &*shot.kept {
            return Ok(card.clone());
        }
        let shape = Shape::of(shot);
        let card = self.card(shape)?;
        let into: Vec<_> = match shape.deep {
            true => self.trays(shape)?,
            false => card.views.iter().map(|view| view.texture().clone()).collect(),
        };
        for (at, texture) in into.iter().enumerate() {
            self.gpu.fill(texture, rows_of(&shot.look, at, texture)?, shot.look.strides[at] as u32);
        }
        if shape.deep {
            let mut orders = self.gpu.orders();
            for (raw, target) in into.iter().zip(&card.views) {
                let raw = raw.create_view(&Default::default());
                self.kit.pass(&self.gpu, &mut orders, "lift", &[(RAW, &raw)], target);
            }
            self.gpu.queue.submit([orders.finish()]);
        }
        Ok(card)
    }
}

impl Hands for Softener {
    fn measure(&mut self, shot: &Shot) -> Result<Grid> {
        self.film.load(&self.gpu, shot)?;
        let (view, size) = self.film.picture().context("no picture to look at")?;
        let view = view.clone();
        self.look_at(&view, size)
    }

    fn owned(&mut self, shot: &Shot) -> Result<Shot> {
        Ok(shot.again())
    }

    fn mix(&mut self, last: &Shot, shot: &Shot, share: f64) -> Result<Shot> {
        let (old, new) = (self.copy(last)?, self.copy(shot)?);
        let made = self.card(new.shape)?;
        self.gpu.write(&self.kit.recipe, &[Recipe { size: [0.; 2], share: share as f32, unused: 0. }]);
        let mut orders = self.gpu.orders();
        for (at, target) in made.views.iter().enumerate() {
            let given = [(NOW, &new.views[at]), (BEFORE, &old.views[at])];
            self.kit.pass(&self.gpu, &mut orders, "blend", &given, target);
        }
        self.gpu.queue.submit([orders.finish()]);
        let look = Look { planes: [null(); 3], strides: [0; 3], ..shot.look };
        Ok(Shot::new(Kept::Card(made), look))
    }

    fn layout(&self, shot: &Shot) -> usize {
        1 + is_paired(shot) as usize
    }
}
