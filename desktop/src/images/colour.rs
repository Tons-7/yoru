use gpui::{Background, Hsla, Rgba, linear_color_stop, linear_gradient};

const SLANT: f32 = 160.;
const READABLE: f32 = 0.6;

pub type Colour = [u8; 3];

pub fn read(text: &str) -> Option<Colour> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

pub fn tint(colour: Colour, alpha: f32) -> Hsla {
    let [r, g, b] = colour.map(|part| part as f32 / 255.);
    Rgba { r, g, b, a: alpha }.into()
}

pub fn readable(colour: Colour) -> Hsla {
    let [mut r, mut g, mut b] = colour.map(|part| part as f32 / 255.);
    for _ in 0..8 {
        if 0.2126 * r + 0.7152 * g + 0.0722 * b >= READABLE {
            break;
        }
        [r, g, b] = [r, g, b].map(|part| part + (1. - part) * 0.25);
    }
    Rgba { r, g, b, a: 1. }.into()
}

pub fn waiting(colour: Colour) -> Background {
    linear_gradient(SLANT, linear_color_stop(tint(colour, 0.32), 0.), linear_color_stop(tint(colour, 0.12), 1.))
}

pub fn average(pixels: &[u8]) -> Colour {
    let mut sums = [0u64; 3];
    let mut whole = 0u64;
    for pixel in pixels.as_chunks::<4>().0 {
        let [r, g, b, a] = pixel.map(u64::from);
        let vivid = r.max(g).max(b) - r.min(g).min(b);
        let weight = a * (32 + vivid);
        sums[0] += r * weight;
        sums[1] += g * weight;
        sums[2] += b * weight;
        whole += weight;
    }
    sums.map(|sum| sum.checked_div(whole).unwrap_or(0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_like_on_the_web() {
        assert_eq!(read("#e4a15d"), Some([0xe4, 0xa1, 0x5d]));
        for broken in ["", "red", "#12345", "#zzzzzz", "#+12345", "e4a15d", "#é1234"] {
            assert_eq!(read(broken), None, "{broken}");
        }
        assert_eq!(tint([255, 0, 0], 0.5).a, 0.5);
    }

    #[test]
    fn dark_colours_become_readable() {
        for colour in [[0, 0, 0], [20, 10, 90], [255, 255, 255], [228, 161, 93]] {
            let light = Rgba::from(readable(colour));
            assert!(0.2126 * light.r + 0.7152 * light.g + 0.0722 * light.b >= 0.59, "{colour:?}");
        }
        let kept = Rgba::from(readable([200, 220, 200]));
        assert!((kept.g - 220. / 255.).abs() < 0.01);
    }

    #[test]
    fn the_average_leans_to_the_vivid_part() {
        assert_eq!(average(&[10, 20, 30, 255, 10, 20, 30, 255]), [10, 20, 30]);
        assert_eq!(average(&[]), [0, 0, 0]);
        assert_eq!(average(&[200, 100, 0, 0]), [0, 0, 0]);
        let [r, g, b] = average(&[128, 128, 128, 255, 255, 0, 0, 255]);
        assert!(r > 230 && g < 30 && b < 30);
    }
}
