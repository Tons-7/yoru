use std::fmt::Write as _;
use std::ptr::null;
use std::time::{Duration, Instant};

use super::av::Look;
use super::caption::Captions;
use super::film::Film;
use super::film_cases::{Case, Said, cases};
use super::flow::{Kept, Shot};
use super::gpu::{Gpu, Target};
use super::pairs::{self, Size};
use super::sharp::{Level, Mode, Sharp};
use super::snapshot::{self, Titles};
use super::soften::Softener;
use board::carded;
pub use board::{input, read};

const MODES: [Mode; 6] = [Mode::A, Mode::B, Mode::C, Mode::AA, Mode::BB, Mode::CA];
const LEVELS: [Level; 3] = [Level::Light, Level::Balanced, Level::Full];
const SIZES: [(Size, Size); 3] = [((320, 180), (1280, 720)), ((640, 360), (960, 540)), ((321, 181), (641, 361))];
const FLASHES: usize = 14;
const FLASHING: Size = (320, 180);
const TIMED: usize = 60;
const PAUSE: Duration = Duration::from_millis(16);

#[cfg(any(feature = "cross", not(windows)))]
mod board {
    use wgpu::{TextureFormat, TextureUsages};

    use super::super::gpu::View;
    use super::*;

    pub type Board = View;

    pub fn input(gpu: &Gpu, size: Size, pixels: &[u8]) -> Board {
        let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        let texture = gpu.texture(size, TextureFormat::Rgba8Unorm, usage).unwrap();
        gpu.fill(&texture, pixels, size.0 * 4);
        texture.create_view(&Default::default())
    }

    pub fn read(gpu: &Gpu, board: &Board) -> Vec<u8> {
        let bytes = gpu.start_read(board.texture()).unwrap().finish().unwrap();
        gpu.check().unwrap();
        bytes
    }

    pub fn carded(_: &Gpu, look: Look, _: &[Vec<u8>]) -> Look {
        look
    }
}

#[cfg(all(windows, not(feature = "cross")))]
mod board {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
        ID3D11ShaderResourceView, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_SAMPLE_DESC,
    };
    use windows::core::Interface;

    use super::*;

    pub type Board = ID3D11ShaderResourceView;

    fn made(gpu: &Gpu, size: Size, format: DXGI_FORMAT, (bytes, stride): (&[u8], u32)) -> ID3D11Texture2D {
        let about = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: bytes.as_ptr().cast(), SysMemPitch: stride, SysMemSlicePitch: 0 };
        let mut texture = None;
        unsafe { gpu.device.CreateTexture2D(&about, Some(&data), Some(&mut texture)).unwrap() };
        texture.unwrap()
    }

    pub fn input(gpu: &Gpu, size: Size, pixels: &[u8]) -> Board {
        let texture = made(gpu, size, DXGI_FORMAT_R8G8B8A8_UNORM, (pixels, size.0 * 4));
        let mut view = None;
        unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view)).unwrap() };
        view.unwrap()
    }

    pub fn read(gpu: &Gpu, board: &Board) -> Vec<u8> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut copy = None;
        unsafe {
            let texture: ID3D11Texture2D = board.GetResource().unwrap().cast().unwrap();
            texture.GetDesc(&mut about);
            about.Usage = D3D11_USAGE_STAGING;
            (about.BindFlags, about.MiscFlags) = (0, 0);
            about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device.CreateTexture2D(&about, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            gpu.context.CopyResource(&copy, &texture);
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let each = if about.Format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 };
            let row = |at: usize| mapped.pData.cast::<u8>().add(at * mapped.RowPitch as usize);
            let row = |at| std::slice::from_raw_parts(row(at), about.Width as usize * each);
            (0..about.Height as usize).flat_map(row).copied().collect()
        }
    }

    pub fn carded(gpu: &Gpu, mut look: Look, planes: &[Vec<u8>]) -> Look {
        if !look.planes[2].is_null() {
            return look;
        }
        let format = if look.depth > 8 { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 };
        let size = (look.width as u32, look.height as u32);
        let texture = made(gpu, size, format, (&planes.concat(), look.strides[0] as u32));
        (look.texture, look.planes) = (texture.into_raw(), [null(); 3]);
        look
    }
}

fn case(name: &str) -> Case {
    cases().into_iter().find(|case| case.name == name).unwrap()
}

fn seconds(work: impl FnOnce()) -> f64 {
    let from = Instant::now();
    work();
    from.elapsed().as_secs_f64()
}

#[test]
fn every_mode_and_level_is_kept_for_comparing() {
    let Ok(gpu) = Gpu::open() else { return };
    for (source, shown) in SIZES {
        let board = input(&gpu, source, &pairs::scene(source));
        for mode in MODES {
            for level in LEVELS {
                let mut sharp = Sharp::new(&gpu, mode, level, source, shown).unwrap();
                let made = sharp.run(&gpu, &board).unwrap();
                let bytes = read(&gpu, &made);
                assert_eq!(bytes.len(), sharp.size().0 as usize * sharp.size().1 as usize * 8);
                assert!(bytes.as_chunks::<8>().0.iter().any(|pixel| *pixel != bytes[..8]), "{mode:?} {level:?}");
                pairs::keep(&format!("sharp-{mode:?}-{level:?}-{}.half", source.0), sharp.size(), &bytes);
            }
        }
    }
}

#[test]
fn the_time_of_every_mode_and_level_is_noted() {
    if pairs::folder().is_none() {
        return;
    }
    let gpu = Gpu::open().unwrap();
    let (source, shown) = ((1920, 1080), (3840, 2160));
    let board = input(&gpu, source, &pairs::scene(source));
    let mut words = String::new();
    for mode in MODES {
        for level in LEVELS {
            let mut made = None;
            let start = seconds(|| made = Some(Sharp::new(&gpu, mode, level, source, shown).unwrap()));
            let mut sharp = made.unwrap();
            let mut paint = 0.;
            for _ in 0..TIMED {
                paint += seconds(|| drop(sharp.run(&gpu, &board).unwrap()));
                std::thread::sleep(PAUSE);
            }
            let cost = sharp.cost().map_or("no clock".into(), |cost| format!("{:.2} ms", cost.as_secs_f64() * 1000.));
            let each = paint * 1000. / TIMED as f64;
            let _ = writeln!(words, "{mode:?} {level:?}: {cost}, asking takes {each:.2} ms, ready in {start:.2} s");
        }
    }
    pairs::note("time-sharp", &words);
}

struct Kind {
    name: &'static str,
    depth: i32,
    packed: bool,
}

const KINDS: [Kind; 4] = [
    Kind { name: "planes", depth: 8, packed: false },
    Kind { name: "planes-10bit", depth: 10, packed: false },
    Kind { name: "nv12", depth: 8, packed: true },
    Kind { name: "p010", depth: 10, packed: true },
];

fn planes(kind: &Kind, size: Size, pixels: &[u8]) -> Vec<Vec<u8>> {
    let (wide, high) = (size.0 as usize, size.1 as usize);
    let unit = (1 << (kind.depth - 8)) as f32;
    let raised = if kind.packed { (16 - kind.depth) % 8 } else { 0 };
    let part = |value: f32| ((value * unit).round() as u16) << raised;
    let color = |x: usize, y: usize| {
        let [red, green, blue] = [0, 1, 2].map(|at| pixels[(y * wide + x) * 4 + at] as f32 / 255.);
        let light = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        [16. + 219. * light, 128. + 224. * (blue - light) / 1.8556, 128. + 224. * (red - light) / 1.5748]
    };
    let halved = || (0..high / 2).flat_map(|y| (0..wide / 2).map(move |x| color(x * 2, y * 2)));
    let mut all: Vec<Vec<u16>> =
        vec![(0..high).flat_map(|y| (0..wide).map(move |x| (x, y))).map(|(x, y)| part(color(x, y)[0])).collect()];
    if kind.packed {
        all.push(halved().flat_map(|color| [part(color[1]), part(color[2])]).collect());
    } else {
        all.extend([1, 2].map(|at| halved().map(|color| part(color[at])).collect::<Vec<_>>()));
    }
    let bytes = |plane: Vec<u16>| match kind.depth {
        8 => plane.into_iter().map(|value| value as u8).collect(),
        _ => plane.into_iter().flat_map(u16::to_le_bytes).collect(),
    };
    all.into_iter().map(bytes).collect()
}

fn shot(gpu: &Gpu, kind: &Kind, size: Size, planes: Vec<Vec<u8>>, at: usize) -> Shot {
    let about = case("film-8bit-420");
    let mut look = about.look(&about.frames[0]);
    (look.width, look.height, look.shown_width, look.shown_height) =
        (size.0 as i32, size.1 as i32, size.0 as i32, size.1 as i32);
    (look.depth, look.at, look.lasts) = (kind.depth, at as f64 / 24., 1. / 24.);
    let row = size.0 as i32 * if kind.depth > 8 { 2 } else { 1 };
    look.strides = if kind.packed { [row, row, 0] } else { [row, row / 2, row / 2] };
    look.planes = std::array::from_fn(|at| planes.get(at).map_or(null(), |plane| plane.as_ptr()));
    let look = carded(gpu, look, &planes);
    let mut planes = planes.into_iter();
    Shot::new(Kept::Planes(std::array::from_fn(|_| planes.next().unwrap_or_default())), look)
}

fn seen(gpu: &Gpu, film: &mut Film, shot: &Shot) -> Vec<u8> {
    film.load(gpu, shot).unwrap();
    let (view, _) = film.picture().unwrap();
    read(gpu, view)
}

#[test]
fn flashes_are_softened_in_every_layout_and_kept_for_comparing() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut film = Film::new(&gpu).unwrap();
    for kind in KINDS {
        let mut softener = Softener::new(&gpu.shared()).unwrap();
        let (mut words, mut told) = (String::new(), Vec::new());
        for at in 0..FLASHES {
            let planes = planes(&kind, FLASHING, &pairs::flashing(FLASHING, at));
            let (made, softened) = softener.soften(shot(&gpu, &kind, FLASHING, planes, at)).unwrap();
            let bytes = seen(&gpu, &mut film, &made);
            assert_eq!(bytes.len(), FLASHING.0 as usize * FLASHING.1 as usize * 8);
            let _ = writeln!(words, "{at}: {softened}");
            told.push(softened);
            pairs::keep(&format!("soften-{}-{at:02}.half", kind.name), FLASHING, &bytes);
        }
        assert!(told[..6].iter().all(|softened| !softened) && told[7..].contains(&true), "{}: {told:?}", kind.name);
        pairs::note(&format!("soften-{}", kind.name), &words);
    }
}

#[test]
fn the_time_to_soften_is_noted() {
    if pairs::folder().is_none() {
        return;
    }
    let gpu = Gpu::open().unwrap();
    let mut words = String::new();
    let size = (1920, 1080);
    let frames = [6, 7].map(|at| pairs::flashing(size, at));
    for kind in KINDS {
        let mut softener = Softener::new(&gpu.shared()).unwrap();
        let both = [0, 1].map(|at| planes(&kind, size, &frames[at]));
        let shots: Vec<_> = (0..TIMED).map(|at| shot(&gpu, &kind, size, both[at % 2].clone(), at)).collect();
        let whole = seconds(|| shots.into_iter().for_each(|shot| drop(softener.soften(shot).unwrap())));
        let _ = writeln!(words, "{}: {:.2} ms", kind.name, whole * 1000. / TIMED as f64);
    }
    pairs::note("time-soften", &words);
}

#[test]
fn screenshots_with_both_kinds_of_words_are_kept_for_comparing() {
    let Ok(gpu) = Gpu::open() else { return };
    let named =
        ["film-shapes", "film-pictures", "film-shapes", "film-pictures", "film-cropped", "film-stretched-pixels"];
    for (at, name) in named.into_iter().enumerate() {
        let case = case(name);
        let mut film = Film::new(&gpu).unwrap();
        let mut captions = Captions::new(&gpu).unwrap();
        film.load(&gpu, &Shot::new(Kept::Planes(Default::default()), case.look(&case.frames[0]))).unwrap();
        match &case.said {
            Said::Nothing => {}
            Said::Shapes(pieces) => captions.set_pieces(&gpu, pieces).unwrap(),
            Said::Pictures(pictures) => captions.set_pictures(&gpu, pictures).unwrap(),
        }
        let any_size = at == 1;
        let size = snapshot::full_size(film.size(), |room| film.area(room));
        let room = if any_size { size } else { [(500, 300), (640, 400), (230, 170)][at % 3] };
        let draw = |target: &Target, area| captions.draw(&gpu, target, area);
        let titles = Titles { film: film.area(room), area: film.area(room), any_size, draw: &draw };
        let titles = (!captions.is_empty()).then_some(titles);
        let from = Instant::now();
        let shot = snapshot::start(&gpu, size, |target, size| film.draw(&gpu, target, size), titles).unwrap();
        let picture = shot.finish().unwrap();
        let time = from.elapsed().as_secs_f64() * 1000.;
        assert_eq!(picture.pixels.len(), size.0 as usize * size.1 as usize * 3);
        pairs::note(&format!("time-screenshot-{at}"), &format!("{name}: {time:.2} ms"));
        pairs::keep(&format!("screenshot-{at}-{name}"), size, &picture.pixels);
    }
}
