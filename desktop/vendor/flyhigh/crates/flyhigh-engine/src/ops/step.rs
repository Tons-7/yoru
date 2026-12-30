//! `Step`: one dispatch or copy of a plan, its bind group and metadata; plan dumps for the golden tests.

use crate::gpu::memory::{Buffer, Charge};
use crate::{Gpu, Tensor};
use std::rc::Rc;

pub enum Step {
    Compute { pipe: &'static str, bg: wgpu::BindGroup, groups: (u32, u32, u32), meta: Rc<StepMeta> },
    Copy { src: Rc<Buffer>, so: u64, dst: Rc<Buffer>, dof: u64, size: u64 },
}
impl Step {
    pub(crate) fn allocations(&self) -> impl Iterator<Item = &Rc<Charge>> {
        let (allocs, params, copies): (&[_], _, [_; 2]) = match self {
            Self::Compute { meta, .. } => (&meta.buffers, meta.params_buffer.as_ref(), [None, None]),
            Self::Copy { src, dst, .. } => (&[], None, [Some(&src.charge), Some(&dst.charge)]),
        };
        allocs.iter().map(|b| &b.charge).chain(params.map(|p| &p.charge)).chain(copies.into_iter().flatten())
    }
}
pub type OpOutput = (Tensor, Vec<Step>);

/// What a compute step binds and its parameter bytes: a bind group is opaque once built, and the golden-plan tests
/// (`plan_dump`) need to see the structure of a plan to catch an accidental change.
pub struct StepMeta {
    pub bindings: Vec<Binding>,
    pub params: Vec<u8>,
    pub(crate) params_buffer: Option<Rc<Buffer>>,
    // the bound buffers in binding order without the uniform; `Gpu::bind` steps can be rebuilt from them
    pub(crate) buffers: Vec<Buffer>,
    pub(crate) rebindable: bool,
}
#[derive(Clone)]
pub enum Binding {
    Buffer(u64),
    Texture(u32, u32),
    Sampler,
    Params,
}
pub(crate) fn meta<'a>(
    bindings: Vec<Binding>,
    params: &[u8],
    buffers: impl IntoIterator<Item = &'a Buffer>,
    params_buffer: Option<Rc<Buffer>>,
) -> Rc<StepMeta> {
    Rc::new(StepMeta {
        bindings,
        params: params.to_vec(),
        params_buffer,
        buffers: buffers.into_iter().cloned().collect(),
        rebindable: false,
    })
}
/// One line per step: pipeline, workgroup counts, every binding (buffer size, texture size, sampler, the parameter
/// uniform) and the parameter bytes as u32 words. The same plan always dumps the same text, so a dump is a golden.
pub fn plan_dump(plan: &[Step]) -> String {
    let mut out = String::new();
    for (i, s) in plan.iter().enumerate() {
        match s {
            Step::Copy { so, dof, size, .. } => out += &format!("{i:>3} copy {size} B (+{so} -> +{dof})\n"),
            Step::Compute { pipe, groups, meta, .. } => {
                let b: Vec<String> = meta
                    .bindings
                    .iter()
                    .map(|b| match b {
                        Binding::Buffer(n) => format!("buf{n}"),
                        Binding::Texture(w, h) => format!("tex{w}x{h}"),
                        Binding::Sampler => "sampler".into(),
                        Binding::Params => "params".into(),
                    })
                    .collect();
                let words: Vec<String> = meta
                    .params
                    .chunks(4)
                    .map(|c| {
                        let mut w = [0u8; 4];
                        w[..c.len()].copy_from_slice(c);
                        format!("{:08x}", u32::from_le_bytes(w))
                    })
                    .collect();
                out += &format!(
                    "{i:>3} {pipe} ({},{},{}) [{}] {}\n",
                    groups.0,
                    groups.1,
                    groups.2,
                    b.join(" "),
                    words.join(" ")
                );
            }
        }
    }
    out
}

pub fn workgroups_2d(ow: u32, oh: u32, c: u32) -> (u32, u32, u32) {
    (ow.div_ceil(8), oh.div_ceil(8), c)
}

/// `groups` workgroups of a kernel that indexes them in one line, in rows of the most a dimension takes (65535): a
/// network at a 5K frame's size passes it. The kernel's index is `gid.x + gid.y * num_workgroups.x * its width`.
pub(crate) fn workgroups_1d(groups: u32) -> (u32, u32, u32) {
    const MOST: u32 = 65535;
    if groups <= MOST {
        (groups, 1, 1)
    } else {
        (MOST, groups.div_ceil(MOST), 1)
    }
}

impl Gpu {
    // build a bind group (ins at 0..n, out at n, uniform at n+1, extras at n+2..); it keeps its buffers alive
    pub fn bind(
        &self,
        pipe: &'static str,
        ins: &[&Buffer],
        params: &[u8],
        out: &Buffer,
        extra: &[&Buffer],
    ) -> (wgpu::BindGroup, Rc<StepMeta>) {
        let pb = Rc::new(self.small(params).expect("parameters fit a slab"));
        let mut e: Vec<wgpu::BindGroupEntry> = ins
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.binding() })
            .collect();
        let n = ins.len() as u32;
        e.push(wgpu::BindGroupEntry { binding: n, resource: out.binding() });
        e.push(wgpu::BindGroupEntry { binding: n + 1, resource: pb.binding() });
        for (i, b) in extra.iter().enumerate() {
            e.push(wgpu::BindGroupEntry { binding: n + 2 + i as u32, resource: b.binding() });
        }
        let mut bindings: Vec<Binding> = ins.iter().map(|b| Binding::Buffer(b.size())).collect();
        bindings.push(Binding::Buffer(out.size()));
        bindings.push(Binding::Params);
        bindings.extend(extra.iter().map(|b| Binding::Buffer(b.size())));
        (
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipeline(pipe).get_bind_group_layout(0),
                entries: &e,
            }),
            Rc::new(StepMeta {
                bindings,
                params: params.to_vec(),
                params_buffer: Some(pb),
                buffers: ins.iter().copied().chain([out]).chain(extra.iter().copied()).cloned().collect(),
                rebindable: true,
            }),
        )
    }
    pub(crate) fn rebind(
        &self,
        pipe: &'static str,
        bindings: &[Binding],
        buffers: &[Buffer],
        params: Option<&Buffer>,
    ) -> wgpu::BindGroup {
        let mut next = buffers.iter();
        let entries: Vec<wgpu::BindGroupEntry> = bindings
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: match b {
                    Binding::Params => params.expect("a bound uniform").binding(),
                    _ => next.next().expect("a buffer per buffer binding").binding(),
                },
            })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline(pipe).get_bind_group_layout(0),
            entries: &entries,
        })
    }
    pub fn compute_step(
        &self,
        pipe: &'static str,
        ins: &[&Buffer],
        params: &[u8],
        out: &Buffer,
        groups: (u32, u32, u32),
    ) -> Step {
        let (bg, meta) = self.bind(pipe, ins, params, out, &[]);
        Step::Compute { pipe, bg, groups, meta }
    }
    pub fn compute_step_ex(
        &self,
        pipe: &'static str,
        ins: &[&Buffer],
        params: &[u8],
        out: &Buffer,
        extra: &[&Buffer],
        groups: (u32, u32, u32),
    ) -> Step {
        let (bg, meta) = self.bind(pipe, ins, params, out, extra);
        Step::Compute { pipe, bg, groups, meta }
    }
    /// Every dispatch of `plan` within the workgroups the device takes a dimension; a network far above the sizes its
    /// kernels were laid out for asks for more, which the device would refuse only when the plan runs.
    pub(crate) fn check_groups(&self, plan: &[Step]) -> anyhow::Result<()> {
        let most = self.device.limits().max_compute_workgroups_per_dimension;
        for s in plan {
            if let Step::Compute { pipe, groups: (x, y, z), .. } = s {
                anyhow::ensure!(
                    *x.max(y).max(z) <= most,
                    "{pipe} at this internal size asks for {x} x {y} x {z} workgroups, the device takes {most} a side"
                );
            }
        }
        Ok(())
    }
}

pub fn clone_step(s: &Step) -> Step {
    match s {
        Step::Compute { pipe, bg, groups, meta } => {
            Step::Compute { pipe, bg: bg.clone(), groups: *groups, meta: meta.clone() }
        }
        Step::Copy { src, so, dst, dof, size } => {
            Step::Copy { src: src.clone(), so: *so, dst: dst.clone(), dof: *dof, size: *size }
        }
    }
}
