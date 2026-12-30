use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Result, anyhow, ensure};
use gpui::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage, imageops};

use super::colour::{self, Colour};
use super::scale::scale;
use super::want::{Fit, Want};

const LONGEST_SIDE: u32 = 16384;
const MOST_PIXELS: u64 = 40_000_000;
const MOST_MEMORY: u64 = 200 << 20;
const BIG_PIXELS: u64 = 4_000_000;
const WIDEST_CUT: u32 = 4;
const GLIMPSE: u32 = 12;
const BLUR: f32 = 1.6;

static BIG: Mutex<()> = Mutex::new(());

pub struct Ready {
    pub image: Arc<RenderImage>,
    pub bytes: usize,
    pub colour: Colour,
    pub glimpse: Arc<RenderImage>,
}

pub fn size_of(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

pub fn known(bytes: &[u8]) -> bool {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    matches!(image::guess_format(bytes), Ok(Jpeg | Png | WebP | Gif))
}

fn open(bytes: &[u8]) -> Result<DynamicImage> {
    ensure!(known(bytes), "not a picture we show");
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LONGEST_SIDE);
    limits.max_image_height = Some(LONGEST_SIDE);
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let pixels = width as u64 * height as u64;
    ensure!(width > 0 && height > 0, "an empty picture");
    ensure!(pixels <= MOST_PIXELS && decoder.total_bytes() <= MOST_MEMORY, "{width} x {height} is too large");
    let turned = decoder.orientation()?;
    let _alone = (pixels > BIG_PIXELS).then(|| BIG.lock().unwrap_or_else(PoisonError::into_inner));
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    Ok(picture)
}

fn room(size: (u32, u32), want: &Want) -> (u32, u32) {
    let (across, down) = (want.width as f64 / size.0 as f64, want.height as f64 / size.1 as f64);
    let scale = match want.fit {
        Fit::Fill => across.max(down),
        Fit::Whole => across.min(down),
    }
    .min(1.);
    let part = |side: u32| ((side as f64 * scale).round() as u32).max(1);
    (part(size.0), part(size.1))
}

fn cut(picture: DynamicImage, want: &Want) -> DynamicImage {
    let (width, height) = (picture.width(), picture.height());
    let (across, down) = room((width, height), want);
    let keep = |side: u32, shown: u32, wanted: u32| {
        let most = wanted.saturating_mul(WIDEST_CUT);
        if shown <= most { side } else { ((side as u64 * most as u64 / shown as u64) as u32).max(1) }
    };
    let (wide, tall) = (keep(width, across, want.width), keep(height, down, want.height));
    if want.fit == Fit::Whole || (wide, tall) == (width, height) {
        return picture;
    }
    picture.crop_imm((width - wide) / 2, (height - tall) / 2, wide, tall)
}

fn spread(picture: &mut RgbaImage) {
    for pixel in picture.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        for part in &mut pixel[..3] {
            *part = ((*part as u32 * alpha + 127) / 255) as u8;
        }
    }
}

fn gather(picture: &mut RgbaImage) {
    for pixel in picture.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        for part in &mut pixel[..3] {
            *part = (*part as u32 * 255 + alpha / 2).checked_div(alpha).unwrap_or(0).min(255) as u8;
        }
    }
}

fn shrink(picture: DynamicImage, want: &Want) -> RgbaImage {
    let picture = cut(picture, want);
    let (width, height) = room((picture.width(), picture.height()), want);
    let clear = picture.color().has_alpha();
    let mut picture = picture.into_rgba8();
    if (width, height) == picture.dimensions() {
        return picture;
    }
    if clear {
        spread(&mut picture);
    }
    let (rough_width, rough_height) = (width.saturating_mul(2), height.saturating_mul(2));
    if picture.width() > rough_width.saturating_mul(2) && picture.height() > rough_height.saturating_mul(2) {
        picture = imageops::thumbnail(&picture, rough_width, rough_height);
    }
    let mut picture = scale(&picture, width, height);
    if clear {
        gather(&mut picture);
    }
    picture
}

fn soften(picture: &RgbaImage) -> RgbaImage {
    let blurred = imageops::fast_blur(picture, BLUR);
    scale(&blurred, blurred.width() * 4, blurred.height() * 4)
}

fn glimpse(picture: &RgbaImage) -> RgbaImage {
    let long = picture.width().max(picture.height()).max(1);
    let part = |side: u32| (side * GLIMPSE / long).clamp(1, side.max(1));
    let small = imageops::thumbnail(picture, part(picture.width()), part(picture.height()));
    scale(&small, small.width() * 3, small.height() * 3)
}

pub fn paintable(mut picture: RgbaImage) -> Arc<RenderImage> {
    for pixel in picture.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(picture)]))
}

fn work(bytes: &[u8], want: &Want) -> Result<Ready> {
    let mut picture = shrink(open(bytes)?, want);
    if want.soft {
        picture = soften(&picture);
    }
    let colour = colour::average(&picture);
    let glimpse = paintable(glimpse(&picture));
    let image = paintable(picture);
    Ok(Ready { bytes: size_of(&image), image, colour, glimpse })
}

fn carefully<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("the picture is broken")))
}

pub fn prepare(bytes: &[u8], want: &Want) -> Result<Ready> {
    carefully(|| work(bytes, want))
}

pub fn whole(bytes: &[u8]) -> Result<RgbaImage> {
    carefully(|| Ok(open(bytes)?.into_rgba8()))
}

#[cfg(test)]
pub mod tests {
    use image::codecs::gif::GifEncoder;
    use image::{Rgb, RgbImage, Rgba};

    use super::*;

    pub fn sample(width: u32, height: u32, seed: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let turn = seed as f32 * 0.7;
            let wave = ((u * 6. + turn).sin() * (v * 5. - turn).cos() * 0.5 + 0.5) * 170.;
            let grain = ((x * 31 + y * 17 + seed * 7) % 23) as f32;
            Rgb([wave + grain, (wave * (turn.sin() * 0.5 + 0.5)) + grain, 200. * v + grain].map(|part| part as u8))
        })
    }

    pub fn packed(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn fill(width: u32, height: u32) -> Want {
        Want { url: "a".into(), width, height, fit: Fit::Fill, soft: false }
    }

    fn dimensions(ready: &Ready) -> (i32, i32) {
        let size = ready.image.size(0);
        (size.width.0, size.height.0)
    }

    #[test]
    fn every_kind_is_shrunk_to_what_is_shown() {
        let picture = DynamicImage::from(sample(460, 650, 1));
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP, ImageFormat::Gif] {
            let source = if format == ImageFormat::Gif { picture.to_rgba8().into() } else { picture.clone() };
            let ready = prepare(&packed(&source, format), &fill(160, 256)).unwrap();
            assert_eq!(dimensions(&ready), (181, 256), "{format:?}");
            assert_eq!(ready.bytes, 181 * 256 * 4);
            assert!(size_of(&ready.glimpse) <= 36 * 36 * 4);
        }
    }

    #[test]
    fn small_pictures_are_never_blown_up() {
        let ready = prepare(&packed(&sample(100, 140, 1).into(), ImageFormat::Png), &fill(320, 512)).unwrap();
        assert_eq!(dimensions(&ready), (100, 140));
        let whole = Want::natural("a".into());
        let ready = prepare(&packed(&sample(2600, 600, 1).into(), ImageFormat::Jpeg), &whole).unwrap();
        assert_eq!(dimensions(&ready), (1280, 295));
    }

    #[test]
    fn very_wide_pictures_lose_their_ends() {
        let ready = prepare(&packed(&sample(9000, 100, 1).into(), ImageFormat::Jpeg), &fill(160, 256)).unwrap();
        assert_eq!(dimensions(&ready), (640, 100));
    }

    #[test]
    fn grey_and_deep_pictures_are_read() {
        let picture = DynamicImage::from(RgbImage::from_pixel(90, 90, Rgb([90, 90, 90])));
        let kinds = [
            (DynamicImage::from(picture.to_luma8()), ImageFormat::Jpeg),
            (DynamicImage::from(picture.to_luma8()), ImageFormat::Png),
            (DynamicImage::from(picture.to_luma_alpha8()), ImageFormat::Png),
            (DynamicImage::from(picture.to_rgb16()), ImageFormat::Png),
            (DynamicImage::from(picture.to_rgba16()), ImageFormat::Png),
        ];
        for (picture, format) in kinds {
            let ready = prepare(&packed(&picture, format), &fill(32, 32)).unwrap();
            assert!(ready.colour.iter().all(|part| part.abs_diff(90) <= 2), "{format:?} {:?}", ready.colour);
        }
    }

    #[test]
    fn colours_and_places_survive() {
        let mut picture = RgbImage::from_pixel(400, 400, Rgb([200, 40, 20]));
        for (_, _, pixel) in picture.enumerate_pixels_mut().filter(|(_, y, _)| *y >= 200) {
            *pixel = Rgb([10, 20, 180]);
        }
        let ready = prepare(&packed(&picture.into(), ImageFormat::Png), &fill(64, 64)).unwrap();
        let bytes = ready.image.as_bytes(0).unwrap();
        assert_eq!(&bytes[..4], [20, 40, 200, 255]);
        assert_eq!(&bytes[bytes.len() - 4..], [180, 20, 10, 255]);
    }

    #[test]
    fn clear_edges_keep_their_colour() {
        let picture =
            RgbaImage::from_fn(300, 300, |x, _| if x < 151 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 255, 0, 0]) });
        let ready = prepare(&packed(&picture.into(), ImageFormat::Png), &fill(64, 64)).unwrap();
        for pixel in ready.image.as_bytes(0).unwrap().as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 8) {
            assert!(pixel[1] < 20 && pixel[2] > 230, "{pixel:?}");
        }
        assert_eq!(ready.colour, [255, 0, 0]);
    }

    #[test]
    fn a_soft_copy_is_small_and_smooth() {
        let ready = prepare(&packed(&sample(1900, 400, 1).into(), ImageFormat::Jpeg), &Want::soft("a".into())).unwrap();
        assert_eq!(dimensions(&ready), (128, 28));
    }

    #[test]
    fn of_a_moving_picture_the_first_frame_is_shown() {
        let mut moving = Vec::new();
        let mut encoder = GifEncoder::new(&mut moving);
        for shade in [250u8, 5, 5, 5] {
            encoder.encode_frame(Frame::new(RgbaImage::from_pixel(90, 90, Rgba([shade, shade, shade, 255])))).unwrap();
        }
        drop(encoder);
        let ready = prepare(&moving, &fill(32, 32)).unwrap();
        assert_eq!(ready.image.frame_count(), 1);
        assert!(ready.colour[0] > 240);
    }

    fn png_head(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = packed(&sample(4, 4, 1).into(), ImageFormat::Png);
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        let mut crc = !0u32;
        for byte in &bytes[12..29] {
            crc ^= *byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 1 { crc >> 1 ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        bytes
    }

    #[test]
    fn hostile_pictures_are_refused() {
        assert!(prepare(&png_head(4, 4), &fill(32, 32)).is_ok());
        for (width, height) in [(60000, 60000), (16384, 16384), (16384, 9000), (0, 10), (u32::MAX, 1)] {
            assert!(prepare(&png_head(width, height), &fill(32, 32)).is_err(), "{width} x {height}");
        }
        for text in ["", "a", "<html>no</html>", "<svg width='9' height='9'/>", "GIF89a", "RIFF1234WEBP"] {
            assert!(prepare(text.as_bytes(), &fill(32, 32)).is_err(), "{text}");
        }
        let odd = packed(&sample(40, 40, 1).into(), ImageFormat::Bmp);
        assert!(prepare(&odd, &fill(32, 32)).is_err());
    }

    #[test]
    fn damaged_pictures_never_stop_the_app() {
        let picture = DynamicImage::from(sample(64, 48, 1));
        let mut seed = 0x9e37_79b9u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP, ImageFormat::Gif] {
            let source = if format == ImageFormat::Gif { picture.to_rgba8().into() } else { picture.clone() };
            let good = packed(&source, format);
            for turn in 0..600 {
                let mut bad = good.clone();
                for _ in 0..1 + turn % 6 {
                    let at = next() % bad.len();
                    bad[at] = next() as u8;
                }
                if turn % 3 == 0 {
                    bad.truncate(next() % bad.len());
                }
                if let Ok(ready) = prepare(&bad, &fill(32, 32)) {
                    assert!(ready.bytes <= 128 * 128 * 4);
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn how_long_a_picture_takes() {
        let cases = [
            ("cover 460 x 650 for 160", sample(460, 650, 1), fill(160, 256)),
            ("cover 460 x 650 for 320", sample(460, 650, 1), fill(320, 512)),
            ("cover 230 x 325 for 160", sample(230, 325, 1), fill(160, 256)),
            ("banner 1900 x 400 for 1280", sample(1900, 400, 1), fill(1280, 384)),
            ("banner 1900 x 400 soft", sample(1900, 400, 1), Want::soft("a".into())),
            ("photo 6000 x 4000 for 320", sample(6000, 4000, 1), fill(320, 192)),
        ];
        for (name, picture, want) in cases {
            for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
                let bytes = packed(&picture.clone().into(), format);
                let turns = if picture.width() > 3000 { 3 } else { 25 };
                let mut open_times = Vec::new();
                let mut times = Vec::new();
                for _ in 0..turns {
                    let begun = std::time::Instant::now();
                    open(&bytes).unwrap();
                    open_times.push(begun.elapsed().as_secs_f64() * 1000.);
                    let begun = std::time::Instant::now();
                    prepare(&bytes, &want).unwrap();
                    times.push(begun.elapsed().as_secs_f64() * 1000.);
                }
                times.sort_by(f64::total_cmp);
                open_times.sort_by(f64::total_cmp);
                let (all, only) = (times[turns / 2], open_times[turns / 2]);
                println!("{name} {format:?} {} KB: {all:.2} ms, opening alone {only:.2} ms", bytes.len() / 1024);
            }
        }
    }
}
