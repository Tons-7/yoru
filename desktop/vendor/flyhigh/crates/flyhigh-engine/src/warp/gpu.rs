//! The camera warp on the GPU: each source frame's global image shift against the previous one, the screen-locked mask
//! (warp_lock, warp_dilate) and the turned frame (warp_render). The shift is searched on a pyramid of cell grids
//! (warp_cells): every candidate on the coarsest (warp_shift), then a few cells around the result on each finer one
//! (warp_refine), the minimum of each taken by warp_best. It reaches the calibrator through a 16-byte readback a frame
//! or so later; nothing here waits on the GPU.
use super::calib::{CalibOptions, InputCalibrator};
use crate::gpu::memory::{Buffer, Charge, Kind};
use crate::gpu::readback::Readback;
use crate::options::Options;
use crate::{Gpu, OptionsError};
use bytemuck::{Pod, Zeroable};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Coarse to fine: cells per frame, search range in cells, compared-cell stride. The coarsest covers +-40 degrees of
/// yaw per frame, 2400 degrees a second at 60 fps.
const LEVELS: [Level; 3] = [
    Level { grid: (32, 18), range: (12, 6), stride: 1 },
    Level { grid: (128, 72), range: (6, 6), stride: 1 },
    Level { grid: (512, 288), range: (6, 6), stride: 2 },
];
/// Readbacks in flight at once; beyond that a frame's shift goes unmeasured.
const IN_FLIGHT: usize = 4;
/// The mask's block, in pixels (warp_lock.wgsl).
const BLOCK: u32 = 8;
/// Bind-group ids of the warp's own two output textures, out of the way of the host's.
const OWN_KEY: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Level {
    grid: (u32, u32),
    range: (i32, i32),
    stride: u32,
}

impl Level {
    fn candidates(&self) -> (u32, u32) {
        (2 * self.range.0 as u32 + 1, 2 * self.range.1 as u32 + 1)
    }
}

/// Experimental: the camera warp does not hold up in real play yet. Its options (`Stream::set_warp_options`) can change
/// at any time; the warp itself starts with the first mouse input. Screen-locked blocks (a weapon, a HUD) are kept in
/// place while the world turns: a block is locked when the camera turn explains it worse than standing still and it
/// barely changed in place, on `lock_confirm` moving pairs in a row. Blocks the host protects
/// (`SessionOptions::protection_mask`) are always kept.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, Options)]
#[serde(default, deny_unknown_fields)]
pub struct WarpOptions {
    /// The game's horizontal field of view: how a shift at the centre maps to a turn of the camera, and so how the
    /// rest of the frame moves with it. 106 is a 90 degree horizontal view at 4:3 widened to 16:9, the default of most
    /// shooters; set the game's own (and the zoomed one while a scope is up), or the edges of a turned frame move too
    /// much or too little.
    #[option(values = "10 to 170 degrees")]
    pub hfov_deg: f64,
    #[option(skip)]
    #[serde(skip)]
    pub calib: CalibOptions,
    /// On a pair that turned, a block counts as locked to the screen when standing still explains it better than the
    /// turn by this much (a mean channel difference) and by `lock_rel`, and it barely changed in place (`lock_still`,
    /// `lock_still_rel`).
    #[option(default = "6/255", values = "0 to 1")]
    pub lock_margin: f32,
    /// The share of the turned difference by which standing still must explain a block better, beside `lock_margin`.
    /// Higher locks fewer blocks.
    #[option(values = "0 to 1")]
    pub lock_rel: f32,
    /// A locked block's difference in place stays under this (a mean channel difference); a locked block that changes
    /// this much on a pair without a measured turn is unlocked.
    #[option(default = "4/255", values = "0 to 1")]
    pub lock_still: f32,
    /// The share of the turned difference a block's difference in place stays under, beside `lock_still`.
    #[option(values = "0 to 1")]
    pub lock_still_rel: f32,
    /// Moving pairs in a row that must lock a block before the render keeps it: one is quicker on a HUD that just
    /// appeared and takes more of the world with it.
    #[option(values = "1 to 255")]
    pub lock_confirm: u32,
    /// Realtime with the fast render, while the warp is on: each generated frame is moved from the blend of its source
    /// frames' cameras to the camera the mouse had at its own moment, so a turn that speeds up or slows down between
    /// two source frames shows where the camera was. Only what moves with the camera moves (a weapon or a HUD stays),
    /// within the same render. The environment variable `FH_MOUSE_MIDDLE=1` sets the default to on.
    #[option(default = "off", values = "on, off", c = "middles (0, 1)")]
    pub middles: bool,
}

impl WarpOptions {
    pub fn validate(&self) -> Result<(), OptionsError> {
        let err = |field, reason: String| Err(OptionsError { field, reason });
        if !(10.0..=170.0).contains(&self.hfov_deg) {
            return err("hfov_deg", format!("{} is not 10 to 170 degrees", self.hfov_deg));
        }
        let shares = [
            ("lock_margin", self.lock_margin),
            ("lock_rel", self.lock_rel),
            ("lock_still", self.lock_still),
            ("lock_still_rel", self.lock_still_rel),
        ];
        if let Some((field, v)) = shares.into_iter().find(|(_, v)| !(0.0..=1.0).contains(v)) {
            return err(field, format!("{v} is not 0 to 1"));
        }
        if !(1..=255).contains(&self.lock_confirm) {
            return err("lock_confirm", format!("{} is not 1 to 255", self.lock_confirm));
        }
        Ok(())
    }
}

impl Default for WarpOptions {
    fn default() -> Self {
        WarpOptions {
            hfov_deg: 106.0,
            calib: CalibOptions::default(),
            lock_margin: 6.0 / 255.0,
            lock_rel: 0.3,
            lock_still: 4.0 / 255.0,
            lock_still_rel: 0.25,
            lock_confirm: 2,
            middles: std::env::var("FH_MOUSE_MIDDLE").is_ok_and(|v| v.trim() == "1"),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GridP {
    gw: u32,
    gh: u32,
    _a: u32,
    _b: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CellsP {
    gw: u32,
    gh: u32,
    w: u32,
    h: u32,
    f: f32,
    ha: f32,
    he: f32,
    _a: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShiftP {
    gw: u32,
    gh: u32,
    rx: i32,
    ry: i32,
    ncx: u32,
    _a: u32,
    _b: u32,
    _c: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RefineP {
    gw: u32,
    gh: u32,
    rx: i32,
    ry: i32,
    ncx: u32,
    mgw: u32,
    mgh: u32,
    stride: u32,
    cw: f32,
    ch: f32,
    ha: f32,
    he: f32,
    w: u32,
    h: u32,
    _a: u32,
    _b: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BestP {
    fine: u32,
    _a: u32,
    rx: i32,
    ry: i32,
    ncx: u32,
    ncy: u32,
    cw: f32,
    ch: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LockP {
    w: u32,
    h: u32,
    gw: u32,
    gh: u32,
    margin: f32,
    rel: f32,
    f: f32,
    still: f32,
    still_rel: f32,
    confirm: f32,
    _a: f32,
    _b: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RenderP {
    w: u32,
    h: u32,
    gw: u32,
    gh: u32,
    sx: f32,
    sy: f32,
    f: f32,
    _a: f32,
}

type Shift = Option<(f64, f64)>;

/// What the camera warp believes now (`Calibration`) and the options it runs with.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WarpReport {
    pub on: bool,
    /// The host captured the mouse (relative input, no cursor).
    pub captured: bool,
    /// Correlation of the last fit between counts and image shifts.
    pub r: f64,
    pub lag_ms: f64,
    /// Image pixels per count, horizontal and vertical (signed: a game may invert either axis).
    pub gain_x: f64,
    pub gain_y: f64,
    pub hfov_deg: f64,
    /// The host protects some pixels (`SessionOptions::protection_mask`): their blocks are kept in place.
    pub host_mask: bool,
    /// `WarpOptions::middles`
    #[serde(default)]
    pub middles: bool,
}

struct LevelBufs {
    cells: [Buffer; 2],
    p_cells: Buffer,
    p_search: Buffer,
    p_best: Buffer,
    best: Buffer,
    bg_cells: HashMap<(usize, usize), wgpu::BindGroup>,
    bg_search: [Option<wgpu::BindGroup>; 2],
    bg_best: Option<wgpu::BindGroup>,
}

pub struct CameraWarp {
    w: u32,
    h: u32,
    opts: WarpOptions,
    focal: f32,
    calib: InputCalibrator,
    sampler: wgpu::Sampler,
    levels: Vec<LevelBufs>,
    cur: usize,
    prev: Option<(usize, wgpu::TextureView)>,
    /// The search differences of the level being searched (levels run in order, so they share it).
    sad: Buffer,
    zero: Buffer,
    mask: Buffer,
    confirmed: Buffer,
    /// [gh][gw], 1 = a block with a pixel the host protects (`set_host_mask`)
    host: Buffer,
    host_mask: Cell<bool>,
    grown: Buffer,
    p_lock: Buffer,
    p_grow: Buffer,
    p_render: [Buffer; 2],
    out: [(wgpu::Texture, wgpu::TextureView); 2],
    out_i: usize,
    stages: Vec<(Rc<Buffer>, Rc<Cell<bool>>)>,
    _out_memory: Charge,
    /// Frames in arrival order with their shift on its way; the calibrator takes them in that order.
    pending: VecDeque<(f64, Option<Readback<Shift>>)>,
    bg_lock: HashMap<(usize, usize), wgpu::BindGroup>,
    bg_grow: Option<wgpu::BindGroup>,
    bg_render: HashMap<(usize, usize, usize), wgpu::BindGroup>,
    last_shift: Shift,
}

fn uniform<T: Pod>(gpu: &Gpu, label: &str, v: &T) -> Buffer {
    uniform_bytes(gpu, label, bytemuck::bytes_of(v))
}

fn uniform_bytes(gpu: &Gpu, label: &str, bytes: &[u8]) -> Buffer {
    gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytes,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

fn rewrite(gpu: &Gpu, b: &Buffer, bytes: &[u8]) {
    gpu.queue.write_buffer(b.raw(), b.offset(), bytes);
}

/// The uniforms that follow from the frame size and the options: the focal length in pixels, per level the cell, search
/// and best parameters, and the lock's.
struct Params {
    focal: f32,
    levels: Vec<(CellsP, Vec<u8>, BestP)>,
    lock: LockP,
}

fn params(w: u32, h: u32, opts: &WarpOptions) -> Params {
    let (mgw, mgh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let ha = (opts.hfov_deg.clamp(10.0, 170.0) * 0.5).to_radians();
    let f = (0.5 * w as f64 / ha.tan()) as f32;
    let (ha, he) = (ha as f32, (0.5 * h as f32 / f).atan());
    let levels = LEVELS
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (gw, gh) = l.grid;
            let (ncx, ncy) = l.candidates();
            let (cw, ch) = (f * 2.0 * ha / gw as f32, f * 2.0 * he / gh as f32);
            let (rx, ry) = l.range;
            let search = if i == 0 {
                bytemuck::bytes_of(&ShiftP { gw, gh, rx, ry, ncx, _a: 0, _b: 0, _c: 0 }).to_vec()
            } else {
                let stride = l.stride;
                let p = RefineP { gw, gh, rx, ry, ncx, mgw, mgh, stride, cw, ch, ha, he, w, h, _a: 0, _b: 0 };
                bytemuck::bytes_of(&p).to_vec()
            };
            let fine = (i > 0) as u32;
            let cells = CellsP { gw, gh, w, h, f, ha, he, _a: 0.0 };
            (cells, search, BestP { fine, _a: 0, rx, ry, ncx, ncy, cw, ch })
        })
        .collect();
    let lock = LockP {
        w,
        h,
        gw: mgw,
        gh: mgh,
        margin: opts.lock_margin,
        rel: opts.lock_rel,
        f,
        still: opts.lock_still,
        still_rel: opts.lock_still_rel,
        confirm: opts.lock_confirm as f32,
        _a: 0.0,
        _b: 0.0,
    };
    Params { focal: f, levels, lock }
}

/// The host's protection mask (one byte per pixel of a `w` x `h` frame, nonzero protects) on the warp's 8 x 8 blocks:
/// 1 where a block has a protected pixel.
pub fn host_blocks(w: u32, h: u32, mask: &[u8]) -> Vec<f32> {
    let gw = w.div_ceil(BLOCK) as usize;
    let mut blocks = vec![0.0f32; gw * h.div_ceil(BLOCK) as usize];
    for (y, row) in mask.chunks_exact(w as usize).enumerate() {
        for (x, _) in row.iter().enumerate().filter(|(_, v)| **v != 0) {
            blocks[y / BLOCK as usize * gw + x / BLOCK as usize] = 1.0;
        }
    }
    blocks
}

fn storage(gpu: &Gpu, label: &str, bytes: u64, extra: wgpu::BufferUsages) -> Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | extra,
        mapped_at_creation: false,
    })
}

fn tex(view: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(view)
}

fn bind(gpu: &Gpu, pipe: &wgpu::ComputePipeline, label: &str, list: &[wgpu::BindingResource]) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> =
        list.iter().enumerate().map(|(i, r)| wgpu::BindGroupEntry { binding: i as u32, resource: r.clone() }).collect();
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: &pipe.get_bind_group_layout(0),
        entries: &entries,
    })
}

impl CameraWarp {
    pub fn new(gpu: &Gpu, w: u32, h: u32, opts: WarpOptions) -> CameraWarp {
        let (mgw, mgh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
        let params = params(w, h, &opts);
        let none = wgpu::BufferUsages::empty();
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fh_warp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let levels = LEVELS
            .iter()
            .zip(&params.levels)
            .enumerate()
            .map(|(i, (l, (cells, search, best)))| {
                let (gw, gh) = l.grid;
                LevelBufs {
                    cells: [0, 1].map(|_| storage(gpu, "fh_warp_cells", (gw * gh * 4) as u64, none)),
                    p_cells: uniform(gpu, "fh_warp_cells_p", cells),
                    p_search: uniform_bytes(gpu, if i == 0 { "fh_warp_shift_p" } else { "fh_warp_refine_p" }, search),
                    p_best: uniform(gpu, "fh_warp_best_p", best),
                    best: storage(gpu, "fh_warp_best", 16, wgpu::BufferUsages::COPY_SRC),
                    bg_cells: HashMap::new(),
                    bg_search: [None, None],
                    bg_best: None,
                }
            })
            .collect();
        let most = LEVELS.iter().map(|l| l.candidates().0 * l.candidates().1).max().unwrap_or(1);
        let out = [0, 1].map(|_| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("fh_warp_out"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let v = t.create_view(&Default::default());
            (t, v)
        });
        let stages = (0..IN_FLIGHT)
            .map(|_| {
                let b = gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("fh_warp_stage"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (Rc::new(b), Rc::new(Cell::new(false)))
            })
            .collect();
        let render_p = RenderP { w, h, gw: mgw, gh: mgh, sx: 0.0, sy: 0.0, f: 0.0, _a: 0.0 };
        let mask_bytes = (mgw * mgh * 4) as u64;
        CameraWarp {
            w,
            h,
            opts,
            focal: params.focal,
            calib: InputCalibrator::new(opts.calib),
            sampler,
            levels,
            cur: 0,
            prev: None,
            sad: storage(gpu, "fh_warp_sad", (most * 2 * 4) as u64, none),
            zero: storage(gpu, "fh_warp_zero", 16, none),
            // zeroed at creation: nothing is screen-locked until a pair with motion says so
            mask: storage(gpu, "fh_warp_mask", mask_bytes, wgpu::BufferUsages::COPY_SRC),
            confirmed: storage(gpu, "fh_warp_confirmed", mask_bytes, none),
            host: storage(gpu, "fh_warp_host", mask_bytes, wgpu::BufferUsages::COPY_DST),
            host_mask: Cell::new(false),
            grown: storage(gpu, "fh_warp_grown", mask_bytes, none),
            p_lock: uniform(gpu, "fh_warp_lock_p", &params.lock),
            p_grow: uniform(gpu, "fh_warp_grow_p", &GridP { gw: mgw, gh: mgh, _a: 0, _b: 0 }),
            p_render: [0, 1].map(|_| uniform(gpu, "fh_warp_render_p", &render_p)),
            out,
            out_i: 0,
            _out_memory: gpu.memory.charge(Kind::AuxiliaryTextures, u64::from(w) * u64::from(h) * 4 * 2),
            stages,
            pending: VecDeque::new(),
            bg_lock: HashMap::new(),
            bg_grow: None,
            bg_render: HashMap::new(),
            last_shift: None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    pub fn report(&self) -> WarpReport {
        let c = self.calib.report();
        WarpReport {
            on: c.on,
            captured: c.captured,
            r: c.r,
            lag_ms: c.lag_ms,
            gain_x: c.gain_x,
            gain_y: c.gain_y,
            hfov_deg: self.opts.hfov_deg,
            host_mask: self.host_mask.get(),
            middles: self.opts.middles,
        }
    }

    pub fn options(&self) -> &WarpOptions {
        &self.opts
    }

    /// New options from the next source frame on; the calibration stays. A new field of view starts the next shift
    /// afresh: the cells of the frame before were taken at the old one.
    pub fn set_options(&mut self, gpu: &Gpu, opts: WarpOptions) {
        let p = params(self.w, self.h, &opts);
        if p.focal != self.focal {
            self.break_pair();
        }
        for (l, (cells, search, best)) in self.levels.iter().zip(&p.levels) {
            rewrite(gpu, &l.p_cells, bytemuck::bytes_of(cells));
            rewrite(gpu, &l.p_search, search);
            rewrite(gpu, &l.p_best, bytemuck::bytes_of(best));
        }
        rewrite(gpu, &self.p_lock, bytemuck::bytes_of(&p.lock));
        self.focal = p.focal;
        self.calib.set_options(opts.calib);
        self.opts = opts;
    }

    /// The blocks the host protects (`host_blocks`), None for none: kept in place by the render and left out of the
    /// shift search from the next source frame on, whatever the lock finds.
    pub fn set_host_mask(&self, gpu: &Gpu, blocks: Option<&[f32]>) {
        let n = (self.w.div_ceil(BLOCK) * self.h.div_ceil(BLOCK)) as usize;
        let zero = vec![0.0f32; n];
        let blocks = blocks.unwrap_or(&zero);
        assert_eq!(blocks.len(), n, "host mask blocks");
        rewrite(gpu, &self.host, bytemuck::cast_slice(blocks));
        self.host_mask.set(blocks.iter().any(|&b| b > 0.0));
    }

    /// The last measured shift between consecutive source frames (pixels), None when it could not be measured.
    pub fn last_shift(&self) -> Shift {
        self.last_shift
    }

    /// Mouse counts at host time `t` (ms), as the game receives them.
    pub fn mouse(&mut self, t: f64, dx: f64, dy: f64) {
        self.calib.mouse(t, dx, dy);
    }

    /// Whether the host has the mouse captured (a game camera) or released (a cursor): released turns the warp off at
    /// once.
    pub fn set_captured(&mut self, captured: bool) {
        self.calib.set_captured(captured);
    }

    /// The next frame starts afresh: no shift is measured against the one before (a seek, a gap in the source).
    pub fn break_pair(&mut self) {
        self.prev = None;
    }

    /// Slot `key` went away: the bind groups cached for it refer to a texture that is gone. The previous frame stays.
    pub fn forget_key(&mut self, key: usize) {
        for l in &mut self.levels {
            l.bg_cells.retain(|k, _| k.0 != key);
        }
        self.bg_lock.retain(|k, _| k.0 != key && k.1 != key);
        self.bg_render.retain(|k, _| k.0 != key && k.1 != key);
    }

    /// The source textures were recreated: the cached bind groups refer to the old ones.
    pub fn forget_textures(&mut self) {
        for l in &mut self.levels {
            l.bg_cells.clear();
        }
        self.bg_lock.clear();
        self.bg_render.clear();
        self.prev = None;
    }

    /// Hands every finished shift to the calibrator, oldest first; one still in flight holds the later ones back.
    /// `frame` and `render` do this themselves; a host calls it to see the calibration move without either.
    pub fn collect(&mut self, gpu: &Gpu) {
        #[cfg(not(target_arch = "wasm32"))]
        gpu.device.poll(wgpu::PollType::Poll).ok();
        #[cfg(target_arch = "wasm32")]
        let _ = gpu;
        while let Some((t, rb)) = self.pending.pop_front() {
            let shift = match rb {
                None => None,
                Some(rb) => match rb.try_finish() {
                    Ok(r) => r.ok().flatten(),
                    Err(rb) => {
                        self.pending.push_front((t, Some(rb)));
                        return;
                    }
                },
            };
            self.last_shift = shift;
            self.calib.frame(t, shift);
        }
    }

    /// A source frame arrived at host time `t` (ms): its shift against the previous source frame is measured, and
    /// the screen-locked mask updated. `src.0` is a stable id of the texture (bind groups are cached per id).
    pub fn frame(&mut self, gpu: &Gpu, src: (usize, &wgpu::TextureView), t: f64) {
        self.collect(gpu);
        self.cur ^= 1;
        let cur = self.cur;
        let p_cells = gpu.pipeline("warp_cells");
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fh_warp") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&p_cells);
            for (l, lv) in self.levels.iter_mut().zip(&LEVELS) {
                let bg = l.bg_cells.entry((src.0, cur)).or_insert_with(|| {
                    let r = [
                        tex(src.1),
                        wgpu::BindingResource::Sampler(&self.sampler),
                        l.cells[cur].binding(),
                        l.p_cells.binding(),
                    ];
                    bind(gpu, &p_cells, "fh_warp_cells", &r)
                });
                pass.set_bind_group(0, &*bg, &[]);
                pass.dispatch_workgroups(lv.grid.0.div_ceil(8), lv.grid.1.div_ceil(8), 1);
            }
        }
        let stage = self.stages.iter().find(|(_, busy)| !busy.get()).map(|(s, b)| (s.clone(), b.clone()));
        let measured = match (self.prev.clone(), stage) {
            (Some((pk, pv)), Some((stage, busy))) => {
                busy.set(true);
                self.measure(gpu, &mut enc, (pk, &pv), src);
                let last = &self.levels[self.levels.len() - 1].best;
                enc.copy_buffer_to_buffer(last.raw(), last.offset(), stage.raw(), stage.offset(), 16);
                Some((stage, busy))
            }
            _ => None,
        };
        gpu.queue.submit(Some(enc.finish()));
        let rb = measured.map(|(stage, busy)| {
            let decode = |d: &[u8]| {
                let b: &[f32] = bytemuck::cast_slice(&d[..16]);
                (b[2] > 0.5).then_some((b[0] as f64, b[1] as f64))
            };
            Readback::tracked(&stage, Box::new(decode), Some(Box::new(move || busy.set(false))))
        });
        self.pending.push_back((t, rb));
        self.prev = Some((src.0, src.1.clone()));
    }

    fn measure(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        prev: (usize, &wgpu::TextureView),
        src: (usize, &wgpu::TextureView),
    ) {
        let cur = self.cur;
        let (p_shift, p_refine, p_best) =
            (gpu.pipeline("warp_shift"), gpu.pipeline("warp_refine"), gpu.pipeline("warp_best"));
        let (p_lock, p_grow) = (gpu.pipeline("warp_lock"), gpu.pipeline("warp_dilate"));
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        for (i, lv) in LEVELS.iter().enumerate() {
            let (above, rest) = self.levels.split_at_mut(i);
            let l = &mut rest[0];
            let prior = above.last().map_or(&self.zero, |a| &a.best);
            let (a, b) = (&l.cells[cur ^ 1], &l.cells[cur]);
            let search = l.bg_search[cur].get_or_insert_with(|| {
                if i == 0 {
                    let r = [a, b, &self.sad, &l.p_search].map(|x| x.binding());
                    bind(gpu, &p_shift, "fh_warp_shift", &r)
                } else {
                    let r = [a, b, &self.sad, &l.p_search, prior, &self.mask].map(|x| x.binding());
                    bind(gpu, &p_refine, "fh_warp_refine", &r)
                }
            });
            let best = l.bg_best.get_or_insert_with(|| {
                let r = [&self.sad, &l.best, &l.p_best, prior].map(|x| x.binding());
                bind(gpu, &p_best, "fh_warp_best", &r)
            });
            let (ncx, ncy) = lv.candidates();
            pass.set_pipeline(if i == 0 { &p_shift } else { &p_refine });
            pass.set_bind_group(0, &*search, &[]);
            pass.dispatch_workgroups(ncx * ncy, 1, 1);
            pass.set_pipeline(&p_best);
            pass.set_bind_group(0, &*best, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let result = &self.levels[self.levels.len() - 1].best;
        let lock = self.bg_lock.entry((prev.0, src.0)).or_insert_with(|| {
            let r = [
                tex(prev.1),
                tex(src.1),
                wgpu::BindingResource::Sampler(&self.sampler),
                self.mask.binding(),
                self.p_lock.binding(),
                result.binding(),
                self.confirmed.binding(),
                self.host.binding(),
            ];
            bind(gpu, &p_lock, "fh_warp_lock", &r)
        });
        let grow = self.bg_grow.get_or_insert_with(|| {
            let r = [&self.mask, &self.grown, &self.p_grow].map(|x| x.binding());
            bind(gpu, &p_grow, "fh_warp_dilate", &r)
        });
        let (mgw, mgh) = (self.w.div_ceil(BLOCK), self.h.div_ceil(BLOCK));
        pass.set_pipeline(&p_lock);
        pass.set_bind_group(0, &*lock, &[]);
        pass.dispatch_workgroups(mgw.div_ceil(8), mgh.div_ceil(8), 1);
        pass.set_pipeline(&p_grow);
        pass.set_bind_group(0, &*grow, &[]);
        pass.dispatch_workgroups(mgw.div_ceil(8), mgh.div_ceil(8), 1);
    }

    /// The shift `render` would apply now to a frame showing the moment of host time `t_frame`, None while off.
    pub fn shift(&self, t_frame: f64, now: f64) -> Shift {
        self.calib.shift(t_frame, now)
    }

    /// `src` (a frame showing the moment of host time `t_frame`, ms) turned by the camera motion the mouse made since,
    /// for presenting at `now`; None while the warp is off or the turn is under a quarter pixel (present `src` as it
    /// is). The texture is the warp's own (rgba8unorm) and stays valid until the render after next.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        src: (usize, &wgpu::TextureView),
        t_frame: f64,
        now: f64,
    ) -> Option<&wgpu::Texture> {
        let shift = self.decide(gpu, t_frame, now)?;
        Some(self.render_shift(gpu, src, shift))
    }

    /// The shift to apply now (finished measurements collected first), None while off or under a quarter pixel.
    pub fn decide(&mut self, gpu: &Gpu, t_frame: f64, now: f64) -> Shift {
        self.collect(gpu);
        self.calib.shift(t_frame, now).filter(|s| s.0.hypot(s.1) >= 0.25)
    }

    /// For an in-between at phase `t` of the sources that arrived at `ta` and `tb`: the shift to the camera of its
    /// moment and the camera's image motion from A to B (`InputCalibrator::middle`), None while off or under a
    /// quarter pixel.
    pub fn decide_middle(&mut self, gpu: &Gpu, ta: f64, tb: f64, t: f64) -> Option<((f64, f64), (f64, f64))> {
        self.collect(gpu);
        self.calib.middle(ta, tb, t).filter(|m| m.0 .0.hypot(m.0 .1) >= 0.25)
    }

    /// `src` turned by a given image shift at the centre (pixels) into the warp's own texture.
    pub fn render_shift(&mut self, gpu: &Gpu, src: (usize, &wgpu::TextureView), shift: (f64, f64)) -> &wgpu::Texture {
        self.out_i ^= 1;
        let i = self.out_i;
        let own = self.out[i].1.clone();
        self.draw(gpu, src, (OWN_KEY - i, &own), shift);
        &self.out[i].0
    }

    /// `src` turned by `shift` into `dst`, an rgba8unorm storage texture of the warp's size (another frame than `src`).
    /// `dst.0` is a stable id like `src.0`, from the same space.
    pub fn render_into(
        &mut self,
        gpu: &Gpu,
        src: (usize, &wgpu::TextureView),
        dst: (usize, &wgpu::TextureView),
        shift: (f64, f64),
    ) {
        self.out_i ^= 1;
        self.draw(gpu, src, dst, shift);
    }

    fn draw(
        &mut self,
        gpu: &Gpu,
        src: (usize, &wgpu::TextureView),
        dst: (usize, &wgpu::TextureView),
        shift: (f64, f64),
    ) {
        let i = self.out_i;
        let (mgw, mgh) = (self.w.div_ceil(BLOCK), self.h.div_ceil(BLOCK));
        let (sx, sy) = (shift.0 as f32, shift.1 as f32);
        let p = RenderP { w: self.w, h: self.h, gw: mgw, gh: mgh, sx, sy, f: self.focal, _a: 0.0 };
        gpu.queue.write_buffer(self.p_render[i].raw(), self.p_render[i].offset(), bytemuck::bytes_of(&p));
        let pipe = gpu.pipeline("warp_render");
        let bg = self.bg_render.entry((src.0, dst.0, i)).or_insert_with(|| {
            let r = [
                tex(src.1),
                wgpu::BindingResource::Sampler(&self.sampler),
                self.grown.binding(),
                tex(dst.1),
                self.p_render[i].binding(),
            ];
            bind(gpu, &pipe, "fh_warp_render", &r)
        });
        let mut enc =
            gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fh_warp_render") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &*bg, &[]);
            pass.dispatch_workgroups(self.w.div_ceil(8), self.h.div_ceil(8), 1);
        }
        gpu.queue.submit(Some(enc.finish()));
    }

    /// The screen-locked mask, 1 per locked 8 x 8 block, row-major (a blocking readback, for tests and tools).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_mask(&self, gpu: &Gpu) -> Vec<f32> {
        let bytes = (self.w.div_ceil(BLOCK) * self.h.div_ceil(BLOCK) * 4) as u64;
        let stage = gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        // the lock kernel's own mask, before growing: what was detected
        enc.copy_buffer_to_buffer(self.mask.raw(), self.mask.offset(), stage.raw(), stage.offset(), bytes);
        gpu.queue.submit(Some(enc.finish()));
        let rb = Readback::tracked(&stage, Box::new(|d: &[u8]| bytemuck::cast_slice::<u8, f32>(d).to_vec()), None);
        rb.block(gpu).unwrap_or_default()
    }
}
