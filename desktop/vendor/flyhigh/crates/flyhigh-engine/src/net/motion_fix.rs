//! FH_Crosswind and FH_Vernier (`NetOpts::motion_fix`): a stage of the fast render between the network's
//! maps of the middle and the frames drawn from them. The network finds motion on a much reduced picture: equal rows
//! that scroll alias there, and what it finds is off by a fraction of a pixel. Both show on the half level: the frames
//! at 1 / (2 f) of their size, f the stage's scale (`scale`); the quarter level and its grid of cells are half that.

use crate::gpu::memory::{Buffer, Charge, Kind};
use crate::ops::step::meta;
use crate::{clone_step, workgroups_2d, Binding, Gpu, Step};
use bytemuck::{Pod, Zeroable};
use std::cell::RefCell;
use std::collections::HashMap;

type Tex = (wgpu::Texture, wgpu::TextureView, Charge);
type Input<'a> = (usize, &'a wgpu::TextureView);
type Planes = ([Tex; 2], Vec<Step>);

/// `struct P` of the stage's kernels; `a`, `b` and `f` mean what each kernel says, `z` is the stage's scale.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct P {
    w: u32,
    h: u32,
    w1: u32,
    h1: u32,
    w2: u32,
    h2: u32,
    wq: u32,
    hq: u32,
    wp: u32,
    hp: u32,
    a: u32,
    b: u32,
    fsx: f32,
    fsy: f32,
    t: f32,
    vs: f32,
    f: [f32; 6],
    z: f32,
}

/// The shifts the search tries either way, in half-level texels: 128 lines of a 1080-line frame.
const REACH: u32 = 64;
/// crosswind_score.wgsl's: the shifts a workgroup tries on each point, and the chunks the points are split into.
const SHIFTS: u32 = 8;
const CHUNKS: u32 = 8;
/// A point of the high-passed half-level luma counts as textured above this (0..1).
const TEXTURED: f32 = 0.03;
/// A textured point follows a shift when the other frame holds its value there within this plus a quarter of it.
const SAME: (f32, f32) = (0.015, 0.25);
/// A shift is a hypothesis when this share of the textured points follows it, and this much more than on average.
const FOLLOWED: (f32, f32) = (0.2, 0.08);
/// The search steps by a half-level texel, 2 f frame pixels: the pixels between two shifts are taken from the peak of
/// the scores when it lies this far from the best one (in steps).
const ODD: f32 = 0.15;
/// A cell votes for the side that leaves this much less of the frames' difference (0..1, quarter-level luma).
const VOTE: f32 = 0.01;
/// The region whose votes decide, in cells of the quarter grid (4 f frame pixels) either way.
const REGION: u32 = 16;
// the tiles of crosswind_votes.wgsl and crosswind_box.wgsl reach 16 cells either way
const _: () = assert!(REGION <= 16);
/// A hypothesis holds a region with this share of its cells for it and this many times the votes against below them.
const HOLDS: (f32, f32) = (0.04, 3.0);
/// Inside a held region a cell that moves on its own keeps the network's motion: the hypothesis leaves this there.
const WRONG: f32 = 0.06;
/// A cell takes a shift that is exact for it: the fine texture it takes to judge (0..1, high-passed half-level luma),
/// and the share of it the shift may leave (unrelated texture leaves 1.4).
const EXACT: (f32, f32) = (0.004, 0.8);
/// A strip joins a region where the frames differ in place by this and its shift is at least that many pixels (of the
/// frame at scale 1, f times as many at scale f).
const STRIP: (f32, f32) = (0.01, 2.0);
/// FH_Vernier's stages, coarse first: level (2 quarter, 1 half), steps, damping, largest shift (frame pixels
/// at scale 1, f times as many at scale f).
const VERNIER: [(u32, u32, f32, f32); 2] = [(2, 1, 5e-5, 3.0), (1, 2, 2e-5, 1.5)];
/// The share of a window's difference a shift must explain to count, and to count in full.
const EXPLAINS: (f32, f32) = (0.15, 0.4);
/// A cell stands still when the frames' difference on it in place is at most this share of the warped one (squares).
const STILL: f32 = 0.03;
/// The network's motion A to B under which the half level may overrule the quarter level's shift (frame pixels at scale
/// 1, f times as many at scale f).
const SMALL: f32 = 3.0;

/// The stage's scale f: the half level keeps about 540 lines of the frame's shorter side, the size the constants in
/// texels and cells are set for; content is sized to the shorter side, a portrait video's text to its width.
fn scale(frame: (u32, u32)) -> u32 {
    ((frame.0.min(frame.1) + 540) / 1080).max(1)
}

// PERF: some 20 small passes a pair, and the lumas and planes are rgba16float for one or two channels: r16float and
// rg16float are no storage formats in WebGPU's core
pub(crate) struct MotionFix {
    /// `NetOpts::motion_fix`
    pub(crate) level: u32,
    base: P,
    sampler: wgpu::Sampler,
    /// the luma of the frame being prepared, half and quarter level
    luma: [Tex; 2],
    /// per input slot: its high-passed planes (half, quarter) and the steps that make them
    planes: RefCell<HashMap<usize, Planes>>,
    counts: Buffer,
    cands: Buffer,
    cost: Tex,
    mean: Tex,
    votes: [Tex; 4],
    fine: Tex,
    pick: Tex,
    grown: Tex,
    motion: Tex,
    terms: [[Tex; 2]; 2],
    solved: Tex,
    corr: [Tex; 3],
    maps: Tex,
    stage: RefCell<HashMap<(usize, usize), Vec<Step>>>,
}

fn tex(gpu: &Gpu, label: &str, w: u32, h: u32, layers: u32) -> Tex {
    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: layers },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let dimension = if layers > 1 { wgpu::TextureViewDimension::D2Array } else { wgpu::TextureViewDimension::D2 };
    let v = t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(dimension), ..Default::default() });
    let charge = gpu.memory.charge(Kind::AuxiliaryTextures, u64::from(w) * u64::from(h) * u64::from(layers) * 8);
    (t, v, charge)
}

enum R<'a> {
    Tex(&'a Tex),
    View(&'a wgpu::TextureView, u32, u32),
    Sampler,
    Buf(&'a Buffer),
}

impl MotionFix {
    /// Whether a frame holds the stage: its quarter grid has room for a region whose votes decide.
    pub(crate) fn fits(frame: (u32, u32)) -> bool {
        frame.0.min(frame.1).div_ceil(2 * scale(frame)).div_ceil(2) > 2 * REGION
    }

    /// `level`: bit 0 FH_Crosswind, bit 1 FH_Vernier. `frame` and `padded` in pixels, `grid` the maps'
    /// size, `fs` the maps' motion in frame pixels, `vs` the scale of their visibility.
    pub(crate) fn new(
        gpu: &Gpu,
        level: u32,
        frame: (u32, u32),
        padded: (u32, u32),
        grid: (u32, u32),
        fs: (f32, f32),
        vs: f32,
    ) -> MotionFix {
        let (w, h) = frame;
        let z = scale(frame);
        let (w1, h1) = (w.div_ceil(2 * z), h.div_ceil(2 * z));
        let (w2, h2) = (w1.div_ceil(2), h1.div_ceil(2));
        let base = P {
            w,
            h,
            w1,
            h1,
            w2,
            h2,
            wq: grid.0,
            hq: grid.1,
            wp: padded.0,
            hp: padded.1,
            a: 0,
            b: 0,
            fsx: fs.0,
            fsy: fs.1,
            t: 0.5,
            vs,
            f: [0.0; 6],
            z: z as f32,
        };
        let q = |label: &str| tex(gpu, label, w2, h2, 1);
        let half = |label: &str| tex(gpu, label, w1, h1, 1);
        let storage = |label, size| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        MotionFix {
            level,
            base,
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fh_motion_fix"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            luma: [half("fh_luma_half"), q("fh_luma_quarter")],
            planes: Default::default(),
            counts: storage("fh_crosswind_counts", u64::from(2 * (2 * REACH + 1) + 1) * u64::from(CHUNKS) * 4),
            cands: storage("fh_crosswind_hypotheses", 32),
            cost: q("fh_crosswind_cost"),
            mean: q("fh_crosswind_mean"),
            votes: [q("fh_votes_for"), q("fh_votes_against"), q("fh_votes_for_rows"), q("fh_votes_against_rows")],
            fine: q("fh_crosswind_fine"),
            pick: q("fh_crosswind_pick"),
            grown: q("fh_crosswind_grown"),
            motion: q("fh_motion_middle"),
            terms: [
                [half("fh_vernier_terms"), half("fh_vernier_terms")],
                [q("fh_vernier_terms"), q("fh_vernier_terms")],
            ],
            solved: q("fh_vernier_solved"),
            corr: [q("fh_vernier_none"), q("fh_vernier_shift"), q("fh_vernier_shift")],
            maps: tex(gpu, "fh_maps_corrected", grid.0, grid.1, 3),
            stage: Default::default(),
        }
    }

    /// The maps the render reads in place of the network's.
    pub(crate) fn maps(&self) -> &wgpu::TextureView {
        &self.maps.1
    }

    /// The cached steps bind slot textures by index: a removed slot's index can come back with another texture.
    pub(crate) fn forget_slots(&self) {
        self.planes.borrow_mut().clear();
        self.stage.borrow_mut().clear();
    }

    pub(crate) fn has_planes(&self, slot: usize) -> bool {
        self.planes.borrow().contains_key(&slot)
    }

    /// The memory of an input slot's planes, made at its first pair.
    pub(crate) fn plane_bytes(&self) -> u64 {
        (u64::from(self.base.w1) * u64::from(self.base.h1) + u64::from(self.base.w2) * u64::from(self.base.h2)) * 8
    }

    fn step(&self, gpu: &Gpu, pipe: &'static str, res: &[R<'_>], p: P, groups: (u32, u32, u32)) -> Step {
        let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_motion_fix_params"),
            contents: bytemuck::bytes_of(&p),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mut entries = Vec::with_capacity(res.len() + 1);
        let mut bindings = Vec::with_capacity(res.len() + 1);
        let mut buffers: Vec<&Buffer> = Vec::new();
        for (i, r) in res.iter().enumerate() {
            let (resource, binding) = match r {
                R::Tex(t) => (wgpu::BindingResource::TextureView(&t.1), Binding::Texture(t.0.width(), t.0.height())),
                R::View(v, w, h) => (wgpu::BindingResource::TextureView(v), Binding::Texture(*w, *h)),
                R::Sampler => (wgpu::BindingResource::Sampler(&self.sampler), Binding::Sampler),
                R::Buf(b) => {
                    buffers.push(b);
                    (b.binding(), Binding::Buffer(b.size()))
                }
            };
            entries.push(wgpu::BindGroupEntry { binding: i as u32, resource });
            bindings.push(binding);
        }
        entries.push(wgpu::BindGroupEntry { binding: res.len() as u32, resource: pb.binding() });
        bindings.push(Binding::Params);
        buffers.push(&pb);
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(pipe),
            layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
            entries: &entries,
        });
        Step::Compute { pipe, bg, groups, meta: meta(bindings, bytemuck::bytes_of(&p), buffers, None) }
    }

    /// The planes of the frame in input slot `slot`, to run whenever the slot holds a new frame.
    pub(crate) fn plane_steps(&self, gpu: &Gpu, slot: Input<'_>) -> Vec<Step> {
        let mut planes = self.planes.borrow_mut();
        let b = self.base;
        let (_, steps) = planes.entry(slot.0).or_insert_with(|| {
            let own = [tex(gpu, "fh_plane_half", b.w1, b.h1, 1), tex(gpu, "fh_plane_quarter", b.w2, b.h2, 1)];
            let half = P { a: b.w1, b: b.h1, ..b };
            let quarter = P { a: b.w2, b: b.h2, ..b };
            let steps = vec![
                self.step(
                    gpu,
                    "plane_luma",
                    &[R::View(slot.1, b.w, b.h), R::Sampler, R::Tex(&self.luma[0])],
                    b,
                    workgroups_2d(b.w1, b.h1, 1),
                ),
                self.step(
                    gpu,
                    "plane_high_next",
                    &[R::Tex(&self.luma[0]), R::Sampler, R::Tex(&own[0]), R::Tex(&self.luma[1])],
                    half,
                    workgroups_2d(b.w1, b.h1, 1),
                ),
                self.step(
                    gpu,
                    "plane_high",
                    &[R::Tex(&self.luma[1]), R::Sampler, R::Tex(&own[1])],
                    quarter,
                    workgroups_2d(b.w2, b.h2, 1),
                ),
            ];
            (own, steps)
        });
        steps.iter().map(clone_step).collect()
    }

    /// From the network's maps of the middle to `MotionFix::maps`, for input slots (`a`, `b`) whose planes exist.
    pub(crate) fn stage_steps(&self, gpu: &Gpu, maps: &wgpu::TextureView, a: usize, b: usize) -> Vec<Step> {
        let mut stage = self.stage.borrow_mut();
        let steps = stage.entry((a, b)).or_insert_with(|| {
            let planes = self.planes.borrow();
            let (pa, pb) = (&planes.get(&a).expect("the pair stage made frame A's planes").0, &planes[&b].0);
            let base = self.base;
            let quarter = workgroups_2d(base.w2, base.h2, 1);
            let with = |a: u32, b: u32, f: &[f32]| {
                let mut p = P { a, b, ..base };
                p.f[..f.len()].copy_from_slice(f);
                p
            };
            let mut s = Vec::new();
            if self.level & 1 != 0 {
                s.push(self.step(
                    gpu,
                    "crosswind_score",
                    &[R::Tex(&pa[0]), R::Tex(&pb[0]), R::Buf(&self.counts)],
                    with(REACH, 0, &[TEXTURED, SAME.0, SAME.1]),
                    (2 * (2 * REACH + 1).div_ceil(SHIFTS), CHUNKS, 1),
                ));
                s.push(self.step(
                    gpu,
                    "crosswind_select",
                    &[R::Buf(&self.counts), R::Buf(&self.cands)],
                    with(REACH, 0, &[FOLLOWED.0, FOLLOWED.1, ODD]),
                    (1, 1, 1),
                ));
                s.push(self.step(
                    gpu,
                    "crosswind_cost",
                    &[
                        R::View(maps, base.wq, base.hq),
                        R::Tex(&pa[1]),
                        R::Tex(&pb[1]),
                        R::Tex(&pa[0]),
                        R::Tex(&pb[0]),
                        R::Sampler,
                        R::Buf(&self.cands),
                        R::Tex(&self.cost),
                        R::Tex(&self.fine),
                    ],
                    with(0, 0, &[EXACT.0]),
                    quarter,
                ));
                let [vf, va, rf, ra] = &self.votes;
                s.push(self.step(
                    gpu,
                    "crosswind_votes",
                    &[R::Tex(&self.cost), R::Buf(&self.cands), R::Tex(&self.mean), R::Tex(rf), R::Tex(ra)],
                    with(REGION, 0, &[VOTE]),
                    (base.w2.div_ceil(64), base.h2.div_ceil(4), 1),
                ));
                s.push(self.step(
                    gpu,
                    "crosswind_box",
                    &[R::Tex(rf), R::Tex(ra), R::Buf(&self.cands), R::Tex(vf), R::Tex(va)],
                    with(REGION, 0, &[]),
                    (base.w2.div_ceil(8), base.h2.div_ceil(32), 1),
                ));
                s.push(self.step(
                    gpu,
                    "crosswind_pick",
                    &[
                        R::Tex(&self.mean),
                        R::Tex(vf),
                        R::Tex(va),
                        R::Buf(&self.cands),
                        R::Tex(&self.fine),
                        R::Tex(&self.pick),
                    ],
                    with(0, 0, &[VOTE, HOLDS.0, HOLDS.1, WRONG, EXACT.1]),
                    quarter,
                ));
            }
            // without FH_Crosswind `cands` stays zero: only the motion
            s.push(self.step(
                gpu,
                "crosswind_grow",
                &[
                    R::Tex(&self.pick),
                    R::Tex(&self.mean),
                    R::Buf(&self.cands),
                    R::View(maps, base.wq, base.hq),
                    R::Sampler,
                    R::Tex(&self.grown),
                    R::Tex(&self.motion),
                ],
                with(self.level >> 1, 0, &[STRIP.0, STRIP.1 * base.z]),
                quarter,
            ));
            // the correction so far: none, then one of the two the steps write in turn
            let mut corr = 0;
            let (mut step, last) = (0, VERNIER.iter().map(|v| v.1).sum::<u32>());
            if self.level & 2 != 0 {
                for (level, steps, damping, cap) in VERNIER {
                    let (planes, terms, size) = match level {
                        2 => ((&pa[1], &pb[1]), &self.terms[1], (base.w2, base.h2)),
                        _ => ((&pa[0], &pb[0]), &self.terms[0], (base.w1, base.h1)),
                    };
                    for _ in 0..steps {
                        let next = if corr == 1 { 2 } else { 1 };
                        step += 1;
                        s.push(self.step(
                            gpu,
                            "vernier_products",
                            &[
                                R::Tex(&self.motion),
                                R::Tex(&self.corr[corr]),
                                R::Tex(planes.0),
                                R::Tex(planes.1),
                                R::Sampler,
                                R::Tex(&terms[0]),
                                R::Tex(&terms[1]),
                            ],
                            with(level, 0, &[]),
                            workgroups_2d(size.0, size.1, 1),
                        ));
                        s.push(self.step(
                            gpu,
                            "vernier_solve",
                            &[R::Tex(&terms[0]), R::Tex(&terms[1]), R::Sampler, R::Tex(&self.solved)],
                            with(level, 0, &[damping, cap * base.z, EXPLAINS.0, EXPLAINS.1]),
                            quarter,
                        ));
                        s.push(self.step(
                            gpu,
                            "vernier_smooth",
                            &[
                                R::Tex(&self.solved),
                                R::Tex(&self.corr[corr]),
                                R::Tex(&self.corr[next]),
                                R::Tex(&terms[1]),
                                R::Sampler,
                                R::Tex(&self.motion),
                            ],
                            with(level, u32::from(step == last), &[STILL, SMALL * base.z]),
                            quarter,
                        ));
                        corr = next;
                    }
                }
            }
            s.push(self.step(
                gpu,
                "maps_apply",
                &[
                    R::View(maps, base.wq, base.hq),
                    R::Sampler,
                    R::Tex(&self.grown),
                    R::Tex(&self.corr[corr]),
                    R::Tex(&self.maps),
                ],
                base,
                workgroups_2d(base.wq, base.hq, 1),
            ));
            s
        });
        steps.iter().map(clone_step).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::readback::Readback;

    fn texture(gpu: &Gpu, w: u32, h: u32, texels: Option<&[[f32; 4]]>) -> Tex {
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        if let Some(texels) = texels {
            let bits: Vec<u16> = texels.iter().flatten().map(|v| half::f16::from_f32(*v).to_bits()).collect();
            gpu.queue.write_texture(
                t.as_image_copy(),
                bytemuck::cast_slice(&bits),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.width() * 8), rows_per_image: None },
                t.size(),
            );
        }
        let v = t.create_view(&wgpu::TextureViewDescriptor::default());
        (t, v, gpu.memory.charge(Kind::AuxiliaryTextures, 0))
    }

    fn texels(gpu: &Gpu, t: &Tex) -> Vec<[f32; 4]> {
        let stage = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(t.0.width() * t.0.height() * 8),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let layout =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.0.width() * 8), rows_per_image: None };
        enc.copy_texture_to_buffer(
            t.0.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &stage, layout },
            t.0.size(),
        );
        gpu.queue.submit(Some(enc.finish()));
        let bytes = Readback::new(stage, Box::new(|d: &[u8]| d.to_vec()), None).block(gpu).unwrap();
        let halves: Vec<f32> = bytes.as_chunks::<2>().0.iter().map(|b| half::f16::from_le_bytes(*b).to_f32()).collect();
        halves.as_chunks::<4>().0.to_vec()
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn a_near_singular_window_stores_no_shift() {
        let gpu = Gpu::new().expect("native GPU");
        // a quarter grid of 32 x 16 cells, 256 bytes a row of rgba16float
        let o = MotionFix::new(&gpu, 2, (128, 64), (128, 64), (32, 16), (1.0, 1.0), 1.0);
        let (w, h) = (o.base.w2, o.base.h2);
        // the quarter level's terms times GAIN: strong gradients and no difference, but one 5 x 5 block with a
        // difference and no gradient, whose middle cell the solve divides by the damping squared: past f16's range
        let block = |x: u32, y: u32| (10..15).contains(&x) && (4..9).contains(&y);
        let t0: Vec<[f32; 4]> = (0..w * h)
            .map(|i| if block(i % w, i / w) { [0.0, 0.0, 0.0, 3400.0] } else { [60000.0, 0.0, 60000.0, 0.0] })
            .collect();
        let t1 = vec![[0.0, 1.0, 1.0, 0.0]; (w * h) as usize];
        let (t0, t1) = (texture(&gpu, w, h, Some(&t0)), texture(&gpu, w, h, Some(&t1)));
        let none = texture(&gpu, w, h, Some(&vec![[0.0; 4]; (w * h) as usize]));
        let (solved, corr, motion) = (texture(&gpu, w, h, None), texture(&gpu, w, h, None), texture(&gpu, w, h, None));
        let (level, _, damping, cap) = VERNIER[0];
        let with = |f: &[f32]| {
            let mut p = P { a: level, ..o.base };
            p.f[..f.len()].copy_from_slice(f);
            p
        };
        let groups = workgroups_2d(w, h, 1);
        gpu.replay(&[
            o.step(
                &gpu,
                "vernier_solve",
                &[R::Tex(&t0), R::Tex(&t1), R::Sampler, R::Tex(&solved)],
                with(&[damping, cap, EXPLAINS.0, EXPLAINS.1]),
                groups,
            ),
            o.step(
                &gpu,
                "vernier_smooth",
                &[R::Tex(&solved), R::Tex(&none), R::Tex(&corr), R::Tex(&t1), R::Sampler, R::Tex(&motion)],
                with(&[STILL, SMALL]),
                groups,
            ),
        ]);
        // an f16 store past its range is inf on some devices and the largest half on others: either way the
        // smoothing would weigh it by 0
        let middle = texels(&gpu, &solved)[(6 * w + 12) as usize];
        assert_eq!(middle, [0.0; 4], "the singular cell's shift does not count");
        assert!(texels(&gpu, &corr).iter().flatten().all(|v| v.is_finite()), "corrections that are not finite");
    }
}
