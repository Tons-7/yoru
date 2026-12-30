use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

const LARGEST: u32 = 16384;
const LONGEST_NAME: usize = 150;
const MOST_COPIES: u32 = 999;

pub type Area = (f32, f32, f32, f32);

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

pub fn fits(size: (u32, u32)) -> bool {
    (1..=LARGEST).contains(&size.0) && (1..=LARGEST).contains(&size.1)
}

pub fn full_size(film: (u32, u32), place: impl Fn((u32, u32)) -> Area) -> (u32, u32) {
    let wide = place((LARGEST, film.1)).2.round() as u32;
    if wide >= film.0 { (wide, film.1) } else { (film.0, place((film.0, LARGEST)).3.round() as u32) }
}

pub fn moved(area: Area, film: Area, size: (u32, u32)) -> Area {
    let (across, down) = (size.0 as f32 / film.2.max(1.), size.1 as f32 / film.3.max(1.));
    ((area.0 - film.0) * across, (area.1 - film.1) * down, area.2 * across, area.3 * down)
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

pub fn lay_over(pixels: &mut [u8], size: (u32, u32), black: &[u8], white: &[u8], own: (u32, u32)) {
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

fn encode(snapshot: &Snapshot) -> Result<Vec<u8>> {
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

pub fn save(
    snapshot: &Snapshot,
    folder: &Path,
    name: &str,
    copy: impl FnOnce(&Snapshot, &[u8]) -> Result<()>,
) -> Result<Saved> {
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
        assert_eq!((about.width, about.height, read), (5, 3, snapshot.pixels));
    }

    #[test]
    fn a_second_screenshot_keeps_the_first_and_says_if_it_was_copied() {
        let folder = std::env::temp_dir().join(format!("yoru-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let snapshot = Snapshot { width: 1, height: 1, pixels: vec![9; 3] };
        let first = save(&snapshot, &folder, "Show - 0m01s.png", |_, _| Ok(())).unwrap();
        let before = std::fs::read(&first.path).unwrap();
        let other = Snapshot { pixels: vec![200; 3], ..snapshot };
        let second = save(&other, &folder, "Show - 0m01s.png", |_, _| bail!("busy")).unwrap();
        assert_eq!(second.path.file_name().unwrap(), "Show - 0m01s (1).png");
        assert_eq!((first.copied, second.copied), (true, false));
        assert!(std::fs::read(&first.path).unwrap() == before && std::fs::read(&second.path).unwrap() != before);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
