use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
use flyhigh_engine::stream::{self, Generated, HeldFrames, IntervalKind, Mode, StreamOptions};
use flyhigh_engine::{EngineOptions, FrameFormat, Frames, Model, PreciseMotion, SessionOptions};

use super::super::gpu::Gpu;
use super::super::sharp::guarded;
use super::plan::Kind;
use super::share::{Canvas, Fence};

const MODEL: [&str; 3] = ["graph.json", "flyhighfg.json", "flyhighfg.bin"];
const KERNELS: &str = "kernels.txt";
const SPEAKS: (u32, u32) = (0, 26);
const REFINED: u32 = 2;
const HELD: HeldFrames = HeldFrames { mean: 0.0033, max: 0.06 };

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    model: PathBuf,
    pub tuning: PathBuf,
}

impl Files {
    pub fn in_folder(folder: &Path, tuning: PathBuf) -> Self {
        Self { model: folder.to_path_buf(), tuning }
    }

    pub fn missing(&self) -> Option<&'static str> {
        MODEL.into_iter().find(|file| !self.model.join(file).is_file())
    }
}

pub struct Library {
    pub speaks: (u32, u32),
}

impl Library {
    pub fn open(files: &Files) -> Result<Arc<Self>> {
        if let Some(file) = files.missing() {
            bail!("{file} is missing");
        }
        Ok(Arc::new(Self { speaks: SPEAKS }))
    }
}

fn tried<T>(gpu: &Gpu, work: impl FnOnce() -> Result<T>) -> Result<T> {
    guarded(gpu, "FlyHigh", || {
        catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("FlyHigh stopped by itself")))
    })
}

pub struct Engine {
    gpu: Gpu,
    engine: flyhigh_engine::Engine,
    model: Model,
    done: Arc<Fence>,
    kernels: PathBuf,
    kept: Cell<usize>,
}

impl Engine {
    pub fn open(gpu: &Gpu, _: Arc<Library>, files: &Files, _: &str, done: &Arc<Fence>) -> Result<Rc<Self>> {
        let model = Model::from_dir(&files.model)?;
        let options = EngineOptions {
            autotune: true,
            tensor_cores: true,
            tune_cache: Some(files.tuning.clone()),
            ..Default::default()
        };
        let own = gpu.clone();
        let engine = tried(gpu, || {
            flyhigh_engine::Engine::with_device(own.instance, own.adapter, own.device, own.queue, &options)
        })?;
        let kernels = files.tuning.join(KERNELS);
        let known = std::fs::read_to_string(&kernels).unwrap_or_default();
        tried(gpu, || Ok(engine.gpu().precompile_together(&known.lines().collect::<Vec<_>>())))?;
        Ok(Rc::new(Self { gpu: gpu.clone(), engine, model, done: done.clone(), kernels, kept: Cell::default() }))
    }

    fn remember(&self) {
        let mut used = self.engine.gpu().compiled_kernels();
        if self.kept.replace(used.len()) == used.len() {
            return;
        }
        used.sort_unstable();
        let used = used.join("\n");
        if std::fs::read_to_string(&self.kernels).is_ok_and(|before| before == used) {
            return;
        }
        let kept = self.kernels.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(error) = kept.and_then(|_| std::fs::write(&self.kernels, used)) {
            eprintln!("smooth motion's kernel list isn't kept: {error}");
        }
    }

    pub fn finish(&self, value: u64) -> Result<()> {
        self.done.mark(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ready {
    pub base: usize,
    pub start: f64,
    pub end: f64,
    pub replaced: bool,
}

pub struct Stream {
    engine: Rc<Engine>,
    stream: RefCell<stream::Stream>,
}

impl Stream {
    pub fn open(engine: &Rc<Engine>, size: (u32, u32), precise: bool, held: bool, deep: bool) -> Result<Self> {
        let format = if deep { FrameFormat::Rgba16Float } else { FrameFormat::Rgba8 };
        let picture = SessionOptions {
            precise_motion: if precise { PreciseMotion::On } else { PreciseMotion::Off },
            precise_iterations: REFINED,
            k: if precise { 0 } else { REFINED },
            nearest_source: true,
            static_protection: None,
            fast_render: deep,
            frames: Frames { format, ..Default::default() },
            ..SessionOptions::new(size.0, size.1)
        };
        let options = StreamOptions {
            mode: Mode::Video,
            cadence: held,
            held_frames: Some(HELD),
            inputs: 0,
            outputs: 0,
            ..Default::default()
        };
        let stream = tried(&engine.gpu, || stream::Stream::open(&engine.engine, &engine.model, &picture, &options))?;
        Ok(Self { engine: engine.clone(), stream: RefCell::new(stream) })
    }

    fn does<T>(&self, work: impl FnOnce(&mut stream::Stream, &flyhigh_engine::Gpu) -> Result<T>) -> Result<T> {
        tried(&self.engine.gpu, || work(&mut self.stream.borrow_mut(), self.engine.engine.gpu()))
    }

    pub fn add_input(&self, canvas: &Canvas) -> Result<usize> {
        self.does(|stream, _| stream.add_input_texture(canvas.texture.clone()))
    }

    pub fn add_output(&self, canvas: &Canvas) -> Result<usize> {
        self.does(|stream, _| stream.add_output_texture(canvas.texture.clone()))
    }

    pub fn warm_up(&self) -> Result<()> {
        self.does(|stream, gpu| stream.warm_up(gpu))?;
        self.engine.remember();
        Ok(())
    }

    pub fn next_input(&self, busy: &[u32]) -> Option<usize> {
        self.stream.borrow_mut().next_input(|slot| busy.contains(&(slot as u32)))
    }

    pub fn compare(&self, before: usize, slot: usize) -> Result<Kind> {
        let class =
            self.does(|stream, gpu| stream.classify(gpu, before, slot).map(|told| told.block(gpu)).transpose())?;
        self.engine.remember();
        Ok(match class.map(|class| class.kind) {
            Some(IntervalKind::Cut) => Kind::Cut,
            Some(IntervalKind::Hold) => Kind::Held,
            Some(IntervalKind::Motion) | None => Kind::Moving,
        })
    }

    pub fn push(&self, slot: usize, at: f64) -> Result<Option<Ready>> {
        self.does(|stream, gpu| {
            let push = stream.push(gpu, slot, at * 1000.)?;
            let Some(interval) = push.interval else { return Ok(None) };
            if push.stats_pending {
                stream.resolve_stats(gpu).context("reading how the picture moved")?;
            }
            Ok(Some(Ready {
                base: interval.base,
                start: interval.start_pts / 1000.,
                end: interval.end_pts / 1000.,
                replaced: stream.real_replaced(),
            }))
        })
    }

    pub fn make(&self, share: f32, out: usize) -> Result<bool> {
        self.does(|stream, gpu| Ok(stream.generate(gpu, share, out)? == Generated::Written))
    }

    pub fn reset(&self) -> Result<()> {
        self.stream.borrow_mut().reset();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_are_named() {
        let files = Files::in_folder(Path::new("Z:/nothing here"), PathBuf::new());
        assert_eq!(files.missing(), Some("graph.json"));
        assert!(Library::open(&files).err().unwrap().to_string().contains("graph.json is missing"));
    }
}
