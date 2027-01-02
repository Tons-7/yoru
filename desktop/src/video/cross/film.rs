#[path = "light.rs"]
mod light;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use wgpu::{
    BindGroup, BindGroupLayout, BindingResource, BindingType, Buffer, BufferBindingType, BufferUsages, Color,
    CommandEncoder, Features, FilterMode, LoadOp, PrimitiveTopology, RenderPipeline, Sampler, SamplerBindingType,
    ShaderModule, ShaderStages, Texture, TextureFormat, TextureSampleType, TextureUsages, TextureViewDimension,
};

use light::{Light, can_measure};

use super::av::Look;
use super::film_math::{Area, Colors, colors, covering, luma_weights, placed, taps};
use super::flow::{Kept, Shot};
use super::gpu::{Gpu, Target, View, blacken, paint};
use super::light_math::{self, Shine};
pub use super::light_math::{Bright, is_hdr};
use super::tones::Tones;

const PAGE: &str = include_str!("page.wgsl");
const EVEN: &str = include_str!("film_even.wgsl");
const EXACT: &str = include_str!("film_exact.wgsl");
const FILM: &str = include_str!("film.wgsl");
const PAPER: TextureFormat = TextureFormat::Rgba16Float;
pub const UNIFORM: BindingType =
    BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sizes {
    source: [f32; 2],
    taps: [f32; 2],
    area: [f32; 4],
}

#[derive(Clone, Copy, Default)]
pub struct Stroke {
    pub blend: Option<wgpu::BlendState>,
    pub shape: PrimitiveTopology,
    pub stamps: &'static [Option<wgpu::VertexBufferLayout<'static>>],
}

pub struct Brush {
    code: ShaderModule,
    entries: (&'static str, &'static str),
    layout: wgpu::PipelineLayout,
    stroke: Stroke,
    ready: RefCell<Vec<(TextureFormat, RenderPipeline)>>,
}

struct Sheet {
    texture: Texture,
    view: View,
}

struct Page {
    target: Target,
    group: BindGroup,
}

struct Reader {
    exact: bool,
    measures: bool,
    layout: BindGroupLayout,
    color: Brush,
}

pub struct Film {
    reader: Reader,
    spare: Option<Reader>,
    exact: bool,
    picture: BindGroupLayout,
    fit: Brush,
    even: Sampler,
    colors: Buffer,
    whole: Buffer,
    sizes: Buffer,
    colored: Option<Colors>,
    sized: Cell<Option<Sizes>>,
    sheets: Vec<Sheet>,
    card: Option<Arc<Kept>>,
    source: Option<BindGroup>,
    page: Option<Page>,
    other: RefCell<Option<(View, BindGroup)>>,
    board: Option<Page>,
    size: (u32, u32),
    shape: f64,
    fill: bool,
    tones: Tones,
    light: Option<Light>,
    shine: Option<Shine>,
    screen: Option<Bright>,
    refused: Option<Bright>,
}

pub fn picture_of(kind: TextureSampleType) -> BindingType {
    BindingType::Texture { sample_type: kind, view_dimension: TextureViewDimension::D2, multisampled: false }
}

pub fn seats(gpu: &Gpu, seen: ShaderStages, seats: &[(u32, BindingType)]) -> BindGroupLayout {
    let seat = |(binding, ty): &(u32, BindingType)| wgpu::BindGroupLayoutEntry {
        binding: *binding,
        visibility: seen,
        ty: *ty,
        count: None,
    };
    let entries: Vec<_> = seats.iter().map(seat).collect();
    gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries })
}

pub fn order(gpu: &Gpu, groups: &[&BindGroupLayout]) -> wgpu::PipelineLayout {
    let groups: Vec<_> = groups.iter().map(|group| Some(*group)).collect();
    let about = wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &groups, immediate_size: 0 };
    gpu.device.create_pipeline_layout(&about)
}

pub fn clipped(area: Area, size: (u32, u32)) -> Option<[u32; 4]> {
    let side = |at: f32, long: f32, room: u32| {
        let (low, high) = (at.max(0.) as u32, (at + long).clamp(0., room as f32) as u32);
        (high > low).then(|| (low, high - low))
    };
    let ((left, wide), (top, high)) = (side(area.0, area.2, size.0)?, side(area.1, area.3, size.1)?);
    Some([left, top, wide, high])
}

impl Brush {
    pub fn new(
        gpu: &Gpu,
        code: &ShaderModule,
        entries: (&'static str, &'static str),
        groups: &[&BindGroupLayout],
        stroke: Stroke,
    ) -> Self {
        Self { code: code.clone(), entries, layout: order(gpu, groups), stroke, ready: RefCell::default() }
    }

    pub fn ready(&self, gpu: &Gpu, format: TextureFormat) -> RenderPipeline {
        let mut ready = self.ready.borrow_mut();
        if let Some((_, brush)) = ready.iter().find(|(known, _)| *known == format) {
            return brush.clone();
        }
        let writes = if self.stroke.blend.is_some() { wgpu::ColorWrites::COLOR } else { wgpu::ColorWrites::ALL };
        let brush = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.entries.1),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.code,
                entry_point: Some(self.entries.0),
                compilation_options: Default::default(),
                buffers: self.stroke.stamps,
            },
            primitive: wgpu::PrimitiveState { topology: self.stroke.shape, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.code,
                entry_point: Some(self.entries.1),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: self.stroke.blend, write_mask: writes })],
            }),
            multiview_mask: None,
            cache: None,
        });
        ready.push((format, brush.clone()));
        brush
    }
}

fn views(card: &Option<Arc<Kept>>) -> Option<&[View]> {
    match card.as_deref() {
        Some(Kept::Card(card)) => Some(card.views()),
        _ => None,
    }
}

impl Reader {
    fn new(gpu: &Gpu, exact: bool, measures: bool) -> Self {
        let kind = if exact { TextureSampleType::Uint } else { TextureSampleType::Float { filterable: true } };
        let sheet = picture_of(kind);
        let layout = seats(
            gpu,
            if measures { ShaderStages::FRAGMENT | ShaderStages::COMPUTE } else { ShaderStages::FRAGMENT },
            &[
                (0, UNIFORM),
                (1, BindingType::Sampler(SamplerBindingType::Filtering)),
                (3, UNIFORM),
                (4, sheet),
                (5, sheet),
                (6, sheet),
            ],
        );
        let code = gpu.code(&Self::code(exact).concat());
        let color = Brush::new(gpu, &code, ("cover", "color"), &[&layout], Stroke::default());
        Self { exact, measures, layout, color }
    }

    fn code(exact: bool) -> [&'static str; 3] {
        [PAGE, if exact { EXACT } else { EVEN }, FILM]
    }
}

impl Sheet {
    fn write(&self, gpu: &Gpu, plane: *const u8, stride: usize) -> Result<()> {
        let size = self.texture.size();
        let each = self.texture.format().block_copy_size(None).context("unknown picture format")? as usize;
        let (row, rows) = (size.width as usize * each, size.height as usize);
        if plane.is_null() || stride < row {
            bail!("the picture is incomplete");
        }
        let held = unsafe { std::slice::from_raw_parts(plane, stride * (rows - 1) + row) };
        let (held, stride) = if stride.is_multiple_of(each) {
            (Cow::Borrowed(held), stride)
        } else {
            (Cow::Owned(held.chunks(stride).flat_map(|held| &held[..row]).copied().collect()), row)
        };
        gpu.fill(&self.texture, &held, stride as u32);
        Ok(())
    }
}

impl Film {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let picture = seats(
            gpu,
            ShaderStages::FRAGMENT,
            &[
                (0, UNIFORM),
                (1, BindingType::Sampler(SamplerBindingType::Filtering)),
                (2, picture_of(TextureSampleType::Float { filterable: true })),
            ],
        );
        let fit = Brush::new(gpu, &gpu.code(PAGE), ("cover", "fit"), &[&picture], Stroke::default());
        let reader = Reader::new(gpu, false, can_measure(gpu));
        reader.color.ready(gpu, PAPER);
        gpu.check().context("preparing the picture")?;
        Ok(Self {
            reader,
            spare: None,
            exact: !gpu.can(Features::TEXTURE_FORMAT_16BIT_NORM),
            picture,
            fit,
            even: gpu.sampler(FilterMode::Linear),
            colors: gpu.buffer(size_of::<Colors>(), BufferUsages::UNIFORM),
            whole: gpu.buffer(size_of::<Sizes>(), BufferUsages::UNIFORM),
            sizes: gpu.buffer(size_of::<Sizes>(), BufferUsages::UNIFORM),
            colored: None,
            sized: Cell::new(None),
            sheets: Vec::new(),
            card: None,
            source: None,
            page: None,
            other: RefCell::new(None),
            board: None,
            size: (0, 0),
            shape: 16. / 9.,
            fill: false,
            tones: Tones::hd(),
            light: None,
            shine: None,
            screen: None,
            refused: None,
        })
    }

    fn sheet(&mut self, gpu: &Gpu, at: usize, size: (u32, u32), format: TextureFormat) -> Result<&Sheet> {
        let fits = self.sheets.get(at).is_some_and(|sheet| {
            (sheet.texture.width(), sheet.texture.height()) == size && sheet.texture.format() == format
        });
        if !fits {
            self.source = None;
            self.sheets.truncate(at);
            let texture = gpu.texture(size, format, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)?;
            let view = texture.create_view(&Default::default());
            self.sheets.push(Sheet { texture, view });
        }
        Ok(&self.sheets[at])
    }

    fn copy(&mut self, gpu: &Gpu, look: &Look) -> Result<(u32, u32)> {
        let whole = (look.width as u32, look.height as u32);
        let planar = !look.planes[2].is_null();
        let (one, two) = match (look.depth > 8, self.reader.exact) {
            (false, _) => (TextureFormat::R8Unorm, TextureFormat::Rg8Unorm),
            (true, false) => (TextureFormat::R16Unorm, TextureFormat::Rg16Unorm),
            (true, true) => (TextureFormat::R16Uint, TextureFormat::Rg16Uint),
        };
        let count = if planar { 3 } else { 2 };
        for at in 0..count {
            let halved = |size: u32, shift: i32| if at == 0 { size } else { (size + (1 << shift) - 1) >> shift };
            let size = (halved(whole.0, look.chroma_x), halved(whole.1, look.chroma_y));
            let format = if at == 1 && !planar { two } else { one };
            let stride = look.strides[at].max(0) as usize;
            self.sheet(gpu, at, size, format)?.write(gpu, look.planes[at], stride)?;
        }
        if self.sheets.len() > count {
            self.sheets.truncate(count);
            self.source = None;
        }
        Ok(whole)
    }

    fn page_of(&self, gpu: &Gpu, size: (u32, u32)) -> Result<Page> {
        let target = gpu.target(size, PAPER)?;
        let group = self.group_of(gpu, &target.view);
        Ok(Page { target, group })
    }

    fn group_of(&self, gpu: &Gpu, view: &View) -> BindGroup {
        gpu.bind(
            &self.picture,
            &[
                (0, self.sizes.as_entire_binding()),
                (1, BindingResource::Sampler(&self.even)),
                (2, BindingResource::TextureView(view)),
            ],
        )
    }

    fn page(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<()> {
        if self.page.as_ref().is_none_or(|page| page.target.size != size) {
            self.page = Some(self.page_of(gpu, size)?);
            let source = [size.0 as f32, size.1 as f32];
            gpu.write(&self.whole, &[Sizes { source, taps: [1.; 2], area: [0., 0., source[0], source[1]] }]);
        }
        Ok(())
    }

    pub fn load(&mut self, gpu: &Gpu, shot: &Shot) -> Result<()> {
        let card = matches!(&*shot.kept, Kept::Card(_)).then(|| shot.kept.clone());
        if self.card.as_ref().map(Arc::as_ptr) != card.as_ref().map(Arc::as_ptr) {
            (self.card, self.source) = (card, None);
        }
        self.take(gpu, &shot.look)
    }

    fn read_with(&mut self, gpu: &Gpu, exact: bool) {
        if self.reader.exact != exact {
            let measures = self.reader.measures;
            let next = self.spare.take().unwrap_or_else(|| Reader::new(gpu, exact, measures));
            self.spare = Some(std::mem::replace(&mut self.reader, next));
            self.source = None;
        }
    }

    fn take(&mut self, gpu: &Gpu, look: &Look) -> Result<()> {
        let look = &Look { matrix: light_math::matrix(look), ..*look };
        if look.shown_width <= 0 || look.shown_height <= 0 {
            bail!("the picture has no size");
        }
        if let Some(why) = light_math::refusal(look) {
            bail!(why);
        }
        if !look.texture.is_null() {
            bail!("the graphics card gave an unknown picture format");
        }
        self.read_with(gpu, self.exact && look.depth > 8 && self.card.is_none());
        let (sheet, planar) = match views(&self.card) {
            Some(views) => ((look.width as u32, look.height as u32), views.len() == 3),
            None => (self.copy(gpu, look)?, !look.planes[2].is_null()),
        };
        let size = (look.shown_width as u32, look.shown_height as u32);
        self.page(gpu, size)?;
        self.size = size;
        self.shape = look.shown_width as f64 * look.shape / look.shown_height as f64;
        let colors = colors(look, sheet, planar);
        if self.colored.replace(colors) != Some(colors) {
            gpu.write(&self.colors, &[colors]);
        }
        self.shine = light_math::shine(look);
        self.tones = match &self.shine {
            Some(_) => Tones::hd(),
            None => Tones::new(luma_weights(look), look.full_range != 0),
        };
        self.gather(gpu);
        let mut orders = gpu.orders();
        if let (Some(shine), Some(source)) = (&self.shine, &self.source) {
            let light = match &mut self.light {
                Some(light) => light,
                missing => missing.insert(Light::new(gpu, &self.reader, &self.picture)?),
            };
            light.learn(gpu, &self.reader);
            light.aim(gpu, shine, self.screen);
            light.measure(gpu, &mut orders, shine, (source, self.reader.exact), size, look.at);
        }
        self.develop(gpu, &mut orders);
        gpu.queue.submit([orders.finish()]);
        Ok(())
    }

    fn gather(&mut self, gpu: &Gpu) {
        if self.source.is_some() {
            return;
        }
        let given: Vec<&View> = match views(&self.card) {
            Some(views) => views.iter().collect(),
            None => self.sheets.iter().map(|sheet| &sheet.view).collect(),
        };
        let Some(last) = given.last() else { return };
        let sheet = |at: usize| BindingResource::TextureView(given.get(at).unwrap_or(last));
        self.source = Some(gpu.bind(
            &self.reader.layout,
            &[
                (0, self.whole.as_entire_binding()),
                (1, BindingResource::Sampler(&self.even)),
                (3, self.colors.as_entire_binding()),
                (4, sheet(0)),
                (5, sheet(1)),
                (6, sheet(2)),
            ],
        ));
    }

    fn develop(&self, gpu: &Gpu, orders: &mut CommandEncoder) {
        let (Some(page), Some(source)) = (&self.page, &self.source) else {
            return;
        };
        let mut pass = paint(orders, &page.target.view, LoadOp::Clear(Color::BLACK));
        pass.set_bind_group(0, source, &[]);
        let light = self.light.as_ref().filter(|_| self.shine.is_some());
        match light.and_then(|light| Some((light.glow(self.reader.exact)?, &light.lamp))) {
            Some((glow, lamp)) => {
                pass.set_pipeline(&glow.ready(gpu, PAPER));
                pass.set_bind_group(1, lamp, &[]);
            }
            None => pass.set_pipeline(&self.reader.color.ready(gpu, PAPER)),
        }
        pass.draw(0..3, 0..1);
    }

    pub fn set_screen(&mut self, gpu: &Gpu, screen: Option<Bright>) -> bool {
        if self.refused.is_some() && self.refused == screen {
            return false;
        }
        self.refused = None;
        if self.screen == screen {
            return false;
        }
        self.screen = screen;
        let (Some(shine), Some(light)) = (&self.shine, &mut self.light) else {
            return false;
        };
        if screen.is_none() {
            self.board = None;
        }
        light.aim(gpu, shine, screen);
        let mut orders = gpu.orders();
        self.develop(gpu, &mut orders);
        gpu.queue.submit([orders.finish()]);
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

    fn plainly(&self) -> &Brush {
        self.light.as_ref().filter(|_| self.is_bright()).map_or(&self.fit, |light| &light.wide)
    }

    pub fn paper(&mut self, gpu: &Gpu, target: &Target, room: (u32, u32)) -> Result<Target> {
        let Some(light) = self.light.as_ref().filter(|_| self.is_bright()) else {
            return Ok(target.clone());
        };
        if light.last_step(target.format).is_none() {
            let refused = self.screen;
            self.set_screen(gpu, None);
            self.refused = refused;
            return Ok(target.clone());
        }
        if self.board.as_ref().is_none_or(|board| board.target.size != room) {
            self.board = None;
            self.board = Some(self.page_of(gpu, room)?);
        }
        self.board.as_ref().map(|board| board.target.clone()).context("no board")
    }

    pub fn finish(&self, gpu: &Gpu, target: &Target) {
        let Some(light) = self.light.as_ref().filter(|_| self.is_bright()) else {
            return;
        };
        let (Some(board), Some(brush)) = (&self.board, light.last_step(target.format)) else {
            return;
        };
        let area = (0., 0., board.target.size.0 as f32, board.target.size.1 as f32);
        let Some([left, top, wide, high]) = clipped(area, target.size) else {
            return;
        };
        let mut orders = gpu.orders();
        let load = if (wide, high) == target.size { LoadOp::Clear(Color::BLACK) } else { LoadOp::Load };
        let mut pass = paint(&mut orders, &target.view, load);
        pass.set_pipeline(&brush.ready(gpu, target.format));
        pass.set_scissor_rect(left, top, wide, high);
        pass.set_bind_group(0, &board.group, &[]);
        pass.set_bind_group(1, &light.lamp, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        gpu.queue.submit([orders.finish()]);
    }

    pub fn area(&self, room: (u32, u32)) -> Area {
        placed(self.shape, room)
    }

    pub fn spread(&self, room: (u32, u32)) -> Area {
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

    pub fn draw(&self, gpu: &Gpu, target: &Target, room: (u32, u32)) {
        self.other.replace(None);
        let Some(page) = &self.page else {
            return blacken(gpu, target);
        };
        self.lay_out(gpu, self.plainly(), (&page.group, page.target.size), target, self.spread(room), true);
    }

    pub fn picture(&self) -> Option<(&View, (u32, u32))> {
        self.page.as_ref().map(|page| (&page.target.view, page.target.size))
    }

    pub fn become_made(&mut self, size: (u32, u32), shape: f64) {
        (self.size, self.shape) = (size, shape);
    }

    pub fn draw_other(&self, gpu: &Gpu, target: &Target, room: (u32, u32), (view, size): (&View, (u32, u32))) {
        let mut other = self.other.borrow_mut();
        if other.as_ref().is_none_or(|(known, _)| known != view) {
            *other = Some((view.clone(), self.group_of(gpu, view)));
        }
        if let Some((_, group)) = &*other {
            self.lay_out(gpu, self.plainly(), (group, size), target, self.spread(room), true);
        }
    }

    pub fn write(&self, gpu: &Gpu, target: &Target) {
        if let Some(page) = &self.page {
            let size = page.target.size;
            let area = (0., 0., size.0 as f32, size.1 as f32);
            self.lay_out(gpu, self.plainly(), (&page.group, size), target, area, size == target.size);
        }
    }

    fn lay_out(
        &self,
        gpu: &Gpu,
        brush: &Brush,
        (group, size): (&BindGroup, (u32, u32)),
        target: &Target,
        area: Area,
        alone: bool,
    ) {
        let sizes = Sizes {
            source: [size.0 as f32, size.1 as f32],
            taps: [taps(size.0, area.2), taps(size.1, area.3)],
            area: [area.0, area.1, area.2, area.3],
        };
        if self.sized.replace(Some(sizes)) != Some(sizes) {
            gpu.write(&self.sizes, &[sizes]);
        }
        let mut orders = gpu.orders();
        let load = if alone { LoadOp::Clear(Color::BLACK) } else { LoadOp::Load };
        let mut pass = paint(&mut orders, &target.view, load);
        if let Some([left, top, wide, high]) = clipped(area, target.size) {
            pass.set_pipeline(&brush.ready(gpu, target.format));
            pass.set_scissor_rect(left, top, wide, high);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        gpu.queue.submit([orders.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::caption::Captions;
    use super::super::film_cases::{Case, Said, Way, cases, check_greys, check_woven, from_pq, published};
    use super::super::gpu::{DEEP, LINEAR};
    use super::super::light_math::to_pq;
    use super::super::pairs;
    use super::super::soften::Softener;
    use super::super::soften_judge::Hands as _;
    use super::*;

    fn read(gpu: &Gpu, target: &Target) -> Vec<u32> {
        let bytes = gpu.start_read(target.view.texture()).unwrap().finish().unwrap();
        bytes.as_chunks::<4>().0.iter().map(|pixel| u32::from_le_bytes(*pixel)).collect()
    }

    fn drawn(
        gpu: &Gpu,
        film: &mut Film,
        room: (u32, u32),
        screen: Option<Bright>,
        draw: impl FnOnce(&Film, &Target),
    ) -> Vec<u32> {
        let format = if screen.is_some() { TextureFormat::Rgb10a2Unorm } else { TextureFormat::Rgba8Unorm };
        let target = gpu.target(room, format).unwrap();
        let paper = film.paper(gpu, &target, room).unwrap();
        draw(film, &paper);
        film.finish(gpu, &target);
        gpu.check().unwrap();
        read(gpu, &target)
    }

    fn plain(gpu: &Gpu, exact: bool, look: &Look, screen: Option<Bright>) -> Vec<u32> {
        let size = (look.width as u32, look.height as u32);
        let mut film = Film::new(gpu).unwrap();
        film.exact |= exact;
        film.set_screen(gpu, screen);
        film.take(gpu, look).unwrap();
        drawn(gpu, &mut film, size, screen, |film, paper| film.draw(gpu, paper, size))
    }

    fn shown(gpu: &Gpu, case: &Case, exact: bool) -> Vec<u32> {
        let mut film = Film::new(gpu).unwrap();
        let mut captions = Captions::new(gpu).unwrap();
        film.exact |= exact;
        film.set_fill(case.fill);
        film.set_screen(gpu, case.screen);
        for frame in &case.frames {
            film.take(gpu, &case.look(frame)).unwrap();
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
            for exact in [false, true] {
                let bytes: Vec<u8> = shown(&gpu, &case, exact).into_iter().flat_map(u32::to_le_bytes).collect();
                assert!(bytes.iter().any(|byte| *byte != bytes[0]), "{}", case.name);
                let name = if exact { format!("exact-{}", case.name) } else { case.name.into() };
                pairs::keep(&name, case.room, &bytes);
            }
        }
    }

    #[test]
    fn woven_rows_are_smoothed_only_where_they_comb() {
        let Ok(gpu) = Gpu::open() else { return };
        check_woven(|look| plain(&gpu, false, look, None));
    }

    #[test]
    fn greys_follow_the_published_curve_on_every_screen() {
        let Ok(gpu) = Gpu::open() else { return };
        check_greys(|look, screen| plain(&gpu, false, look, screen));
        check_greys(|look, screen| plain(&gpu, true, look, screen));
    }

    fn half(bits: u16) -> f64 {
        let (power, part) = ((bits >> 10 & 31) as i32, (bits & 1023) as f64 / 1024.);
        let size = if power == 0 { part * 2f64.powi(-14) } else { (1. + part) * 2f64.powi(power - 15) };
        if bits >> 15 == 1 { -size } else { size }
    }

    fn values(gpu: &Gpu, target: &Target) -> Vec<[f64; 3]> {
        let bytes = gpu.start_read(target.view.texture()).unwrap().finish().unwrap();
        if target.format == LINEAR {
            let parts: Vec<f64> = bytes.as_chunks::<2>().0.iter().map(|part| half(u16::from_le_bytes(*part))).collect();
            return parts.as_chunks::<4>().0.iter().map(|[red, green, blue, _]| [*red, *green, *blue]).collect();
        }
        let part = |pixel: u32, at: u32| (pixel >> (10 * at) & 1023) as f64 / 1023.;
        let pixels = bytes.as_chunks::<4>().0.iter().map(|pixel| u32::from_le_bytes(*pixel));
        pixels.map(|pixel| [0, 1, 2].map(|at| part(pixel, at))).collect()
    }

    fn lit(gpu: &Gpu, codes: &[[u16; 3]], screen: Bright, format: TextureFormat) -> Vec<[f64; 3]> {
        let planes: Vec<Vec<u16>> = (0..3).map(|at| codes.iter().map(|code| code[at]).collect()).collect();
        let mut look = Look { depth: 10, transfer: 16, matrix: 9, primaries: 9, ..unsafe { std::mem::zeroed() } };
        let size = (codes.len() as u32, 1);
        (look.width, look.height, look.shown_width, look.shown_height, look.shape) =
            (size.0 as i32, 1, size.0 as i32, 1, 1.);
        look.planes = [0, 1, 2].map(|at| planes[at].as_ptr().cast());
        look.strides = [2 * size.0 as i32; 3];
        let mut film = Film::new(gpu).unwrap();
        film.set_screen(gpu, Some(screen));
        film.take(gpu, &look).unwrap();
        let target = gpu.target(size, format).unwrap();
        let paper = film.paper(gpu, &target, size).unwrap();
        assert!(film.is_bright() && paper.view != target.view);
        film.draw(gpu, &paper, size);
        film.finish(gpu, &target);
        gpu.check().unwrap();
        values(gpu, &target)
    }

    #[test]
    fn a_screen_with_headroom_gets_light_as_multiples_of_white() {
        let Ok(gpu) = Gpu::open() else { return };
        let codes: Vec<[u16; 3]> = (0..220).map(|at| [64 + at * 4, 512, 512]).collect();
        for screen in [
            Bright { white: 203., peak: 203. },
            Bright { white: 203., peak: 406. },
            Bright { white: 203., peak: 1624. },
            Bright { white: 203., peak: 10000. },
        ] {
            let most = to_pq(screen.peak);
            for (at, got) in lit(&gpu, &codes, screen, LINEAR).into_iter().enumerate() {
                let want = from_pq(published(at as f64 * 4. / 876., most)) / screen.white;
                for got in got {
                    assert!((got - want).abs() < 0.0005 + 0.006 * want, "{screen:?}, {at}: {got} is not {want}");
                    assert!(got <= screen.peak / screen.white * 1.002, "{screen:?}, {at}: {got}");
                }
            }
        }
    }

    #[test]
    fn colours_reach_an_hdr_screen_as_the_film_says() {
        let Ok(gpu) = Gpu::open() else { return };
        let to_plain = [[1.6605, -0.5876, -0.0728], [-0.1246, 1.1329, -0.0083], [-0.0182, -0.1006, 1.1187]];
        let codes: Vec<[u16; 3]> =
            (0..27u16).map(|at| [300 + at / 9 * 120, 512 - 60 + at / 3 % 3 * 60, 512 - 60 + at % 3 * 60]).collect();
        let screen = Bright { white: 203., peak: 10000. };
        let (linear, deep) = (lit(&gpu, &codes, screen, LINEAR), lit(&gpu, &codes, screen, DEEP));
        let mut beyond = 0;
        for (at, code) in codes.iter().enumerate() {
            let light = (code[0] as f64 - 64.) / 876.;
            let (blue, red) = ((code[1] as f64 - 512.) / 896., (code[2] as f64 - 512.) / 896.);
            let (red, blue) = (light + 1.4746 * red, light + 1.8814 * blue);
            let film = [red, (light - 0.2627 * red - 0.0593 * blue) / 0.6780, blue];
            let nits = film.map(from_pq);
            let largest = nits.into_iter().fold(0., f64::max) / screen.white;
            for part in 0..3 {
                assert!((deep[at][part] - film[part]).abs() < 2.2 / 1023., "{at}: {:?} is not {film:?}", deep[at]);
                let want = (0..3).map(|one| to_plain[part][one] * nits[one]).sum::<f64>() / screen.white;
                let got = linear[at][part];
                assert!((got - want).abs() < 0.0005 + 0.008 * largest, "{at}: {got} is not {want}");
                beyond += (got < -0.001) as usize;
            }
        }
        assert!(beyond > 0);
    }

    #[test]
    fn words_and_controls_over_an_hdr_film_are_as_bright_as_the_desktop() {
        let Ok(gpu) = Gpu::open() else { return };
        let case = cases().into_iter().find(|case| case.name == "film-hdr10-on-hdr").unwrap();
        let room = (32, 18);
        for (white, peak) in [(203., 203.), (203., 1624.), (240., 600.)] {
            for format in [LINEAR, DEEP] {
                let mut film = Film::new(&gpu).unwrap();
                film.set_screen(&gpu, Some(Bright { white, peak }));
                film.take(&gpu, &case.look(&case.frames[0])).unwrap();
                let target = gpu.target(room, format).unwrap();
                let paper = film.paper(&gpu, &target, room).unwrap();
                for (color, nits) in [(Color::BLACK, 0.), (Color::WHITE, white)] {
                    let mut orders = gpu.orders();
                    drop(paint(&mut orders, &paper.view, LoadOp::Clear(color)));
                    gpu.queue.submit([orders.finish()]);
                    film.finish(&gpu, &target);
                    let (want, by) = if format == LINEAR { (nits / white, 0.001) } else { (to_pq(nits), 1.1 / 1023.) };
                    for got in values(&gpu, &target).into_iter().flatten() {
                        assert!((got - want).abs() < by, "{white} {peak} {format:?}: {got} is not {want}");
                    }
                }
            }
        }
        gpu.check().unwrap();
    }

    #[test]
    fn a_surface_that_refuses_hdr_gets_the_plain_picture_until_the_screen_changes() {
        let Ok(gpu) = Gpu::open() else { return };
        let case = cases().into_iter().find(|case| case.name == "film-hdr10-on-hdr").unwrap();
        let (look, room) = (case.look(&case.frames[0]), case.room);
        let screen = Bright { white: 203., peak: 812. };
        let mut film = Film::new(&gpu).unwrap();
        film.take(&gpu, &look).unwrap();
        let show = |film: &mut Film, format: TextureFormat| {
            let target = gpu.target(room, format).unwrap();
            let paper = film.paper(&gpu, &target, room).unwrap();
            film.draw(&gpu, &paper, room);
            film.finish(&gpu, &target);
            values(&gpu, &target)
        };
        let plain = show(&mut film, TextureFormat::Rgba8Unorm);
        assert!(film.set_screen(&gpu, Some(screen)) && film.is_bright());
        assert!(show(&mut film, TextureFormat::Rgba8Unorm) == plain && !film.is_bright());
        assert!(!film.set_screen(&gpu, Some(screen)) && !film.is_bright());
        assert!(show(&mut film, TextureFormat::Rgba8Unorm) == plain);
        assert!(film.set_screen(&gpu, Some(Bright { peak: 600., ..screen })) && film.is_bright());
        let bright = show(&mut film, LINEAR);
        assert!(film.is_bright() && bright.iter().flatten().any(|part| *part > 1.5));
        assert!(film.set_screen(&gpu, None) && !film.is_bright());
        assert!(show(&mut film, TextureFormat::Rgba8Unorm) == plain);
        assert!(film.set_screen(&gpu, Some(screen)) && film.is_bright());
        gpu.check().unwrap();
    }

    #[test]
    fn a_card_and_the_same_frame_give_the_same_picture() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut softener = Softener::new(&gpu.shared()).unwrap();
        let all = cases();
        let names = ["film-8bit-420", "film-10bit-420", "film-nv12", "film-p010", "film-hdr10-as-sdr", "film-p010-hdr"];
        for exact in [false, true] {
            let mut film = Film::new(&gpu).unwrap();
            film.exact |= exact;
            for name in names {
                let case = all.iter().find(|case| case.name == name).unwrap();
                let shot = || Shot::new(Kept::Planes(Default::default()), case.look(&case.frames[0]));
                let card = softener.mix(&shot(), &shot(), 0.5).unwrap();
                let mut show = |shot: &Shot| {
                    film.load(&gpu, shot).unwrap();
                    assert_eq!(film.card.is_some(), matches!(&*shot.kept, Kept::Card(_)));
                    drawn(&gpu, &mut film, case.room, None, |film, paper| film.draw(&gpu, paper, case.room))
                };
                let (before, softened, after) = (show(&shot()), show(&card), show(&shot()));
                assert!(before == after, "{name}");
                let parts = |pixels: &[u32]| pixels.iter().flat_map(|pixel| pixel.to_le_bytes()).collect::<Vec<_>>();
                let (before, softened) = (parts(&before), parts(&softened));
                let far = before.iter().zip(&softened).filter(|(one, two)| one.abs_diff(**two) > 1).count();
                let most = if name.contains("hdr") { before.len() / 1000 } else { 0 };
                assert!(far <= most, "{name}, exact {exact}: {far}");
            }
        }
        gpu.check().unwrap();
    }

    #[test]
    fn a_card_that_cannot_measure_still_shows_hdr_films() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut film = Film::new(&gpu).unwrap();
        film.reader = Reader::new(&gpu, false, false);
        let light: Vec<u16> = (0..256).map(|at| 64 + at % 128 * 5).collect();
        let grey = [512u16; 256];
        let mut look = Look { depth: 10, transfer: 16, matrix: 9, ..unsafe { std::mem::zeroed() } };
        (look.width, look.height, look.shown_width, look.shown_height, look.shape) = (128, 2, 128, 2, 1.);
        look.planes = [light.as_ptr(), grey.as_ptr(), grey.as_ptr()].map(|plane| plane.cast());
        look.strides = [256; 3];
        film.take(&gpu, &look).unwrap();
        let shown = drawn(&gpu, &mut film, (128, 2), None, |film, paper| film.draw(&gpu, paper, (128, 2)));
        let greys: Vec<u32> = shown[..128].iter().map(|pixel| pixel & 255).collect();
        assert!(greys.windows(2).all(|pair| pair[1] + 1 >= pair[0]), "{greys:?}");
        assert!(greys[0] <= 1 && greys[127] >= 200, "{greys:?}");
        assert!(greys[90] > 100 && greys[90] < 250, "{greys:?}");
    }

    #[test]
    fn a_second_picture_of_the_same_kind_uses_what_is_there() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut film = Film::new(&gpu).unwrap();
        let all = cases();
        let mut take = |name: &str| {
            let case = all.iter().find(|case| case.name == name).unwrap();
            film.take(&gpu, &case.look(&case.frames[0])).unwrap();
            (film.source.clone().unwrap(), film.page.as_ref().unwrap().target.view.clone())
        };
        let first = take("film-8bit-420");
        assert!(take("film-full-range") == first);
        let packed = take("film-nv12");
        assert!(packed.0 != first.0 && packed.1 == first.1);
        assert!(take("film-10bit-420").0 != packed.0);
        gpu.check().unwrap();
    }

    #[test]
    fn a_broken_picture_is_refused_and_the_next_one_is_shown() {
        let Ok(gpu) = Gpu::open() else { return };
        let mut film = Film::new(&gpu).unwrap();
        let case = &cases()[1];
        let good = case.look(&case.frames[0]);
        let gone = [good.planes[0], std::ptr::null(), good.planes[2]];
        assert!(film.take(&gpu, &Look { planes: gone, ..good }).is_err());
        assert!(film.take(&gpu, &Look { strides: [9; 3], ..good }).is_err());
        assert!(film.take(&gpu, &Look { width: 1 << 20, ..good }).is_err());
        assert!(film.take(&gpu, &Look { width: 0, ..good }).is_err());
        assert!(film.take(&gpu, &Look { shown_height: 0, ..good }).is_err());
        assert!(film.take(&gpu, &Look { dolby_only: 5, ..good }).is_err());
        let slanted = good.strides.map(|stride| stride - 1);
        film.take(&gpu, &Look { strides: slanted, ..good }).unwrap();
        film.take(&gpu, &good).unwrap();
        gpu.check().unwrap();
    }

    #[test]
    fn only_what_is_on_the_page_is_painted() {
        assert_eq!(clipped((0., 0., 100., 50.), (100, 50)), Some([0, 0, 100, 50]));
        assert_eq!(clipped((-20., 10., 140., 20.), (100, 50)), Some([0, 10, 100, 20]));
        assert_eq!(clipped((90., 40., 30., 30.), (100, 50)), Some([90, 40, 10, 10]));
        assert_eq!(clipped((-30., 0., 30., 50.), (100, 50)), None);
        assert_eq!(clipped((100., 0., 30., 50.), (100, 50)), None);
    }
}
