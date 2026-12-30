//! The GPU context: device, queue, compiled pipelines, the buffer arena and the autotune table.

pub mod alloc;
pub mod device;
pub mod dxc;
pub mod exec;
pub(crate) mod kept;
pub mod memory;
pub mod pipeline;
pub(crate) mod pool;
pub mod priority;
pub mod readback;
pub mod slices;
pub mod timing;

use crate::TuneTable;
use memory::{Buffer, Charge, Memory};
use std::collections::HashMap;
use std::rc::Rc;

pub struct Gpu {
    pub f32_mode: bool,
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub p: std::cell::RefCell<HashMap<&'static str, Rc<wgpu::ComputePipeline>>>,
    pub zero: Rc<Buffer>,
    pub ones: Rc<Buffer>,
    pub name: String,
    pub coop: bool,
    // every subgroup is 32 lanes: the adapter's minimum and maximum subgroup sizes are both 32 (an RTX 5070 Ti; a
    // Radeon 890M reports 32 to 64). See `cand_fits_subgroups`
    pub sub32: bool,
    pub autotune: bool,
    pub tune: std::cell::RefCell<TuneTable>,
    pub tune_file: Option<std::path::PathBuf>,
    pub(crate) memory: Memory,
    pub(crate) live: std::cell::RefCell<Vec<std::rc::Weak<Charge>>>,
    pub bgra_storage: bool,
    pub timestamps: bool,
    pub ts_inside: bool, // + TIMESTAMP_QUERY_INSIDE_ENCODERS (native): per-step profile_plan
    pub(crate) timing: std::cell::RefCell<timing::TimingState>,
    pub shader_compiler: Option<dxc::ShaderCompiler>,
    // Some while a plan is built: dead tensors' buffers go to later ones, safe because the plan is static
    pub arena: std::cell::RefCell<Option<Vec<Rc<Buffer>>>>,
    pub(crate) workspace: std::cell::RefCell<Option<alloc::Workspace>>,
    // by address; the Weak pins the allocation, so a non-arena buffer cannot reuse a dropped one's address
    pub arena_ids: std::cell::RefCell<HashMap<usize, std::rc::Weak<Buffer>>>,
    /// while set, a tensor of this many bytes gets a buffer no step has written (see `net::build::FreshOutput`)
    pub(crate) fresh_bytes: std::cell::Cell<Option<u64>>,
    pub(crate) reused: std::cell::RefCell<std::collections::HashSet<usize>>,
    pub scratch: std::cell::RefCell<Vec<Rc<Buffer>>>,
    pub(crate) slab: std::cell::RefCell<Option<(std::rc::Weak<Buffer>, u64)>>,
    /// while plans are built (`Gpu::build_plans`): their small buffers go in slabs of their own
    pub(crate) in_build: std::cell::Cell<bool>,
    pub alloc_bytes: std::cell::Cell<u64>,
    /// The stage a Stream's warm-up kept, by the options that decide it (`Stream::open_ladder`): the next open with them
    /// starts there.
    pub(crate) kept_stages: std::cell::RefCell<kept::KeptStages>,
    pub identity: device::Identity,
    /// Adapters tried before this one that made no device, and why.
    pub skipped: Vec<device::SkippedAdapter>,
    /// Why the device was lost, once it is (`Engine::lost`).
    pub(crate) lost: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The GPU times and memory streams on this device measured, by what they were opened with (`Engine::estimate`).
    pub(crate) costs: std::cell::RefCell<HashMap<String, crate::engine::Costs>>,
}

impl Gpu {
    /// Why the device was lost, once it reported the loss (`Engine::lost`).
    pub fn lost_reason(&self) -> Option<String> {
        self.lost.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// The last field of an object that owns GPU memory. Writes staged on the queue keep what they touch until a
/// submission, and wgpu frees a resource only after it sees that resource's last submission finish.
pub(crate) struct Release {
    device: wgpu::Device,
    queue: wgpu::Queue,
    lost: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl Release {
    pub(crate) fn new(gpu: &Gpu) -> Release {
        Release { device: gpu.device.clone(), queue: gpu.queue.clone(), lost: gpu.lost.clone() }
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        // a lost device has no work left to finish, and wgpu raises its fatal error on a wait for it
        if self.lost.lock().map_or(true, |l| l.is_some()) {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.queue.submit([]);
            readback::quiet_wait(&self.device, &self.queue);
        }));
    }
}
