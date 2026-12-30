use std::path::Path;

use anyhow::{Result, ensure};
use wgpu::{Color, LoadOp, TextureFormat};

use super::clipboard::copy;
use super::gpu::{Gpu, Reading, Target, paint};
use super::sharp::guarded;
use super::snapshot_file::{Area, Snapshot, fits, lay_over, moved, save};
pub use super::snapshot_file::{Saved, full_size, name};

pub struct Titles<'a> {
    pub film: Area,
    pub area: Area,
    pub any_size: bool,
    pub draw: &'a dyn Fn(&Target, Area),
}

struct Copied {
    reading: Reading,
    size: (u32, u32),
}

pub struct Pending {
    film: Copied,
    titles: Option<[Copied; 2]>,
}

fn drawn(gpu: &Gpu, size: (u32, u32), draw: impl FnOnce(&Target)) -> Result<Copied> {
    guarded(gpu, "drawing the screenshot", || {
        let target = gpu.target(size, TextureFormat::Bgra8Unorm)?;
        draw(&target);
        Ok(Copied { reading: gpu.start_read(target.view.texture())?, size })
    })
}

pub fn start(
    gpu: &Gpu,
    size: (u32, u32),
    film: impl FnOnce(&Target, (u32, u32)),
    titles: Option<Titles>,
) -> Result<Pending> {
    ensure!(fits(size), "no picture is shown yet");
    let own = titles.as_ref().map(|titles| (titles.film.2.round() as u32, titles.film.3.round() as u32));
    let direct = titles.as_ref().is_some_and(|titles| titles.any_size) || own == Some(size);
    let picture = drawn(gpu, size, |target| {
        film(target, size);
        if let Some(titles) = titles.as_ref().filter(|_| direct) {
            (titles.draw)(target, moved(titles.area, titles.film, size));
        }
    })?;
    let over = |titles: &Titles, own: (u32, u32), shade: Color| {
        drawn(gpu, own, |target| {
            let mut orders = gpu.orders();
            drop(paint(&mut orders, &target.view, LoadOp::Clear(shade)));
            gpu.queue.submit([orders.finish()]);
            (titles.draw)(target, moved(titles.area, titles.film, own));
        })
    };
    let titles = match (titles, own) {
        (Some(titles), Some(own)) if !direct && fits(own) => {
            Some([over(&titles, own, Color::BLACK)?, over(&titles, own, Color::WHITE)?])
        }
        _ => None,
    };
    Ok(Pending { film: picture, titles })
}

impl Copied {
    fn pixels(self) -> Result<Vec<u8>> {
        let pixels = self.reading.finish()?;
        Ok(pixels.as_chunks::<4>().0.iter().flat_map(|[blue, green, red, _]| [*red, *green, *blue]).collect())
    }
}

impl Pending {
    pub fn finish(self) -> Result<Snapshot> {
        let size = self.film.size;
        let mut pixels = self.film.pixels()?;
        if let Some([black, white]) = self.titles {
            let own = black.size;
            lay_over(&mut pixels, size, &black.pixels()?, &white.pixels()?, own);
        }
        Ok(Snapshot { width: size.0, height: size.1, pixels })
    }
}

pub fn keep(snapshot: &Snapshot, folder: &Path, name: &str) -> Result<Saved> {
    save(snapshot, folder, name, copy)
}
