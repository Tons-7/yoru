use std::cell::Cell;
use std::time::Instant;

use anyhow::{Context as _, Result};
use wgpu::{
    BindGroup, BindGroupLayout, BindingResource, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferUsages, LoadOp, PrimitiveTopology, ShaderStages, Texture, TextureFormat, TextureSampleType, TextureUsages,
    VertexBufferLayout, VertexStepMode,
};

use super::caption_math::{
    Group, LARGEST, MOST_PAGES, Ready, Spare, Stamp, groups, grown, packed, room, rows, stamp, visible,
};
use super::film::{Brush, Stroke, UNIFORM, clipped, picture_of, seats};
use super::gpu::{Gpu, Target, View, paint};
use super::piece::{Picture, Piece};

const CODE: &str = include_str!("caption.wgsl");
const STAMPS: &[Option<VertexBufferLayout<'static>>] = &[Some(VertexBufferLayout {
    array_stride: size_of::<Stamp>() as u64,
    step_mode: VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![0 => Sint32x2, 1 => Uint32x2, 2 => Uint32x2, 3 => Uint32, 4 => Unorm8x4],
})];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    room: [f32; 2],
    origin: [f32; 2],
    canvas: [f32; 2],
    ratio: [f32; 2],
    corner: [f32; 2],
    size: [f32; 2],
}

struct Seat {
    buffer: Buffer,
    held: Cell<Option<Place>>,
}

struct Page {
    texture: Texture,
    view: View,
    size: (u32, u32),
}

struct Stamps {
    buffer: Buffer,
    room: usize,
}

struct Layer {
    texture: Texture,
    seat: Seat,
    group: BindGroup,
    size: (u32, u32),
    at: (u32, u32),
    canvas: (u32, u32),
}

pub struct Captions {
    pieces: BindGroupLayout,
    picture: BindGroupLayout,
    ink: Brush,
    stretch: Brush,
    seat: Seat,
    pages: Vec<Page>,
    group: Option<BindGroup>,
    stamps: Option<Stamps>,
    sheet: Vec<u8>,
    count: u32,
    layers: Vec<Layer>,
    largest: u32,
    spare: Spare,
}

fn blending(source: BlendFactor) -> BlendState {
    let part = |src_factor| BlendComponent {
        src_factor,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    };
    BlendState { color: part(source), alpha: part(BlendFactor::One) }
}

fn texture(gpu: &Gpu, size: (u32, u32), format: TextureFormat) -> Result<(Texture, View)> {
    let texture = gpu.texture(size, format, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)?;
    let view = texture.create_view(&Default::default());
    Ok((texture, view))
}

impl Seat {
    fn new(gpu: &Gpu) -> Self {
        Self { buffer: gpu.buffer(size_of::<Place>(), BufferUsages::UNIFORM), held: Cell::new(None) }
    }

    fn put(&self, gpu: &Gpu, place: Place) {
        if self.held.replace(Some(place)) != Some(place) {
            gpu.write(&self.buffer, &[place]);
        }
    }
}

impl Page {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let (texture, view) = texture(gpu, size, TextureFormat::R8Unorm)?;
        Ok(Self { texture, view, size })
    }

    fn write(&self, gpu: &Gpu, sheet: &mut Vec<u8>, used: (u32, u32), covers: &[Ready]) {
        let wide = used.0 as usize;
        sheet.resize(wide * used.1 as usize, 0);
        for ((left, top), row) in covers.iter().flat_map(rows) {
            sheet[top * wide + left..][..row.len()].copy_from_slice(row);
        }
        gpu.queue.write_texture(
            self.texture.as_image_copy(),
            sheet,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(used.0), rows_per_image: None },
            wgpu::Extent3d { width: used.0, height: used.1, depth_or_array_layers: 1 },
        );
    }
}

impl Layer {
    fn new(gpu: &Gpu, layout: &BindGroupLayout, size: (u32, u32)) -> Result<Self> {
        let (texture, view) = texture(gpu, size, TextureFormat::Rgba8Unorm)?;
        let seat = Seat::new(gpu);
        let given = [(0, seat.buffer.as_entire_binding()), (1, BindingResource::TextureView(&view))];
        let group = gpu.bind(layout, &given);
        Ok(Self { texture, seat, group, size, at: (0, 0), canvas: (1, 1) })
    }

    fn write(&mut self, gpu: &Gpu, group: &Group) {
        group.send(|pixels, row| gpu.fill(&self.texture, pixels, row));
        self.at = group.from;
        self.canvas = group.canvas;
    }
}

impl Captions {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let sheet = picture_of(TextureSampleType::Float { filterable: false });
        let seen = ShaderStages::VERTEX_FRAGMENT;
        let pieces = seats(gpu, seen, &[(0, UNIFORM), (1, sheet), (2, sheet), (3, sheet), (4, sheet)]);
        let picture = seats(gpu, seen, &[(0, UNIFORM), (1, sheet)]);
        let code = gpu.code(CODE);
        let shape = PrimitiveTopology::TriangleStrip;
        let plain = Stroke { blend: Some(blending(BlendFactor::SrcAlpha)), shape, stamps: STAMPS };
        let ready = Stroke { blend: Some(blending(BlendFactor::One)), shape, stamps: &[] };
        let ink = Brush::new(gpu, &code, ("stamp", "ink"), &[&pieces], plain);
        let stretch = Brush::new(gpu, &code, ("lay", "stretch"), &[&picture], ready);
        gpu.check().context("preparing the subtitles")?;
        Ok(Self {
            pieces,
            picture,
            ink,
            stretch,
            seat: Seat::new(gpu),
            pages: Vec::new(),
            group: None,
            stamps: None,
            sheet: Vec::new(),
            count: 0,
            layers: Vec::new(),
            largest: LARGEST.min(gpu.device.limits().max_texture_dimension_2d),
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
                self.pages[at].write(gpu, &mut self.sheet, *used, &ready);
            } else {
                let here: Vec<_> = ready.iter().filter(|(spot, ..)| spot.page as usize == at).copied().collect();
                self.pages[at].write(gpu, &mut self.sheet, *used, &here);
            }
        }
        self.list(gpu, &ready);
        self.gather(gpu);
        self.count = ready.len() as u32;
        Ok(())
    }

    fn make_page(&mut self, gpu: &Gpu, at: usize, used: (u32, u32)) -> Result<()> {
        let held = self.pages.get(at).map_or((0, 0), |page| page.size);
        let Some(size) = grown(held, used, self.largest) else {
            return Ok(());
        };
        let page = Page::new(gpu, size)?;
        self.group = None;
        match self.pages.get_mut(at) {
            Some(old) => *old = page,
            None => self.pages.push(page),
        }
        Ok(())
    }

    fn list(&mut self, gpu: &Gpu, ready: &[Ready]) {
        let list: Vec<Stamp> = ready.iter().map(stamp).collect();
        if self.stamps.as_ref().is_none_or(|stamps| stamps.room < ready.len()) {
            let room = ready.len().next_power_of_two().max(64);
            let buffer = gpu.buffer(room * size_of::<Stamp>(), BufferUsages::VERTEX);
            self.stamps = Some(Stamps { buffer, room });
        }
        if let Some(stamps) = &self.stamps {
            gpu.write(&stamps.buffer, &list);
        }
    }

    fn gather(&mut self, gpu: &Gpu) {
        let Some(last) = self.pages.last().filter(|_| self.group.is_none()) else {
            return;
        };
        let page = |at: usize| BindingResource::TextureView(&self.pages.get(at).unwrap_or(last).view);
        let mut given = vec![(0, self.seat.buffer.as_entire_binding())];
        given.extend((0..MOST_PAGES).map(|at| (at as u32 + 1, page(at))));
        self.group = Some(gpu.bind(&self.pieces, &given));
    }

    fn loosen(&mut self, used: &[(u32, u32)], now: Instant) {
        if self.spare.is_old(self.pages.iter().map(|page| page.size), used.iter().copied(), now) {
            self.pages.clear();
            self.sheet = Vec::new();
            (self.group, self.stamps) = (None, None);
        }
    }

    pub fn set_pictures(&mut self, gpu: &Gpu, pictures: &[Picture]) -> Result<()> {
        self.count = 0;
        self.loosen(&[], Instant::now());
        let mut old = std::mem::take(&mut self.layers);
        let mut layers = Vec::new();
        for group in groups(pictures, self.largest) {
            let mut layer = match old.iter().position(|layer| layer.size == group.size()) {
                Some(at) => old.swap_remove(at),
                None => Layer::new(gpu, &self.picture, group.size())?,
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

    pub fn draw(&self, gpu: &Gpu, target: &Target, area: (f32, f32, f32, f32)) {
        let Some([left, top, width, height]) = room(area).filter(|_| !self.is_empty()) else {
            return;
        };
        let Some(clip) = clipped((left, top, width, height), target.size) else {
            return;
        };
        let place =
            Place { room: [target.size.0 as f32, target.size.1 as f32], origin: [left, top], ..Default::default() };
        let pieces = self.stamps.as_ref().zip(self.group.as_ref()).filter(|_| self.count > 0);
        if pieces.is_some() {
            self.seat.put(gpu, place);
        }
        for layer in &self.layers {
            let canvas = [layer.canvas.0 as f32, layer.canvas.1 as f32];
            layer.seat.put(
                gpu,
                Place {
                    canvas,
                    ratio: [canvas[0] / width, canvas[1] / height],
                    corner: [layer.at.0 as f32, layer.at.1 as f32],
                    size: [layer.size.0 as f32, layer.size.1 as f32],
                    ..place
                },
            );
        }
        let mut orders = gpu.orders();
        let mut pass = paint(&mut orders, &target.view, LoadOp::Load);
        pass.set_scissor_rect(clip[0], clip[1], clip[2], clip[3]);
        if let Some((stamps, group)) = pieces {
            pass.set_pipeline(&self.ink.ready(gpu, target.format));
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(0, stamps.buffer.slice(..));
            pass.draw(0..4, 0..self.count);
        }
        if !self.layers.is_empty() {
            pass.set_pipeline(&self.stretch.ready(gpu, target.format));
        }
        for layer in &self.layers {
            pass.set_bind_group(0, &layer.group, &[]);
            pass.draw(0..4, 0..1);
        }
        drop(pass);
        gpu.queue.submit([orders.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::caption_math::slow::{
        Area, backdrop, broken_pictures, broken_pieces, crowded_scene, picture_scenes, piece_scenes, rounded, same,
        slow_pictures, slow_pieces, solid, wide_scenes,
    };
    use super::*;

    fn drawn(gpu: &Gpu, captions: &Captions, size: (u32, u32), area: Area) -> Vec<u8> {
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
        let format = TextureFormat::Bgra8Unorm;
        let texture = gpu.texture(size, format, usage).unwrap();
        gpu.fill(&texture, &backdrop(size), size.0 * 4);
        let view = texture.create_view(&Default::default());
        captions.draw(gpu, &Target { view, format, size }, area);
        gpu.check().unwrap();
        gpu.start_read(&texture).unwrap().finish().unwrap()
    }

    fn check(captions: &mut Captions, gpu: &Gpu, pieces: &[Piece], size: (u32, u32), area: Area) {
        captions.set_pieces(gpu, pieces).expect("pieces");
        assert!(!captions.is_empty());
        rounded(&drawn(gpu, captions, size, area), (pieces, size, area), 50);
    }

    #[test]
    fn pieces_match_a_slow_exact_blend() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut captions = Captions::new(&gpu).expect("captions");
        for (pieces, size, area) in piece_scenes() {
            check(&mut captions, &gpu, &pieces, size, area);
        }
    }

    #[test]
    fn a_very_wide_piece_is_drawn_whole() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut captions = Captions::new(&gpu).expect("captions");
        for (pieces, size, area) in wide_scenes().into_iter().filter(|scene| scene.1.0 <= gpu_side(&gpu)) {
            check(&mut captions, &gpu, &pieces, size, area);
        }
    }

    fn gpu_side(gpu: &Gpu) -> u32 {
        gpu.device.limits().max_texture_dimension_2d
    }

    #[test]
    fn order_holds_across_pages() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut captions = Captions::new(&gpu).expect("captions");
        captions.largest = 512;
        let (pieces, size, area) = crowded_scene();
        check(&mut captions, &gpu, &pieces, size, area);
        assert!(captions.pages.len() > 1);
    }

    #[test]
    fn broken_pieces_are_skipped() {
        let Ok(gpu) = Gpu::open() else { return };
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

    #[test]
    fn pictures_match_a_slow_exact_stretch() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut captions = Captions::new(&gpu).expect("captions");
        for (pictures, size, area) in picture_scenes() {
            captions.set_pictures(&gpu, &pictures).expect("pictures");
            assert!(!captions.is_empty());
            same(&drawn(&gpu, &captions, size, area), &slow_pictures(&pictures, size, area), size.0);
        }
        captions.set_pictures(&gpu, &broken_pictures()).expect("broken pictures");
        assert!(captions.is_empty());
    }

    #[test]
    fn unused_memory_is_given_back_after_a_while() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut captions = Captions::new(&gpu).expect("captions");
        captions.set_pieces(&gpu, &[solid(0, 0, (4000, 3000), [255; 4])]).expect("large");
        assert_eq!(captions.pages[0].size, (4096, 4096));
        let start = Instant::now();
        captions.loosen(&[(200, 50)], start);
        assert_eq!(captions.pages.len(), 1);
        captions.loosen(&[(200, 50)], start + Duration::from_secs(9));
        assert!(captions.pages.is_empty() && captions.group.is_none());
        check(&mut captions, &gpu, &[solid(3, 3, (20, 20), [9, 8, 7, 200])], (64, 32), (0., 0., 64., 32.));
    }
}
