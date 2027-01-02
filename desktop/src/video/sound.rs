use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig};

use super::clock::Clock;

const FADE: f32 = 0.005;
pub const GAP: f64 = 0.04;
const LONGEST_GAP: f64 = 30.;
const BLEND: f64 = 0.01;

struct Run {
    frames: usize,
    step: f64,
}

pub struct Ring {
    samples: VecDeque<f32>,
    tail: VecDeque<f32>,
    blend: usize,
    runs: VecDeque<Run>,
    end: f64,
    rate: f64,
    speed: f64,
    exact: bool,
}

impl Ring {
    pub fn new() -> Self {
        Self {
            samples: VecDeque::new(),
            tail: VecDeque::new(),
            blend: 0,
            runs: VecDeque::new(),
            end: 0.,
            rate: 48000.,
            speed: 1.,
            exact: true,
        }
    }

    pub fn clear(&mut self, at: f64) {
        self.samples.clear();
        self.tail.clear();
        self.runs.clear();
        self.end = at;
        self.exact = true;
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
    }

    fn step(&self) -> f64 {
        self.speed / self.rate
    }

    pub fn seconds(&self) -> f64 {
        self.runs.iter().map(|run| run.frames as f64 * run.step).sum()
    }

    fn frames_before(&self, at: f64) -> usize {
        let (mut left, mut frames) = (at - self.start(), 0);
        for run in &self.runs {
            let within = (left / run.step).round().max(0.) as usize;
            if within < run.frames {
                return frames + within;
            }
            left -= run.frames as f64 * run.step;
            frames += run.frames;
        }
        frames
    }

    fn grow(&mut self, frames: usize) {
        let step = self.step();
        self.end += frames as f64 * step;
        match self.runs.back_mut() {
            Some(run) if run.step == step => run.frames += frames,
            _ if frames > 0 => self.runs.push_back(Run { frames, step }),
            _ => {}
        }
    }

    fn start(&self) -> f64 {
        self.end - self.seconds()
    }

    pub fn end(&self) -> f64 {
        self.end
    }

    pub fn lasting(&self, samples: usize) -> f64 {
        (samples / 2) as f64 * self.step()
    }

    pub fn cut_after(&mut self, at: f64) {
        let (start, mut kept) = (self.start(), self.frames_before(at));
        self.exact = true;
        if kept * 2 < self.samples.len() {
            self.tail = self.samples.split_off(kept * 2);
            self.tail.truncate((BLEND * self.rate) as usize * 2);
            self.blend = self.tail.len();
            self.runs.retain_mut(|run| {
                run.frames = run.frames.min(kept);
                kept -= run.frames;
                run.frames > 0
            });
            self.end = start + self.seconds();
        }
    }

    fn add(&mut self, stereo: &[f32]) {
        for new in stereo {
            let old = self.tail.pop_front().unwrap_or(*new);
            let share = self.tail.len() as f32 / self.blend.max(1) as f32;
            self.samples.push_back(new + (old - new) * share);
        }
        self.grow(stereo.len() / 2);
    }

    pub fn skip_to(&mut self, at: f64) {
        if at <= self.start() {
            return;
        }
        let mut frames = self.frames_before(at);
        self.samples.drain(..frames * 2);
        self.runs.retain_mut(|run| {
            let gone = run.frames.min(frames);
            frames -= gone;
            run.frames -= gone;
            run.frames > 0
        });
        if self.samples.is_empty() {
            self.end = self.end.max(at);
            self.exact = true;
        }
    }

    pub fn push(&mut self, at: Option<f64>, stereo: &[f32]) {
        let mut stereo = stereo;
        if let Some(at) = at {
            let off = at - self.end;
            let small = if self.exact { 0. } else { GAP };
            if off > small {
                let frames = (off.min(LONGEST_GAP) / self.step()).round() as usize;
                self.samples.extend(std::iter::repeat_n(0., frames * 2));
                self.grow(frames);
            } else if off < -small {
                let early = ((-off / self.step()).round() as usize).saturating_mul(2).min(stereo.len());
                stereo = &stereo[early..];
            }
        }
        self.exact &= stereo.is_empty();
        self.add(stereo);
    }

    fn pop(&mut self) -> Option<[f32; 2]> {
        let left = self.samples.pop_front()?;
        if let Some(run) = self.runs.front_mut() {
            run.frames -= 1;
            if run.frames == 0 {
                self.runs.pop_front();
            }
        }
        Some([left, self.samples.pop_front().unwrap_or(left)])
    }
}

pub struct Shared {
    pub ring: Mutex<Ring>,
    pub clock: Clock,
    pub volume: AtomicU32,
    pub lost: AtomicBool,
    pub absent: AtomicBool,
    pub resting: AtomicBool,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            ring: Mutex::new(Ring::new()),
            clock: Clock::new(),
            volume: AtomicU32::new(1f32.to_bits()),
            lost: AtomicBool::new(false),
            absent: AtomicBool::new(false),
            resting: AtomicBool::new(false),
        }
    }

    fn restart(&self, rate: u32) {
        let mut ring = self.ring.lock().expect("sound");
        ring.clear(self.clock.now());
        ring.rate = rate as f64;
    }

    pub fn pass(&self, speed: f64) {
        let mut ring = self.ring.lock().expect("sound");
        let unheard = self.absent.load(Ordering::Acquire) || self.lost.load(Ordering::Acquire);
        if unheard {
            ring.skip_to(self.clock.now());
        }
        if unheard || ring.samples.is_empty() {
            self.clock.set_speed(speed);
        }
    }
}

pub struct Speaker {
    stream: cpal::Stream,
    pub rate: u32,
}

fn place<T: SizedSample + FromSample<f32>>(out: &mut [T], [left, right]: [f32; 2]) {
    match out {
        [only] => *only = T::from_sample((left + right) / 2.),
        [first, second, rest @ ..] => {
            *first = T::from_sample(left);
            *second = T::from_sample(right);
            rest.fill(T::from_sample(0.));
        }
        [] => {}
    }
}

fn fill<T: SizedSample + FromSample<f32>>(
    out: &mut [T],
    channels: usize,
    delay: f64,
    step: f32,
    gain: &mut f32,
    shared: &Shared,
) {
    let running = shared.clock.running();
    let volume = f32::from_bits(shared.volume.load(Ordering::Relaxed));
    let mut ring = shared.ring.lock().expect("sound");
    let start = ring.start();
    let speed = ring.runs.front().map(|run| run.step * ring.rate);
    for slot in out.chunks_mut(channels) {
        let aim = if running { volume } else { 0. };
        *gain += (aim - *gain).clamp(-step, step);
        let sample = if running || *gain > 0. { ring.pop() } else { None };
        place(slot, sample.map_or([0.; 2], |both| both.map(|one| if one.is_finite() { one * *gain } else { 0. })));
    }
    drop(ring);
    if let Some(speed) = speed.filter(|_| running) {
        shared.clock.follow(start - delay * speed, speed);
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream> {
    let channels = config.channels as usize;
    let step = 1. / (FADE * config.sample_rate as f32);
    let mut gain = 0.;
    let trouble = shared.clone();
    let stream = device.build_output_stream::<T, _, _>(
        config,
        move |out, info: &OutputCallbackInfo| {
            let time = info.timestamp();
            let delay = time.playback.saturating_duration_since(time.callback).as_secs_f64();
            fill(out, channels, delay, step, &mut gain, &shared);
        },
        move |error| {
            use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
            if !matches!(error.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                trouble.lost.store(true, Ordering::Release);
            }
        },
        None,
    )?;
    Ok(stream)
}

impl Speaker {
    pub fn open(shared: &Arc<Shared>) -> Result<Self> {
        let device = cpal::default_host().default_output_device().context("no sound output")?;
        let config = device.default_output_config()?;
        let format = config.sample_format();
        let config: StreamConfig = config.into();
        let rate = config.sample_rate;
        shared.lost.store(false, Ordering::Release);
        let sound = shared.clone();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, sound)?,
            SampleFormat::I32 => build::<i32>(&device, config, sound)?,
            SampleFormat::I16 => build::<i16>(&device, config, sound)?,
            other => bail!("this sound output uses {other}, which isn't supported"),
        };
        shared.restart(rate);
        stream.play()?;
        Ok(Self { stream, rate })
    }

    pub fn rest(&self) -> bool {
        self.stream.pause().is_ok()
    }

    pub fn wake(&self) -> Result<()> {
        Ok(self.stream.play()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(rate: f64) -> Ring {
        Ring { rate, ..Ring::new() }
    }

    #[test]
    fn late_sound_leaves_silence_before_it() {
        let mut ring = ring(100.);
        ring.push(Some(0.5), &[1.; 20]);
        assert_eq!(ring.samples.len(), 120);
        assert_eq!(ring.samples[99], 0.);
        assert_eq!(ring.samples[100], 1.);
        assert!((ring.end - 0.6).abs() < 1e-9);
        assert!(ring.start().abs() < 1e-9);
    }

    #[test]
    fn sound_before_the_place_is_cut_off() {
        let mut ring = ring(100.);
        ring.clear(10.);
        ring.push(Some(9.9), &[1.; 40]);
        assert_eq!(ring.samples.len(), 20);
        assert!((ring.start() - 10.).abs() < 1e-9);
    }

    #[test]
    fn stepping_through_frames_takes_the_sound_along() {
        let mut ring = ring(100.);
        ring.push(Some(0.), &[1.; 40]);
        ring.skip_to(0.05);
        assert_eq!(ring.samples.len(), 30);
        assert!((ring.start() - 0.05).abs() < 1e-9);
        ring.skip_to(0.01);
        assert_eq!(ring.samples.len(), 30);
        ring.skip_to(0.5);
        assert!(ring.samples.is_empty() && ring.start() == 0.5);
    }

    #[test]
    fn small_timing_errors_do_not_cut_sound() {
        let mut ring = ring(100.);
        ring.push(Some(0.), &[1.; 20]);
        ring.push(Some(0.09), &[1.; 20]);
        ring.push(Some(0.22), &[1.; 20]);
        assert_eq!(ring.samples.len(), 60);
    }

    #[test]
    fn the_first_sound_after_a_jump_sits_exactly_in_place() {
        let mut ring = ring(100.);
        ring.clear(10.);
        ring.push(Some(9.7), &[1.; 40]);
        ring.push(Some(9.97), &[1.; 40]);
        assert_eq!(ring.samples.len(), 34);
        assert!((ring.start() - 10.).abs() < 1e-9 && (ring.end - 10.17).abs() < 1e-9);
        ring.clear(20.);
        ring.push(Some(20.03), &[1.; 40]);
        assert_eq!(ring.samples.iter().position(|one| *one == 1.), Some(6));
    }

    #[test]
    fn a_very_late_start_never_moves_the_place() {
        let mut ring = ring(100.);
        ring.push(Some(60.), &[1.; 20]);
        assert!(ring.start().abs() < 1e-9);
    }

    #[test]
    fn another_track_takes_over_without_a_hole() {
        let mut ring = ring(1000.);
        ring.push(Some(0.), &[1.; 1000]);
        ring.cut_after(0.3);
        assert!((ring.end - 0.3).abs() < 1e-9);
        ring.push(Some(0.25), &[0.; 1000]);
        assert_eq!(ring.samples.len(), 1500);
        assert!(ring.samples[599] == 1. && ring.samples[620] == 0.);
        let steps = ring.samples.iter().zip(ring.samples.iter().skip(1)).map(|(a, b)| (a - b).abs());
        assert!(steps.fold(0., f32::max) < 0.1);
    }

    #[test]
    fn new_sound_in_small_pieces_blends_in_once() {
        let mut ring = ring(1000.);
        ring.push(Some(0.), &[1.; 1000]);
        ring.cut_after(0.3);
        for _ in 0..20 {
            ring.push(None, &[0.; 6]);
        }
        let ends: Vec<f32> = ring.samples.iter().skip(598).copied().collect();
        assert!(ends.windows(2).all(|pair| pair[1] <= pair[0] && pair[0] - pair[1] < 0.1));
        assert_eq!(ends.last(), Some(&0.));
    }

    #[test]
    fn without_an_output_the_clock_uses_the_sound_up() {
        let shared = Shared::new();
        shared.ring.lock().unwrap().push(Some(0.), &[1.; 96000]);
        shared.clock.jump(0.75);
        shared.pass(1.);
        assert!((shared.ring.lock().unwrap().seconds() - 1.).abs() < 1e-9);
        shared.absent.store(true, Ordering::Release);
        shared.pass(1.);
        assert!((shared.ring.lock().unwrap().seconds() - 0.25).abs() < 1e-9);
    }

    #[test]
    fn faster_sound_covers_more_of_the_film() {
        let mut ring = ring(100.);
        ring.push(Some(0.), &[1.; 200]);
        ring.cut_after(0.5);
        ring.set_speed(2.);
        ring.push(Some(0.4), &[1.; 200]);
        assert_eq!(ring.samples.len(), 100 + 200 - 10);
        assert!((ring.end - 2.4).abs() < 1e-9 && ring.start().abs() < 1e-9);
        ring.skip_to(1.5);
        assert_eq!(ring.samples.len(), 90);
        assert!((ring.start() - 1.5).abs() < 1e-9);
        for _ in 0..45 {
            assert!(ring.pop().is_some());
        }
        assert!(ring.pop().is_none() && ring.runs.is_empty() && ring.seconds() == 0.);
    }

    #[test]
    fn a_pause_fades_out_and_keeps_the_rest() {
        let shared = Shared::new();
        shared.ring.lock().unwrap().push(Some(0.), &[1.; 2000]);
        let mut gain = 1.;
        let mut out = [9f32; 400];
        fill(&mut out, 2, 0., 0.01, &mut gain, &shared);
        assert!(out[0] > 0.9 && out[399] == 0. && gain == 0.);
        assert!(shared.ring.lock().unwrap().samples.len() >= 1790);
    }

    #[test]
    fn extra_speakers_stay_quiet_and_one_speaker_gets_both_sides() {
        let mut six = [9f32; 6];
        place(&mut six, [0.5, -0.5]);
        assert_eq!(six, [0.5, -0.5, 0., 0., 0., 0.]);
        let mut one = [9f32; 1];
        place(&mut one, [0.5, 0.1]);
        assert!((one[0] - 0.3).abs() < 1e-6);
    }
}
