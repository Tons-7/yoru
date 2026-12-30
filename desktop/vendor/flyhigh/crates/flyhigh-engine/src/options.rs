//! Engine-wide options (`EngineOptions`, `Precision`), per-network options (`NetOpts`) and their defaults; the option
//! declarations' reference (`OptionInfo`, `groups`) behind `#[derive(Options)]` (ARCHITECTURE.md).

use crate::Blob;
pub use flyhigh_options::Options;
use std::fmt;

/// One option as the reference shows it (`#[derive(Options)]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionInfo {
    pub name: &'static str,
    /// The default, as text.
    pub default: String,
    /// The range or the choices; empty when the type says it all.
    pub values: &'static str,
    /// The field of the C struct.
    pub c: &'static str,
    pub doc: &'static str,
}

/// A layer's options: the group, its introduction and its options with the defaults filled in.
pub struct OptionGroup {
    pub name: &'static str,
    pub doc: &'static str,
    pub options: Vec<OptionInfo>,
}

/// Every group in layer order, with the defaults a host gets when it passes nothing (the session at 1920 x 1080).
pub fn groups() -> Vec<OptionGroup> {
    use crate::{pacer::PacerOptions, stream::StreamOptions, warp::WarpOptions, SessionOptions};
    vec![
        OptionGroup {
            name: EngineOptions::GROUP,
            doc: EngineOptions::GROUP_DOC,
            options: EngineOptions::default().describe(),
        },
        OptionGroup {
            name: SessionOptions::GROUP,
            doc: SessionOptions::GROUP_DOC,
            options: SessionOptions::new(1920, 1080).describe(),
        },
        OptionGroup {
            name: StreamOptions::GROUP,
            doc: StreamOptions::GROUP_DOC,
            options: StreamOptions::default().describe(),
        },
        OptionGroup {
            name: WarpOptions::GROUP,
            doc: WarpOptions::GROUP_DOC,
            options: WarpOptions::default().describe(),
        },
        OptionGroup {
            name: PacerOptions::GROUP,
            doc: PacerOptions::GROUP_DOC,
            options: PacerOptions::default().describe(),
        },
    ]
}

/// A default's `Debug` text as the reference shows it: `None` is off, `Some(x)` is x, booleans are on and off, a
/// struct loses its name and braces (`Some(SceneCut { threshold: 0.08 })` reads "threshold 0.08"), a whole number
/// drops its `.0`.
pub fn default_text(debug: &str) -> String {
    let s = debug.trim();
    match s {
        "None" | "false" => return "off".into(),
        "true" => return "on".into(),
        _ => {}
    }
    let s = s.strip_prefix("Some(").and_then(|r| r.strip_suffix(')')).unwrap_or(s);
    if let Some(whole) = s.strip_suffix(".0").filter(|n| n.parse::<i64>().is_ok()) {
        return whole.to_string();
    }
    match s.find(" { ") {
        Some(i) => s[i + 3..].trim_end_matches(" }").replace(": ", " "),
        None => s.to_string(),
    }
}

/// An option outside its range: which field and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsError {
    pub field: &'static str,
    pub reason: String,
}

impl fmt::Display for OptionsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "option {}: {}", self.field, self.reason)
    }
}

impl std::error::Error for OptionsError {}

/// Fixed when the engine (the device) is created; the sessions and streams on it inherit them. A host that passes
/// nothing gets the platform's best backend and adapter, the f16 kernels, the tensor-core kernels on an NVIDIA GPU
/// over Vulkan and an autotune at the first build of every frame size. In the browser only `precision`,
/// `tensor_cores` and `autotune` apply: the browser picks the backend and the adapter. `from_env` adds the developer
/// overrides (`FH_*`, docs/development.md) the CLI tools honour; library hosts pass the options explicitly.
#[derive(Clone, Debug, Options)]
pub struct EngineOptions {
    /// wgpu backend. Automatic picks the platform's best (Vulkan on Windows and Linux, Metal on macOS, WebGPU in the
    /// browser). Force DX12 when presenting through DirectComposition or sharing D3D12 resources; it needs the DXC DLLs
    /// beside the library (`dxc_path`, docs/platforms.md).
    #[option(
        default = "automatic",
        values = "automatic, Vulkan, DX12, Metal, OpenGL",
        c = "backend (0 automatic, 1 Vulkan, 2 DX12, 3 Metal, 4 OpenGL)"
    )]
    pub backend: Option<wgpu::Backends>,
    /// Use the cooperative-matrix kernels on the GPUs they are known to run on: NVIDIA over Vulkan. A GPU of another
    /// vendor gets the portable kernels even when its driver exposes cooperative matrices. Off = the portable
    /// kernels everywhere, the same ones the browser runs.
    #[option(values = "on, off", c = "tensor_cores (0, 1)")]
    pub tensor_cores: bool,
    /// When a session is built, time every applicable conv kernel per layer shape and keep the fastest: slower builds
    /// of a new frame size, faster frames after. Off = the fixed kernel routing. Native only; the browser tunes
    /// explicitly.
    #[option(values = "on, off", c = "autotune (0, 1)")]
    pub autotune: bool,
    /// Which GPU. `low-power` for the integrated one, `#N` for an index in `list_adapters()`, `vvvv:dddd` for a PCI
    /// vendor and device in hex, `luid:` and 16 hex digits for a LUID (Windows: the GPU of a host's D3D11 device,
    /// `HighPart` then `LowPart`), `uuid:` and 32 for a Vulkan `deviceUUID`, any other text for a case-insensitive part
    /// of the adapter name (`4060`, `radeon`). A selector that names one GPU through several backends tries them in
    /// `adapter_order()`'s order. An unknown selector fails with the list of adapters. Native only.
    #[option(
        default = "the high-performance GPU",
        values = "low-power, #N, vvvv:dddd, luid:..., uuid:..., part of the name",
        c = "adapter (NULL = default)"
    )]
    pub adapter: Option<String>,
    /// Tensor precision. Automatic uses f16 where the GPU has shader-f16 and the f32 path elsewhere (GPUs without f16
    /// arithmetic, WebGPU without the feature), so the engine runs there instead of failing. f32 moves twice the bytes
    /// and is slightly slower; the pictures match within rounding. Tensor cores need f16.
    #[option(default = "automatic", values = "automatic, f16, f32", c = "precision (0, 1, 2)")]
    pub precision: Precision,
    /// Where the autotune results persist, one file per GPU, driver, precision, kernel set and engine version. The
    /// first build on a GPU times the kernels, later starts reuse the choices. None = in memory for this process only.
    /// Native only.
    #[option(default = "none (in memory)", values = "a directory", c = "tune_cache (NULL = none)")]
    pub tune_cache: Option<std::path::PathBuf>,
    /// Small blocks from the GPU memory allocator. With large blocks (off) the allocator keeps far more memory reserved
    /// than the engine uses and never hands it back. Matters when a game fills the video memory: the driver starts
    /// moving memory and both stutter.
    #[option(values = "on, off", c = "compact_memory (0, 1)")]
    pub compact_memory: bool,
    /// Windows, DX12 only: the directory (or the file) of `dxcompiler.dll`, with `dxil.dll` beside it. By default the
    /// engine looks beside its own module (the executable, or flyhigh.dll), then wgpu looks on the DLL search path, and
    /// without the DLL the kernels go through FXC: the set compiles far slower and has no shader-f16, so the f32
    /// kernels run. `DeviceInfo::shader_compiler` says which one loaded.
    #[option(
        default = "beside the library",
        values = "a directory, or dxcompiler.dll itself",
        c = "dxc_path (NULL = default)"
    )]
    pub dxc_path: Option<std::path::PathBuf>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Precision {
    #[default]
    Auto,
    F16,
    F32,
}
impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            backend: None,
            tensor_cores: true,
            autotune: true,
            adapter: None,
            precision: Precision::Auto,
            tune_cache: None,
            compact_memory: true,
            dxc_path: None,
        }
    }
}
impl EngineOptions {
    pub fn from_env() -> EngineOptions {
        let backend = match std::env::var("FH_BACKEND").ok().as_deref() {
            Some("vulkan") => Some(wgpu::Backends::VULKAN),
            Some("dx12") => Some(wgpu::Backends::DX12),
            Some("metal") => Some(wgpu::Backends::METAL),
            Some("gl") => Some(wgpu::Backends::GL),
            _ => None,
        };
        let mut o = EngineOptions { backend, ..EngineOptions::default() };
        if std::env::var_os("FH_NO_COOP").is_some() {
            o.tensor_cores = false;
        }
        if std::env::var_os("FH_NO_AUTOTUNE").is_some() {
            o.autotune = false;
        }
        o.adapter = std::env::var("FH_ADAPTER").ok().filter(|s| !s.is_empty());
        o.tune_cache = std::env::var_os("FH_TUNE_CACHE").map(std::path::PathBuf::from);
        o.dxc_path = std::env::var_os("FH_DXC_PATH").map(std::path::PathBuf::from);
        if std::env::var_os("FH_MEM_PERF").is_some() {
            o.compact_memory = false;
        }
        o.precision = match std::env::var("FH_PRECISION").ok().as_deref() {
            Some("f32") => Precision::F32,
            Some("f16") => Precision::F16,
            _ => Precision::Auto,
        };
        o
    }
}

/// Per-session network options (part of the static plans, so they are fixed when a session is built).
#[derive(Clone, Copy, Debug)]
pub struct NetOpts {
    /// periodic-structure repair of the pair flow (GMHS, gmhs.rs): 0 off, 1 safe, 2 aggressive (drawn content)
    pub repair: u32,
    /// keep the GMHS cost maps alive after the pair stage (cadence smoothing reads them; needs repair > 0)
    pub keep_maps: bool,
    /// bicubic source sampling in the render kernel (false = bilinear)
    pub cubic: bool,
    /// static protection: pixels that stayed the same for the last `static_frames` source pairs (a HUD, burnt-in
    /// subtitles, a logo) are taken from the sources instead of the network (keep_static.wgsl). A generator's pair
    /// sessions share the counters, so they see every pair once, in order.
    pub keep_static: bool,
    /// static protection: consecutive unchanged source pairs before a pixel is protected (1..255)
    pub static_frames: u32,
    /// static protection: largest per-channel change (0..255 levels) still counted as unchanged
    pub static_tolerance: u32,
    /// fast render (texture path): the in-between is sampled from the source textures with hardware bilinear filtering
    /// straight into the output texture (render_tex.wgsl); false = the exact bicubic render of the model. Honoured by
    /// `SessionExt` only.
    pub fast_render: bool,
    /// the host's protection mask (`SessionExt::write_mask`): the pixels it marks are taken from the sources like
    /// statically protected ones, with or without `keep_static`
    pub protection_mask: bool,
    /// decisive blend in the render: where the two warped frames disagree, one of them instead of their blend
    pub decisive: bool,
    /// the decisive blend's coherent pick (FH_V1, pick.wgsl): the source is chosen by the visibility vote over a
    /// region, feathered, instead of each pixel's own vote; without `decisive` it does nothing
    pub coherent: bool,
    /// FH_Contrail (`SessionOptions::contrail`), realtime only: a held frame of video reads as a stop.
    pub contrail: bool,
    /// a learned `contrail_plane` fades out on large moves while a Stream's camera warp is on (`Contrail::Mouse`)
    pub contrail_gate: bool,
    /// still test in the render: a pixel that stayed (a HUD over a moving world) keeps the still pixels
    pub still: bool,
    /// FH_Pin, the fast render's still test (`SessionOptions::pin`). Flat patches are left out: a thin fast object
    /// crossing a still flat background between the frames would be erased by the sources' mean.
    pub pin: bool,
    /// nearest-source regions after the render: where the warped frames disagree over a region, the nearer frame alone
    pub near: bool,
    /// pyramid levels of the pair stage (`model::graph::cascade`); 0 or 1 = the plain graph
    pub cascade: u32,
    /// fine iterations at each cascade level above the coarsest, coarse to fine
    pub cascade_iters: [u32; 3],
    /// the residual head of the t-dependent network (the graph's `use_refine` ops); off, a zero residual
    pub refine: bool,
    /// static protection on 2 x 2 cells of the frame (`StaticProtection::cell`), the fast render only
    pub static_half: bool,
    /// FH_Anchor, static protection's part for what the world shows through (anchor_edges.wgsl): with `keep_static` and
    /// the fast render
    pub anchor: bool,
    /// with `anchor`, its hold cell by cell (anchor_hold.wgsl), off by default: only a stage search that times it runs
    /// it unasked
    pub anchor_hold: bool,
    /// the model's fourth visibility class (in place): render flag bit 4
    pub vis4: bool,
    /// the frames' format and encoding (`SessionOptions::frames`)
    pub frames: crate::Frames,
    /// The stage between the network's maps and the fast render with `linear_t` (net/motion_fix.rs): bit 0
    /// FH_Crosswind (`SessionOptions::crosswind`), bit 1 FH_Vernier (`vernier`); 0 = none.
    pub motion_fix: u32,
}
/// The default of `SessionOptions::crosswind`: off; FH_CROSSWIND=1 turns it on.
pub fn crosswind_default() -> bool {
    std::env::var("FH_CROSSWIND").is_ok_and(|v| v.trim() == "1")
}
/// The default of `SessionOptions::vernier`: off; FH_VERNIER=1 turns it on.
pub fn vernier_default() -> bool {
    std::env::var("FH_VERNIER").is_ok_and(|v| v.trim() == "1")
}
/// The default of `SessionOptions::precise_motion`: off; FH_PRECISE=1 turns it on, FH_PRECISE=auto to auto.
pub fn precise_default() -> crate::PreciseMotion {
    match std::env::var("FH_PRECISE").as_deref().map(str::trim) {
        Ok("1") => crate::PreciseMotion::On,
        Ok("auto") => crate::PreciseMotion::Auto,
        _ => crate::PreciseMotion::Off,
    }
}
/// Whether precise motion applies to a frame: above 960 px on the long side, where the plain pair stage runs on 480
/// lines, below the frame; frames up to 960 px already run at their own size.
pub fn precise_applies(w: u32, h: u32) -> bool {
    w.max(h) > 960
}
/// The internal size of precise motion when the host gives none: the 800-line rung, 800 lines on the short side (aspect
/// kept, multiples of 32), never above the frame, so a frame of 800 lines or fewer keeps its own size. Half of it is
/// the level the motion is found on, so the search range stays that of the 400-line picture while the result is
/// refined on the 800-line one.
pub fn precise_internal(w: u32, h: u32) -> (u32, u32) {
    if !precise_applies(w, h) {
        return (w, h);
    }
    let s = (800.0 / w.min(h) as f64).min(1.0);
    let rw = (((w as f64 * s / 32.0).round() * 32.0) as u32).max(64);
    let rh = (((h as f64 * s / 32.0).round() * 32.0) as u32).max(64);
    (rw.min(w), rh.min(h))
}
/// The internal size of the full precise stage: the frame itself in multiples of 32, for frames above the 800-line rung
/// of `precise_internal`; None where precise motion already runs at the frame's size or does not apply.
pub fn precise_full_internal(w: u32, h: u32) -> Option<(u32, u32)> {
    let full = ((w / 32 * 32).max(64), (h / 32 * 32).max(64));
    (precise_applies(w, h) && full.1 > precise_internal(w, h).1).then_some(full)
}
/// The share of `precise_budget_ms` a source frame on the full precise stage must fit for a Stream to keep it: it
/// costs more than the 800-line stage and gains only on some sources, so only a GPU with room to spare runs it.
pub const PRECISE_FULL_BUDGET_SHARE: f64 = 0.5;
/// The full precise stage costs at least the 800-line stage's time and this share of it again for each further 800-line
/// network's area it covers: the network's part of a stage grows with its area, the fixed rest does not, and this is
/// below the network's part on the fastest GPUs, where the rest weighs most. Over its share of the budget by that, it
/// is not built.
pub const PRECISE_FULL_GROWTH: f64 = 0.2;
/// Fine iterations on the lifted level of precise motion. Three follow small moving objects closer than two, at a sixth
/// more GPU time for the pair; `PreciseMotion::Auto` steps down to two before it gives precise motion up.
pub const PRECISE_ITERATIONS: u32 = 3;
/// Pyramid levels and fine iterations of the pair stage: two levels with `iterations` on the lifted one for precise
/// motion, else the plain graph. `FH_CASCADE` (levels) and `FH_CASCADE_K` (fine iterations per level, coarse to fine,
/// comma separated) override both for comparisons.
pub fn cascade_for(precise: bool, iterations: u32) -> (u32, [u32; 3]) {
    match std::env::var_os("FH_CASCADE") {
        Some(_) => cascade_default(),
        None => (if precise { 2 } else { 0 }, [iterations.max(1); 3]),
    }
}
/// The comparison override of `cascade_for`.
pub fn cascade_default() -> (u32, [u32; 3]) {
    let levels = std::env::var("FH_CASCADE").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
    let given: Vec<u32> = std::env::var("FH_CASCADE_K")
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_default();
    let mut iters = [2; 3];
    for (i, slot) in iters.iter_mut().enumerate() {
        if let Some(&v) = given.get(i).or(given.last()) {
            *slot = v;
        }
    }
    (levels, iters)
}
/// The default of `SessionOptions::blend`: FH_V1; FH_BLEND=soft or decisive for comparisons.
pub fn blend_default() -> crate::Blend {
    match std::env::var("FH_BLEND").as_deref().map(str::trim) {
        Ok("soft") => crate::Blend::Soft,
        Ok("decisive") => crate::Blend::Decisive,
        _ => crate::Blend::FhV1,
    }
}
/// The default of `SessionOptions::contrail`: mouse; FH_CONTRAIL=off or on for comparisons.
pub fn contrail_default() -> crate::Contrail {
    match std::env::var("FH_CONTRAIL").as_deref().map(str::trim) {
        Ok("off") => crate::Contrail::Off,
        Ok("on") => crate::Contrail::On,
        _ => crate::Contrail::Mouse,
    }
}
/// The default of `SessionOptions::nearest_source`: off, FH_NEAR=1 turns it on. The regions help on flicks the network
/// cannot follow but cost quality on ordinary motion, so they stay off until a test separates the two.
pub fn near_default() -> bool {
    std::env::var("FH_NEAR").is_ok_and(|v| v.trim() == "1")
}
/// The still test for hosts on the exact render with static protection (Session, Stream realtime); FH_STILL=0 turns
/// it off for comparisons. The fast render, a render without static protection and the model's reference render
/// (`NetOpts::new`, the parity fixtures) have none.
pub fn still_default() -> bool {
    std::env::var("FH_STILL").map_or(true, |v| v.trim() != "0")
}
/// Whether static protection holds see-through overlays too (`NetOpts::anchor`): `StaticProtection::anchor`, which
/// FH_ANCHOR=0 turns off for comparisons.
pub fn anchor_default() -> bool {
    std::env::var("FH_ANCHOR").map_or(true, |v| v.trim() != "0")
}
/// FH_ANCHOR_HOLD, for comparisons: 0 leaves FH_Anchor's hold (anchor_hold.wgsl) out, 1 runs it whatever the options
/// say; unset, `StaticProtection::anchor` decides.
pub fn anchor_hold_override() -> Option<bool> {
    match std::env::var("FH_ANCHOR_HOLD").as_deref().map(str::trim) {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    }
}
/// Static plane positions a side of a cell of FH_Anchor's hold (anchor_hold.wgsl), for a frame of `hp` lines padded to
/// 32 and a plane of `scale` pixels a position: cells of about a pixel of a 1080-line frame, so that what the hold sees
/// follows the frame's size.
pub(crate) fn hold_cell(hp: u32, scale: u32) -> u32 {
    ((hp as f32 / 1080.0 / scale as f32).round() as u32).max(1)
}
/// Frame pixels a side of a cell of FH_Anchor's contours (anchor_edges.wgsl) in a frame of `h` lines: 2 of a 1080-line
/// frame, so their grid is about the same at any size.
pub(crate) fn anchor_cell(h: u32) -> f32 {
    (2.0 * h as f32 / 1080.0).max(1.0)
}
/// FH_Anchor's lengths are given for 1080 lines; in a frame of `h` lines they are this many times as long: its share of
/// 1080 lines, but no less than at 540, where the contours' cells reach a pixel and the picture's detail stops shrinking
/// with them (a window shown in a corner, a small preview).
pub(crate) fn anchor_scale(h: u32) -> f32 {
    (h as f32 / 1080.0).max(0.5)
}
/// The default of `SessionOptions::pin`: on; FH_PIN=0 turns it off for comparisons.
pub fn pin_default() -> bool {
    std::env::var("FH_PIN").map_or(true, |v| v.trim() != "0")
}
/// Default `static_tolerance`: below 4 levels a pixel counts as unchanged (lossless capture: exactly equal; video:
/// codec noise).
pub const DEFAULT_STATIC_TOLERANCE: u32 = 4;
/// Default `static_frames`: about 130 ms of a 60 fps source, long enough that an object passing over a background
/// does not qualify.
pub const DEFAULT_STATIC_FRAMES: u32 = 8;
/// Default `precise_budget_ms`: about a third of a 60 fps source interval for what a source frame costs at x2. A
/// mid-range GPU's precise stage at 1080p fits it with static protection; an entry-level one steps down to a smaller
/// network.
pub const DEFAULT_PRECISE_BUDGET_MS: f64 = 6.0;
/// The library-wide default repair level: off. On recorded games, video and drawn fences the periodic repair changed
/// next to nothing for about a tenth of the pair's GPU time; drawn content can still ask for 1 or 2.
pub const DEFAULT_REPAIR: u32 = 0;
impl NetOpts {
    /// defaults for a model: repair `DEFAULT_REPAIR`, no kept maps, the checkpoint's render sampler
    pub fn new(blob: &Blob) -> NetOpts {
        NetOpts {
            repair: DEFAULT_REPAIR,
            keep_maps: false,
            cubic: blob.render_cubic,
            keep_static: false,
            static_frames: DEFAULT_STATIC_FRAMES,
            static_tolerance: DEFAULT_STATIC_TOLERANCE,
            fast_render: false,
            protection_mask: false,
            decisive: false,
            coherent: false,
            contrail: false,
            contrail_gate: false,
            still: false,
            pin: false,
            near: false,
            cascade: cascade_for(false, PRECISE_ITERATIONS).0,
            cascade_iters: cascade_for(false, PRECISE_ITERATIONS).1,
            refine: true,
            static_half: false,
            anchor: anchor_default(),
            anchor_hold: anchor_hold_override().unwrap_or(false),
            vis4: blob.vis4,
            frames: crate::Frames::default(),
            motion_fix: 0,
        }
    }
    /// The render's mode word (render.wgsl / render_tex.wgsl): bit 0 decisive blend, bit 1 still test, bit 2
    /// nearest-source regions (`ops::render`, the exact render only), bit 4 the fourth visibility class, bit 6 the
    /// decisive blend's coherent pick and bit 7 FH_Pin (render_tex.wgsl only). Bit 3 is the render's own: the age plane's
    /// tile map is bound; bit 5 the build's: the maps are the middle's (a head held there, the exact render); bit 8 the
    /// fast render's: the light-change statistics (photo_stats.wgsl) are bound.
    pub fn render_flags(&self) -> u32 {
        self.decisive as u32
            | (self.still as u32) << 1
            | (self.near as u32) << 2
            | (self.vis4 as u32) << 4
            | ((self.decisive && self.coherent) as u32) << 6
            | (self.pin as u32) << 7
    }
    /// Something protects pixels: the automatic detection, the host's mask or both (the age pass runs).
    pub fn protects(&self) -> bool {
        self.keep_static || self.protection_mask
    }
    /// FH_Anchor runs: its contours raise the ages of the fast render's automatic protection.
    pub fn anchors(&self) -> bool {
        self.anchor && self.keep_static && self.fast_render
    }
    /// The age at which a pixel is protected: `static_frames` with the automatic detection, else 2, which only the
    /// mask's 255 reaches while age 0 stays clear of the apply pass's two-pair ramp.
    pub fn protecting_age(&self) -> u32 {
        if self.keep_static {
            self.static_frames.clamp(1, 255)
        } else {
            2
        }
    }
}

/// The internal network size the runtime picks when the host gives none: the frame itself up to 960 px on the long
/// side, above that the 480-line rung, 480 lines on the short side (aspect kept, multiples of 8): a portrait frame is
/// the picture of a landscape one turned. The model is scale-specific.
pub fn default_internal(w: u32, h: u32) -> (u32, u32) {
    if w.max(h) <= 960 {
        return (w, h);
    }
    let s = (480.0 / w.min(h) as f64).min(1.0);
    let rw = (((w as f64 * s / 8.0).round() * 8.0) as u32).max(64);
    let rh = (((h as f64 * s / 8.0).round() * 8.0) as u32).max(64);
    (rw.min(w), rh.min(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_and_option_is_documented() {
        let groups = groups();
        assert_eq!(groups.iter().map(|g| g.name).collect::<Vec<_>>(), ["Engine", "Session", "Stream", "Warp", "Pacer"]);
        for g in &groups {
            assert!(!g.doc.is_empty(), "{} has no introduction", g.name);
            let mut seen = std::collections::HashSet::new();
            for o in &g.options {
                assert!(!o.doc.is_empty(), "{}.{} has no doc", g.name, o.name);
                assert!(!o.default.is_empty(), "{}.{} has no default text", g.name, o.name);
                assert!(!o.doc.contains('|') && !o.values.contains('|'), "{}.{} would break the table", g.name, o.name);
                assert!(seen.insert(o.name), "{}.{} twice", g.name, o.name);
            }
        }
        let session = &groups[1].options;
        assert_eq!(session.iter().find(|o| o.name == "k").map(|o| o.default.as_str()), Some("0 (auto)"));
        assert_eq!(
            session.iter().find(|o| o.name == "static_protection").map(|o| o.default.as_str()),
            Some("frames 8, tolerance 4, cell 1, anchor Auto")
        );
    }

    #[test]
    fn default_text_reads_like_the_reference() {
        assert_eq!(default_text("None"), "off");
        assert_eq!(default_text("true"), "on");
        assert_eq!(default_text("Some(SceneCut { threshold: 0.08 })"), "threshold 0.08");
        assert_eq!(default_text("Some(HeldFrames { mean: 0.0033, max: 0.06 })"), "mean 0.0033, max 0.06");
        assert_eq!(default_text("Auto"), "Auto");
        assert_eq!(default_text("0.97"), "0.97");
        assert_eq!(default_text("60.0"), "60");
    }
}
