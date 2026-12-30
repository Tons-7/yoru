//! Adapter selection and device creation: features, limits, the f16 / f32 decision; or a device the host already has.

use super::memory::{Kind, Memory};
use crate::{parse_tune, EngineOptions, Gpu, Precision};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use wgpu::util::DeviceExt;

/// The adapters the engine can run on, in the order `EngineOptions::adapter = "#N"` indexes them (native).
#[cfg(not(target_arch = "wasm32"))]
pub fn list_adapters(backends: Option<wgpu::Backends>) -> Vec<wgpu::AdapterInfo> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    if let Some(b) = backends {
        desc.backends = b;
    }
    let b = desc.backends;
    pollster::block_on(wgpu::Instance::new(desc).enumerate_adapters(b)).iter().map(|a| a.get_info()).collect()
}

/// What names a GPU across APIs and processes: the LUID (Windows: DXGI's, and Vulkan's `deviceLUID`) and Vulkan's
/// `deviceUUID`, which CUDA and other Vulkan devices report for the same GPU too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// `HighPart` in the upper 32 bits, `LowPart` in the lower.
    pub luid: Option<u64>,
    pub uuid: Option<[u8; 16]>,
}

pub(crate) fn identity(_: &wgpu::Adapter) -> Identity {
    Identity::default()
}

/// An adapter as a host lists and picks it: `adapter_order`, and `DeviceInfo::adapter` for the one in use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdapterEntry {
    /// What `EngineOptions::adapter` takes to pick this GPU: `luid:` and 16 hex digits where the adapter has a LUID
    /// (Windows), else `uuid:` and 32 (Vulkan), else `vvvv:dddd`.
    pub selector: String,
    pub name: String,
    /// `vulkan`, `dx12`, `metal`, `gl` or `webgpu`.
    pub backend: String,
    /// `discrete`, `integrated`, `virtual`, `cpu` or `other`.
    pub device_type: String,
    pub vendor: u32,
    pub device: u32,
    pub luid: Option<String>,
    pub uuid: Option<String>,
}

impl AdapterEntry {
    pub(crate) fn new(info: &wgpu::AdapterInfo, id: Identity) -> AdapterEntry {
        let luid = id.luid.map(|l| format!("{l:016x}"));
        let uuid = id.uuid.map(|u| u.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let selector = match (&luid, &uuid) {
            (Some(l), _) => format!("luid:{l}"),
            (None, Some(u)) => format!("uuid:{u}"),
            _ => format!("{:04x}:{:04x}", info.vendor, info.device),
        };
        AdapterEntry {
            selector,
            name: info.name.clone(),
            backend: backend_name(info.backend).to_string(),
            device_type: match info.device_type {
                wgpu::DeviceType::DiscreteGpu => "discrete",
                wgpu::DeviceType::IntegratedGpu => "integrated",
                wgpu::DeviceType::VirtualGpu => "virtual",
                wgpu::DeviceType::Cpu => "cpu",
                wgpu::DeviceType::Other => "other",
            }
            .to_string(),
            vendor: info.vendor,
            device: info.device,
            luid,
            uuid,
        }
    }
}

fn backend_name(b: wgpu::Backend) -> &'static str {
    match b {
        wgpu::Backend::Vulkan => "vulkan",
        wgpu::Backend::Dx12 => "dx12",
        wgpu::Backend::Metal => "metal",
        wgpu::Backend::Gl => "gl",
        wgpu::Backend::BrowserWebGpu => "webgpu",
        wgpu::Backend::Noop => "noop",
    }
}

/// An adapter `Engine::new` tried before the one it runs on, and why it made no device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkippedAdapter {
    pub name: String,
    pub backend: String,
    pub reason: String,
}

fn is_default(sel: Option<&str>) -> bool {
    matches!(sel, None | Some("") | Some("high-performance") | Some("low-power"))
}

fn hex_bytes<const N: usize>(s: &str) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    if s.len() != 2 * N {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The adapters of `list` that `sel` names, in the order they are tried: one GPU through each backend that reaches
/// it, native APIs first.
pub(crate) fn pick_adapters(list: Vec<wgpu::Adapter>, sel: &str) -> Result<Vec<wgpu::Adapter>> {
    let names: Vec<String> = list
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let n = a.get_info();
            format!("#{i} {} ({:?}, {:04x}:{:04x})", n.name, n.backend, n.vendor, n.device)
        })
        .collect();
    let ids = sel
        .split_once(':')
        .and_then(|(v, d)| Some((u32::from_str_radix(v, 16).ok()?, u32::from_str_radix(d, 16).ok()?)));
    let lower = sel.to_lowercase();
    let mut picked: Vec<wgpu::Adapter> = if let Some(l) = lower.strip_prefix("luid:") {
        let luid =
            u64::from_str_radix(l, 16).map_err(|_| anyhow::anyhow!("adapter '{sel}': luid: takes 16 hex digits"))?;
        list.into_iter().filter(|a| identity(a).luid == Some(luid)).collect()
    } else if let Some(u) = lower.strip_prefix("uuid:") {
        let uuid = hex_bytes::<16>(u).ok_or_else(|| anyhow::anyhow!("adapter '{sel}': uuid: takes 32 hex digits"))?;
        list.into_iter().filter(|a| identity(a).uuid == Some(uuid)).collect()
    } else if let Some(n) = sel.strip_prefix('#').and_then(|n| n.parse::<usize>().ok()) {
        list.into_iter().nth(n).into_iter().collect()
    } else if let Some((v, d)) = ids {
        list.into_iter()
            .filter(|a| {
                let n = a.get_info();
                n.vendor == v && n.device == d
            })
            .collect()
    } else {
        list.into_iter().filter(|a| a.get_info().name.to_lowercase().contains(&lower)).collect()
    };
    anyhow::ensure!(!picked.is_empty(), "no adapter matches '{sel}'; available: {}", names.join(", "));
    picked.sort_by_key(|a| {
        let info = a.get_info();
        preference(info.device_type, info.backend, false)
    });
    Ok(picked)
}

/// The adapters `Engine::new` would try for `opts`, in the order it tries them, each next one only when the one
/// before makes no device: with no `adapter` (or `high-performance` / `low-power`) the platform's pick first and then
/// every other adapter of the allowed backends, the discrete GPU before the integrated one, a native API before GL,
/// the CPU's last; with a selector every adapter it names, native APIs first. What a host's GPU list shows: an
/// entry's `selector` picks it.
#[cfg(not(target_arch = "wasm32"))]
pub fn adapter_order(opts: &EngineOptions) -> Result<Vec<AdapterEntry>> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    if let Some(b) = opts.backend {
        desc.backends = b;
    }
    let backends = desc.backends;
    let instance = wgpu::Instance::new(desc);
    let all = pollster::block_on(instance.enumerate_adapters(backends));
    let order = if is_default(opts.adapter.as_deref()) {
        let first = pollster::block_on(instance.request_adapter(&request_options(opts))).ok();
        let first_info = first.as_ref().map(|a| a.get_info());
        first.into_iter().chain(fall_through(all, first_info.as_slice(), opts)).collect()
    } else {
        pick_adapters(all, opts.adapter.as_deref().unwrap_or_default())?
    };
    Ok(order.iter().map(|a| AdapterEntry::new(&a.get_info(), identity(a))).collect())
}

fn request_options(opts: &EngineOptions) -> wgpu::RequestAdapterOptions<'static, 'static> {
    wgpu::RequestAdapterOptions {
        power_preference: if opts.adapter.as_deref() == Some("low-power") {
            wgpu::PowerPreference::LowPower
        } else {
            wgpu::PowerPreference::HighPerformance
        },
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }
}

/// `all` but the adapters already tried, in the default order.
#[cfg(not(target_arch = "wasm32"))]
fn fall_through(mut all: Vec<wgpu::Adapter>, tried: &[wgpu::AdapterInfo], opts: &EngineOptions) -> Vec<wgpu::Adapter> {
    let low = opts.adapter.as_deref() == Some("low-power");
    all.retain(|a| !tried.contains(&a.get_info()));
    all.sort_by_key(|a| {
        let info = a.get_info();
        preference(info.device_type, info.backend, low)
    });
    all
}

/// Where an adapter stands in the default order: the discrete GPU first (the integrated one first for `low-power`),
/// a native API before GL, the CPU's last.
fn preference(device_type: wgpu::DeviceType, backend: wgpu::Backend, low_power: bool) -> (u8, u8) {
    let kind = match (device_type, low_power) {
        (wgpu::DeviceType::DiscreteGpu, false) | (wgpu::DeviceType::IntegratedGpu, true) => 0,
        (wgpu::DeviceType::IntegratedGpu, false) | (wgpu::DeviceType::DiscreteGpu, true) => 1,
        (wgpu::DeviceType::VirtualGpu, _) | (wgpu::DeviceType::Other, _) => 2,
        (wgpu::DeviceType::Cpu, _) => 3,
    };
    (kind, u8::from(backend == wgpu::Backend::Gl))
}

struct Caps {
    f32_mode: bool,
    coop: bool,
    timestamps: bool,
    ts_inside: bool,
    bgra_storage: bool,
}

// the coop kernels need 16x16x16 f16 -> f32 tiles; Metal exposes only 8x8 and its compiler rejects ours
fn tile16(adapter: &wgpu::Adapter) -> bool {
    adapter.cooperative_matrix_properties().iter().any(|p| {
        p.m_size == 16
            && p.n_size == 16
            && p.k_size == 16
            && p.ab_type == wgpu::CooperativeScalarType::F16
            && p.cr_type == wgpu::CooperativeScalarType::F32
    })
}

const NVIDIA: u32 = 0x10de;

// HACK: the coop kernels are validated on NVIDIA only; another vendor lost the device in them. FH_COOP_ANY=1 overrides
fn coop_known_to_run(vendor: u32, any: bool) -> bool {
    vendor == NVIDIA || any
}

fn caps_of(adapter: &wgpu::Adapter, features: wgpu::Features, opts: &EngineOptions) -> Result<Caps> {
    let has_f16 = features.contains(wgpu::Features::SHADER_F16);
    anyhow::ensure!(
        has_f16 || opts.precision != Precision::F16,
        "precision F16 requested but the device lacks shader-f16"
    );
    let f32_mode = opts.precision == Precision::F32 || !has_f16;
    // the cooperative-matrix kernels are f16 throughout
    let coop = features.contains(wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX)
        && tile16(adapter)
        && opts.tensor_cores
        && coop_known_to_run(adapter.get_info().vendor, std::env::var_os("FH_COOP_ANY").is_some())
        && !f32_mode;
    let timestamps = features.contains(wgpu::Features::TIMESTAMP_QUERY);
    let ts_inside = timestamps && features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let bgra_storage = features.contains(wgpu::Features::BGRA8UNORM_STORAGE);
    Ok(Caps { f32_mode, coop, timestamps, ts_inside, bgra_storage })
}

impl Gpu {
    /// CLI / developer entry: `EngineOptions::from_env()` and the capability report on stdout
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> Result<Gpu> {
        pollster::block_on(Gpu::new_async(&EngineOptions::from_env(), true))
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_with(opts: &EngineOptions) -> Result<Gpu> {
        pollster::block_on(Gpu::new_async(opts, false))
    }
    pub async fn new_async(opts: &EngineOptions, verbose: bool) -> Result<Gpu> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        if let Some(b) = opts.backend {
            desc.backends = b;
        }
        // WGPU_DX12_COMPILER in the environment is a developer override and wins over the option
        #[cfg(windows)]
        if matches!(desc.backend_options.dx12.shader_compiler, wgpu::Dx12Compiler::Auto) {
            desc.backend_options.dx12.shader_compiler = super::dxc::choose(opts.dxc_path.as_deref());
        }
        let backends = desc.backends;
        let instance = wgpu::Instance::new(desc);
        let default = is_default(opts.adapter.as_deref());
        let mut next: VecDeque<wgpu::Adapter> = match opts.adapter.as_deref() {
            Some(sel) if !default => pick_adapters(instance.enumerate_adapters(backends).await, sel)?.into(),
            _ => instance.request_adapter(&request_options(opts)).await.into_iter().collect(),
        };
        // the default pick can be an adapter whose driver makes no device (a GPU's GL beside a Vulkan without it): the
        // next one in the default order that does, whichever backend reaches it
        #[cfg(not(target_arch = "wasm32"))]
        let mut fall_back = default;
        let mut skipped: Vec<(wgpu::AdapterInfo, String)> = Vec::new();
        let (adapter, (device, queue, caps)) = loop {
            let Some(adapter) = next.pop_front() else {
                #[cfg(not(target_arch = "wasm32"))]
                if std::mem::take(&mut fall_back) {
                    let tried: Vec<wgpu::AdapterInfo> = skipped.iter().map(|(info, _)| info.clone()).collect();
                    next.extend(fall_through(instance.enumerate_adapters(backends).await, &tried, opts));
                    continue;
                }
                anyhow::ensure!(!skipped.is_empty(), "no wgpu adapter");
                let why: Vec<String> =
                    skipped.iter().map(|(i, e)| format!("{} ({:?}): {e}", i.name, i.backend)).collect();
                anyhow::bail!("no adapter makes a device: {}", why.join("; "));
            };
            match Gpu::open(&adapter, opts, verbose).await {
                Ok(opened) => break (adapter, opened),
                Err(e) => skipped.push((adapter.get_info(), format!("{e:#}"))),
            }
        };
        let mut gpu = Gpu::assemble(instance, adapter, device, queue, opts, caps);
        let lost = gpu.lost.clone();
        gpu.device.set_device_lost_callback(move |reason, message| {
            *lost.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{reason:?}: {message}"));
        });
        gpu.skipped = skipped
            .into_iter()
            .map(|(i, reason)| SkippedAdapter { name: i.name, backend: backend_name(i.backend).to_string(), reason })
            .collect();
        if verbose {
            if let Some(c) = gpu.shader_compiler {
                println!("  dx12 shader compiler: {c:?}");
            }
        }
        Ok(gpu)
    }

    /// A device on `adapter` with the features and limits `opts` and the adapter call for, and the capabilities.
    async fn open(
        adapter: &wgpu::Adapter,
        opts: &EngineOptions,
        verbose: bool,
    ) -> Result<(wgpu::Device, wgpu::Queue, Caps)> {
        let info = adapter.get_info();
        let f = adapter.features();
        let alim = adapter.limits();
        let caps = caps_of(adapter, f, opts)?;
        let mut feats = if caps.f32_mode { wgpu::Features::empty() } else { wgpu::Features::SHADER_F16 };
        if caps.timestamps {
            feats |= wgpu::Features::TIMESTAMP_QUERY;
        }
        if caps.ts_inside {
            feats |= wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        }
        if caps.bgra_storage {
            feats |= wgpu::Features::BGRA8UNORM_STORAGE;
        }
        if caps.coop {
            feats |= wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX;
        }
        // rgb10a2unorm outputs are storage textures only where the adapter says so (`Frames`)
        if f.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
            feats |= wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        }
        if verbose {
            println!("  caps: SUBGROUP={} COOP_MATRIX(tensor cores)={} SHADER_F16={} TIMESTAMPS={} (inside encoders {}) wg_storage={}B",
                     f.contains(wgpu::Features::SUBGROUP), f.contains(wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX), f.contains(wgpu::Features::SHADER_F16),
                     caps.timestamps, caps.ts_inside, alim.max_compute_workgroup_storage_size);
            println!("  backend={:?} driver='{}' driver_info='{}'", info.backend, info.driver, info.driver_info);
            let cmp = adapter.cooperative_matrix_properties();
            println!("  cooperative_matrix configs exposed: {}", cmp.len());
            for p in cmp.iter().take(6) {
                println!("    {:?}", p);
            }
        }
        // fused4 stages ~23 KB in shared memory; the portable kernels fit WebGPU's 16 KB, so 32 KB only where available
        let wg_storage = alim.max_compute_workgroup_storage_size.clamp(16384, 32768);
        // WebGPU's minimum sizes (8192 px a texture side, 128 MiB a binding) are passed by an 8K frame's planes and by
        // a network at a 4K frame's own size
        let required_limits = wgpu::Limits {
            max_compute_workgroup_storage_size: wg_storage,
            max_texture_dimension_2d: alim.max_texture_dimension_2d,
            max_storage_buffer_binding_size: alim.max_storage_buffer_binding_size,
            max_buffer_size: alim.max_buffer_size,
            ..wgpu::Limits::default()
        };
        let desc = wgpu::DeviceDescriptor {
            label: Some("flyhigh"),
            required_features: feats,
            required_limits,
            // the smallest blocks wgpu allows: larger ones stay reserved, mostly empty, once the build's tensors are gone
            memory_hints: if opts.compact_memory {
                wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: 4 << 20..4 << 20 }
            } else {
                wgpu::MemoryHints::Performance
            },
            experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
            trace: wgpu::Trace::Off,
            default_queue: Default::default(),
        };
        let (device, queue) =
            adapter.request_device(&desc).await.map_err(|e| anyhow::anyhow!("no wgpu device: {e:?}"))?;
        Ok((device, queue, caps))
    }

    /// The engine on a device the host already has (a game's or a player's wgpu device): the kernels use what the
    /// device was created with (shader-f16, else the f32 path; cooperative matrices and timestamp queries when
    /// enabled) and never reconfigure it. `instance` and `adapter` are the ones the device came from.
    pub fn from_device(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        opts: &EngineOptions,
    ) -> Result<Gpu> {
        let caps = caps_of(&adapter, device.features(), opts)?;
        Ok(Gpu::assemble(instance, adapter, device, queue, opts, caps))
    }

    /// A frame of `w` x `h` with the network at `iw` x `ih` fits the device under `net`: its textures, and the buffers
    /// at the frame's size (the frames as tensors, static protection's counters, FH_Pin's statistics) within one
    /// binding and one buffer.
    pub(crate) fn check_frame(&self, (w, h): (u32, u32), (iw, ih): (u32, u32), net: &crate::NetOpts) -> Result<()> {
        let l = self.device.limits();
        let side = l.max_texture_dimension_2d;
        anyhow::ensure!(w.max(h) <= side, "frame {w}x{h}: this device's textures are at most {side} px a side");
        let pad = |n: u32| u64::from(n.div_ceil(32) * 32);
        let (wp, hp) = (pad(w), pad(h));
        let e = self.esize() as u64;
        // the fast render reads the sources' textures, unless the network runs at the frame's own size
        let tensors = !net.fast_render || (pad(iw), pad(ih)) == (wp, hp);
        let planes = match (net.fast_render, net.static_half && !net.protection_mask) {
            (false, _) => 3 * wp * hp,
            (true, false) => 2 * wp * hp,
            (true, true) => wp * hp / 2,
        };
        let largest = [
            tensors.then_some(3 * wp * hp * e),
            net.protects().then_some((planes + wp.div_ceil(8) * hp.div_ceil(8)) * e),
            (net.fast_render && net.pin).then_some(4 * wp * hp),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0);
        let most = l.max_storage_buffer_binding_size.min(l.max_buffer_size);
        anyhow::ensure!(
            largest <= most,
            "frame {w}x{h}: a buffer of {largest} bytes at the frame's size, this device binds at most {most}"
        );
        crate::hdr::check(self, net)
    }

    /// `build` with the device's validation and out-of-memory errors returned instead of raised: a plan beyond what
    /// the device holds. The browser cannot wait for them here; there the device raises them.
    pub(crate) fn checked<T>(&self, build: impl FnOnce() -> Result<T>) -> Result<T> {
        #[cfg(not(target_arch = "wasm32"))]
        let (oom, validation) = (
            self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
            self.device.push_error_scope(wgpu::ErrorFilter::Validation),
        );
        let built = build();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let validation = pollster::block_on(validation.pop());
            if let Some(e) = validation.or(pollster::block_on(oom.pop())) {
                let why = match &e {
                    wgpu::Error::Validation { description, .. } | wgpu::Error::Internal { description, .. } => {
                        description.trim().to_string()
                    }
                    wgpu::Error::OutOfMemory { .. } => e.to_string(),
                };
                anyhow::bail!("the device cannot hold this plan: {why}");
            }
        }
        built
    }

    fn assemble(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        opts: &EngineOptions,
        caps: Caps,
    ) -> Gpu {
        let info = adapter.get_info();
        let name = format!("{:?} {} ({:?})", info.backend, info.name, info.device_type);
        let identity = identity(&adapter);
        #[cfg(windows)]
        let shader_compiler = (info.backend == wgpu::Backend::Dx12).then(super::dxc::loaded);
        #[cfg(not(windows))]
        let shader_compiler = None;
        let memory = Memory::default();
        let zero = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_zero"),
            contents: bytemuck::cast_slice(&[0f32; 256]),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        });
        // a PReLU slope of 1 makes the fused epilogue the identity, so no-activation convs use the same fast kernel
        let ones_bytes: Vec<u8> = if caps.f32_mode {
            bytemuck::cast_slice(&vec![1f32; 1024]).to_vec()
        } else {
            bytemuck::cast_slice(&vec![half::f16::from_f32(1.0).to_bits(); 1024]).to_vec()
        };
        let ones = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_ones"),
            contents: &ones_bytes,
            usage: wgpu::BufferUsages::STORAGE,
        });
        let tune_file = opts.tune_cache.as_ref().map(|d| {
            let drv: u32 = format!("{} {}", info.driver, info.driver_info)
                .bytes()
                .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            d.join(format!(
                "tune-{:04x}-{:04x}-{:08x}-{}-{}-{}.txt",
                info.vendor,
                info.device,
                drv,
                if caps.f32_mode { "f32" } else { "f16" },
                if caps.coop { "tc" } else { "portable" },
                env!("CARGO_PKG_VERSION")
            ))
        });
        let tune0 = tune_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| parse_tune(&t))
            .unwrap_or_default();
        let costs = tune_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(costs_file(f)).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Gpu {
            f32_mode: caps.f32_mode,
            instance,
            adapter,
            device,
            queue,
            p: std::cell::RefCell::new(HashMap::new()),
            zero: Rc::new(memory.buffer(Kind::InitializedBuffers, zero)),
            ones: Rc::new(memory.buffer(Kind::InitializedBuffers, ones)),
            memory,
            name,
            coop: caps.coop,
            sub32: info.subgroup_min_size == 32 && info.subgroup_max_size == 32,
            autotune: opts.autotune,
            tune: std::cell::RefCell::new(tune0),
            tune_file,
            live: Default::default(),
            bgra_storage: caps.bgra_storage,
            timestamps: caps.timestamps,
            ts_inside: caps.ts_inside,
            timing: Default::default(),
            shader_compiler,
            arena: std::cell::RefCell::new(None),
            workspace: std::cell::RefCell::new(None),
            arena_ids: std::cell::RefCell::new(HashMap::new()),
            fresh_bytes: Default::default(),
            reused: Default::default(),
            scratch: std::cell::RefCell::new(Vec::new()),
            slab: Default::default(),
            in_build: Default::default(),
            alloc_bytes: std::cell::Cell::new(0),
            kept_stages: Default::default(),
            identity,
            skipped: Vec::new(),
            lost: Default::default(),
            costs: std::cell::RefCell::new(costs),
        }
    }

    /// What a stream measured (`Stream::measure_costs`, `Stream::gpu_times`) under its options' key, for
    /// `Engine::estimate`; `persist` writes it beside the autotune results too.
    pub(crate) fn remember_costs(&self, key: &str, costs: crate::Costs, persist: bool) {
        self.costs.borrow_mut().insert(key.to_string(), costs);
        if let (true, Some(f)) = (persist, &self.tune_file) {
            if let Ok(text) = serde_json::to_string(&*self.costs.borrow()) {
                let _ = std::fs::write(costs_file(f), text);
            }
        }
    }
}

/// The costs file beside an autotune file: the same GPU, driver, precision, kernel set and engine version.
fn costs_file(tune: &std::path::Path) -> std::path::PathBuf {
    let name = tune.file_name().map(|n| n.to_string_lossy().replacen("tune-", "costs-", 1)).unwrap_or_default();
    tune.with_file_name(name.replace(".txt", ".json"))
}

#[cfg(test)]
mod tests {
    use super::coop_known_to_run;

    #[test]
    fn the_default_falls_through_to_a_native_api_and_the_cpu_last() {
        use super::preference;
        use wgpu::{Backend, DeviceType};
        let mut all = [
            (DeviceType::Cpu, Backend::Vulkan),
            (DeviceType::DiscreteGpu, Backend::Gl),
            (DeviceType::IntegratedGpu, Backend::Vulkan),
            (DeviceType::DiscreteGpu, Backend::Vulkan),
        ];
        all.sort_by_key(|&(t, b)| preference(t, b, false));
        assert_eq!(all[0], (DeviceType::DiscreteGpu, Backend::Vulkan));
        assert_eq!(all[1], (DeviceType::DiscreteGpu, Backend::Gl), "the same GPU through GL before another GPU");
        assert_eq!(all[3], (DeviceType::Cpu, Backend::Vulkan));
        all.sort_by_key(|&(t, b)| preference(t, b, true));
        assert_eq!(all[0], (DeviceType::IntegratedGpu, Backend::Vulkan), "low-power: the integrated one first");
    }

    #[test]
    fn an_adapter_is_picked_by_its_luid_else_its_uuid_else_its_ids() {
        use super::{hex_bytes, AdapterEntry, Identity};
        let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        (info.vendor, info.device) = (0x10de, 0x2684);
        let uuid = [0xab; 16];
        let entry = |luid, uuid| AdapterEntry::new(&info, Identity { luid, uuid }).selector;
        assert_eq!(entry(Some(0x1_0000_00a2), Some(uuid)), "luid:00000001000000a2", "HighPart, then LowPart");
        assert_eq!(entry(None, Some(uuid)), format!("uuid:{}", "ab".repeat(16)));
        assert_eq!(entry(None, None), "10de:2684");
        assert_eq!(hex_bytes::<2>("0aff"), Some([0x0a, 0xff]));
        assert_eq!(hex_bytes::<2>("0af"), None);
    }

    #[test]
    fn cooperative_matrix_kernels_are_for_the_vendor_they_ran_on() {
        assert!(coop_known_to_run(0x10de, false));
        assert!(!coop_known_to_run(0x1002, false) && !coop_known_to_run(0x8086, false));
        assert!(coop_known_to_run(0x1002, true));
    }
}
