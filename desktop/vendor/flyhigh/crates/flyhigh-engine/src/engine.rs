//! `Engine`: the device the engine runs on, its compiled kernels and its autotune table (ARCHITECTURE.md). One per
//! device; models and sessions share it. Create one, or bring the device an application already has.
use crate::gpu::device::{AdapterEntry, SkippedAdapter};
use crate::gpu::dxc::ShaderCompiler;
use crate::gpu::memory::MemoryReport;
use crate::stream::{Stream, StreamOptions};
use crate::{EngineOptions, Gpu, Model, SessionOptions};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

/// Which kernel set the device runs: the plans, their performance and the golden fixtures differ per class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum KernelClass {
    /// f16 with cooperative-matrix (tensor core) GEMMs.
    TcF16,
    /// f16 portable kernels (every WebGPU device with shader-f16).
    PortableF16,
    /// f32 everywhere (devices without shader-f16): twice the memory traffic, the same pictures within rounding.
    PortableF32,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo {
    /// Backend, adapter name and device type.
    pub name: String,
    pub class: KernelClass,
    pub tensor_cores: bool,
    /// Timestamp queries: GPU time per stage can be measured.
    pub timestamps: bool,
    pub bgra_storage: bool,
    /// DX12 only: the HLSL compiler wgpu loaded. `Fxc` means `dxcompiler.dll` was not found
    /// (`EngineOptions::dxc_path`): slow kernel compiles and the f32 kernels.
    pub shader_compiler: Option<ShaderCompiler>,
    /// The adapter the device is on, with its LUID (Windows) or Vulkan `deviceUUID` and the selector that picks it.
    pub adapter: AdapterEntry,
    /// Adapters tried before it that made no device, and why (`adapter_order`).
    pub skipped: Vec<SkippedAdapter>,
}

/// What a stream costs on a device: the GPU milliseconds of its pair stage with the work once a pair before its first
/// in-between (once per source frame) and of one in-between, None until measured, and the bytes of GPU memory it
/// reserves, its plans and the slots it made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Costs {
    pub pair_ms: Option<f64>,
    pub mid_ms: Option<f64>,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineReport {
    pub device: DeviceInfo,
    /// Kernels compiled so far (pipelines compile on first use).
    pub kernels_compiled: usize,
    /// Conv kernel choices known for this device.
    pub tune_entries: usize,
    /// Bytes of tensor buffers created so far.
    pub tensor_bytes: u64,
    /// Live and peak requested buffer and texture bytes. Not driver VRAM usage.
    pub memory: MemoryReport,
}

pub struct Engine {
    gpu: Rc<Gpu>,
}

impl Engine {
    /// A device the engine owns: adapter selection, features and limits per `opts`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(opts: &EngineOptions) -> Result<Engine> {
        Ok(Engine::from_gpu(Gpu::new_with(opts)?))
    }

    /// The browser (and any async host): the same, awaited.
    pub async fn new_async(opts: &EngineOptions) -> Result<Engine> {
        Ok(Engine::from_gpu(Gpu::new_async(opts, false).await?))
    }

    /// The engine on a device the host already has. The kernels use what the device was created with (shader-f16, else
    /// the f32 path; cooperative matrices and timestamp queries when enabled) and never reconfigure it.
    pub fn with_device(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        opts: &EngineOptions,
    ) -> Result<Engine> {
        Ok(Engine::from_gpu(Gpu::from_device(instance, adapter, device, queue, opts)?))
    }

    /// Wraps a GPU context built elsewhere (the CLI tools, the browser shell).
    pub fn from_gpu(gpu: Gpu) -> Engine {
        Engine { gpu: Rc::new(gpu) }
    }

    pub fn from_shared(gpu: Rc<Gpu>) -> Engine {
        Engine { gpu }
    }

    /// The GPU context: device, queue, instance and adapter for the host's own surfaces and copies.
    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// The same, shared (sessions hold one).
    pub fn shared(&self) -> Rc<Gpu> {
        self.gpu.clone()
    }

    pub fn class(&self) -> KernelClass {
        if self.gpu.coop {
            KernelClass::TcF16
        } else if self.gpu.f32_mode {
            KernelClass::PortableF32
        } else {
            KernelClass::PortableF16
        }
    }

    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            name: self.gpu.name.clone(),
            class: self.class(),
            tensor_cores: self.gpu.coop,
            timestamps: self.gpu.timestamps,
            bgra_storage: self.gpu.bgra_storage,
            shader_compiler: self.gpu.shader_compiler,
            adapter: AdapterEntry::new(&self.gpu.adapter.get_info(), self.gpu.identity),
            skipped: self.gpu.skipped.clone(),
        }
    }

    /// Why the device is lost (a driver reset or update, a GPU removed, on some drivers sleep and resume), None while
    /// it works. A lost device stays lost and every call on it fails: drop the streams, sessions and generators made on
    /// it, then the engine, and create a new engine. Native: asks the device without waiting, so a loss the driver
    /// reported shows here before another call fails on it. A device the host brought (`with_device`) reports its loss
    /// through the host's own callback instead.
    pub fn lost(&self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.gpu.lost_reason().is_none() {
            // wgpu raises its fatal error on a poll of a lost device, after the lost callback ran
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = self.gpu.device.poll(wgpu::PollType::Poll);
            }));
        }
        self.gpu.lost_reason()
    }

    /// What a stream of `model` with these options would cost on this device. The GPU times as a stream with the same
    /// options measured them here (`Stream::measure_costs`, `Stream::gpu_times`; with `tune_cache` remembered across
    /// runs), None when none has. The memory as such a stream measured it, else by building the stream's plans and
    /// slots and freeing them again: that runs nothing on the GPU but the autotune of a new size, and with the auto
    /// settings counts the first stage the warm-up times, the most a stream of these options reserves before it
    /// settles. Options the device cannot hold fail as opening the stream would.
    pub fn estimate(&self, model: &Model, session: &SessionOptions, stream: &StreamOptions) -> Result<Costs> {
        self.estimate_ladder(std::slice::from_ref(model), session, stream)
    }

    /// `estimate` for a stream of a ladder of models (`Stream::open_ladder`): the costs of the model it starts on, the
    /// one whose stage a warm-up with these options kept on this device, else the first. A ladder stream remembers
    /// what it measures under the model that runs, so `estimate` of that model alone gives the same times.
    pub fn estimate_ladder(&self, models: &[Model], session: &SessionOptions, stream: &StreamOptions) -> Result<Costs> {
        let m = Stream::ladder_start(self, models, session, stream)?;
        let key = crate::stream::cost_key(&models[m], session, stream);
        if let Some(known) = self.gpu.costs.borrow().get(&key).filter(|c| c.bytes > 0) {
            return Ok(*known);
        }
        // a device that cannot hold the first stage's network opens on a later model
        let report = Stream::open_ladder(self, models, session, stream)?.report();
        let key = crate::stream::cost_key(&models[report.model_index], session, stream);
        let known = self.gpu.costs.borrow().get(&key).copied().unwrap_or_default();
        Ok(Costs { bytes: report.costs.bytes, ..known })
    }

    /// The kernels compiled so far (`Gpu::compiled_kernels`): what a host records to `precompile` next time.
    pub fn compiled_kernels(&self) -> Vec<&'static str> {
        self.gpu.compiled_kernels()
    }

    /// Compiles the named kernels not compiled yet, unknown names skipped (`Gpu::precompile`); returns how many.
    pub fn precompile(&self, names: &[&str]) -> usize {
        self.gpu.precompile(names)
    }

    /// The WGSL and entry point of a kernel as this device compiles it (`Gpu::kernel_wgsl`).
    pub fn kernel_wgsl(&self, name: &str) -> Option<(String, &'static str)> {
        self.gpu.kernel_wgsl(name)
    }

    pub fn report(&self) -> EngineReport {
        EngineReport {
            device: self.info(),
            kernels_compiled: self.gpu.p.borrow().len(),
            tune_entries: self.gpu.tune.borrow().len(),
            tensor_bytes: self.gpu.alloc_bytes.get(),
            memory: self.gpu.memory.report(),
        }
    }
}
