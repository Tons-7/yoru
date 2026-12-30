//! HDR frames (`SessionOptions::frames`): the texel formats and encodings a host's frames may come in, the analysis
//! view every pass in levels reads instead of them, and the fast render's variants that write them back.
use crate::gpu::memory::{Charge, Kind};
use crate::ops::step::meta;
use crate::{workgroups_2d, Binding, Gpu, Step};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// The texels of the frames a host hands over and gets back (`Frames::format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameFormat {
    /// `rgba8unorm` (an imported input may be `bgra8unorm`): SDR frames
    #[serde(rename = "rgba8")]
    Rgba8,
    /// `rgba16float`: a Windows HDR desktop or game (scRGB), a browser's extended-range canvas
    #[serde(rename = "rgba16float")]
    Rgba16Float,
    /// `rgb10a2unorm`: HDR10 swap chains and video
    #[serde(rename = "rgb10a2")]
    Rgb10a2,
}

/// What a frame's values mean (`Frames::encoding`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    /// sRGB-coded BT.709, SDR white at 1.0; above 1.0 the curve goes on (an extended-range `rgba16float` canvas)
    Srgb,
    /// linear BT.709 (scRGB), SDR white at `sdr_white`
    Linear,
    /// PQ (SMPTE ST 2084) BT.2020, SDR white at `sdr_white` nits
    Pq,
}

/// The format and the encoding of a session's frames, in and out alike.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Frames {
    pub format: FrameFormat,
    pub encoding: Encoding,
    /// Where SDR white sits: for `Linear` the value (1.0 = 80 nits, scRGB's own; a Windows HDR desktop puts SDR at
    /// its SDR white level / 80), for `Pq` nits; 0 = 1.0 and 203 nits. `Srgb` has it at 1.0.
    pub sdr_white: f32,
    /// How far the content goes above SDR white, in times it, where the analysis view's roll-off ends; 0 = 16. 1: SDR
    /// content in an HDR format, treated exactly as SDR frames (the view is the picture, the render blends in sRGB
    /// codes); above 1 the render blends in PQ codes.
    pub headroom: f32,
}

impl Default for Frames {
    fn default() -> Self {
        Frames { format: FrameFormat::Rgba8, encoding: Encoding::Srgb, sdr_white: 0.0, headroom: 0.0 }
    }
}

impl Frames {
    /// Frames the engine reads through an analysis view and writes with the HDR render.
    pub fn hdr(&self) -> bool {
        self.format != FrameFormat::Rgba8
    }
    pub fn texture_format(&self) -> wgpu::TextureFormat {
        match self.format {
            FrameFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            FrameFormat::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
            FrameFormat::Rgb10a2 => wgpu::TextureFormat::Rgb10a2Unorm,
        }
    }
    pub fn bytes_per_pixel(&self) -> u32 {
        if self.format == FrameFormat::Rgba16Float {
            8
        } else {
            4
        }
    }
    fn white(&self) -> f32 {
        match (self.encoding, self.sdr_white > 0.0) {
            (Encoding::Srgb, _) => 1.0,
            (_, true) => self.sdr_white,
            (Encoding::Linear, false) => 1.0,
            (Encoding::Pq, false) => 203.0,
        }
    }
    fn head(&self) -> f32 {
        if self.headroom > 0.0 {
            self.headroom
        } else {
            16.0
        }
    }
    /// The reason these frames cannot be, if they cannot.
    pub fn check(&self) -> Result<(), String> {
        match (self.format, self.encoding) {
            (FrameFormat::Rgba8, Encoding::Srgb) => {}
            (FrameFormat::Rgba8, e) => return Err(format!("{e:?} frames need rgba16float or rgb10a2: 8 bits band")),
            (FrameFormat::Rgb10a2, Encoding::Linear) => {
                return Err("linear frames need rgba16float: 10 bits of linear light band in the shadows".into())
            }
            _ => {}
        }
        if !(self.sdr_white >= 0.0 && self.sdr_white.is_finite()) {
            return Err(format!("sdr_white {} is not 0 or a positive value", self.sdr_white));
        }
        if !(self.headroom == 0.0 || (self.headroom >= 1.0 && self.headroom.is_finite())) {
            return Err(format!("headroom {} is not 0 or 1 and above", self.headroom));
        }
        Ok(())
    }
}

/// What a session does with HDR frames (`SessionReport::frames`, `StreamReport::frames`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FramesReport {
    pub format: FrameFormat,
    pub encoding: Encoding,
    /// SDR white in the encoding's terms, the default resolved
    pub sdr_white: f32,
    /// the analysis view's headroom in times SDR white, the default resolved
    pub headroom: f32,
    /// each new frame is converted into the encoding the render blends in: PQ codes, or sRGB codes at headroom 1
    pub converted: bool,
    /// the analysis views and converted frames of the input slots so far
    pub bytes: u64,
}

/// What a session with these network options can do with its frames on `gpu`, or why not.
pub(crate) fn check(gpu: &Gpu, net: &crate::NetOpts) -> anyhow::Result<()> {
    let f = &net.frames;
    f.check().map_err(anyhow::Error::msg)?;
    if !f.hdr() {
        return Ok(());
    }
    anyhow::ensure!(net.fast_render, "HDR frames need fast_render: the exact render builds 8-bit pictures");
    anyhow::ensure!(net.repair < 2, "HDR frames take repair 0 or 1: repair 2's pan render writes 8-bit pictures");
    let format = f.texture_format();
    anyhow::ensure!(writes(gpu, format), "{format:?} frames: this device cannot write them from a compute shader");
    Ok(())
}

/// Whether the device writes `format` from a compute shader: wgpu's guarantee, or the adapter's own word where the
/// device has `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` (rgb10a2unorm: Vulkan, DX12, Metal on most GPUs).
pub(crate) fn writes(gpu: &Gpu, format: wgpu::TextureFormat) -> bool {
    let storage = |f: wgpu::TextureFormatFeatures| f.allowed_usages.contains(wgpu::TextureUsages::STORAGE_BINDING);
    let features = gpu.device.features();
    storage(format.guaranteed_format_features(features))
        || (features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
            && storage(gpu.adapter.get_texture_format_features(format)))
}

/// A host's texture as an input slot of a session with these frames.
pub(crate) fn check_input(f: &Frames, format: wgpu::TextureFormat) -> anyhow::Result<()> {
    if f.format == FrameFormat::Rgba8 {
        anyhow::ensure!(
            matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm),
            "input texture format {format:?}: rgba8unorm or bgra8unorm"
        );
        return Ok(());
    }
    let want = f.texture_format();
    anyhow::ensure!(format == want, "input texture format {format:?}: the session's frames are {want:?}");
    Ok(())
}

/// A host's texture as an output slot of a session with these frames.
pub(crate) fn check_output(f: &Frames, format: wgpu::TextureFormat) -> anyhow::Result<()> {
    let want = f.texture_format();
    let name = match f.format {
        FrameFormat::Rgba8 => "rgba8unorm",
        FrameFormat::Rgba16Float => "rgba16float",
        FrameFormat::Rgb10a2 => "rgb10a2unorm",
    };
    anyhow::ensure!(format == want, "output texture format {format:?}: {name}");
    Ok(())
}

/// The kernels of HDR frames: the conversion of each new frame and the render's variants by output format.
pub(crate) const KERNELS: &[&str] = &["hdr_in", "render_tex_f16", "render_tex_10"];

const FNS: &str = shader!("hdr.wgsl");

pub(crate) fn kernel_source(name: &str) -> Option<(String, &'static str)> {
    let render = |format: &str| {
        let src = shader!("render_tex.wgsl");
        let hooks = src.find("fn ana(").expect("render_tex.wgsl's hooks");
        let end = src[hooks..].find("\n\n").expect("render_tex.wgsl's hooks end") + hooks;
        let dst = "texture_storage_2d<rgba8unorm, write>";
        assert!(src.contains(dst), "render_tex.wgsl's output");
        let hdr = shader!("hdr_render.wgsl");
        let src = format!("{}{}{}\n{}", &src[..hooks], hdr, &src[end..], FNS);
        Some((src.replace(dst, &format!("texture_storage_2d<{format}, write>")), "main"))
    };
    match name {
        "hdr_in" => Some((format!("{}\n{}", shader!("hdr_in.wgsl"), FNS), "main")),
        "render_tex_f16" => render("rgba16float"),
        "render_tex_10" => render("rgb10a2unorm"),
        _ => None,
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct HdrPar {
    enc: u32,
    wdom: u32,
    rt: u32,
    _a: u32,
    white: f32,
    wwhite: f32,
    head: f32,
    _b: f32,
}

fn enc_index(e: Encoding) -> u32 {
    match e {
        Encoding::Srgb => 0,
        Encoding::Linear => 1,
        Encoding::Pq => 2,
    }
}

/// An input slot's analysis view and, where the render does not work in the frame's encoding, its frame in the
/// render's; the conversion step reads the host's texture behind the slot.
struct Slot {
    ana: wgpu::TextureView,
    work: Option<wgpu::TextureView>,
    step: Step,
    _charge: Charge,
}

/// The HDR side of a generator's or a session's input slots, shared by its pair sessions.
pub(crate) struct HdrIn {
    frames: Frames,
    w: u32,
    h: u32,
    copy: bool,
    pub(crate) par: crate::gpu::memory::Buffer,
    slots: RefCell<HashMap<usize, Slot>>,
    /// a slot the classifier converted before its push
    ahead: Cell<Option<usize>>,
    dummy: wgpu::TextureView,
}

impl HdrIn {
    pub(crate) fn new(gpu: &Gpu, frames: Frames, w: u32, h: u32) -> HdrIn {
        let enc = enc_index(frames.encoding);
        let white = frames.white();
        // SDR content (headroom 1) blends in sRGB codes as rgba8 frames do; HDR content in PQ codes, where a highlight
        // the motion misses leaves a dimmer ghost than in sRGB codes or in light
        let wdom = if frames.head() == 1.0 { 0 } else { 2 };
        let copy = wdom != enc;
        let p = HdrPar {
            enc,
            wdom,
            rt: copy as u32,
            _a: 0,
            white,
            // the reference white of PQ video
            wwhite: if !copy {
                white
            } else if wdom == 2 {
                203.0
            } else {
                1.0
            },
            head: frames.head(),
            _b: 0.0,
        };
        let par = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_hdr_params"),
            contents: bytemuck::bytes_of(&p),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let dummy = texture(gpu, 1, 1, wgpu::TextureFormat::Rgba16Float, "fh_hdr_none")
            .create_view(&wgpu::TextureViewDescriptor::default());
        HdrIn { frames, w, h, copy, par, slots: RefCell::new(HashMap::new()), ahead: Cell::new(None), dummy }
    }

    /// The conversion of the frame in `slot` (the host's view `src`): its analysis view and its frame in the
    /// render's encoding. The slot's textures are made on its first frame.
    pub(crate) fn convert(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) -> Step {
        self.ensure(gpu, slot, src);
        crate::clone_step(&self.slots.borrow()[&slot].step)
    }

    /// `convert` for the frame a push takes, unless the classifier converted it before.
    pub(crate) fn convert_new(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) -> Option<Step> {
        if self.ahead.take() == Some(slot) {
            return None;
        }
        Some(self.convert(gpu, slot, src))
    }

    /// `convert` ahead of the push that takes the frame.
    pub(crate) fn convert_ahead(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) -> Step {
        self.ahead.set(Some(slot));
        self.convert(gpu, slot, src)
    }

    pub(crate) fn analysis(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) -> wgpu::TextureView {
        self.ensure(gpu, slot, src);
        self.slots.borrow()[&slot].ana.clone()
    }

    /// What the render samples for `slot`: its frame in the render's encoding.
    pub(crate) fn picture(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) -> wgpu::TextureView {
        self.ensure(gpu, slot, src);
        self.slots.borrow()[&slot].work.clone().unwrap_or_else(|| src.clone())
    }

    /// Input slot `slot` went away; its index may come back with another texture.
    pub(crate) fn forget(&self, slot: usize) {
        self.slots.borrow_mut().remove(&slot);
        if self.ahead.get() == Some(slot) {
            self.ahead.set(None);
        }
    }

    fn ensure(&self, gpu: &Gpu, slot: usize, src: &wgpu::TextureView) {
        if self.slots.borrow().contains_key(&slot) {
            return;
        }
        let (w, h) = (self.w, self.h);
        let ana = texture(gpu, w, h, wgpu::TextureFormat::Rgba8Unorm, "fh_hdr_analysis");
        let work = self.copy.then(|| texture(gpu, w, h, wgpu::TextureFormat::Rgba16Float, "fh_hdr_picture"));
        let bytes = self.slot_bytes();
        let ana = ana.create_view(&wgpu::TextureViewDescriptor::default());
        let work = work.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        let p = [w, h, self.copy as u32, 0];
        let pb = gpu.buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fh_hdr_in_params"),
            contents: bytemuck::cast_slice(&p),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fh_hdr_in"),
            layout: &gpu.pipeline("hdr_in").get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&ana) },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(work.as_ref().unwrap_or(&self.dummy)),
                },
                wgpu::BindGroupEntry { binding: 3, resource: pb.binding() },
                wgpu::BindGroupEntry { binding: 13, resource: self.par.binding() },
            ],
        });
        let m = meta(
            vec![
                Binding::Texture(w, h),
                Binding::Texture(w, h),
                Binding::Texture(w, h),
                Binding::Params,
                Binding::Buffer(self.par.size()),
            ],
            bytemuck::cast_slice(&p),
            [&self.par, &pb],
            None,
        );
        let step = Step::Compute { pipe: "hdr_in", bg, groups: workgroups_2d(w, h, 1), meta: m };
        let charge = gpu.memory.charge(Kind::FrameTextures, bytes);
        self.slots.borrow_mut().insert(slot, Slot { ana, work, step, _charge: charge });
    }

    /// What an input slot's view and converted frame take.
    pub(crate) fn slot_bytes(&self) -> u64 {
        u64::from(self.w) * u64::from(self.h) * if self.copy { 12 } else { 4 }
    }

    pub(crate) fn report(&self) -> FramesReport {
        let f = &self.frames;
        let per = self.slot_bytes();
        FramesReport {
            format: f.format,
            encoding: f.encoding,
            sdr_white: f.white(),
            headroom: f.head(),
            converted: self.copy,
            bytes: per * self.slots.borrow().len() as u64,
        }
    }

    pub(crate) fn render_pipe(&self) -> &'static str {
        match self.frames.format {
            FrameFormat::Rgb10a2 => "render_tex_10",
            _ => "render_tex_f16",
        }
    }
}

fn texture(gpu: &Gpu, w: u32, h: u32, format: wgpu::TextureFormat, label: &str) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
