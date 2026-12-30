//! Tensor buffers: creation, the per-plan arena that reuses dead tensors' buffers, scratch release, memory accounting.

use super::memory::{Buffer, Charge, Kind};
use crate::Gpu;
use std::collections::HashSet;
use std::rc::Rc;
use wgpu::util::DeviceExt;

pub(crate) fn arena_trace() -> bool {
    std::env::var_os("FH_ARENA_TRACE").is_some()
}

#[derive(Default)]
pub(crate) struct Workspace {
    slots: Vec<(u64, Option<Buffer>)>,
    allocated: Vec<Buffer>,
    mismatch: bool,
}

impl Workspace {
    fn reuse(&mut self, size: u64) -> Option<Buffer> {
        if self.slots.is_empty() || self.mismatch {
            return None;
        }
        match self.slots.get(self.allocated.len()) {
            Some((len, buf)) if *len == size => buf.clone(),
            _ => {
                self.mismatch = true;
                None
            }
        }
    }

    pub(crate) fn finish(&mut self, retained: &HashSet<*const Charge>, used: &HashSet<*const Charge>) -> bool {
        if self.slots.is_empty() {
            self.slots = self
                .allocated
                .drain(..)
                .map(|b| {
                    let id = Rc::as_ptr(&b.charge);
                    (b.size(), (used.contains(&id) && !retained.contains(&id)).then_some(b))
                })
                .collect();
            return true;
        }
        let ok = !self.mismatch
            && self.slots.len() == self.allocated.len()
            && self.slots.iter().zip(&self.allocated).all(|((_, shared), actual)| {
                shared.as_ref().is_none_or(|_| !retained.contains(&Rc::as_ptr(&actual.charge)))
            });
        self.allocated.clear();
        ok
    }
}

impl Gpu {
    pub fn buf(&self, data: &[f32]) -> Rc<Buffer> {
        let h: Vec<u16> =
            if self.f32_mode { Vec::new() } else { data.iter().map(|&x| half::f16::from_f32(x).to_bits()).collect() };
        let bytes: &[u8] = if self.f32_mode { bytemuck::cast_slice(data) } else { bytemuck::cast_slice(&h) };
        if let Some(b) = self.small(bytes) {
            return Rc::new(b);
        }
        let raw = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_const"),
            contents: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        });
        Rc::new(self.memory.buffer(Kind::InitializedBuffers, raw))
    }
    /// A constant f32 buffer on either path (weights the kernels read as f32). Constants never come from the arena,
    /// whose buffers plan steps keep writing at run time.
    pub fn buf_f32(&self, data: &[f32]) -> Rc<Buffer> {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if let Some(b) = self.small(bytes) {
            return Rc::new(b);
        }
        let raw = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_const"),
            contents: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        });
        Rc::new(self.memory.buffer(Kind::InitializedBuffers, raw))
    }
    /// A constant buffer of `n` zero elements. A new buffer is zero by the WebGPU rules, so nothing is filled,
    /// converted or uploaded; the size is the one `buf` gives, so plans list the same bindings.
    pub fn zeroed(&self, n: usize) -> Rc<Buffer> {
        self.zeroed_as(n, Kind::InitializedBuffers)
    }
    /// `zeroed` for state the plans keep from pair to pair at the frame's size (static protection, its tiles, the
    /// protection mask): reported apart from the weights and constants.
    pub(crate) fn frame_state(&self, n: usize) -> Rc<Buffer> {
        self.zeroed_as(n, Kind::FrameState)
    }
    fn zeroed_as(&self, n: usize, kind: Kind) -> Rc<Buffer> {
        let raw = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fh_const"),
            size: (((n * self.esize()) as u64 + 3) & !3).max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Rc::new(self.memory.buffer(kind, raw))
    }
    /// A range of a slab for a small buffer that lives as long as the plans. One buffer each would leave the allocator
    /// blocks they shared with the build's short-lived tensors nearly empty but still reserved; a slab is larger than a
    /// block, so it gets one of its own. Plans fill slabs of their own as they are built (`build_plans`), which live as
    /// long as they do; the parameters of the steps made as frames come share smaller ones. Nothing writes a slab after
    /// its upload, and read-only uses of one buffer may share a dispatch.
    pub(crate) fn small(&self, data: &[u8]) -> Option<Buffer> {
        let size = (data.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
        let (limit, slab_size): (u64, u64) =
            if self.in_build.get() { (1 << 20, (4 << 20) + (64 << 10)) } else { (64 << 10, 256 << 10) };
        if size > limit {
            return None;
        }
        let limits = self.device.limits();
        let align = limits.min_storage_buffer_offset_alignment.max(limits.min_uniform_buffer_offset_alignment) as u64;
        let mut current = self.slab.borrow_mut();
        let live = current
            .as_ref()
            .and_then(|(slab, used)| Some((slab.upgrade()?, *used)))
            .filter(|(_, used)| used + size <= slab_size);
        let (slab, used) = live.unwrap_or_else(|| {
            let raw = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fh_small"),
                size: slab_size,
                usage: wgpu::BufferUsages::UNIFORM
                    | wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (Rc::new(self.memory.buffer(Kind::InitializedBuffers, raw)), 0)
        });
        let view = Buffer::slab_range(&slab, used, size);
        *current = Some((Rc::downgrade(&slab), (used + size).next_multiple_of(align)));
        let mut padded = data.to_vec();
        padded.resize(size as usize, 0);
        self.queue.write_buffer(view.raw(), view.offset(), &padded);
        Some(view)
    }
    /// Bytes of tensor buffers still alive (the engine's own video memory, without textures).
    pub fn live_bytes(&self) -> u64 {
        let report = self.memory.report();
        report.tensors.live_bytes + report.cadence_scratch.live_bytes
    }
    /// Sizes of the live tensor buffers, largest first (diagnostics).
    pub fn live_sizes(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.live.borrow().iter().filter_map(|w| w.upgrade()).map(|b| b.bytes).collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v
    }
}

impl Gpu {
    /// `f` building plans, their small buffers in slabs of their own: in slabs other plans, or the steps made as frames
    /// come, had filled, what the plans reserve and keep alive would depend on what was built before them (the stages a
    /// warm-up stepped down from). The slab being filled before is filled again after.
    pub(crate) fn build_plans<T>(&self, f: impl FnOnce() -> T) -> T {
        let outer = (self.slab.replace(None), self.in_build.replace(true));
        let built = f();
        self.slab.replace(outer.0);
        self.in_build.set(outer.1);
        built
    }

    pub fn alloc(&self, n: usize) -> Rc<Buffer> {
        self.alloc_raw((n * self.esize()) as u64)
    }
    /// bytes per tensor element: 2 (f16) or 4 (the f32 path)
    pub fn esize(&self) -> usize {
        if self.f32_mode {
            4
        } else {
            2
        }
    }
    pub fn alloc_f32(&self, n: usize) -> Rc<Buffer> {
        self.alloc_raw((n * 4) as u64)
    }
    // kernel scratch lives only inside one op: `release_scratch` hands it to the arena once the op is built
    pub fn note_scratch(&self, b: &Rc<Buffer>) {
        if self.arena.borrow().is_some() {
            self.scratch.borrow_mut().push(b.clone());
        }
    }
    pub fn release_scratch(&self) {
        let v = std::mem::take(&mut *self.scratch.borrow_mut());
        for b in v {
            self.release(b);
        }
    }
    pub fn alloc_raw(&self, size: u64) -> Rc<Buffer> {
        // an odd count of f16 elements: a storage binding is a whole number of 4-byte words
        let size = size.next_multiple_of(4);
        if let Some(free) = self.arena.borrow_mut().as_mut().filter(|_| self.fresh_bytes.get() != Some(size)) {
            // smallest released buffer that fits (exact size first); kernels address `n` elements, not the buffer size
            if let Some(i) = free.iter().position(|b| b.size() == size).or_else(|| {
                free.iter().enumerate().filter(|(_, b)| b.size() >= size).min_by_key(|(_, b)| b.size()).map(|(i, _)| i)
            }) {
                self.reused.borrow_mut().insert(Rc::as_ptr(&free[i]) as usize);
                if arena_trace() {
                    eprintln!(
                        "arena: alloc {size} <- reuse {} (free: {:?})",
                        free[i].size(),
                        free.iter().map(|b| b.size()).collect::<Vec<_>>()
                    );
                }
                return free.swap_remove(i);
            }
            if arena_trace() {
                eprintln!("arena: alloc {size} <- new (free: {:?})", free.iter().map(|b| b.size()).collect::<Vec<_>>());
            }
        }
        let mut workspace = self.workspace.borrow_mut();
        let b = workspace
            .as_mut()
            .and_then(|w| w.reuse(size))
            .map(Rc::new)
            .unwrap_or_else(|| self.create_tensor(size, Kind::Tensors));
        if let Some(w) = workspace.as_mut() {
            // Clone the raw handle, not Rc<Buffer>, so intra-plan last-use checks are unchanged.
            w.allocated.push((*b).clone());
        }
        if self.arena.borrow().is_some() {
            self.arena_ids.borrow_mut().insert(Rc::as_ptr(&b) as usize, Rc::downgrade(&b));
        }
        b
    }

    pub(crate) fn alloc_shared(&self, size: u64) -> Rc<Buffer> {
        self.create_tensor(size, Kind::Tensors)
    }

    pub(crate) fn alloc_cadence(&self, size: u64) -> Rc<Buffer> {
        self.create_tensor(size, Kind::CadenceScratch)
    }

    fn create_tensor(&self, size: u64, kind: Kind) -> Rc<Buffer> {
        let size = size.next_multiple_of(4);
        self.alloc_bytes.set(self.alloc_bytes.get() + size);
        let raw = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fh_tensor"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let b = Rc::new(self.memory.buffer(kind, raw));
        let mut live = self.live.borrow_mut();
        if live.len() == live.capacity() {
            live.retain(|w| w.strong_count() > 0);
        }
        live.push(Rc::downgrade(&b.charge));
        b
    }
    // only `alloc` buffers, and only when nothing else holds the Rc (views, aliases, copy steps)
    pub fn release(&self, b: Rc<Buffer>) {
        let (count, known) = (
            Rc::strong_count(&b),
            self.arena_ids.borrow().get(&(Rc::as_ptr(&b) as usize)).is_some_and(|w| w.as_ptr() == Rc::as_ptr(&b)),
        );
        if arena_trace() {
            eprintln!(
                "arena: release {} -> {}",
                b.size(),
                if count != 1 {
                    format!("kept (count {count})")
                } else if !known {
                    "kept (not arena)".into()
                } else {
                    "free".into()
                }
            );
        }
        if count != 1 || !known {
            return;
        }
        if let Some(free) = self.arena.borrow_mut().as_mut() {
            free.push(b);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use crate::{Engine, EngineOptions, Tensor};

    #[test]
    #[ignore = "requires a GPU"]
    fn an_odd_count_of_f16_elements_binds_as_storage() {
        let engine = Engine::new(&EngineOptions::default()).unwrap();
        let gpu = engine.gpu();
        // pooled by 2: 27 x 45 = 1215 elements, 2430 bytes in f16, as precise motion makes at 856 x 480
        let x = Tensor { buf: gpu.alloc(54 * 90), c: 1, h: 54, w: 90, c0: 0, scale: 1.0 };
        let (y, steps) = gpu.avgpool(&x, 2);
        assert_eq!(y.buf.size() % 4, 0);
        gpu.replay(&steps);
        gpu.wait();
    }
}
