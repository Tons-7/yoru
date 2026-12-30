use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11DeviceContext,
    ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::core::w;

use super::gpu::Gpu;

const LARGEST: u32 = 16384;
const LOOK_AGAIN: Duration = Duration::from_millis(2);
const LOOKS: usize = 1000;
const LONGEST_NAME: usize = 150;
const MOST_COPIES: u32 = 999;
const CLIPBOARD_TRIES: usize = 15;
const CLIPBOARD_WAIT: Duration = Duration::from_millis(20);
const DIB: u32 = 8;
const DIB_HEAD: u32 = 40;

type Area = (f32, f32, f32, f32);

pub struct Titles<'a> {
    pub film: Area,
    pub area: Area,
    pub any_size: bool,
    pub draw: &'a dyn Fn(&ID3D11RenderTargetView, Area),
}

struct Copied {
    texture: ID3D11Texture2D,
    size: (u32, u32),
}

pub struct Pending {
    context: ID3D11DeviceContext,
    film: Copied,
    titles: Option<[Copied; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub copied: bool,
}

pub fn full_size(film: (u32, u32), place: impl Fn((u32, u32)) -> Area) -> (u32, u32) {
    let wide = place((LARGEST, film.1)).2.round() as u32;
    if wide >= film.0 { (wide, film.1) } else { (film.0, place((film.0, LARGEST)).3.round() as u32) }
}

fn moved(area: Area, film: Area, size: (u32, u32)) -> Area {
    let (across, down) = (size.0 as f32 / film.2.max(1.), size.1 as f32 / film.3.max(1.));
    ((area.0 - film.0) * across, (area.1 - film.1) * down, area.2 * across, area.3 * down)
}

fn canvas(gpu: &Gpu, size: (u32, u32), staging: bool) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: if staging { 0 } else { D3D11_BIND_RENDER_TARGET.0 as u32 },
        CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        ..Default::default()
    };
    let mut texture = None;
    unsafe { gpu.device.CreateTexture2D(&description, None, Some(&mut texture))? };
    texture.context("no memory for the screenshot")
}

fn drawn(gpu: &Gpu, size: (u32, u32), draw: impl FnOnce(&ID3D11RenderTargetView)) -> Result<Copied> {
    let (picture, texture) = (canvas(gpu, size, false)?, canvas(gpu, size, true)?);
    let mut target = None;
    unsafe { gpu.device.CreateRenderTargetView(&picture, None, Some(&mut target))? };
    draw(&target.context("no memory for the screenshot")?);
    unsafe { gpu.context.CopyResource(&texture, &picture) };
    Ok(Copied { texture, size })
}

pub fn start(
    gpu: &Gpu,
    size: (u32, u32),
    film: impl FnOnce(&ID3D11RenderTargetView, (u32, u32)),
    titles: Option<Titles>,
) -> Result<Pending> {
    let fits = |size: (u32, u32)| (1..=LARGEST).contains(&size.0) && (1..=LARGEST).contains(&size.1);
    ensure!(fits(size), "no picture is shown yet");
    let own = titles.as_ref().map(|titles| (titles.film.2.round() as u32, titles.film.3.round() as u32));
    let direct = titles.as_ref().is_some_and(|titles| titles.any_size) || own == Some(size);
    let picture = drawn(gpu, size, |target| {
        film(target, size);
        if let Some(titles) = titles.as_ref().filter(|_| direct) {
            (titles.draw)(target, moved(titles.area, titles.film, size));
        }
    })?;
    let over = |titles: &Titles, own: (u32, u32), shade: f32| {
        drawn(gpu, own, |target| {
            unsafe { gpu.context.ClearRenderTargetView(target, &[shade, shade, shade, 1.]) };
            (titles.draw)(target, moved(titles.area, titles.film, own));
        })
    };
    let titles = match (titles, own) {
        (Some(titles), Some(own)) if !direct && fits(own) => Some([over(&titles, own, 0.)?, over(&titles, own, 1.)?]),
        _ => None,
    };
    unsafe { gpu.context.Flush() };
    Ok(Pending { context: gpu.context.clone(), film: picture, titles })
}

impl Pending {
    fn read(&self, from: &Copied) -> Result<Vec<u8>> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut looks = 0;
        loop {
            let flag = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match unsafe { self.context.Map(&from.texture, 0, D3D11_MAP_READ, flag, Some(&mut mapped)) } {
                Ok(()) => break,
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING && looks < LOOKS => looks += 1,
                Err(error) => return Err(error.into()),
            }
            std::thread::sleep(LOOK_AGAIN);
        }
        let (width, height) = (from.size.0 as usize, from.size.1 as usize);
        let mut pixels = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let row = unsafe {
                std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize), width * 4)
            };
            pixels.extend(row.as_chunks::<4>().0.iter().flat_map(|[blue, green, red, _]| [*red, *green, *blue]));
        }
        unsafe { self.context.Unmap(&from.texture, 0) };
        Ok(pixels)
    }

    pub fn finish(self) -> Result<Snapshot> {
        let mut pixels = self.read(&self.film)?;
        if let Some([black, white]) = &self.titles {
            let (on_black, on_white) = (self.read(black)?, self.read(white)?);
            lay_over(&mut pixels, self.film.size, &on_black, &on_white, black.size);
        }
        Ok(Snapshot { width: self.film.size.0, height: self.film.size.1, pixels })
    }
}

struct Pull {
    first: usize,
    shares: Vec<f32>,
}

fn pulls(from: usize, into: usize) -> Vec<Pull> {
    let ratio = from as f32 / into as f32;
    let reach = ratio.max(1.);
    (0..into)
        .map(|at| {
            let middle = (at as f32 + 0.5) * ratio - 0.5;
            let first = (middle - reach).ceil().max(0.) as usize;
            let last = ((middle + reach).floor() as usize).min(from - 1);
            let mut shares: Vec<f32> =
                (first..=last).map(|place| (1. - (place as f32 - middle).abs() / reach).max(0.)).collect();
            let whole: f32 = shares.iter().sum();
            shares.iter_mut().for_each(|share| *share /= whole);
            Pull { first, shares }
        })
        .collect()
}

fn lay_over(pixels: &mut [u8], size: (u32, u32), black: &[u8], white: &[u8], own: (u32, u32)) {
    let (width, own_width) = (size.0 as usize, own.0 as usize);
    let across = pulls(own_width, width);
    let clear = |y: usize| {
        let row = y * own_width * 3..(y + 1) * own_width * 3;
        black[row.clone()].iter().all(|part| *part == 0) && white[row].iter().all(|part| *part == 255)
    };
    let clear: Vec<bool> = (0..own.1 as usize).map(clear).collect();
    let mut line = vec![[0f32; 4]; own_width];
    for (y, down) in pulls(own.1 as usize, size.1 as usize).iter().enumerate() {
        if clear[down.first..down.first + down.shares.len()].iter().all(|clear| *clear) {
            continue;
        }
        line.fill([0.; 4]);
        for (place, share) in down.shares.iter().enumerate() {
            let from = (down.first + place) * own_width * 3;
            let rows = black[from..].as_chunks::<3>().0.iter().zip(white[from..].as_chunks::<3>().0);
            for (sum, (dark, light)) in line.iter_mut().zip(rows) {
                sum[0] += dark[0] as f32 * share;
                sum[1] += dark[1] as f32 * share;
                sum[2] += dark[2] as f32 * share;
                sum[3] += light[1].saturating_sub(dark[1]) as f32 * share;
            }
        }
        let row = &mut pixels[y * width * 3..(y + 1) * width * 3];
        for (pixel, pull) in row.as_chunks_mut::<3>().0.iter_mut().zip(&across) {
            let mut sum = [0f32; 4];
            for (from, share) in line[pull.first..].iter().zip(&pull.shares) {
                for (sum, from) in sum.iter_mut().zip(from) {
                    *sum += from * share;
                }
            }
            for (part, over) in pixel.iter_mut().zip(sum) {
                *part = (*part as f32 * sum[3] / 255. + over + 0.5) as u8;
            }
        }
    }
}

pub fn name(title: &str, episode: &str, seconds: f64) -> String {
    let whole = seconds.max(0.) as u64;
    let at = format!("{}m{:02}s", whole / 60, whole % 60);
    let parts: Vec<&str> = [title, episode, &at].into_iter().filter(|part| !part.is_empty()).collect();
    let illegal = |letter: char| letter.is_control() || r#"\/:*?"<>|"#.contains(letter);
    let plain = parts.join(" - ").replace(illegal, " ");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut size = 0;
    let short = plain.chars().take_while(|letter| {
        size += letter.len_utf16();
        size <= LONGEST_NAME
    });
    format!("{}.png", short.collect::<String>())
}

pub fn encode(snapshot: &Snapshot) -> Result<Vec<u8>> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, snapshot.width, snapshot.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&snapshot.pixels)?;
    writer.finish()?;
    Ok(file)
}

fn store(folder: &Path, name: &str, file: &[u8]) -> Result<PathBuf> {
    let stem = name.strip_suffix(".png").unwrap_or(name);
    for copy in 0..=MOST_COPIES {
        let path = folder.join(if copy == 0 { format!("{stem}.png") } else { format!("{stem} ({copy}).png") });
        let mut open = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(open) => open,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).context("saving the screenshot"),
        };
        if let Err(error) = open.write_all(file) {
            drop(open);
            let _ = std::fs::remove_file(&path);
            return Err(error).context("saving the screenshot");
        }
        return Ok(path);
    }
    bail!("too many screenshots have this name")
}

fn dib(snapshot: &Snapshot) -> Vec<u8> {
    let stride = (snapshot.width as usize * 3).next_multiple_of(4);
    let size = stride * snapshot.height as usize;
    let mut made = Vec::with_capacity(DIB_HEAD as usize + size);
    for part in [DIB_HEAD, snapshot.width, snapshot.height, 1 | 24 << 16, 0, size as u32, 0, 0, 0, 0] {
        made.extend(part.to_le_bytes());
    }
    for row in snapshot.pixels.chunks_exact(snapshot.width as usize * 3).rev() {
        made.extend(row.as_chunks::<3>().0.iter().flat_map(|[red, green, blue]| [*blue, *green, *red]));
        made.resize(made.len().next_multiple_of(4), 0);
    }
    made
}

fn hand_over(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let place = GlobalLock(memory);
        if place.is_null() {
            let _ = GlobalFree(Some(memory));
            bail!("no memory for the clipboard");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(error.into());
        }
    }
    Ok(())
}

struct Clipboard;

impl Clipboard {
    fn open() -> Result<Self> {
        for _ in 0..CLIPBOARD_TRIES {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(CLIPBOARD_WAIT);
        }
        Err(anyhow!("another app is using the clipboard"))
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn copy(snapshot: &Snapshot, file: &[u8]) -> Result<()> {
    let plain = dib(snapshot);
    let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let _open = Clipboard::open()?;
    unsafe { EmptyClipboard()? };
    if format != 0 {
        hand_over(format, file)?;
    }
    hand_over(DIB, &plain)
}

pub fn keep(snapshot: &Snapshot, folder: &Path, name: &str) -> Result<Saved> {
    let file = encode(snapshot)?;
    let path = store(folder, name, &file)?;
    Ok(Saved { path, copied: copy(snapshot, &file).is_ok() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_page() {
        assert_eq!(name("Show", "Episode 3", 725.9), "Show - Episode 3 - 12m05s.png");
        assert_eq!(name("Re:Zero / What?", "", 0.), "Re Zero What - 0m00s.png");
        assert_eq!(name("A\tB\n", "\"Yes\" <1|2>", 3661.), "A B - Yes 1 2 - 61m01s.png");
        assert_eq!(name(&"x".repeat(300), "", 1.), format!("{}.png", "x".repeat(150)));
        assert_eq!(name(&"\u{1F600}".repeat(100), "", 1.).chars().count(), 75 + 4);
    }

    #[test]
    fn stretched_pixels_give_the_full_size() {
        let place = |shape: f64| {
            move |room: (u32, u32)| {
                let (width, height) = (room.0 as f64, room.1 as f64);
                if width / height > shape {
                    (0., 0., (height * shape).round() as f32, height as f32)
                } else {
                    (0., 0., width as f32, (width / shape).round() as f32)
                }
            }
        };
        assert_eq!(full_size((1920, 1080), place(16. / 9.)), (1920, 1080));
        assert_eq!(full_size((720, 480), place(16. / 9.)), (853, 480));
        assert_eq!(full_size((720, 480), place(4. / 3.)), (720, 540));
        assert_eq!(full_size((1440, 1080), place(16. / 9.)), (1920, 1080));
    }

    #[test]
    fn picture_subtitles_follow_the_film() {
        let film = (0., 140., 1920., 800.);
        assert_eq!(moved(film, film, (3840, 1600)), (0., 0., 3840., 1600.));
        assert_eq!(moved((0., 0., 1920., 1080.), film, (1920, 800)), (0., -140., 1920., 1080.));
    }

    #[test]
    fn subtitles_drawn_smaller_still_cover_the_same_part() {
        let mut pixels = vec![100u8; 8 * 8 * 3];
        let (mut black, mut white) = (vec![0u8; 4 * 4 * 3], vec![255u8; 4 * 4 * 3]);
        for x in 0..4 {
            let at = (3 * 4 + x) * 3;
            black[at..at + 3].copy_from_slice(&[200, 50, 0]);
            white[at..at + 3].copy_from_slice(&[200, 50, 0]);
        }
        lay_over(&mut pixels, (8, 8), &black, &white, (4, 4));
        assert!(pixels[..4 * 8 * 3].iter().all(|part| *part == 100));
        assert_eq!(pixels[7 * 8 * 3..7 * 8 * 3 + 3], [200, 50, 0]);
    }

    #[test]
    fn half_clear_ink_mixes_with_the_film() {
        let mut pixels = vec![200u8; 2 * 2 * 3];
        lay_over(&mut pixels, (2, 2), &[64; 12], &[191; 12], (2, 2));
        assert!(pixels.iter().all(|part| part.abs_diff(164) <= 1), "{pixels:?}");
    }

    #[test]
    fn the_file_holds_the_same_picture() {
        let pixels: Vec<u8> = (0..5 * 3 * 3).map(|at| (at * 5) as u8).collect();
        let snapshot = Snapshot { width: 5, height: 3, pixels };
        let file = encode(&snapshot).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().unwrap();
        let mut read = vec![0; reader.output_buffer_size().unwrap()];
        let about = reader.next_frame(&mut read).unwrap();
        assert_eq!((about.width, about.height, read), (5, 3, snapshot.pixels.clone()));
        let plain = dib(&snapshot);
        assert_eq!(plain.len(), 40 + 16 * 3);
        assert_eq!(plain[40..43], [snapshot.pixels[32], snapshot.pixels[31], snapshot.pixels[30]]);
    }

    #[test]
    fn a_second_screenshot_keeps_the_first() {
        let folder = std::env::temp_dir().join(format!("yoru-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = store(&folder, "Show - 0m01s.png", b"one").unwrap();
        let second = store(&folder, "Show - 0m01s.png", b"two").unwrap();
        assert_eq!(second.file_name().unwrap(), "Show - 0m01s (1).png");
        assert_eq!((std::fs::read(first).unwrap(), std::fs::read(second).unwrap()), (b"one".to_vec(), b"two".to_vec()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
