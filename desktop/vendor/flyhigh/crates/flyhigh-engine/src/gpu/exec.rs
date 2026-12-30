use crate::{Gpu, Step};

impl Gpu {
    pub fn encode_plan(&self, enc: &mut wgpu::CommandEncoder, plan: &[Step]) {
        self.encode_plan_ts(enc, plan, None)
    }
    // with `qs`: pass-level timestamps, query 0 at the first compute pass's start and 1 at the last one's end
    pub fn encode_plan_ts(&self, enc: &mut wgpu::CommandEncoder, plan: &[Step], qs: Option<&wgpu::QuerySet>) {
        self.encode_plan_query_range(enc, plan, qs.map(|q| (q, 0)))
    }

    pub(crate) fn encode_plan_query_range(
        &self,
        enc: &mut wgpu::CommandEncoder,
        plan: &[Step],
        qs: Option<(&wgpu::QuerySet, u32)>,
    ) {
        let last_c = plan.iter().rposition(|s| matches!(s, Step::Compute { .. }));
        let mut first = true;
        let mut i = 0;
        while i < plan.len() {
            match &plan[i] {
                Step::Copy { src, so, dst, dof, size } => {
                    enc.copy_buffer_to_buffer(src.raw(), src.offset() + *so, dst.raw(), dst.offset() + *dof, *size);
                    i += 1;
                }
                Step::Compute { .. } => {
                    let end = (i..plan.len()).find(|&k| matches!(plan[k], Step::Copy { .. })).unwrap_or(plan.len());
                    let is_last = last_c.is_some_and(|l| l < end);
                    let tw = match qs {
                        Some((q, start)) if first || is_last => Some(wgpu::ComputePassTimestampWrites {
                            query_set: q,
                            beginning_of_pass_write_index: first.then_some(start),
                            end_of_pass_write_index: is_last.then_some(start + 1),
                        }),
                        _ => None,
                    };
                    first = false;
                    let mut cp =
                        enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: tw });
                    while i < end {
                        if let Step::Compute { pipe, bg, groups, .. } = &plan[i] {
                            cp.set_pipeline(&self.pipeline(pipe));
                            cp.set_bind_group(0, bg, &[]);
                            cp.dispatch_workgroups(groups.0, groups.1, groups.2);
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    }
    pub fn replay(&self, plan: &[Step]) {
        if plan.is_empty() {
            return;
        }
        // the GPU starts on the first steps while the rest are recorded, at about 1.5 us a step on the CPU: a 1080p
        // pair with precise motion reaches the GPU 0.19 ms sooner (RTX 4090), a short plan goes whole
        const HEAD: usize = 24;
        let first = if plan.len() > 2 * HEAD { HEAD } else { plan.len() };
        for part in [&plan[..first], &plan[first..]] {
            if part.is_empty() {
                continue;
            }
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            self.encode_plan(&mut enc, part);
            self.queue.submit(Some(enc.finish()));
        }
    }
}
