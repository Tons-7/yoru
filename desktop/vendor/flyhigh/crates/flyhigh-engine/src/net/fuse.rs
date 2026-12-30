//! Fusions over a built pair plan: runs of steps the graph builder emits one op at a time that one kernel does in a
//! single pass, with the same values.
use crate::gpu::memory::Buffer;
use crate::ops::params::{ChannelCopyParams, FineAParams, FineBParams, LumaParams, SadParams, ShiftParams, WarpParams};
use crate::ops::step::{Binding, Step, StepMeta};
use crate::Gpu;
use bytemuck::Pod;

#[cfg(test)]
thread_local! {
    /// Builds on this thread keep the steps as built: tests compare the two.
    pub(crate) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether plans are fused: the fused kernels pack f16 pairs, and FH_NO_FUSE=1 keeps the steps as built.
pub(crate) fn enabled(gpu: &Gpu) -> bool {
    #[cfg(test)]
    if OFF.with(std::cell::Cell::get) {
        return false;
    }
    !gpu.f32_mode && std::env::var_os("FH_NO_FUSE").is_none()
}

/// The fine block's input: four warps (features and images of both frames), two lumas, the SAD volume, the concat and,
/// before a direct convolution, its shift, become `fine_a` and `fine_b`. `skip` (the carried pair's) is kept in step
/// with the plan. A run whose intermediate results anything else reads is left as it is.
pub(crate) fn fine_input(gpu: &Gpu, plan: &mut Vec<Step>, mid: &[Step], mut skip: Option<&mut Vec<bool>>) {
    let mut kinds = Writable::default();
    let mut i = 0;
    while i < plan.len() {
        let Some(run) = match_run(&plan[i..]) else {
            i += 1;
            continue;
        };
        let end = i + run.len;
        let skipped = skip.as_deref().is_some_and(|s| s[i..end.min(s.len())].iter().any(|&k| k));
        if skipped || read_later(&run.internal, &plan[end..], mid, &mut kinds) {
            i += 1;
            continue;
        }
        let steps = run.build(gpu);
        let n = steps.len();
        plan.splice(i..end, steps);
        if let Some(s) = skip.as_deref_mut() {
            if s.len() >= end {
                s.splice(i..end, std::iter::repeat_n(false, n));
            }
        }
        i += n;
    }
}

struct Run {
    len: usize,
    /// what the replaced steps wrote that the fused ones do not
    internal: Vec<Buffer>,
    feat: (Buffer, Buffer),
    images: (Buffer, Buffer),
    flow: Buffer,
    hidden: Buffer,
    out: Buffer,
    shifted: Option<u32>,
    a: FineAParams,
    b: FineBParams,
}

impl Run {
    fn build(&self, gpu: &Gpu) -> Vec<Step> {
        let (h, w) = (self.a.h, self.a.w);
        let img = gpu.alloc((8 * h * w) as usize);
        let fa = gpu.compute_step(
            "fine_a",
            &[&self.images.0, &self.images.1, &self.flow],
            bytemuck::bytes_of(&self.a),
            &img,
            crate::workgroups_2d(w, h, 1),
        );
        let ins = [&self.feat.0, &self.feat.1, &self.flow, &self.hidden, &*img];
        let fb = match self.shifted {
            Some(cinp) => gpu.compute_step(
                "fine_b_shifted",
                &ins,
                bytemuck::bytes_of(&FineBParams { cinp, ..self.b }),
                &self.out,
                (1, h + 2, cinp),
            ),
            None => gpu.compute_step(
                "fine_b",
                &ins,
                bytemuck::bytes_of(&self.b),
                &self.out,
                crate::ops::step::workgroups_1d((self.b.ctot * h * w / 2).div_ceil(256)),
            ),
        };
        vec![fa, fb]
    }
}

fn compute<'a>(s: &'a Step, pipe: &str) -> Option<&'a StepMeta> {
    match s {
        Step::Compute { pipe: p, meta, .. } if *p == pipe => Some(meta),
        _ => None,
    }
}

fn params<T: Pod>(m: &StepMeta) -> Option<T> {
    (m.params.len() == size_of::<T>()).then(|| bytemuck::pod_read_unaligned(&m.params))
}

fn same(a: &Buffer, b: &Buffer) -> bool {
    a.raw() == b.raw() && a.offset() == b.offset() && a.size() == b.size()
}

/// The buffer bound as a step's output: the one before its parameters (`Gpu::bind`).
fn out_of(m: &StepMeta) -> Option<usize> {
    m.bindings.iter().position(|b| matches!(b, Binding::Params)).and_then(|p| p.checked_sub(1))
}

fn match_run(s: &[Step]) -> Option<Run> {
    if s.len() < 8 {
        return None;
    }
    let warps: Vec<(&StepMeta, WarpParams)> = s[..4]
        .iter()
        .map(|st| compute(st, "warp").and_then(|m| Some((m, params::<WarpParams>(m)?))))
        .collect::<Option<_>>()?;
    let [(wa, pa), (wb, pb), (ia, pia), (ib, pib)] = warps[..] else { return None };
    let (l0, l1, sad, cat) =
        (compute(&s[4], "luma")?, compute(&s[5], "luma")?, compute(&s[6], "sad")?, compute(&s[7], "chcopy")?);
    let (pl0, pl1, ps, pc) = (
        params::<LumaParams>(l0)?,
        params::<LumaParams>(l1)?,
        params::<SadParams>(sad)?,
        params::<ChannelCopyParams>(cat)?,
    );
    let (h, w) = (pa.h, pa.w);
    let grid = |p: &WarpParams| p.h == h && p.w == w;
    let flow = &wa.buffers[1];
    let uses_flow = |m: &StepMeta| same(&m.buffers[1], flow);
    if !(warps.iter().all(|(m, p)| grid(p) && uses_flow(m) && p.fs == pa.fs)
        && pb.c == pa.c
        && pia.c == 3
        && pib.c == 3
        && pia.f0 == pa.f0
        && pib.f0 == pb.f0)
    {
        return None;
    }
    let plain_luma = |p: &LumaParams| p.h == h && p.w == w && p.c0 == 0 && p.scale == 1.0;
    if !(plain_luma(&pl0)
        && plain_luma(&pl1)
        && same(&l0.buffers[0], &ia.buffers[2])
        && same(&l1.buffers[0], &ib.buffers[2])
        && ps.h == h
        && ps.w == w
        && same(&sad.buffers[0], &l0.buffers[1])
        && same(&sad.buffers[1], &l1.buffers[1]))
    {
        return None;
    }
    // the concat of [wa, wb, ia, ib, flow view, hidden state, sad] in one chcopy, at the start of its output
    let cf = pa.c;
    let (e3, e6) = (2 * cf + 6, pc.e[6]);
    let srcs = [&wa.buffers[2], &wb.buffers[2], &ia.buffers[2], &ib.buffers[2], flow];
    if !(cat.buffers.len() == 8
        && srcs.iter().zip(&cat.buffers).all(|(a, b)| same(a, b))
        && same(&cat.buffers[6], &sad.buffers[2])
        && pc.hw2 * 2 == h * w
        && pc.dst0 == 0
        && pc.e[..4] == [cf, 2 * cf, 2 * cf + 3, e3]
        && pc.e[4] > e3
        && pc.e[5] > pc.e[4]
        && e6 == pc.e[5] + ps.span * ps.span
        && pc.ctot == e6
        && [0, 1, 2, 3, 6].iter().all(|&k| pc.o[k] == 0 && pc.s[k] == 1.0))
    {
        return None;
    }
    let shift = s
        .get(8)
        .and_then(|st| compute(st, "xshift"))
        .and_then(|m| Some((m, params::<ShiftParams>(m)?)))
        // the fused kernel holds a padded row in workgroup memory
        .filter(|(m, p)| same(&m.buffers[0], &cat.buffers[7]) && p.cin == e6 && p.h == h && p.w == w && w <= 1024);
    let mut internal: Vec<Buffer> = [wa, wb, ia, ib]
        .iter()
        .map(|m| m.buffers[2].clone())
        .chain([l0, l1, sad].iter().map(|m| m.buffers[1].clone()))
        .collect();
    let (out, shifted, len) = match shift {
        Some((m, p)) => {
            internal.push(cat.buffers[7].clone());
            (m.buffers[1].clone(), Some(p.cinp), 9)
        }
        None => (cat.buffers[7].clone(), None, 8),
    };
    // the arena may hand the run's output the buffer of an intermediate it no longer needs (a luma the SAD has read):
    // the fused kernels write that buffer whole, so it is not an intermediate anything later could miss
    internal.retain(|b| !same(b, &out));
    // or the buffer of a source `fine_b` reads (features a warp has read): one dispatch cannot read and write a buffer.
    // The images only `fine_a` reads, a dispatch earlier.
    let reads = [&wa.buffers[0], &wb.buffers[0], flow, &cat.buffers[5]];
    if reads.iter().any(|b| b.raw() == out.raw()) {
        return None;
    }
    Some(Run {
        len,
        internal,
        feat: (wa.buffers[0].clone(), wb.buffers[0].clone()),
        images: (ia.buffers[0].clone(), ib.buffers[0].clone()),
        flow: flow.clone(),
        hidden: cat.buffers[5].clone(),
        out,
        shifted,
        a: FineAParams {
            h,
            w,
            ia0: pia.i0,
            ib0: pib.i0,
            fa0: pa.f0,
            fb0: pb.f0,
            fs: pa.fs,
            isa: pia.is,
            isb: pib.is,
            ls: pl0.scale,
            _b: 0,
            _c: 0,
        },
        b: FineBParams {
            h,
            w,
            cf,
            ctot: e6,
            cinp: 0,
            fa0: pa.i0,
            fb0: pb.i0,
            f0a: pa.f0,
            f0b: pb.f0,
            fl0: pc.o[4],
            nfl: pc.e[4] - e3,
            h0: pc.o[5],
            nh: pc.e[5] - pc.e[4],
            radius: ps.radius,
            span: ps.span,
            _a: 0,
            fs: pa.fs,
            isa: pa.is,
            isb: pb.is,
            fls: pc.s[4],
            hs: pc.s[5],
            _b: 0.0,
            _c: 0.0,
            _d: 0.0,
        },
    })
}

/// Whether a later step reads one of `bufs` before any step writes it again (the arena hands a dead tensor's buffer
/// to a new one, which its producer writes first).
fn read_later(bufs: &[Buffer], rest: &[Step], mid: &[Step], kinds: &mut Writable) -> bool {
    let mut live: Vec<&Buffer> = bufs.iter().collect();
    for st in rest.iter().chain(mid) {
        let (mut reads, mut writes): (Vec<&Buffer>, Vec<&Buffer>) = (Vec::new(), Vec::new());
        match st {
            Step::Compute { pipe, meta, .. } => {
                let out = out_of(meta);
                let written = kinds.of(pipe);
                for (k, b) in meta.buffers.iter().enumerate() {
                    // the buffers skip the parameters' binding, right after the output
                    let binding = if out.is_some_and(|o| k > o) { k + 1 } else { k } as u32;
                    let w = match written {
                        Some(ws) => ws.contains(&binding),
                        None => Some(k) == out,
                    };
                    if w {
                        writes.push(b)
                    } else {
                        reads.push(b)
                    }
                }
            }
            Step::Copy { src, dst, .. } => {
                reads.push(src);
                writes.push(dst);
            }
        }
        if reads.iter().any(|r| live.iter().any(|b| same(r, b))) {
            return true;
        }
        live.retain(|b| !writes.iter().any(|w| same(b, w)));
        if live.is_empty() {
            return false;
        }
    }
    false
}

/// The bindings each kernel can write, from its storage buffers declared read_write: a kernel never reads a buffer the
/// arena just handed it before writing it, so such a binding counts as a write. None for a kernel without a source here.
#[derive(Default)]
struct Writable(std::collections::HashMap<&'static str, Option<Vec<u32>>>);

impl Writable {
    fn of(&mut self, pipe: &'static str) -> Option<&Vec<u32>> {
        self.0
            .entry(pipe)
            .or_insert_with(|| {
                let (src, _) = crate::gpu::pipeline::kernel_source(pipe)?;
                Some(
                    src.split(';')
                        .filter_map(|decl| {
                            let d: String = decl.chars().filter(|c| !c.is_whitespace()).collect();
                            let at = d.find("@binding(")? + "@binding(".len();
                            let n = d[at..at + d[at..].find(')')?].parse().ok()?;
                            d.contains("var<storage,read_write>").then_some(n)
                        })
                        .collect(),
                )
            })
            .as_ref()
    }
}
