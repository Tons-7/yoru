use image::RgbaImage;

struct Reach {
    from: usize,
    parts: Vec<f32>,
}

fn curve(away: f32) -> f32 {
    let away = away.abs();
    if away < 1. {
        (1.5 * away - 2.5) * away * away + 1.
    } else if away < 2. {
        ((-0.5 * away + 2.5) * away - 4.) * away + 2.
    } else {
        0.
    }
}

fn reaches(from: u32, to: u32) -> Vec<Reach> {
    let scale = from as f32 / to as f32;
    let spread = scale.max(1.);
    let last = from as i64 - 1;
    let one = |place: u32| {
        let middle = (place as f32 + 0.5) * scale - 0.5;
        let low = (((middle - 2. * spread).ceil() as i64).max(0)).min(last);
        let high = ((middle + 2. * spread).floor() as i64).clamp(low, last);
        let mut parts: Vec<f32> = (low..=high).map(|at| curve((at as f32 - middle) / spread)).collect();
        let whole: f32 = parts.iter().sum();
        let count = parts.len() as f32;
        for part in &mut parts {
            *part = if whole.abs() > f32::EPSILON { *part / whole } else { 1. / count };
        }
        Reach { from: low as usize, parts }
    };
    (0..to).map(one).collect()
}

pub fn scale(picture: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (wide, tall) = picture.dimensions();
    if wide == 0 || tall == 0 || width == 0 || height == 0 {
        return RgbaImage::new(width, height);
    }
    let (across, down) = (reaches(wide, width), reaches(tall, height));
    let line = wide as usize * 4;
    let source = picture.as_raw();
    let mut row = vec![0f32; line];
    let mut out = RgbaImage::new(width, height);
    for (reach, out) in down.iter().zip(out.chunks_exact_mut(width as usize * 4)) {
        row.fill(0.);
        let lines = source[reach.from * line..].chunks_exact(line);
        for (part, from) in reach.parts.iter().zip(lines) {
            for (sum, byte) in row.iter_mut().zip(from) {
                *sum += *byte as f32 * part;
            }
        }
        let pixels = row.as_chunks::<4>().0;
        for (reach, out) in across.iter().zip(out.as_chunks_mut::<4>().0) {
            let mut sum = [0.5f32; 4];
            for (part, pixel) in reach.parts.iter().zip(&pixels[reach.from..]) {
                for side in 0..4 {
                    sum[side] += pixel[side] * part;
                }
            }
            *out = sum.map(|side| side as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use image::Rgba;
    use image::imageops::{self, FilterType};

    use super::*;
    use crate::images::decode::tests::sample;

    #[test]
    fn plain_colours_stay_the_same() {
        let picture = RgbaImage::from_pixel(97, 53, Rgba([12, 200, 255, 255]));
        for (width, height) in [(1, 1), (10, 7), (97, 53), (300, 200), (1, 90)] {
            let small = scale(&picture, width, height);
            assert_eq!(small.dimensions(), (width, height));
            assert!(small.pixels().all(|pixel| pixel.0 == [12, 200, 255, 255]), "{width} x {height}");
        }
    }

    #[test]
    fn it_matches_the_known_good_way() {
        let picture = image::DynamicImage::from(sample(230, 325, 3)).into_rgba8();
        for (width, height) in [(160, 226), (60, 90), (229, 324), (460, 650)] {
            let ours = scale(&picture, width, height);
            let known = imageops::resize(&picture, width, height, FilterType::CatmullRom);
            let furthest = ours.as_raw().iter().zip(known.as_raw()).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(furthest <= Some(2), "{width} x {height}: {furthest:?}");
        }
    }
}
