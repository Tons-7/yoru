//! `SessionExt`: the texture path with input / output slots, a pair plan, a mid plan and the fast render.

use crate::gpu::memory::{Buffer, Charge};
use crate::net::build::{build_network_with, CarriedPair, PlanResources};
use crate::net::motion_fix::MotionFix;
use crate::ops::params::{AnchorEdgesParams, AnchorHoldParams, AnchorRaiseParams, ChangeParams};
use crate::ops::step::meta;
use crate::{
    clone_step, set_t, workgroups_2d, Binding, Blob, Gpu, NetOpts, PhaseDep, StaticParams, Step, Tensor, TuneTable,
};
use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;

// slot texture steps are cached by slot index: each is a uniform buffer and a bind group (browser GC churn)
pub struct SessionExt {
    pub w: u32,
    pub h: u32,
    pub wp: u32,
    pub hp: u32,
    pub k: u32,
    pub ins: Vec<(wgpu::Texture, wgpu::TextureView)>,
    pub outs: Vec<(wgpu::Texture, wgpu::TextureView)>,
    owned_slots: Vec<Charge>,
    pub a: Tensor,
    pub b: Tensor,
    pub plan_pair: Vec<Step>,
    pub plan_mid: Vec<Step>,
    pub render: Tensor,
    pub t_deps: Vec<PhaseDep>,
    pub cur_t: std::cell::Cell<f32>,
    /// The fast render's camera correction of the next frame (`GenTex::set_camera`).
    pub camera: std::cell::Cell<[f32; 4]>,
    pub env: HashMap<String, Tensor>,
    pub net: NetOpts,
    in_steps: std::cell::RefCell<HashMap<(usize, bool), Step>>, // (slot, is B) -> tex_in step
    down_steps: std::cell::RefCell<HashMap<(usize, bool), Vec<Step>>>, // the same -> fast-path downscale
    down_cols: std::cell::OnceCell<Rc<Buffer>>, // between the passes of a large-ratio downscale, A's and B's
    down_mid: (u32, u32), // the network size (h, w): fast:ai / fast:bi of another size are its quarter
    out_steps: std::cell::RefCell<HashMap<usize, Step>>,
    fast: Option<(wgpu::Sampler, f32, f32)>, // fast render: sampler, flow scale x / y
    fast_steps: std::cell::RefCell<FastRenderCache>, // (slot A, slot B, out) -> render_tex
    age_steps: std::cell::RefCell<HashMap<(usize, usize), Step>>, // fast render + static: (slot A, slot B) -> age pass
    change_steps: std::cell::RefCell<HashMap<(usize, usize, bool), Step>>, // the same, with the pin -> change pass
    pin_steps: std::cell::RefCell<HashMap<(usize, usize), Step>>, // the same -> pin_stats
    photo_steps: std::cell::RefCell<HashMap<(usize, usize), Step>>, // the same -> photo_stats
    tile_change: std::cell::RefCell<Option<TileChange>>,
    carry: Option<CarriedPair>,
    middle: Option<usize>, // `renders_middle`: plan_mid's first step of the frame's render
    contrail: Option<(Step, Step)>,
    contrail_gate: Option<Rc<std::cell::Cell<bool>>>,
    maps: Option<(wgpu::Texture, wgpu::TextureView)>,
    tile_step: std::cell::RefCell<Option<Step>>,
    anchor_steps: std::cell::RefCell<HashMap<(usize, usize), Step>>, // the same -> anchor_edges
    hold_steps: std::cell::RefCell<HashMap<(usize, usize), Step>>,   // the same -> anchor_hold
    raise_steps: std::cell::RefCell<Option<(Rc<Buffer>, [Step; 2])>>, // its tiles, anchor_spread, anchor_raise
    mask_step: std::cell::RefCell<Option<Step>>,
    lock_steps: std::cell::RefCell<Option<[Step; 1]>>,
    /// HDR frames (`NetOpts::frames`): the slots' analysis views and pictures, shared by a generator's sessions
    pub(crate) hdr: Option<Rc<crate::hdr::HdrIn>>,
    motion_fix: Option<MotionFix>,
    /// the input slots of the pair `pair_steps_from` ran last: the stage after the maps reads their planes
    pair_slots: std::cell::Cell<(usize, usize)>,
}
type FastRenderCache = HashMap<(usize, usize, usize), (Step, Buffer, RenderTexParams)>;
/// Static protection on the fast path: changed pixels and tiles, tiles near a change, the pass that dilates them, and
/// every tile's largest age.
type TileChange = (Rc<Buffer>, Rc<Buffer>, Rc<Buffer>, Step, Rc<Buffer>);
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RenderTexParams {
    w: u32,
    h: u32,
    wp: u32,
    hp: u32,
    hq: u32,
    wq: u32,
    f0: u32,
    v0: u32,
    fsx: f32,
    fsy: f32,
    vs: f32,
    min_age: f32,
    use_static: u32,
    sa: f32,
    sb: f32,
    sr: f32,
    cubic: u32,
    decisive: u32,
    tw: u32,
    mw: u32,
    ss: u32,
    sw: u32,
    sh: u32,
    swp: u32,
    t: f32,
    cam: [f32; 4],
    _a: u32,
    _b: u32,
    _c: u32,
}
impl SessionExt {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        blob: &Blob,
        ops: &[Value],
        w: u32,
        h: u32,
        k: u32,
        iw: u32,
        ih: u32,
        tune: Option<&TuneTable>,
        net: &NetOpts,
    ) -> SessionExt {
        Self::new_with(gpu, blob, ops, w, h, k, iw, ih, tune, net, &mut PlanResources::default())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_with(
        gpu: &Gpu,
        blob: &Blob,
        ops: &[Value],
        w: u32,
        h: u32,
        k: u32,
        iw: u32,
        ih: u32,
        tune: Option<&TuneTable>,
        net: &NetOpts,
        resources: &mut PlanResources,
    ) -> SessionExt {
        let (hp, wp) = (h.div_ceil(32) * 32, w.div_ceil(32) * 32);
        // fast render reads the source textures directly: the full-resolution input tensors keep only their shape
        let fast_in = net.fast_render && (iw.div_ceil(32) * 32, ih.div_ceil(32) * 32) != (wp, hp);
        let n = if fast_in { 8 } else { (3 * hp * wp) as usize };
        let a = Tensor { buf: gpu.alloc(n), c: 3, h: hp, w: wp, c0: 0, scale: 1.0 };
        let b = Tensor { buf: gpu.alloc(n), c: 3, h: hp, w: wp, c0: 0, scale: 1.0 };
        let (mut plan_pair, mut plan_mid) = (Vec::new(), Vec::new());
        let (render, env, t_deps) = build_network_with(
            gpu,
            blob,
            ops,
            &a,
            &b,
            k,
            0.5,
            iw,
            ih,
            &mut plan_pair,
            Some(&mut plan_mid),
            tune,
            net,
            resources,
        );
        if crate::net::fuse::enabled(gpu) {
            crate::net::fuse::fine_input(gpu, &mut plan_pair, &plan_mid, resources.carry.as_mut().map(|c| &mut c.skip));
        }
        if std::env::var_os("FH_NO_POOL").is_none() {
            let skip = resources.carry.as_ref().map(|c| &c.skip[..]);
            crate::gpu::pool::compact(gpu, &mut plan_pair, &mut plan_mid, skip);
        }
        let fast = env.get("fast:ftq").map(|ftq| {
            let (ihp, iwp) = (ih.div_ceil(32) * 32, iw.div_ceil(32) * 32);
            let samp = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fh_render_tex"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            (samp, ftq.scale * wp as f32 / iwp as f32, ftq.scale * hp as f32 / ihp as f32)
        });
        let motion_fix = match (&fast, resources.maps.is_some(), net.motion_fix) {
            (Some((_, fsx, fsy)), true, level) if level != 0 && MotionFix::fits((w, h)) => {
                let (ftq, vtq) = (&env["fast:ftq"], &env["fast:vtq"]);
                Some(MotionFix::new(gpu, level, (w, h), (wp, hp), (ftq.w, ftq.h), (*fsx, *fsy), vtq.scale))
            }
            _ => None,
        };
        SessionExt {
            w,
            h,
            wp,
            hp,
            k,
            ins: Vec::new(),
            outs: Vec::new(),
            owned_slots: Vec::new(),
            a,
            b,
            plan_pair,
            plan_mid,
            render,
            t_deps,
            cur_t: std::cell::Cell::new(0.5),
            camera: std::cell::Cell::new([0.0; 4]),
            env,
            net: *net,
            in_steps: Default::default(),
            down_steps: Default::default(),
            down_cols: Default::default(),
            down_mid: (ih.div_ceil(32) * 32, iw.div_ceil(32) * 32),
            out_steps: Default::default(),
            fast,
            fast_steps: Default::default(),
            age_steps: Default::default(),
            change_steps: Default::default(),
            pin_steps: Default::default(),
            photo_steps: Default::default(),
            tile_change: Default::default(),
            carry: resources.carry.take(),
            middle: resources.middle.take(),
            contrail: resources.contrail.take(),
            contrail_gate: resources.contrail_gate.take(),
            maps: resources.maps.take(),
            tile_step: Default::default(),
            anchor_steps: Default::default(),
            hold_steps: Default::default(),
            raise_steps: Default::default(),
            mask_step: Default::default(),
            lock_steps: Default::default(),
            hdr: None,
            motion_fix,
            pair_slots: Default::default(),
        }
    }
    /// built with `NetOpts::fast_render` (and an internal size below the frame size): generate with `mid_fast`
    pub fn is_fast(&self) -> bool {
        self.fast.is_some()
    }
    /// The protection mask (`NetOpts::protection_mask`): one byte per pixel of the frame, 0 interpolates, anything else
    /// is taken from the sources. The padded plane replicates the frame's edge like the age buffer.
    pub fn write_mask(&self, gpu: &Gpu, mask: &[u8]) -> anyhow::Result<()> {
        let m = self.env.get("mask").ok_or_else(|| anyhow::anyhow!("the session was built without protection_mask"))?;
        let (w, h, wp, hp) = (self.w as usize, self.h as usize, self.wp as usize, self.hp as usize);
        anyhow::ensure!(mask.len() == w * h, "mask is {} bytes, {w}x{h} = {} expected", mask.len(), w * h);
        let plane: Vec<f32> = (0..hp)
            .flat_map(|y| {
                let row = &mask[y.min(h - 1) * w..][..w];
                (0..wp).map(move |x| if row[x.min(w - 1)] != 0 { 1.0 } else { 0.0 })
            })
            .collect();
        if gpu.f32_mode {
            gpu.queue.write_buffer(m.buf.raw(), m.buf.offset(), bytemuck::cast_slice(&plane));
        } else {
            let bits: Vec<u16> = plane.iter().map(|&x| half::f16::from_f32(x).to_bits()).collect();
            gpu.queue.write_buffer(m.buf.raw(), m.buf.offset(), bytemuck::cast_slice(&bits));
        }
        Ok(())
    }
    pub fn mid_steps_fast(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        out: (usize, &wgpu::TextureView),
    ) -> Vec<Step> {
        let mut s: Vec<Step> = self.plan_mid.iter().map(clone_step).collect();
        self.motion_fix_stage(gpu, a.0, b.0, &mut s);
        s.push(self.render_tex_step(gpu, a, b, out, None));
        s
    }
    fn motion_fix_stage(&self, gpu: &Gpu, a: usize, b: usize, s: &mut Vec<Step>) {
        if let Some(o) = &self.motion_fix {
            let maps = &self.maps.as_ref().expect("fast render builds the maps texture").1;
            s.extend(o.stage_steps(gpu, maps, a, b));
        }
    }
    // `linear_t`: Some(t) reuses maps computed at t = 0.5 for phase t
    pub fn render_tex_step(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        out: (usize, &wgpu::TextureView),
        linear_t: Option<f32>,
    ) -> Step {
        let pics = self.hdr.as_ref().map(|h| (h.picture(gpu, a.0, a.1), h.picture(gpu, b.0, b.1)));
        let (a, b) = match &pics {
            Some((pa, pb)) => ((a.0, pa), (b.0, pb)),
            None => (a, b),
        };
        let (samp, fsx, fsy) = self.fast.as_ref().expect("session built without fast_render");
        let mut c = self.fast_steps.borrow_mut();
        let step = c.entry((a.0, b.0, out.0)).or_insert_with(|| {
            let (ftq, vtq) = (&self.env["fast:ftq"], &self.env["fast:vtq"]);
            let maps = match &self.motion_fix {
                Some(o) => o.maps(),
                None => &self.maps.as_ref().expect("fast render builds the maps texture").1,
            };
            let age = self.env.get("fast:age");
            let photo = self.env.get("fast:photo");
            let p = RenderTexParams {
                w: self.w,
                h: self.h,
                wp: self.wp,
                hp: self.hp,
                hq: ftq.h,
                wq: ftq.w,
                f0: ftq.c0,
                v0: vtq.c0,
                fsx: *fsx,
                fsy: *fsy,
                vs: vtq.scale,
                min_age: age.map_or(0.0, |t| t.scale),
                use_static: age.is_some() as u32,
                sa: 1.0,
                sb: 1.0,
                sr: 1.0,
                cubic: self.net.cubic as u32,
                // bit 8: render_tex.wgsl reads the pair's change of light
                decisive: self.net.render_flags() | (photo.is_some() as u32) << 8,
                tw: self.env.get("fast:tiles").map_or(0, |t| t.w),
                mw: self.env.get("fast:smask").map_or(0, |t| t.w),
                ss: age.map_or(0, |t| (self.wp / t.w).trailing_zeros()),
                sw: age.map_or(0, |t| self.w.div_ceil(self.wp / t.w)),
                sh: age.map_or(0, |t| self.h.div_ceil(self.wp / t.w)),
                swp: age.map_or(0, |t| t.w),
                t: 0.5,
                cam: [0.0; 4],
                _a: 0,
                _b: 0,
                _c: 0,
            };
            let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fh_render_tex_params"),
                contents: bytemuck::bytes_of(&p),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let age_buf = age.map_or(&gpu.zero, |t| &t.buf);
            let tiles = self.env.get("fast:tiles").map_or(&gpu.zero, |t| &t.buf);
            let smask = self.env.get("fast:smask").map_or(&gpu.zero, |t| &t.buf);
            let pin = self.env.get("fast:pin").map_or(&gpu.zero, |t| &t.buf);
            let pipe = self.hdr.as_ref().map_or("render_tex", |h| h.render_pipe());
            let mut entries = vec![
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(samp) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(maps) },
                wgpu::BindGroupEntry { binding: 6, resource: age_buf.binding() },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(out.1) },
                wgpu::BindGroupEntry { binding: 8, resource: pb.binding() },
                wgpu::BindGroupEntry { binding: 9, resource: tiles.binding() },
                wgpu::BindGroupEntry { binding: 10, resource: smask.binding() },
                wgpu::BindGroupEntry { binding: 11, resource: pin.binding() },
                wgpu::BindGroupEntry { binding: 12, resource: photo.map_or(&gpu.zero, |t| &t.buf).binding() },
            ];
            if let Some(h) = &self.hdr {
                entries.push(wgpu::BindGroupEntry { binding: 13, resource: h.par.binding() });
            }
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fh_render_tex"),
                layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
                entries: &entries,
            });
            let m = meta(
                vec![
                    Binding::Texture(self.w, self.h),
                    Binding::Texture(self.w, self.h),
                    Binding::Sampler,
                    Binding::Texture(ftq.w, ftq.h),
                    Binding::Buffer(age_buf.size()),
                    Binding::Texture(self.w, self.h),
                    Binding::Params,
                    Binding::Buffer(tiles.size()),
                    Binding::Buffer(smask.size()),
                    Binding::Buffer(pin.size()),
                    Binding::Buffer(photo.map_or(&gpu.zero, |t| &t.buf).size()),
                ],
                bytemuck::bytes_of(&p),
                [&**age_buf, &**tiles, &**smask, &**pin, &**photo.map_or(&gpu.zero, |t| &t.buf), &pb],
                None,
            );
            (Step::Compute { pipe, bg, groups: workgroups_2d(self.w, self.h, 1), meta: m }, pb, p)
        });
        let (sa, sb, sr) = match linear_t {
            Some(t) => (2.0 * t, 2.0 * (1.0 - t), 1.0 - (2.0 * t - 1.0).abs()),
            None => (1.0, 1.0, 1.0),
        };
        let tt = linear_t.unwrap_or(self.cur_t.get());
        let cam = self.camera.get();
        if (step.2.sa, step.2.sb, step.2.sr, step.2.t, step.2.cam) != (sa, sb, sr, tt, cam) {
            step.2.sa = sa;
            step.2.sb = sb;
            step.2.sr = sr;
            step.2.t = tt;
            step.2.cam = cam;
            gpu.queue.write_buffer(step.1.raw(), step.1.offset(), bytemuck::bytes_of(&step.2));
        }
        clone_step(&step.0)
    }
    /// linear_t, or a session that `renders_middle`: run the t-dependent network once for the current pair (at t = 0.5)
    pub fn mid_maps_half(&self, gpu: &Gpu) {
        gpu.replay(&self.mid_map_steps_half(gpu));
    }
    pub fn mid_map_steps_half(&self, gpu: &Gpu) -> Vec<Step> {
        self.set_t(gpu, 0.5);
        let mut s: Vec<Step> =
            self.plan_mid[..self.middle.unwrap_or(self.plan_mid.len())].iter().map(clone_step).collect();
        let (a, b) = self.pair_slots.get();
        self.motion_fix_stage(gpu, a, b, &mut s);
        s
    }
    /// The exact render of a model whose head is held at the middle: the t-dependent network makes the middle's maps,
    /// once a pair (`mid_map_steps_half`), and `mid_steps` renders each frame from them.
    pub fn renders_middle(&self) -> bool {
        self.middle.is_some()
    }
    pub fn mid_fast(
        &self,
        gpu: &Gpu,
        t: f32,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        out: (usize, &wgpu::TextureView),
    ) {
        self.set_t(gpu, t);
        gpu.replay(&self.mid_steps_fast(gpu, a, b, out));
    }
    pub fn add_input(&mut self, gpu: &Gpu) -> usize {
        let format = self.net.frames.texture_format();
        let t = gpu.input_texture_f(self.w, self.h, format, &format!("fh_in_{}", self.ins.len()));
        self.owned_slots.push(gpu.memory.rgba8_slot(&t));
        let v = t.create_view(&wgpu::TextureViewDescriptor::default());
        self.ins.push((t, v));
        self.ins.len() - 1
    }
    pub fn add_output(&mut self, gpu: &Gpu) -> usize {
        let format = self.net.frames.texture_format();
        let t = gpu.output_texture_f(self.w, self.h, format, &format!("fh_out_{}", self.outs.len()));
        self.owned_slots.push(gpu.memory.rgba8_slot(&t));
        let v = t.create_view(&wgpu::TextureViewDescriptor::default());
        self.outs.push((t, v));
        self.outs.len() - 1
    }
    /// A slot went away and its index may come back with another texture: the steps cached by slot are rebuilt.
    pub fn forget_slots(&self) {
        self.in_steps.borrow_mut().clear();
        self.down_steps.borrow_mut().clear();
        self.out_steps.borrow_mut().clear();
        self.fast_steps.borrow_mut().clear();
        self.age_steps.borrow_mut().clear();
        self.change_steps.borrow_mut().clear();
        self.pin_steps.borrow_mut().clear();
        self.anchor_steps.borrow_mut().clear();
        self.hold_steps.borrow_mut().clear();
        self.photo_steps.borrow_mut().clear();
        if let Some(o) = &self.motion_fix {
            o.forget_slots();
        }
    }
    fn tex_in_cached(&self, gpu: &Gpu, slot: usize, view: &wgpu::TextureView, is_b: bool) -> Step {
        let mut c = self.in_steps.borrow_mut();
        clone_step(
            c.entry((slot, is_b))
                .or_insert_with(|| gpu.tex_in_step(view, if is_b { &self.b } else { &self.a }, self.w, self.h)),
        )
    }
    fn tex_down_cached(&self, gpu: &Gpu, slot: usize, view: &wgpu::TextureView, is_b: bool) -> Vec<Step> {
        let mut c = self.down_steps.borrow_mut();
        let steps = c.entry((slot, is_b)).or_insert_with(|| {
            let dst = &self.env[if is_b { "fast:bi" } else { "fast:ai" }];
            #[repr(C)]
            #[derive(Clone, Copy, Pod, Zeroable)]
            struct DownsampleParams {
                w: u32,
                h: u32,
                iw: u32,
                ih: u32,
                ow: u32,
                oh: u32,
                _a: u32,
                _b: u32,
            }
            let p =
                DownsampleParams { w: self.w, h: self.h, iw: self.wp, ih: self.hp, ow: dst.w, oh: dst.h, _a: 0, _b: 0 };
            let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fh_tex_down_params"),
                contents: bytemuck::bytes_of(&p),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let step = |pipe: &'static str,
                        src: wgpu::BindingResource,
                        src_b: Binding,
                        out: &Buffer,
                        tab: Option<&Buffer>,
                        groups| {
                let mut entries = vec![
                    wgpu::BindGroupEntry { binding: 0, resource: src },
                    wgpu::BindGroupEntry { binding: 1, resource: out.binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: pb.binding() },
                ];
                let mut bindings = vec![src_b, Binding::Buffer(out.size()), Binding::Params];
                let mut bufs = vec![out, &pb];
                if let Some(t) = tab {
                    entries.push(wgpu::BindGroupEntry { binding: 3, resource: t.binding() });
                    bindings.push(Binding::Buffer(t.size()));
                    bufs.push(t);
                }
                let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
                    entries: &entries,
                });
                Step::Compute { pipe, bg, groups, meta: meta(bindings, bytemuck::bytes_of(&p), bufs, None) }
            };
            let tex = || wgpu::BindingResource::TextureView(view);
            let texb = Binding::Texture(self.w, self.h);
            let quarter = (dst.h, dst.w) != self.down_mid;
            // tex_down_sep.wgsl holds 48 input rows a tile of 8 output rows: up to about a 4.5x downscale
            let sh = self.hp as f64 / dst.h as f64;
            let rows = (8.0 * sh + 2.0 * sh.max(1.0)).ceil() + 2.0;
            if !quarter && std::env::var_os("FH_TEX_DOWN_2D").is_some() {
                vec![step("tex_down", tex(), texb, &dst.buf, None, workgroups_2d(dst.w, dst.h, 1))]
            } else if !quarter && rows <= 48.0 {
                vec![step("tex_down_sep", tex(), texb, &dst.buf, None, (dst.w.div_ceil(16), dst.h.div_ceil(8), 1))]
            } else {
                let mid = if quarter { self.down_mid } else { (dst.h, dst.w) };
                let tab = down_table(&composed(self.hp, mid.0, dst.h), &composed(self.wp, mid.1, dst.w));
                let tab = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("fh_tex_down_weights"),
                    contents: bytemuck::cast_slice(&tab),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                // f32 RGB planes: frame_state counts elements of the network's size
                let n = (12 * dst.h * self.wp) as usize;
                let tmp = self.down_cols.get_or_init(|| gpu.frame_state(n.div_ceil(gpu.esize()))).clone();
                vec![
                    step("tex_down_v", tex(), texb, &tmp, Some(&tab), (self.wp.div_ceil(64), dst.h, 1)),
                    step(
                        "tex_down_h",
                        tmp.binding(),
                        Binding::Buffer(tmp.size()),
                        &dst.buf,
                        Some(&tab),
                        (dst.w.div_ceil(8), dst.h, 1),
                    ),
                ]
            }
        });
        steps.iter().map(clone_step).collect()
    }
    /// the tex_out step into output slot `slot` (whose texture view is `view`), cached
    pub fn tex_out_cached(&self, gpu: &Gpu, slot: usize, view: &wgpu::TextureView) -> Step {
        let mut c = self.out_steps.borrow_mut();
        clone_step(c.entry(slot).or_insert_with(|| gpu.tex_out_step(&self.render, view, self.w, self.h, false)))
    }
    pub fn pair_steps(&self, gpu: &Gpu, ia: usize, ib: usize) -> Vec<Step> {
        self.pair_steps_views(gpu, (ia, &self.ins[ia].1), (ib, &self.ins[ib].1))
    }
    // the cache key is the host's slot index: the view behind a slot must never change
    pub fn pair_steps_views(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
    ) -> Vec<Step> {
        self.pair_steps_from(gpu, a, b, false)
    }
    /// The pair stage of the pair this session ran last, again (for its GPU time): FH_Contrail's state stays as that
    /// pair left it, where a first pair's step would clear it and the pair's frames would lose the bend.
    pub fn pair_rerun_steps(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
    ) -> Vec<Step> {
        let mut s = self.pair_steps_from(gpu, a, b, false);
        if self.contrail.is_some() {
            s.remove(0);
        }
        s
    }
    /// The pair stage; `carried`: frame A is the frame B of the pair this session ran last, its texture unchanged
    /// since, so what the encoder made of it then is taken over instead of computed again (the same values).
    pub fn pair_steps_from(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        carried: bool,
    ) -> Vec<Step> {
        let views = self.hdr.as_ref().map(|h| (h.analysis(gpu, a.0, a.1), h.analysis(gpu, b.0, b.1)));
        let (a, b) = match &views {
            Some((va, vb)) => ((a.0, va), (b.0, vb)),
            None => (a, b),
        };
        let mut s = Vec::with_capacity(self.plan_pair.len() + 8);
        // before anything of this pair writes: the motion the last pair left is this pair's previous one
        if let Some((save, fresh)) = &self.contrail {
            s.push(clone_step(if carried { save } else { fresh }));
        }
        self.pair_slots.set((a.0, b.0));
        if let Some(o) = self.motion_fix.as_ref().filter(|_| self.fast.is_some()) {
            // frame A's planes are the ones it got as the last pair's frame B, unless a removed slot dropped them
            if !carried || !o.has_planes(a.0) {
                s.extend(o.plane_steps(gpu, a));
            }
            s.extend(o.plane_steps(gpu, b));
        }
        if let Some(c) = self.carry.as_ref().filter(|_| carried) {
            // the copies go first: they read frame B's buffers before this pair writes them
            s.extend(c.copies.iter().map(clone_step));
            s.extend(self.tex_down_cached(gpu, b.0, b.1, true));
            self.age_step(gpu, a, b, true, &mut s);
            self.pin_step(gpu, a, b, &mut s);
            self.photo_step(gpu, a, b, &mut s);
            let keep = |i: usize| !c.skip.get(i).copied().unwrap_or(false);
            s.extend(self.plan_pair.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, st)| clone_step(st)));
            self.anchor_step(gpu, a, b, &mut s);
            return s;
        }
        if self.fast.is_some() {
            if self.env.contains_key("fast:ai") {
                s.extend(self.tex_down_cached(gpu, a.0, a.1, false));
                s.extend(self.tex_down_cached(gpu, b.0, b.1, true));
            } else {
                s.push(self.tex_in_cached(gpu, a.0, a.1, false));
                s.push(self.tex_in_cached(gpu, b.0, b.1, true));
            }
            self.age_step(gpu, a, b, true, &mut s);
            self.pin_step(gpu, a, b, &mut s);
            self.photo_step(gpu, a, b, &mut s);
            s.extend(self.plan_pair.iter().map(clone_step));
            self.anchor_step(gpu, a, b, &mut s);
            return s;
        }
        s.push(self.tex_in_cached(gpu, a.0, a.1, false));
        s.push(self.tex_in_cached(gpu, b.0, b.1, true));
        s.extend(self.plan_pair.iter().map(clone_step));
        s
    }
    /// What a pair still has to run when nothing will be generated from it: the static protection's counters, which
    /// every later pair reads. Empty without static protection.
    pub fn idle_steps(&self, gpu: &Gpu, a: (usize, &wgpu::TextureView), b: (usize, &wgpu::TextureView)) -> Vec<Step> {
        let views = self.hdr.as_ref().map(|h| (h.analysis(gpu, a.0, a.1), h.analysis(gpu, b.0, b.1)));
        let (a, b) = match &views {
            Some((va, vb)) => ((a.0, va), (b.0, vb)),
            None => (a, b),
        };
        let mut s = Vec::new();
        if self.fast.is_some() {
            self.age_step(gpu, a, b, false, &mut s);
            return s;
        }
        let counts = |st: &&Step| {
            matches!(
                st,
                Step::Compute {
                    pipe: "keep_static_change"
                        | "keep_static_near"
                        | "keep_static_age"
                        | "keep_static_lock"
                        | "age_tiles",
                    ..
                }
            )
        };
        if self.plan_pair.iter().any(|st| counts(&st)) {
            // the exact path counts on the full-resolution tensors
            s.push(self.tex_in_cached(gpu, a.0, a.1, false));
            s.push(self.tex_in_cached(gpu, b.0, b.1, true));
            s.extend(self.plan_pair.iter().filter(counts).map(clone_step));
        }
        s
    }
    /// Whether `pair_steps_from` has a shorter plan for a carried frame A.
    pub fn carries(&self) -> bool {
        self.carry.is_some()
    }
    /// Whether static protection's change pass makes FH_Pin's statistics: on the frame's own pixels, with FH_Anchor.
    /// Without FH_Anchor pin_stats.wgsl as a pass of its own costs the pair less.
    fn pin_in_change(&self) -> bool {
        self.env.contains_key("fast:pin")
            && self.env.contains_key("anchor:motion")
            && self.env.get("fast:age").is_some_and(|age| age.w == self.wp)
    }
    fn pin_step(&self, gpu: &Gpu, a: (usize, &wgpu::TextureView), b: (usize, &wgpu::TextureView), s: &mut Vec<Step>) {
        let Some(pin) = self.env.get("fast:pin").filter(|_| !self.pin_in_change()) else { return };
        // 16 x 16 pixels a workgroup (pin_stats.wgsl)
        let groups = (self.w.div_ceil(16), self.h.div_ceil(16), 1);
        s.push(self.pair_pass(gpu, "pin_stats", &self.pin_steps, a, b, &pin.buf, groups));
    }
    fn photo_step(&self, gpu: &Gpu, a: (usize, &wgpu::TextureView), b: (usize, &wgpu::TextureView), s: &mut Vec<Step>) {
        let Some(photo) = self.env.get("fast:photo") else { return };
        s.push(self.pair_pass(gpu, "photo_stats", &self.photo_steps, a, b, &photo.buf, (1, 1, 1)));
    }
    /// A pass over the pair's source frames into `out`, its parameters the frame size, cached by the pair's slots.
    #[allow(clippy::too_many_arguments)]
    fn pair_pass(
        &self,
        gpu: &Gpu,
        pipe: &'static str,
        cache: &std::cell::RefCell<HashMap<(usize, usize), Step>>,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        out: &Buffer,
        groups: (u32, u32, u32),
    ) -> Step {
        let mut c = cache.borrow_mut();
        let step = c.entry((a.0, b.0)).or_insert_with(|| {
            let p = [self.w, self.h, 0, 0];
            let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fh_pair_pass_params"),
                contents: bytemuck::cast_slice(&p),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                    wgpu::BindGroupEntry { binding: 2, resource: out.binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: pb.binding() },
                ],
            });
            Step::Compute {
                pipe,
                bg,
                groups,
                meta: meta(
                    vec![
                        Binding::Texture(self.w, self.h),
                        Binding::Texture(self.w, self.h),
                        Binding::Buffer(out.size()),
                        Binding::Params,
                    ],
                    bytemuck::cast_slice(&p),
                    [out, &pb],
                    None,
                ),
            }
        });
        clone_step(step)
    }
    /// Static protection's passes over the pair; `pair`: frames will be generated from it, which read FH_Pin's
    /// statistics.
    fn age_step(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        pair: bool,
        s: &mut Vec<Step>,
    ) {
        let Some(age) = self.env.get("fast:age") else { return };
        // the plane the protection runs on: the frame's pixels, or its 2 x 2 cells where the build halved it
        let (swp, shp) = (age.w, age.h);
        let scale = self.wp / swp;
        let (sw, sh) = (self.w.div_ceil(scale), self.h.div_ceil(scale));
        let params = || StaticParams::new(&self.net, sw, sh, swp, shp).scaled(self.w, self.h, scale);
        let (tw, th) = (sw.div_ceil(8), sh.div_ceil(8));
        let mut tile_change = self.tile_change.borrow_mut();
        let (pix, changed, near, near_step, own) = &*tile_change.get_or_insert_with(|| {
            let (changed, near) = (gpu.frame_state((tw * th) as usize), gpu.frame_state((tw * th) as usize));
            let pix = gpu.frame_state((sw * sh) as usize);
            let p = [tw, th, 0, 0];
            let step = gpu.compute_step(
                "keep_static_near",
                &[&changed],
                bytemuck::cast_slice(&p),
                &near,
                workgroups_2d(tw, th, 1),
            );
            let own = gpu.frame_state((swp.div_ceil(8) * shp.div_ceil(8)) as usize);
            (pix, changed, near, step, own)
        });
        let pinned = pair && self.pin_in_change();
        let mut cs = self.change_steps.borrow_mut();
        let change = cs.entry((a.0, b.0, pinned)).or_insert_with(|| {
            // FH_Anchor's hold takes its cells' luma from here, where every pixel is read anyway
            let luma = self.env.get("anchor:luma");
            let p = ChangeParams {
                s: params(),
                hold: luma.map_or(0, |_| crate::options::hold_cell(self.hp, scale)),
                hwp: luma.map_or(0, |l| l.w),
                _a: 0,
                _b: 0,
            };
            let luma = luma.map_or(&gpu.zero, |l| &l.buf);
            let samp = &self.fast.as_ref().expect("fast render").0;
            let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fh_change_params"),
                contents: bytemuck::bytes_of(&p),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let pipe = if pinned { "keep_static_change_pin" } else { "keep_static_change_tex" };
            let mut entries = vec![
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                wgpu::BindGroupEntry { binding: 2, resource: changed.binding() },
                wgpu::BindGroupEntry { binding: 3, resource: pb.binding() },
                wgpu::BindGroupEntry { binding: 4, resource: pix.binding() },
                wgpu::BindGroupEntry { binding: 5, resource: luma.binding() },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(samp) },
            ];
            let mut bindings = vec![
                Binding::Texture(self.w, self.h),
                Binding::Texture(self.w, self.h),
                Binding::Buffer(changed.size()),
                Binding::Params,
                Binding::Buffer(pix.size()),
                Binding::Buffer(luma.size()),
                Binding::Sampler,
            ];
            let mut buffers = vec![&**changed, &pb, &**pix, luma];
            if pinned {
                let pin = &self.env["fast:pin"].buf;
                entries.push(wgpu::BindGroupEntry { binding: 7, resource: pin.binding() });
                bindings.push(Binding::Buffer(pin.size()));
                buffers.push(pin);
            }
            let groups = if pinned {
                // four 8 x 8 tiles a workgroup (keep_static_change_tex.wgsl)
                (sw.div_ceil(16), sh.div_ceil(16), 1)
            } else {
                workgroups_2d(sw, sh, 1)
            };
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
                entries: &entries,
            });
            Step::Compute { pipe, bg, groups, meta: meta(bindings, bytemuck::bytes_of(&p), buffers, None) }
        });
        s.push(clone_step(change));
        s.push(clone_step(near_step));
        let mut c = self.age_steps.borrow_mut();
        let step = c.entry((a.0, b.0)).or_insert_with(|| {
            let p = params();
            let mask = self.env.get("mask").map_or(&gpu.zero, |m| &m.buf);
            let state = &self.env["static:state"].buf;
            let old = &self.env["fast:old"].buf;
            let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fh_age_params"),
                contents: bytemuck::bytes_of(&p),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gpu.pipeline("keep_static_age_tex").get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                    wgpu::BindGroupEntry { binding: 2, resource: age.buf.binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: pb.binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: mask.binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: state.binding() },
                    wgpu::BindGroupEntry { binding: 6, resource: near.binding() },
                    wgpu::BindGroupEntry { binding: 7, resource: pix.binding() },
                    wgpu::BindGroupEntry { binding: 8, resource: own.binding() },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::Sampler(&self.fast.as_ref().expect("fast render").0),
                    },
                    wgpu::BindGroupEntry { binding: 10, resource: old.binding() },
                ],
            });
            Step::Compute {
                pipe: "keep_static_age_tex",
                bg,
                // four 8 x 8 tiles a workgroup (keep_static_age_tex.wgsl)
                groups: (swp.div_ceil(32), shp.div_ceil(8), 1),
                meta: meta(
                    vec![
                        Binding::Texture(self.w, self.h),
                        Binding::Texture(self.w, self.h),
                        Binding::Buffer(age.buf.size()),
                        Binding::Params,
                        Binding::Buffer(mask.size()),
                        Binding::Buffer(state.size()),
                        Binding::Buffer(near.size()),
                        Binding::Buffer(pix.size()),
                        Binding::Buffer(own.size()),
                        Binding::Sampler,
                        Binding::Buffer(old.size()),
                    ],
                    bytemuck::bytes_of(&p),
                    [&*age.buf, &**mask, &**state, &**near, &**pix, &**own, &**old, &pb],
                    None,
                ),
            }
        });
        s.push(clone_step(step));
        let mut lock = self.lock_steps.borrow_mut();
        let steps = lock.get_or_insert_with(|| {
            let p = StaticParams { planes: 2, ..params() };
            let state = &self.env["static:state"].buf;
            // four 8 x 8 tiles a workgroup (keep_static_lock.wgsl)
            let lock = (swp.div_ceil(32), shp.div_ceil(8), 1);
            let old = &self.env["fast:old"].buf;
            [gpu.compute_step_ex("keep_static_lock", &[state], bytemuck::bytes_of(&p), &age.buf, &[own, old], lock)]
        });
        s.extend(steps.iter().map(clone_step));
        // FH_Anchor raises ages after the pair's motion is known, and the maps of them are made then
        if !self.env.contains_key("anchor:motion") {
            self.age_maps(gpu, age, own, s);
        }
    }
    /// What the render looks up before it reads ages: the largest one around a tile and the protected pixels' bits.
    fn age_maps(&self, gpu: &Gpu, age: &Tensor, own: &Buffer, s: &mut Vec<Step>) {
        let (swp, shp) = (age.w, age.h);
        let scale = self.wp / swp;
        let (sw, sh) = (self.w.div_ceil(scale), self.h.div_ceil(scale));
        debug_assert!(shp >= sh);
        if let Some(tiles) = self.env.get("fast:tiles") {
            let mut c = self.tile_step.borrow_mut();
            s.push(clone_step(c.get_or_insert_with(|| {
                let p = [sw, sh, swp, tiles.w, tiles.h, 0, 0, 0];
                let groups = workgroups_2d(tiles.w, tiles.h, 1);
                gpu.compute_step("age_tiles", &[own], bytemuck::cast_slice(&p), &tiles.buf, groups)
            })));
            if let Some(smask) = self.env.get("fast:smask") {
                let mut c = self.mask_step.borrow_mut();
                s.push(clone_step(c.get_or_insert_with(|| {
                    let p = [sw, sh, smask.w, 0];
                    let groups = (smask.w.div_ceil(64), sh, 1);
                    gpu.compute_step(
                        "static_mask_bits",
                        &[&self.env["fast:old"].buf],
                        bytemuck::cast_slice(&p),
                        &smask.buf,
                        groups,
                    )
                })));
            }
        }
    }
    /// FH_Anchor, after the pair's motion: the contours the world went across while they stayed, and the ages of what
    /// they make up raised to the protecting one.
    fn anchor_step(
        &self,
        gpu: &Gpu,
        a: (usize, &wgpu::TextureView),
        b: (usize, &wgpu::TextureView),
        s: &mut Vec<Step>,
    ) {
        let (Some(motion), Some(age)) = (self.env.get("anchor:motion"), self.env.get("fast:age")) else { return };
        let tile_change = self.tile_change.borrow();
        let (_, changed, _, _, own) = tile_change.as_ref().expect("age_step ran before");
        let count = self.env.get("anchor:count");
        let hold = self.env.get("anchor:hold").zip(self.env.get("anchor:bits"));
        let luma = self.env.get("anchor:luma").map_or(&gpu.zero, |l| &l.buf);
        // the hold's cells: plane positions a side, their valid grid, frame pixels a side
        let scale = self.wp / age.w;
        let m = crate::options::hold_cell(self.hp, scale);
        let (hw, hh) = (self.w.div_ceil(scale).div_ceil(m), self.h.div_ceil(scale).div_ceil(m));
        let k = crate::options::anchor_scale(self.h);
        // FH_Anchor's contours: frame pixels a cell, tiles of 4 x 4 cells
        let cell = crate::options::anchor_cell(self.h);
        let (cw, ch) = ((self.w as f32 / cell).ceil() as u32, (self.h as f32 / cell).ceil() as u32);
        let (tw, th) = (cw.div_ceil(4), ch.div_ceil(4));
        let mut raise = self.raise_steps.borrow_mut();
        let (tiles, after) = &*raise.get_or_insert_with(|| {
            let n = (tw * th) as usize;
            let (tiles, dense) = (gpu.frame_state(n), gpu.frame_state(n));
            let p = [tw, th, 0, 0];
            let groups = workgroups_2d(tw, th, 1);
            let spread = gpu.compute_step("anchor_spread", &[&tiles], bytemuck::cast_slice(&p), &dense, groups);
            let p = AnchorRaiseParams {
                w: self.w.div_ceil(scale),
                h: self.h.div_ceil(scale),
                wp: age.w,
                hp: age.h,
                tw,
                th,
                scale,
                min_age: age.scale,
                hold: if hold.is_some() { m } else { 0 },
                hw,
                hh,
                hwp: hold.map_or(0, |(c, _)| c.w),
                hhp: hold.map_or(0, |(c, _)| c.h),
                // 2 px of a 1080-line frame
                reach: ((2.0 * k / (scale * m) as f32).round() as u32).max(1),
                tile: 4.0 * cell,
                _b: 0,
            };
            let bits = hold.map_or(&gpu.zero, |(_, b)| &b.buf);
            let raise = gpu.compute_step_ex(
                "anchor_raise",
                &[&dense],
                bytemuck::bytes_of(&p),
                &age.buf,
                &[own, &self.env["fast:old"].buf, bits, luma],
                // four 8 x 8 tiles a workgroup (anchor_raise.wgsl)
                (age.w.div_ceil(32), age.h.div_ceil(8), 1),
            );
            (tiles, [spread, raise])
        });
        if let Some(count) = count {
            let mut c = self.anchor_steps.borrow_mut();
            let edges = c.entry((a.0, b.0)).or_insert_with(|| {
                let p = AnchorEdgesParams {
                    w: self.w,
                    h: self.h,
                    cw,
                    ch,
                    tw,
                    th,
                    mw: motion.w,
                    mh: motion.h,
                    ux: cell * motion.w as f32 / self.wp as f32,
                    uy: cell * motion.h as f32 / self.hp as f32,
                    cell,
                    k,
                };
                let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("fh_anchor_params"),
                    contents: bytemuck::bytes_of(&p),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let samp = &self.fast.as_ref().expect("fast render").0;
                let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &gpu.pipeline("anchor_edges").get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(samp) },
                        wgpu::BindGroupEntry { binding: 3, resource: motion.buf.binding() },
                        wgpu::BindGroupEntry { binding: 4, resource: count.buf.binding() },
                        wgpu::BindGroupEntry { binding: 5, resource: tiles.binding() },
                        wgpu::BindGroupEntry { binding: 6, resource: pb.binding() },
                    ],
                });
                Step::Compute {
                    pipe: "anchor_edges",
                    bg,
                    // 16 x 16 cells a workgroup (anchor_edges.wgsl)
                    groups: (p.cw.div_ceil(16), p.ch.div_ceil(16), 1),
                    meta: meta(
                        vec![
                            Binding::Texture(self.w, self.h),
                            Binding::Texture(self.w, self.h),
                            Binding::Sampler,
                            Binding::Buffer(motion.buf.size()),
                            Binding::Buffer(count.buf.size()),
                            Binding::Buffer(tiles.size()),
                            Binding::Params,
                        ],
                        bytemuck::bytes_of(&p),
                        [&*motion.buf, &*count.buf, &**tiles, &pb],
                        None,
                    ),
                }
            });
            s.push(clone_step(edges));
        }
        if let Some((held, bits)) = hold {
            let mut c = self.hold_steps.borrow_mut();
            s.push(clone_step(c.entry((a.0, b.0)).or_insert_with(|| {
                let (sw, sh) = (self.w.div_ceil(scale), self.h.div_ceil(scale));
                let p = AnchorHoldParams {
                    w: hw,
                    h: hh,
                    wp: held.w,
                    hp: held.h,
                    fw: self.w,
                    fh: self.h,
                    cell: scale * m,
                    pscale: scale,
                    tw: sw.div_ceil(8),
                    th: sh.div_ceil(8),
                    mw: motion.w,
                    mh: motion.h,
                    ux: (scale * m * motion.w) as f32 / self.wp as f32,
                    uy: (scale * m * motion.h) as f32 / self.hp as f32,
                    k,
                    _a: 0,
                };
                let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("fh_anchor_hold_params"),
                    contents: bytemuck::bytes_of(&p),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let samp = &self.fast.as_ref().expect("fast render").0;
                let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &gpu.pipeline("anchor_hold").get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a.1) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b.1) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(samp) },
                        wgpu::BindGroupEntry { binding: 3, resource: motion.buf.binding() },
                        wgpu::BindGroupEntry { binding: 4, resource: changed.binding() },
                        wgpu::BindGroupEntry { binding: 5, resource: held.buf.binding() },
                        wgpu::BindGroupEntry { binding: 6, resource: bits.buf.binding() },
                        wgpu::BindGroupEntry { binding: 7, resource: pb.binding() },
                        wgpu::BindGroupEntry { binding: 8, resource: luma.binding() },
                    ],
                });
                Step::Compute {
                    pipe: "anchor_hold",
                    bg,
                    // 32 x 8 cells a workgroup (anchor_hold.wgsl)
                    groups: (held.w / 32, held.h / 8, 1),
                    meta: meta(
                        vec![
                            Binding::Texture(self.w, self.h),
                            Binding::Texture(self.w, self.h),
                            Binding::Sampler,
                            Binding::Buffer(motion.buf.size()),
                            Binding::Buffer(changed.size()),
                            Binding::Buffer(held.buf.size()),
                            Binding::Buffer(bits.buf.size()),
                            Binding::Params,
                            Binding::Buffer(luma.size()),
                        ],
                        bytemuck::bytes_of(&p),
                        [&*motion.buf, &**changed, &*held.buf, &*bits.buf, &pb, luma],
                        None,
                    ),
                }
            })));
        }
        if count.is_some() {
            s.push(clone_step(&after[0]));
        }
        s.push(clone_step(&after[1]));
        self.age_maps(gpu, age, own, s);
    }
    /// The exact render's frame at the phase last set: the t-dependent network and the render, or the render alone in a
    /// session that `renders_middle`.
    pub fn mid_steps(&self, gpu: &Gpu, slot: usize, out: &wgpu::TextureView) -> Vec<Step> {
        let mut s: Vec<Step> = self.plan_mid[self.middle.unwrap_or(0)..].iter().map(clone_step).collect();
        s.push(self.tex_out_cached(gpu, slot, out));
        s
    }

    /// `SessionOptions::blend` as the render applies it.
    pub fn blend(&self) -> crate::Blend {
        match (self.net.decisive, self.net.coherent) {
            (true, true) => crate::Blend::FhV1,
            (true, false) => crate::Blend::Decisive,
            _ => crate::Blend::Soft,
        }
    }

    /// `NetOpts::motion_fix` in effect: 0 on a frame the stage does not fit (`MotionFix::fits`).
    pub fn motion_fix(&self) -> u32 {
        self.motion_fix.as_ref().map_or(0, |o| o.level)
    }
    /// The memory the stage of `NetOpts::motion_fix` keeps of each input slot.
    pub fn motion_fix_plane_bytes(&self) -> u64 {
        self.motion_fix.as_ref().map_or(0, |o| o.plane_bytes())
    }

    /// FH_Contrail bends the path of the in-betweens.
    pub fn contrail_bends(&self) -> bool {
        self.contrail.is_some()
    }

    /// FH_Contrail learned under `Contrail::Mouse`: `on` while the host's mouse drives the camera, which fades the bend
    /// out on large moves; it applies from the next run of the t-dependent network.
    pub fn set_contrail_gate(&self, gpu: &Gpu, on: bool) {
        let Some(g) = &self.contrail_gate else { return };
        if g.get() != on {
            g.set(on);
            set_t(gpu, &self.t_deps, self.cur_t.get());
        }
    }
    pub fn set_t(&self, gpu: &Gpu, t: f32) {
        if t != self.cur_t.get() {
            set_t(gpu, &self.t_deps, t);
            self.cur_t.set(t);
        }
    }
    pub fn pair(&self, gpu: &Gpu, ia: usize, ib: usize) {
        gpu.replay(&self.pair_steps(gpu, ia, ib));
    }
    pub fn mid(&self, gpu: &Gpu, t: f32, slot: usize, out: &wgpu::TextureView) {
        self.set_t(gpu, t);
        gpu.replay(&self.mid_steps(gpu, slot, out));
    }
}

/// The antialiased bilinear downscale of `n_in` samples to `n_out` along one axis (= torch interpolate antialias=True,
/// interp.wgsl and tex_down*.wgsl): each output's first input and normalized weights, in their f32 arithmetic.
fn antialiased(n_in: u32, n_out: u32) -> Vec<(u32, Vec<f32>)> {
    let s = n_in as f32 / n_out as f32;
    let fs = s.max(1.0);
    (0..n_out)
        .map(|o| {
            let c = (o as f32 + 0.5) * s;
            let lo = ((c - fs + 0.5).floor() as i64).max(0) as u32;
            let hi = ((c + fs + 0.5).floor() as i64).min(n_in as i64) as u32;
            let w: Vec<f32> = (lo..hi).map(|x| (1.0 - ((x as f32 + 0.5 - c) / fs).abs()).max(0.0)).collect();
            let sum: f32 = w.iter().sum();
            (lo, w.iter().map(|v| v / sum).collect())
        })
        .collect()
}

/// `n0` -> `n1` -> `n2` as one filter: two antialiased downscales in a row are linear, so they compose into one
/// weight per input sample. `n1 == n2` is the single downscale.
fn composed(n0: u32, n1: u32, n2: u32) -> Vec<(u32, Vec<f32>)> {
    let first = antialiased(n0, n1);
    if n1 == n2 {
        return first;
    }
    antialiased(n1, n2)
        .into_iter()
        .map(|(lo2, w2)| {
            let rows = &first[lo2 as usize..lo2 as usize + w2.len()];
            let lo = rows.iter().map(|r| r.0).min().unwrap_or(0);
            let hi = rows.iter().map(|r| r.0 + r.1.len() as u32).max().unwrap_or(0);
            let mut w = vec![0f32; (hi - lo) as usize];
            for (b, (l1, w1)) in w2.iter().zip(rows) {
                for (i, a) in w1.iter().enumerate() {
                    w[(l1 - lo) as usize + i] += b * a;
                }
            }
            (lo, w)
        })
        .collect()
}

/// tex_down_v.wgsl's `tab`: (start, count, offset) per output row then per output column, then the weights' bits.
fn down_table(rows: &[(u32, Vec<f32>)], cols: &[(u32, Vec<f32>)]) -> Vec<u32> {
    let mut head = Vec::with_capacity(3 * (rows.len() + cols.len()));
    let mut weights = Vec::new();
    let base = (3 * (rows.len() + cols.len())) as u32;
    for (lo, w) in rows.iter().chain(cols) {
        head.extend([*lo, w.len() as u32, base + weights.len() as u32]);
        weights.extend(w.iter().map(|v| v.to_bits()));
    }
    head.extend(weights);
    head
}
