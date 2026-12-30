//! FH_Contrail: the plane of path positions a FlyHighFG2 network reads in place of one phase everywhere, from the
//! acceleration across the previous pair (contrail.wgsl, contrail_k.wgsl) or from the curvature the model's own
//! network computes (contrail_feats.wgsl, contrail_gate.wgsl).

use crate::gpu::memory::Buffer;
use crate::ops::step::Step;
use crate::{workgroups_2d, Gpu, Tensor};
use std::rc::Rc;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ContrailParams {
    pub h: u32,
    pub w: u32,
    pub c0: u32,
    pub valid: u32,
    pub scale: f32,
    pub thr: f32,
    pub t: f32,
    pub gain: f32,
}

/// The learned curvature network reads motion in pixels of a picture this tall: precise motion's 800-line rung.
pub const CONTRAIL_LEARNED_LINES: u32 = 800;

/// Where the learned bend fades out (contrail_gate.wgsl): the pair's motion A -> B in pixels of a
/// `CONTRAIL_LEARNED_LINES` picture, full bend under the first, none over the second.
pub const CONTRAIL_GATE_PX: (f32, f32) = (12.0, 24.0);

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ContrailGateParams {
    pub h: u32,
    pub w: u32,
    pub c0: u32,
    pub fc0: u32,
    pub scale: f32,
    pub fscale: f32,
    pub t: f32,
    pub gain: f32,
    pub lo: f32,
    pub hi: f32,
    pub _a: u32,
    pub _b: u32,
}

impl ContrailGateParams {
    pub fn at(self, t: f32) -> ContrailGateParams {
        ContrailGateParams { t, ..self }
    }
}

impl ContrailParams {
    pub fn new(flow: &Tensor, thr: f32, t: f32) -> ContrailParams {
        ContrailParams { h: flow.h, w: flow.w, c0: flow.c0, valid: 1, scale: flow.scale, thr, t, gain: 1.0 }
    }
    pub fn at(self, t: f32) -> ContrailParams {
        ContrailParams { t, ..self }
    }
}

impl Gpu {
    /// The buffer that keeps a pair's motion for the next pair: four planes, the flag of a following pair, and the
    /// steps of this pair and of the three before it (contrail.wgsl).
    pub fn contrail_state(&self, flow: &Tensor) -> Rc<Buffer> {
        self.frame_state((4 * flow.h * flow.w + 5) as usize)
    }
    /// Run first in a pair: `valid` keeps the motion the last pair left in `flow` as this pair's previous one; not
    /// valid marks that no pair leads into this one.
    pub fn contrail_save(&self, flow: &Tensor, state: &Buffer, valid: bool) -> Step {
        let p = ContrailParams { valid: valid as u32, ..ContrailParams::new(flow, 0.0, 0.5) };
        self.compute_step(
            "contrail_save",
            &[&*flow.buf],
            bytemuck::bytes_of(&p),
            state,
            workgroups_2d(flow.w, flow.h, 1),
        )
    }
    /// Run after the pair writes its motion: notes the pair's step, and the previous pair stops leading into this one
    /// when its step stands out of the steps around it (contrail.wgsl `cadence`). `thr`: |d|^2 in the network's
    /// pixels under which a point counts as still.
    pub fn contrail_cadence(&self, flow: &Tensor, state: &Buffer, thr: f32) -> Step {
        let p = ContrailParams::new(flow, thr, 0.5);
        self.compute_step("contrail_cadence", &[&*flow.buf], bytemuck::bytes_of(&p), state, (1, 1, 1))
    }
    /// The plane of path positions at phase `t` (a 1-plane tensor on the motion's grid) and the parameters of its
    /// last step, which carry the phase. `thr`: |d|^2 in the network's pixels under which a point counts as still.
    pub fn contrail_tau(&self, flow: &Tensor, state: &Buffer, thr: f32, t: f32) -> (Tensor, Vec<Step>, ContrailParams) {
        let p = ContrailParams::new(flow, thr, t);
        let n = (flow.h * flow.w) as usize;
        let (k, out) = (self.alloc(n), self.alloc(n));
        let groups = workgroups_2d(flow.w, flow.h, 1);
        let pk = ContrailParams { c0: 0, scale: 1.0, ..p };
        let steps = vec![
            self.compute_step("contrail_k", &[&*flow.buf, state], bytemuck::bytes_of(&p), &k, groups),
            self.compute_step("contrail_tau", &[&*k], bytemuck::bytes_of(&pk), &out, groups),
        ];
        (Tensor { buf: out, c: 1, h: flow.h, w: flow.w, c0: 0, scale: 1.0 }, steps, pk)
    }
    /// The inputs of a model's learned curvature network (contrail_feats.wgsl): 12 planes on the motion's grid, its
    /// motions in pixels of a `CONTRAIL_LEARNED_LINES` picture for a network `lines` tall.
    pub fn contrail_feats(&self, flow: &Tensor, state: &Buffer, thr: f32, lines: u32) -> (Tensor, Vec<Step>) {
        let p = ContrailParams {
            gain: CONTRAIL_LEARNED_LINES as f32 / lines as f32,
            ..ContrailParams::new(flow, thr, 0.5)
        };
        let out = self.alloc(12 * (flow.h * flow.w) as usize);
        let step = self.compute_step(
            "contrail_feats",
            &[&*flow.buf, state],
            bytemuck::bytes_of(&p),
            &out,
            workgroups_2d(flow.w, flow.h, 1),
        );
        (Tensor { buf: out, c: 12, h: flow.h, w: flow.w, c0: 0, scale: 1.0 }, vec![step])
    }
    /// `contrail_plane` with the bend faded out where the pair's motion (`flow`, on the same grid) grows from `lo`
    /// to `hi`, in the flow's own units (pixels of the network's input).
    pub fn contrail_plane_gated(
        &self,
        k: &Tensor,
        flow: &Tensor,
        lo: f32,
        hi: f32,
        t: f32,
    ) -> (Tensor, Vec<Step>, ContrailGateParams) {
        let p = ContrailGateParams {
            h: k.h,
            w: k.w,
            c0: k.c0,
            fc0: flow.c0,
            scale: k.scale,
            fscale: flow.scale,
            t,
            gain: 1.0,
            lo,
            hi,
            _a: 0,
            _b: 0,
        };
        let out = self.alloc((k.h * k.w) as usize);
        let step = self.compute_step(
            "contrail_gate",
            &[&*k.buf, &*flow.buf],
            bytemuck::bytes_of(&p),
            &out,
            workgroups_2d(k.w, k.h, 1),
        );
        (Tensor { buf: out, c: 1, h: k.h, w: k.w, c0: 0, scale: 1.0 }, vec![step], p)
    }
    /// The plane of path positions at phase `t` from a curvature the model computed (plane `k.c0` of `k`), with the
    /// parameters of its step, which carry the phase.
    pub fn contrail_plane(&self, k: &Tensor, t: f32) -> (Tensor, Vec<Step>, ContrailParams) {
        let p = ContrailParams { h: k.h, w: k.w, c0: k.c0, valid: 1, scale: k.scale, thr: 0.0, t, gain: 1.0 };
        let out = self.alloc((k.h * k.w) as usize);
        let step =
            self.compute_step("contrail_tau", &[&*k.buf], bytemuck::bytes_of(&p), &out, workgroups_2d(k.w, k.h, 1));
        (Tensor { buf: out, c: 1, h: k.h, w: k.w, c0: 0, scale: 1.0 }, vec![step], p)
    }
}
