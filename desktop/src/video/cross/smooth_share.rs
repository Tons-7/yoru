use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use wgpu::{TextureFormat, TextureUsages};

use super::super::gpu::{Gpu, Target, View};
use super::super::sharp::guarded;

const LOOK_AGAIN: Duration = Duration::from_micros(300);
const LONGEST: Duration = Duration::from_secs(10);

pub struct Canvas {
    pub texture: wgpu::Texture,
    pub view: View,
    pub target: Target,
}

impl Canvas {
    pub fn new(gpu: &Gpu, size: (u32, u32), deep: bool) -> Result<Self> {
        let format = if deep { TextureFormat::Rgba16Float } else { TextureFormat::Rgba8Unorm };
        let usage = TextureUsages::TEXTURE_BINDING
            | TextureUsages::STORAGE_BINDING
            | TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST;
        let texture = guarded(gpu, "picture memory for smooth motion", || gpu.texture(size, format, usage))?;
        let view = texture.create_view(&Default::default());
        Ok(Self { target: Target { view: view.clone(), format, size }, texture, view })
    }

    pub fn copy_from(&self, gpu: &Gpu, other: &Self) {
        let mut orders = gpu.orders();
        orders.copy_texture_to_texture(
            other.texture.as_image_copy(),
            self.texture.as_image_copy(),
            self.texture.size(),
        );
        gpu.queue.submit([orders.finish()]);
    }
}

pub struct Fence {
    gpu: Gpu,
    reached: Arc<AtomicU64>,
}

impl Fence {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        Ok(Self { gpu: gpu.clone(), reached: Arc::default() })
    }

    pub fn mark(&self, value: u64) -> Result<()> {
        let reached = self.reached.clone();
        self.gpu.queue.on_submitted_work_done(move || {
            reached.fetch_max(value, Ordering::AcqRel);
        });
        Ok(())
    }

    pub fn order_after(&self, _: u64) {}

    pub fn reached(&self) -> u64 {
        let _ = self.gpu.poll(wgpu::PollType::Poll);
        self.reached.load(Ordering::Acquire)
    }

    pub fn wait(&self, value: u64, stopped: impl Fn() -> bool) -> Result<bool> {
        let until = Instant::now() + LONGEST;
        loop {
            if self.reached() >= value {
                return Ok(true);
            }
            if self.gpu.is_lost() {
                bail!("the graphics card was reset");
            }
            if stopped() {
                return Ok(false);
            }
            if Instant::now() > until {
                bail!("the graphics card didn't answer in time");
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    }
}

pub struct Pen(Gpu);

impl Pen {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        Ok(Self(gpu.clone()))
    }

    pub fn draw<T>(&self, draw: impl FnOnce(&Gpu) -> Result<T>) -> Result<T> {
        guarded(&self.0, "drawing for smooth motion", || draw(&self.0))
    }
}

pub fn card(gpu: &Gpu) -> Result<(String, String)> {
    Ok((gpu.name.to_string(), String::new()))
}

pub fn memory(_: &Gpu) -> Option<(u64, u64)> {
    None
}

pub fn is_lost(gpu: &Gpu) -> bool {
    gpu.is_lost()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_reached_when_the_card_is_done() {
        let Ok(gpu) = Gpu::open() else { return };
        let fence = Fence::new(&gpu).unwrap();
        let (from, to) = (Canvas::new(&gpu, (64, 32), false).unwrap(), Canvas::new(&gpu, (64, 32), false).unwrap());
        gpu.fill(&from.texture, &[77; 64 * 32 * 4], 64 * 4);
        to.copy_from(&gpu, &from);
        assert_eq!(fence.reached(), 0);
        fence.mark(3).unwrap();
        assert!(fence.wait(3, || false).unwrap());
        assert_eq!(fence.reached(), 3);
        assert!(!fence.wait(4, || true).unwrap());
        let read = gpu.start_read(&to.texture).unwrap().finish().unwrap();
        assert!(read.iter().all(|value| *value == 77));
    }
}
