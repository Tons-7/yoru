use anyhow::{Context as _, Result};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_BUFFER;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BUFFER_DESC,
    D3D11_BUFFER_SRV, D3D11_BUFFER_SRV_0, D3D11_BUFFER_SRV_1, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DEFAULT,
    ID3D11Buffer, ID3D11ComputeShader, ID3D11PixelShader, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_UNKNOWN};
use windows::core::s;

use super::super::av::Look;
use super::super::gpu::Gpu;
use super::{Page, compile, constants, texture, view};

const CODE: [&str; 2] = [include_str!("film.hlsl"), include_str!("light.hlsl")];
const PQ: i32 = 16;
const HLG: i32 = 18;
const UNSAID: i32 = 2;
const BT2020: i32 = 9;
const ICTCP: i32 = 14;
const IPT: i32 = 15;
const WHOLE: f64 = 10000.;
const PAPER: f64 = 203.;
const HLG_PEAK: f64 = 1000.;
const SOFT: f32 = 0.1;
const BINS: usize = 512;
const SIDE: u32 = 16;
const GRID: (u32, u32) = (1920, 1080);
const LEAP: f64 = 0.1;
const RISE: f64 = 0.6;
const FALL: f64 = 0.8;
const LONGEST_STEP: f64 = 0.5;

type Rows = [[f64; 3]; 3];
type Spots = [[f64; 2]; 3];

const D65: [f64; 2] = [0.3127, 0.3290];
const WIDE: Spots = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]];
const PLAIN: Spots = [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060]];
const CINEMA: Spots = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bright {
    pub white: f64,
    pub peak: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shine {
    hlg: bool,
    spots: Spots,
    limit: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tone {
    inward: [[f32; 4]; 3],
    outward: [[f32; 4]; 3],
    back: [[f32; 4]; 3],
    white: f32,
    most: f32,
    most_code: f32,
    hlg: f32,
    soft: f32,
    bright: f32,
    spare: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Meter {
    grid: [u32; 2],
    rise: f32,
    fall: f32,
    fresh: f32,
    limit: f32,
    leap: f32,
    idle: f32,
}

pub struct Light {
    pub glow: ID3D11PixelShader,
    pub wide: ID3D11PixelShader,
    pub finish: ID3D11PixelShader,
    count: ID3D11ComputeShader,
    judge: ID3D11ComputeShader,
    tone: ID3D11Buffer,
    meter: ID3D11Buffer,
    bins: ID3D11UnorderedAccessView,
    gauge: ID3D11UnorderedAccessView,
    pub level: ID3D11ShaderResourceView,
    last: Option<f64>,
    board: Option<Page>,
}

pub fn refusal(look: &Look) -> Option<&'static str> {
    if look.dolby_only != 0 || look.matrix == IPT {
        return Some("this file is Dolby Vision only, so its colours would come out wrong. Another release will play");
    }
    (look.matrix == ICTCP).then_some("this file stores its colours in a rare way (ICtCp) that can't be shown yet")
}

pub fn matrix(look: &Look) -> i32 {
    if look.matrix == UNSAID && matches!(look.transfer, PQ | HLG) { BT2020 } else { look.matrix }
}

pub fn shine(look: &Look) -> Option<Shine> {
    let spots = match look.primaries {
        1 => PLAIN,
        11 | 12 => CINEMA,
        _ => WIDE,
    };
    match look.transfer {
        PQ => Some(Shine { hlg: false, spots, limit: WHOLE }),
        HLG => Some(Shine { hlg: true, spots, limit: HLG_PEAK }),
        _ => None,
    }
}

fn to_pq(nits: f64) -> f64 {
    let p = (nits / WHOLE).clamp(0., 1.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * p) / (1. + 2392. / 128. * p)).powf(2523. / 32.)
}

fn times(one: Rows, two: Rows) -> Rows {
    std::array::from_fn(|y| std::array::from_fn(|x| (0..3).map(|at| one[y][at] * two[at][x]).sum()))
}

fn inverse(of: Rows) -> Rows {
    let small = |y: usize, x: usize| {
        let (a, b, c, d) = ((y + 1) % 3, (y + 2) % 3, (x + 1) % 3, (x + 2) % 3);
        of[a][c] * of[b][d] - of[a][d] * of[b][c]
    };
    let whole: f64 = (0..3).map(|x| of[0][x] * small(0, x)).sum();
    std::array::from_fn(|y| std::array::from_fn(|x| small(x, y) / whole))
}

fn to_eye(spots: Spots) -> Rows {
    let lift = |[x, y]: [f64; 2]| [x / y, 1., (1. - x - y) / y];
    let (columns, white) = (spots.map(lift), lift(D65));
    let bare: Rows = std::array::from_fn(|y| std::array::from_fn(|x| columns[x][y]));
    let parts = inverse(bare).map(|row| (0..3).map(|at| row[at] * white[at]).sum::<f64>());
    std::array::from_fn(|y| std::array::from_fn(|x| bare[y][x] * parts[x]))
}

fn between(from: Spots, to: Spots) -> [[f32; 4]; 3] {
    let rows = times(inverse(to_eye(to)), to_eye(from));
    rows.map(|row| [row[0] as f32, row[1] as f32, row[2] as f32, 0.])
}

fn tone(shine: &Shine, screen: Option<Bright>) -> Tone {
    let white = screen.map_or(PAPER, |screen| screen.white);
    let most = screen.map_or(PAPER, |screen| screen.peak.max(white));
    Tone {
        inward: between(shine.spots, WIDE),
        outward: between(WIDE, PLAIN),
        back: between(PLAIN, WIDE),
        white: (white / WHOLE) as f32,
        most: (most / WHOLE) as f32,
        most_code: to_pq(most) as f32,
        hlg: shine.hlg as u8 as f32,
        soft: if screen.is_some() { 0. } else { SOFT },
        bright: screen.is_some() as u8 as f32,
        spare: [0.; 2],
    }
}

fn meter(shine: &Shine, size: (u32, u32), last: Option<f64>, at: f64) -> Meter {
    let step = last.map(|last| at - last).filter(|step| (0. ..=LONGEST_STEP).contains(step));
    let pace = |time: f64| (1. - (-step.unwrap_or(0.) / time).exp()) as f32;
    Meter {
        grid: [size.0.clamp(1, GRID.0), size.1.clamp(1, GRID.1)],
        rise: pace(RISE),
        fall: pace(FALL),
        fresh: step.is_none() as u8 as f32,
        limit: to_pq(shine.limit) as f32,
        leap: pace(LEAP),
        idle: 0.,
    }
}

fn list(gpu: &Gpu, each: usize, count: usize) -> Result<ID3D11Buffer> {
    let description = D3D11_BUFFER_DESC {
        ByteWidth: (each * count) as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: each as u32,
        ..Default::default()
    };
    let zeros = vec![0u8; each * count];
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: zeros.as_ptr().cast(), ..Default::default() };
    let mut buffer = None;
    unsafe { gpu.device.CreateBuffer(&description, Some(&data), Some(&mut buffer))? };
    buffer.context("no list")
}

fn writable(gpu: &Gpu, buffer: &ID3D11Buffer) -> Result<ID3D11UnorderedAccessView> {
    let mut made = None;
    unsafe { gpu.device.CreateUnorderedAccessView(buffer, None, Some(&mut made))? };
    made.context("no list to write")
}

fn readable(gpu: &Gpu, buffer: &ID3D11Buffer) -> Result<ID3D11ShaderResourceView> {
    let description = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D11_BUFFER_SRV {
                Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 1 },
            },
        },
    };
    let mut made = None;
    unsafe { gpu.device.CreateShaderResourceView(buffer, Some(&description), Some(&mut made))? };
    made.context("no list to read")
}

impl Light {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let code = CODE.concat();
        let picture = |entry| -> Result<ID3D11PixelShader> {
            let mut made = None;
            unsafe { gpu.device.CreatePixelShader(&compile(&code, entry, s!("ps_5_0"))?, None, Some(&mut made))? };
            made.context("no shader")
        };
        let sum = |entry| -> Result<ID3D11ComputeShader> {
            let mut made = None;
            unsafe { gpu.device.CreateComputeShader(&compile(&code, entry, s!("cs_5_0"))?, None, Some(&mut made))? };
            made.context("no shader")
        };
        let gauge = list(gpu, size_of::<[f32; 4]>(), 1)?;
        Ok(Self {
            glow: picture(s!("glow"))?,
            wide: picture(s!("wide"))?,
            finish: picture(s!("finish"))?,
            count: sum(s!("count"))?,
            judge: sum(s!("judge"))?,
            tone: constants(gpu, size_of::<Tone>())?,
            meter: constants(gpu, size_of::<Meter>())?,
            bins: writable(gpu, &list(gpu, size_of::<u32>(), BINS)?)?,
            level: readable(gpu, &gauge)?,
            gauge: writable(gpu, &gauge)?,
            last: None,
            board: None,
        })
    }

    pub fn aim(&self, gpu: &Gpu, shine: &Shine, screen: Option<Bright>) {
        let tone = tone(shine, screen);
        unsafe { gpu.context.UpdateSubresource(&self.tone, 0, None, (&raw const tone).cast(), 0, 0) };
    }

    pub fn measure(
        &mut self,
        gpu: &Gpu,
        shine: &Shine,
        sheets: &[Option<ID3D11ShaderResourceView>],
        colors: &ID3D11Buffer,
        even: &ID3D11SamplerState,
        size: (u32, u32),
        at: f64,
    ) {
        let meter = meter(shine, size, self.last.replace(at), at);
        let groups = meter.grid.map(|side| side.div_ceil(SIDE));
        let lists = [Some(self.bins.clone()), Some(self.gauge.clone())];
        unsafe {
            let context = &gpu.context;
            context.UpdateSubresource(&self.meter, 0, None, (&raw const meter).cast(), 0, 0);
            context.CSSetConstantBuffers(0, Some(&[Some(colors.clone())]));
            context.CSSetConstantBuffers(2, Some(&[Some(self.tone.clone()), Some(self.meter.clone())]));
            context.CSSetSamplers(0, Some(&[Some(even.clone())]));
            context.CSSetShaderResources(0, Some(sheets));
            context.CSSetUnorderedAccessViews(0, 2, Some(lists.as_ptr()), None);
            context.CSSetShader(&self.count, None);
            context.Dispatch(groups[0], groups[1], 1);
            context.CSSetShader(&self.judge, None);
            context.Dispatch(1, 1, 1);
            context.CSSetUnorderedAccessViews(0, 2, Some([const { None }; 2].as_ptr()), None);
            context.CSSetShaderResources(0, Some(&[None, None, None]));
            context.CSSetShader(None, None);
        }
    }

    pub fn lay(&self, gpu: &Gpu) {
        unsafe {
            gpu.context.PSSetConstantBuffers(2, Some(&[Some(self.tone.clone())]));
            gpu.context.PSSetShaderResources(3, Some(&[Some(self.level.clone())]));
        }
    }

    pub fn lift(&self, gpu: &Gpu) {
        unsafe { gpu.context.PSSetShaderResources(3, Some(&[None])) };
    }

    pub fn board(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<&Page> {
        if self.board.as_ref().is_none_or(|board| board.size != size) {
            self.board = None;
            self.board = Some(Page::new(gpu, size)?);
        }
        self.board.as_ref().context("no board")
    }

    pub fn drawn(&self) -> Option<&Page> {
        self.board.as_ref()
    }

    pub fn drop_board(&mut self) {
        self.board = None;
    }
}

impl Page {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let texture = texture(gpu, size, format, D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)?;
        let mut target = None;
        unsafe { gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target))? };
        Ok(Self { target: target.context("no page")?, view: view(gpu, &texture, format)?, size })
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    };

    use super::super::Film;
    use super::*;

    const WIDE_SIDE: usize = 220;

    fn from_pq(code: f64) -> f64 {
        let p = code.clamp(0., 1.).powf(32. / 2523.);
        WHOLE * ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p)).powf(16384. / 2610.)
    }

    fn published(code: f64, top: f64, most: f64) -> f64 {
        let (x, most) = (code / top, most / top);
        let knee = 2. * most - 1.;
        if most >= 1. || x < knee {
            return code;
        }
        let t = (x - knee) / (1. - knee);
        let (square, cube) = (t * t, t * t * t);
        let start = (2. * cube - 3. * square + 1.) * knee + (cube - 2. * square + t) * (1. - knee);
        top * (start + (3. * square - 2. * cube) * most)
    }

    fn drawn(gpu: &Gpu, look: &Look, screen: Option<Bright>, format: DXGI_FORMAT) -> Vec<u32> {
        let size = (look.width as u32, look.height as u32);
        let texture = texture(gpu, size, format, D3D11_BIND_RENDER_TARGET.0).unwrap();
        let (mut target, mut copy) = (None, None);
        let mut about = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut film = Film::new(gpu).unwrap();
        film.set_screen(gpu, screen);
        film.take(gpu, look).unwrap();
        unsafe {
            gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target)).unwrap();
            let target = target.unwrap();
            let paper = film.paper(gpu, &target, size).unwrap();
            film.draw(gpu, &paper, size);
            film.finish(gpu, &target);
            texture.GetDesc(&mut about);
            about.Usage = D3D11_USAGE_STAGING;
            about.BindFlags = 0;
            about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device.CreateTexture2D(&about, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            gpu.context.CopyResource(&copy, &texture);
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let row = |at| mapped.pData.cast::<u32>().add(at * mapped.RowPitch as usize / 4);
            (0..size.1 as usize).flat_map(|at| std::slice::from_raw_parts(row(at), size.0 as usize)).copied().collect()
        }
    }

    fn check_greys(gpu: &Gpu, screen: Option<Bright>) {
        let light: Vec<u16> = (0..2 * WIDE_SIDE).map(|at| (64 + at % WIDE_SIDE * 4) as u16).collect();
        let grey = vec![512u16; 2 * WIDE_SIDE];
        let mut look: Look = unsafe { std::mem::zeroed() };
        (look.width, look.height, look.shown_width, look.shown_height) = (WIDE_SIDE as i32, 2, WIDE_SIDE as i32, 2);
        (look.shape, look.depth, look.transfer, look.matrix, look.primaries) = (1., 10, PQ, UNSAID, BT2020);
        look.planes = [light.as_ptr().cast(), grey.as_ptr().cast(), grey.as_ptr().cast()];
        look.strides = [2 * WIDE_SIDE as i32; 3];
        let most = to_pq(screen.map_or(PAPER, |screen| screen.peak));
        let format = if screen.is_some() { DXGI_FORMAT_R10G10B10A2_UNORM } else { DXGI_FORMAT_R8G8B8A8_UNORM };
        for (at, got) in drawn(gpu, &look, screen, format).into_iter().take(WIDE_SIDE).enumerate() {
            let code = published(at as f64 * 4. / 876., 1., most);
            let (got, want) = match screen {
                Some(_) => (got & 1023, code * 1023.),
                None => (got & 255, (from_pq(code) / PAPER).powf(1. / 2.4) * 255.),
            };
            assert!((got as f64 - want).abs() < 1.6, "{at}: {got} is not {want}");
        }
    }

    fn rows_of(gpu: &Gpu, light: impl Fn(u8) -> u8, interlaced: bool) -> Vec<u8> {
        let light: Vec<u8> = (0..16).flat_map(|row| [light(row); 16]).collect();
        let grey = vec![128u8; 256];
        let mut look: Look = unsafe { std::mem::zeroed() };
        (look.width, look.height, look.shown_width, look.shown_height) = (16, 16, 16, 16);
        (look.shape, look.depth, look.transfer, look.matrix) = (1., 8, 1, 1);
        (look.full_range, look.chroma_x, look.chroma_y, look.interlaced) = (1, 1, 1, interlaced as i32);
        look.planes = [light.as_ptr(), grey.as_ptr(), grey.as_ptr()];
        look.strides = [16; 3];
        let all = drawn(gpu, &look, None, DXGI_FORMAT_R8G8B8A8_UNORM);
        all.chunks(16).map(|row| (row[8] >> 8 & 255) as u8).collect()
    }

    #[test]
    fn woven_rows_are_smoothed_only_where_they_comb() {
        let Ok(gpu) = Gpu::open() else { return };
        let close = |got: Vec<u8>, want: &dyn Fn(u8) -> u8| {
            assert!(got.iter().zip(0..).all(|(got, row)| got.abs_diff(want(row)) <= 2), "{got:?}");
        };
        let comb = |row: u8| if row % 2 == 0 { 200 } else { 60 };
        let slope = |row: u8| 40 + row * 4;
        close(rows_of(&gpu, comb, false), &comb);
        close(rows_of(&gpu, comb, true), &|_| 200);
        close(rows_of(&gpu, slope, true), &slope);
    }

    #[test]
    fn greys_follow_the_published_curve_on_every_screen() {
        let Ok(gpu) = Gpu::open() else { return };
        check_greys(&gpu, None);
        check_greys(&gpu, Some(Bright { white: 240., peak: 600. }));
        check_greys(&gpu, Some(Bright { white: 120., peak: WHOLE }));
    }

    #[test]
    fn a_wrong_label_does_not_cut_highlights() {
        let look = Look { transfer: PQ, ..unsafe { std::mem::zeroed() } };
        assert!(shine(&look).is_some());
        assert_eq!(shine(&Look { brightest: 400, master_peak: 1000., ..look }), shine(&look));
    }

    #[test]
    fn dolby_vision_without_a_normal_picture_is_refused() {
        let mut look: Look = unsafe { std::mem::zeroed() };
        look.matrix = BT2020;
        assert_eq!(refusal(&look), None);
        assert!(refusal(&Look { dolby_only: 5, ..look }).is_some());
        assert!(refusal(&Look { matrix: IPT, ..look }).is_some());
        assert!(refusal(&Look { matrix: ICTCP, ..look }).is_some());
    }

    fn near(got: Rows, want: Rows, by: f64) {
        for (got, want) in got.iter().flatten().zip(want.iter().flatten()) {
            assert!((got - want).abs() < by, "{got} is not {want}");
        }
    }

    #[test]
    fn colour_conversions_match_the_published_tables() {
        let wide = [[0.6370, 0.1446, 0.1689], [0.2627, 0.6780, 0.0593], [0.0000, 0.0281, 1.0610]];
        near(to_eye(WIDE), wide, 1e-4);
        let plain = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0114], [0.0164, 0.0880, 0.8956]];
        near(times(inverse(to_eye(WIDE)), to_eye(PLAIN)), plain, 1e-4);
        near(times(inverse(to_eye(WIDE)), to_eye(WIDE)), [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], 1e-12);
    }

    #[test]
    fn pq_matches_the_published_points() {
        for (nits, code) in [(0., 0.), (0.1, 0.0623), (1., 0.1499), (100., 0.5081), (203., 0.5807), (1000., 0.7518)] {
            assert!((to_pq(nits) - code).abs() < 1e-4, "{nits}");
        }
        assert_eq!(to_pq(WHOLE), 1.);
    }

    #[test]
    fn a_jump_starts_measuring_anew() {
        let shine = Shine { hlg: false, spots: WIDE, limit: WHOLE };
        let fresh = |last, at| meter(&shine, (3840, 2160), last, at).fresh == 1.;
        assert!(fresh(None, 0.) && fresh(Some(5.), 4.9) && fresh(Some(5.), 6.));
        assert!(!fresh(Some(5.), 5.04) && !fresh(Some(5.), 5.));
        assert_eq!(meter(&shine, (3840, 2160), None, 0.).grid, [1920, 1080]);
        assert_eq!(meter(&shine, (640, 0), None, 0.).grid, [640, 1]);
    }

    #[test]
    fn a_screen_that_says_less_than_white_still_shows_white() {
        let shine = Shine { hlg: false, spots: WIDE, limit: WHOLE };
        let tone = tone(&shine, Some(Bright { white: 300., peak: 100. }));
        assert_eq!((tone.white, tone.most), (0.03, 0.03));
    }
}
