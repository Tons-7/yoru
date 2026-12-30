use std::path::PathBuf;

pub type Size = (u32, u32);

pub fn folder() -> Option<PathBuf> {
    std::env::var_os("YORU_PAIRS").map(PathBuf::from)
}

pub fn keep(name: &str, size: Size, bytes: &[u8]) {
    let Some(folder) = folder() else { return };
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{name}.{}x{}", size.0, size.1)), bytes).unwrap();
}

pub fn note(name: &str, words: &str) {
    let Some(folder) = folder() else { return };
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{name}.txt")), words).unwrap();
}

fn drawn(size: Size, light: f32) -> Vec<u8> {
    let short = size.0.min(size.1) as f32;
    let mut noise = 7u32;
    let mut pixels = Vec::with_capacity(size.0 as usize * size.1 as usize * 4);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (across, down) = (x as f32 / short, y as f32 / short);
            let far = ((across - 0.9).powi(2) + (down - 0.5).powi(2)).sqrt();
            let mut color = if far < 0.35 {
                [0.93, 0.74, 0.62]
            } else if (across * 3. + down).fract() < 0.5 {
                [0.25 + 0.4 * down, 0.45, 0.8 - 0.3 * down]
            } else {
                [0.35, 0.62 - 0.4 * down, 0.3]
            };
            let ring = ((far - 0.35).abs() * short - 1.6).clamp(0., 1.);
            let slant = (((across * 0.8 + down * 0.6) * 9.).fract() - 0.5).abs() * short / 9.;
            let ink = ring * (slant - 0.9).clamp(0., 1.);
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = ((noise >> 24) as f32 / 255. - 0.5) * 0.02;
            for part in &mut color {
                *part = ((*part * (0.12 + 0.88 * ink) + grain) * light).clamp(0., 1.);
            }
            pixels.extend(color.map(|part| (part * 255. + 0.5) as u8));
            pixels.push(255);
        }
    }
    pixels
}

pub fn scene(size: Size) -> Vec<u8> {
    let real = folder().and_then(|folder| std::fs::read(folder.join(format!("input.{}x{}", size.0, size.1))).ok());
    real.filter(|real| real.len() == size.0 as usize * size.1 as usize * 4).unwrap_or_else(|| drawn(size, 1.))
}

pub fn flashing(size: Size, at: usize) -> Vec<u8> {
    drawn(size, if at < 6 || at % 2 == 0 { 0.35 } else { 1. })
}
