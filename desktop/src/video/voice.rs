use std::collections::VecDeque;
use std::f64::consts::PI;
use std::mem::swap;

const SWITCH: f64 = 0.02;
const WARM: f64 = 0.4;
const LOUDEST: f32 = 100.;

const PRESENCE_AT: f64 = 2500.;
const PRESENCE_GAIN: f64 = 2.;
const VOICE: f32 = 2.;
const FADED_IN: f32 = 1. / 1.5;

const THRESHOLD: f64 = 0.0631;
const RATIO: f64 = 3.;
const ATTACK: f64 = 0.02;
const RELEASE: f64 = 0.25;
const MAKEUP: f64 = 2.;
const KNEE: f64 = 2.82843;

const CROSS_STRENGTH: f64 = 0.3;
const CROSS_AT: f64 = 1050.;
const CROSS_LEVEL: f64 = 0.9;

const LIMIT: f64 = 0.98;
const LOOK_AHEAD: f64 = 0.005;
const LET_GO: f64 = 0.05;

const HOP: f64 = 0.02;
const REACH: f64 = 0.012;
const THIN_RATE: u32 = 12000;
const NEAR: f32 = 0.02;
const SLOWEST: f64 = 0.5;
const FASTEST: f64 = 2.;
const QUIET: f32 = 1e-9;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Boost {
    #[default]
    Off,
    Medium,
    High,
}

impl Boost {
    fn decibels(self) -> f64 {
        match self {
            Self::Off => 0.,
            Self::Medium => 6.,
            Self::High => 12.,
        }
    }

    fn gain(self) -> f64 {
        10f64.powf(self.decibels() / 20.)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub speed: f64,
    pub dialogue: Boost,
    pub volume: Boost,
    pub night: bool,
    pub headphones: bool,
    pub mono: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { speed: 1., dialogue: Boost::Off, volume: Boost::Off, night: false, headphones: false, mono: false }
    }
}

impl Settings {
    pub fn sane(self) -> Self {
        let speed = if self.speed.is_finite() { self.speed.clamp(SLOWEST, FASTEST) } else { 1. };
        Self { speed, ..self }
    }

    fn filters(self) -> bool {
        Self { speed: 1., ..self } != Self::default()
    }
}

struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    held: [f64; 2],
}

impl Filter {
    fn new(b: [f64; 3], a: [f64; 3]) -> Self {
        Self { b: b.map(|one| one / a[0]), a: [a[1] / a[0], a[2] / a[0]], held: [0.; 2] }
    }

    fn presence(rate: f64) -> Self {
        let lift = 10f64.powf(PRESENCE_GAIN / 40.);
        let turn = 2. * PI * PRESENCE_AT / rate;
        let (width, middle) = (turn.sin() / 2., -2. * turn.cos());
        Self::new([1. + width * lift, middle, 1. - width * lift], [1. + width / lift, middle, 1. - width / lift])
    }

    fn cross(rate: f64) -> Self {
        let low = 10f64.powf(-0.75 * CROSS_STRENGTH);
        let turn = 2. * PI * CROSS_AT / rate;
        let width = low.sqrt() * turn.sin() * (low + 1. / low + 2.).sqrt();
        let (more, less, bend) = (low + 1., low - 1., turn.cos());
        Self::new(
            [low * (more - less * bend + width), 2. * low * (less - more * bend), low * (more - less * bend - width)],
            [more + less * bend + width, -2. * (less + more * bend), more + less * bend - width],
        )
    }

    fn pass(&mut self, sample: f64) -> f64 {
        let made = sample * self.b[0] + self.held[0];
        self.held[0] = sample * self.b[1] - made * self.a[0] + self.held[1];
        self.held[1] = sample * self.b[2] - made * self.a[1];
        made
    }

    fn settle(&mut self) {
        for held in &mut self.held {
            if held.abs() < 1e-30 {
                *held = 0.;
            }
        }
    }
}

struct Fourier {
    turns: Vec<[f32; 2]>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
}

impl Fourier {
    fn new(size: usize) -> Self {
        let turn = |at: usize| {
            let angle = -2. * PI * at as f64 / size as f64;
            [angle.cos() as f32, angle.sin() as f32]
        };
        Self { turns: (0..size / 2).map(turn).collect(), real: vec![0.; size], imaginary: vec![0.; size] }
    }

    fn run(&mut self, real: &mut Vec<f32>, imaginary: &mut Vec<f32>) {
        let half = self.turns.len();
        let mut stride = 1;
        while stride <= half {
            let (first, second) = (real.split_at(half), imaginary.split_at(half));
            let into = self.real.chunks_exact_mut(stride * 2).zip(self.imaginary.chunks_exact_mut(stride * 2));
            for (at, (to_real, to_imaginary)) in into.enumerate() {
                let from = at * stride;
                let [cos, sin] = self.turns[from];
                let (ar, br) = (&first.0[from..from + stride], &first.1[from..from + stride]);
                let (ai, bi) = (&second.0[from..from + stride], &second.1[from..from + stride]);
                let (sum_real, turned_real) = to_real.split_at_mut(stride);
                let (sum_imaginary, turned_imaginary) = to_imaginary.split_at_mut(stride);
                for one in 0..stride {
                    let (r, i) = (ar[one] - br[one], ai[one] - bi[one]);
                    sum_real[one] = ar[one] + br[one];
                    sum_imaginary[one] = ai[one] + bi[one];
                    turned_real[one] = r * cos - i * sin;
                    turned_imaginary[one] = r * sin + i * cos;
                }
            }
            swap(real, &mut self.real);
            swap(imaginary, &mut self.imaginary);
            stride *= 2;
        }
    }
}

struct Dialogue {
    step: usize,
    window: Vec<f32>,
    fourier: Fourier,
    left: Vec<f32>,
    right: Vec<f32>,
    centre: Vec<f32>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
    was_centre: Vec<f32>,
    was_side: Vec<f32>,
    speaking: f32,
    enhance: f32,
    share: f64,
    presence: Filter,
    waiting: Vec<f32>,
    early: usize,
}

impl Dialogue {
    fn new(rate: u32, boost: Boost) -> Self {
        let size: usize = match rate {
            0..=50000 => 2048,
            50001..=100000 => 4096,
            _ => 8192,
        };
        let enhance = if boost == Boost::High { 3. } else { 2. };
        Self {
            step: size / 4,
            window: (0..size).map(|at| (PI * at as f64 / (size - 1) as f64).sin() as f32).collect(),
            fourier: Fourier::new(size),
            left: vec![0.; size],
            right: vec![0.; size],
            centre: vec![0.; size],
            real: vec![0.; size],
            imaginary: vec![0.; size],
            was_centre: vec![0.; size / 2 + 1],
            was_side: vec![0.; size / 2 + 1],
            speaking: 0.,
            enhance,
            share: (boost.gain() - 1.) / enhance as f64,
            presence: Filter::presence(rate as f64),
            waiting: Vec::new(),
            early: 3,
        }
    }

    fn process(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        self.waiting.extend_from_slice(stereo);
        let block = self.step * 2;
        let whole = self.waiting.len() / block * block;
        for from in (0..whole).step_by(block) {
            self.take(from);
            self.find_centre();
            self.give(out);
        }
        self.waiting.drain(..whole);
        self.presence.settle();
    }

    fn take(&mut self, from: usize) {
        let kept = self.window.len() - self.step;
        for held in [&mut self.left, &mut self.right, &mut self.centre] {
            held.copy_within(self.step.., 0);
        }
        self.centre[kept..].fill(0.);
        let block = pairs(&self.waiting[from..from + self.step * 2]);
        for ((both, left), right) in block.iter().zip(&mut self.left[kept..]).zip(&mut self.right[kept..]) {
            [*left, *right] = *both;
        }
    }

    fn find_centre(&mut self) {
        let size = self.window.len();
        for at in 0..size {
            self.real[at] = self.left[at] * self.window[at];
            self.imaginary[at] = self.right[at] * self.window[at];
        }
        self.fourier.run(&mut self.real, &mut self.imaginary);
        let (mut centre_change, mut side_change) = (0., 0.);
        for at in 0..=size / 2 {
            let back = (size - at) % size;
            let (r, i) = (self.real[at], self.imaginary[at]);
            let (back_r, back_i) = (self.real[back], self.imaginary[back]);
            let left = [(r + back_r) / 2., (i - back_i) / 2.];
            let right = [(i + back_i) / 2., (back_r - r) / 2.];
            let sum = [left[0] + right[0], left[1] + right[1]];
            let side = [left[0] - right[0], left[1] - right[1]];
            let side_power = side[0] * side[0] + side[1] * side[1];
            let sum_power = sum[0] * sum[0] + sum[1] * sum[1];
            let part = 0.5 * (1. - (side_power / (sum_power + f32::EPSILON)).sqrt());
            let centre_power = part * part * sum_power;
            let (centre_size, side_size) = (centre_power.sqrt(), side_power.sqrt());
            centre_change += (centre_size - self.was_centre[at]).powi(2);
            side_change += (side_size - self.was_side[at]).powi(2);
            self.was_centre[at] = centre_size;
            self.was_side[at] = side_size;
            let kept = part * centre_power / (centre_power + side_power + f32::EPSILON);
            self.real[at] = sum[0] * kept;
            self.imaginary[at] = sum[1] * kept;
        }
        let change = centre_change + side_change;
        let voice = if change > 0. { (VOICE * (centre_change / change - 0.5)).clamp(0., 1.) } else { 0. };
        self.speaking = 0.1 * voice + 0.9 * self.speaking;
        for at in size / 2 + 1..size {
            self.real[at] = self.real[size - at];
            self.imaginary[at] = -self.imaginary[size - at];
        }
        self.fourier.run(&mut self.imaginary, &mut self.real);
        let gain = self.speaking * self.enhance * FADED_IN / size as f32;
        for at in 0..size {
            self.centre[at] += self.real[at] * self.window[at] * gain;
        }
    }

    fn give(&mut self, out: &mut Vec<f32>) {
        for at in 0..self.step {
            let centre = (self.presence.pass(self.centre[at] as f64) * self.share) as f32;
            if self.early == 0 {
                out.extend([self.left[at] + centre, self.right[at] + centre]);
            }
        }
        self.early = self.early.saturating_sub(1);
    }
}

struct Night {
    attack: f64,
    release: f64,
    level: f64,
    start: f64,
    stop: f64,
    threshold: f64,
}

impl Night {
    fn new(rate: f64) -> Self {
        let threshold = THRESHOLD.ln();
        Self {
            attack: (4. / (ATTACK * rate)).min(1.),
            release: (4. / (RELEASE * rate)).min(1.),
            level: 0.,
            start: threshold - KNEE.ln() / 2.,
            stop: threshold + KNEE.ln() / 2.,
            threshold,
        }
    }

    fn gain(&mut self, [left, right]: [f64; 2]) -> f64 {
        let power = ((left.abs() + right.abs()) / 2.).powi(2);
        self.level += (power - self.level) * if power > self.level { self.attack } else { self.release };
        if self.level < 1e-30 {
            self.level = 0.;
            return MAKEUP;
        }
        let loud = self.level.ln() / 2.;
        if loud <= self.start {
            return MAKEUP;
        }
        MAKEUP * (self.wanted(loud) - loud).exp()
    }

    fn wanted(&self, loud: f64) -> f64 {
        let pressed = |at: f64| (at - self.threshold) / RATIO + self.threshold;
        if loud >= self.stop {
            return pressed(loud);
        }
        let width = self.stop - self.start;
        let at = (loud - self.start) / width;
        let (from, to) = (self.start, pressed(self.stop));
        let (leave, reach) = (width, width / RATIO);
        let cube = 2. * from + leave - 2. * to + reach;
        let square = 3. * (to - from) - 2. * leave - reach;
        ((cube * at + square) * at + leave) * at + from
    }
}

struct Limiter {
    ahead: i64,
    rate: f64,
    at: i64,
    held: VecDeque<[f32; 2]>,
    peaks: VecDeque<(i64, f64)>,
    gain: f64,
    rise: f64,
}

impl Limiter {
    fn new(rate: f64) -> Self {
        let ahead = (LOOK_AHEAD * rate) as i64;
        Self { ahead, rate, at: 0, held: VecDeque::new(), peaks: VecDeque::new(), gain: 1., rise: 0. }
    }

    fn let_go(&self, gain: f64) -> f64 {
        (1. - gain) / (self.rate * LET_GO)
    }

    fn note(&mut self, at: i64, gain: f64) {
        let here = (at - self.ahead - 1, self.gain);
        while let Some(&(last, high)) = self.peaks.back() {
            let before = self.peaks.len().checked_sub(2).and_then(|one| self.peaks.get(one));
            let &(from, low) = before.unwrap_or(&here);
            if high < low + (gain - low) * (last - from) as f64 / (at - from) as f64 {
                break;
            }
            self.peaks.pop_back();
        }
        let (from, low, rise) =
            self.peaks.back().map_or((here.0, here.1, self.rise), |&(from, low)| (from, low, self.let_go(low)));
        if gain < low + rise * (at - from) as f64 {
            self.peaks.push_back((at, gain));
        }
    }

    fn pass(&mut self, both: [f32; 2]) -> Option<[f32; 2]> {
        let peak = both[0].abs().max(both[1].abs()) as f64;
        self.held.push_back(both);
        if peak > LIMIT {
            self.note(self.at, LIMIT / peak);
        }
        let now = self.at - self.ahead;
        self.at += 1;
        let mut step = self.rise;
        if let Some(&(at, gain)) = self.peaks.front() {
            step = step.min((gain - self.gain) / (at - now + 1) as f64);
            if at == now {
                self.rise = self.let_go(gain);
                self.peaks.pop_front();
            }
        }
        self.gain = (self.gain + step).min(1.);
        if self.gain == 1. {
            self.rise = 0.;
        }
        if now < 0 {
            return None;
        }
        self.held.pop_front().map(|both| both.map(|one| (one as f64 * self.gain).clamp(-LIMIT, LIMIT) as f32))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    One,
    Two,
    More,
}

struct Middle {
    presence: Filter,
    gain: f64,
    share: f64,
    pace: f64,
    lifted: Vec<f32>,
}

impl Middle {
    fn new(rate: u32) -> Self {
        let exact = rate as f64;
        Self { presence: Filter::presence(exact), gain: 1., share: 0., pace: 1. / (SWITCH * exact), lifted: Vec::new() }
    }

    fn idle(&self, wish: Boost) -> bool {
        wish == Boost::Off && self.share == 0.
    }

    fn lift(&mut self, stereo: &[f32], centre: &[f32], wish: Boost) {
        let aim = if wish == Boost::Off { 0. } else { 1. };
        let gain = if wish == Boost::Off { self.gain } else { wish.gain() };
        if self.share == 0. {
            self.gain = gain;
        }
        self.lifted.clear();
        for (both, &middle) in pairs(stereo).iter().zip(centre) {
            let middle = if middle.is_finite() { middle.clamp(-LOUDEST, LOUDEST) as f64 } else { 0. };
            self.share += (aim - self.share).clamp(-self.pace, self.pace);
            self.gain += (gain - self.gain).clamp(-self.pace * gain, self.pace * gain);
            let extra = ((self.presence.pass(middle) * self.gain - middle) * self.share) as f32;
            self.lifted.extend(both.map(|one| one + extra));
        }
        self.presence.settle();
    }
}

struct Chain {
    wish: Settings,
    kind: Kind,
    dialogue: Option<Dialogue>,
    presence: Option<[Filter; 2]>,
    night: Option<Night>,
    cross: Option<Filter>,
    gain: f64,
    limiter: Limiter,
    taken: u64,
    given: u64,
    from: Vec<f32>,
    made: Vec<f32>,
}

impl Chain {
    fn new(rate: u32, wish: Settings, kind: Kind) -> Self {
        let exact = rate as f64;
        let lift = wish.dialogue != Boost::Off;
        let own = if kind == Kind::One { wish.dialogue.gain() } else { 1. };
        Self {
            wish,
            kind,
            dialogue: (lift && kind == Kind::Two).then(|| Dialogue::new(rate, wish.dialogue)),
            presence: (lift && kind == Kind::One).then(|| [Filter::presence(exact), Filter::presence(exact)]),
            night: wish.night.then(|| Night::new(exact)),
            cross: (wish.headphones && !wish.mono).then(|| Filter::cross(exact)),
            gain: own,
            limiter: Limiter::new(exact),
            taken: 0,
            given: 0,
            from: Vec::new(),
            made: Vec::new(),
        }
    }

    fn lag(&self) -> usize {
        self.taken.saturating_sub(self.given) as usize
    }

    fn process(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        self.taken += stereo.len() as u64 / 2;
        if !self.wish.filters() {
            self.given = self.taken;
            out.extend_from_slice(stereo);
            return;
        }
        self.from.clear();
        self.from.extend(stereo.iter().map(|&one| if one.is_finite() { one.clamp(-LOUDEST, LOUDEST) } else { 0. }));
        if let Some(dialogue) = &mut self.dialogue {
            self.made.clear();
            dialogue.process(&self.from, &mut self.made);
            swap(&mut self.from, &mut self.made);
        }
        let before = out.len();
        let volume = self.wish.volume.gain();
        for both in pairs(&self.from) {
            let mut both = both.map(|one| one as f64 * self.gain);
            if let Some([left, right]) = &mut self.presence {
                both = [left.pass(both[0]), right.pass(both[1])];
            }
            if let Some(night) = &mut self.night {
                let gain = night.gain(both);
                both = both.map(|one| one * gain);
            }
            if let Some(cross) = &mut self.cross {
                let middle = (both[0] + both[1]) * CROSS_LEVEL / 2.;
                let side = cross.pass((both[0] - both[1]) * CROSS_LEVEL / 2.);
                both = [middle + side, middle - side];
            }
            if self.wish.mono {
                both = [(both[0] + both[1]) / 2.; 2];
            }
            out.extend(self.limiter.pass(both.map(|one| (one * volume) as f32)).into_iter().flatten());
        }
        for filter in self.presence.iter_mut().flatten().chain(&mut self.cross) {
            filter.settle();
        }
        self.given += (out.len() - before) as u64 / 2;
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        let goal = out.len() + self.lag() * 2;
        let quiet = [0.; 1024];
        while out.len() < goal {
            self.process(&quiet, out);
        }
        out.truncate(goal);
    }
}

fn pairs(stereo: &[f32]) -> &[[f32; 2]] {
    stereo.as_chunks().0
}

fn dot(first: &[f32], second: &[f32]) -> f32 {
    let mut sums = [0f32; 16];
    let ((one, one_rest), (two, two_rest)) = (first.as_chunks::<16>(), second.as_chunks::<16>());
    let rest: f32 = one_rest.iter().zip(two_rest).map(|(a, b)| a * b).sum();
    for (a, b) in one.iter().zip(two) {
        for lane in 0..16 {
            sums[lane] += a[lane] * b[lane];
        }
    }
    sums.iter().sum::<f32>() + rest
}

fn likeness(first: &[f32], power: f32, second: &[f32]) -> f32 {
    dot(first, second) / (power * dot(second, second)).max(QUIET * QUIET).sqrt()
}

fn thin(stereo: &[f32], every: usize, into: &mut Vec<f32>) {
    into.clear();
    for group in stereo.chunks_exact(every * 2) {
        let sum = pairs(group).iter().fold([0.; 2], |sum: [f32; 2], one| [sum[0] + one[0], sum[1] + one[1]]);
        into.extend(sum);
    }
}

struct Stretch {
    speed: f64,
    hop: usize,
    reach: i64,
    every: usize,
    rise: Vec<f32>,
    held: Vec<f32>,
    base: i64,
    next: i64,
    place: f64,
    thin_next: Vec<f32>,
    thin_held: Vec<f32>,
}

impl Stretch {
    fn new(rate: u32) -> Self {
        let hop = ((HOP * rate as f64) as usize).max(8);
        Self {
            speed: 1.,
            hop,
            reach: (REACH * rate as f64) as i64,
            every: (rate / THIN_RATE).max(1) as usize,
            rise: (0..hop).map(|at| (PI * (at as f64 + 0.5) / (2 * hop) as f64).sin().powi(2) as f32).collect(),
            held: Vec::new(),
            base: 0,
            next: 0,
            place: 0.,
            thin_next: Vec::new(),
            thin_held: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.held.clear();
        (self.base, self.next, self.place) = (0, 0, 0.);
    }

    fn end(&self) -> i64 {
        self.base + self.held.len() as i64 / 2
    }

    fn lag(&self) -> f64 {
        self.end() as f64 - self.place
    }

    fn part(&self, from: i64, frames: usize) -> &[f32] {
        let from = (from - self.base).max(0) as usize * 2;
        &self.held[from..from + frames * 2]
    }

    fn target(&self) -> i64 {
        (self.place + self.hop as f64 * (self.speed - 1.)).round() as i64
    }

    fn needs(&self) -> i64 {
        self.next.max(self.target() + self.reach) + self.hop as i64
    }

    fn process(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        self.held.extend_from_slice(stereo);
        if self.speed == 1. {
            let ready = (self.end() - self.next).max(0) as usize;
            out.extend_from_slice(self.part(self.next, ready));
            self.next = self.end();
            self.place = self.next as f64;
        } else {
            while self.needs() <= self.end() {
                self.step(out);
            }
        }
        self.forget();
    }

    fn forget(&mut self) {
        let back = (self.hop as f64 * (1. - SLOWEST)) as i64 + self.reach + 2;
        let from = self.next.min(self.place as i64 - back) - self.base;
        if from > 0 {
            self.held.drain(..from as usize * 2);
            self.base += from;
        }
    }

    fn step(&mut self, out: &mut Vec<f32>) {
        let best = self.find();
        let (old, new) = (self.part(self.next, self.hop), self.part(best, self.hop));
        for ((old, new), rise) in pairs(old).iter().zip(pairs(new)).zip(&self.rise) {
            out.extend([old[0] + (new[0] - old[0]) * rise, old[1] + (new[1] - old[1]) * rise]);
        }
        self.next = best + self.hop as i64;
        self.place += self.hop as f64 * self.speed;
    }

    fn find(&mut self) -> i64 {
        let target = self.target();
        let (low, high) = ((target - self.reach).max(self.base), (target + self.reach).max(self.base));
        let middle = target.clamp(low, high);
        let hop = self.hop;
        let (mut next, mut near) = (std::mem::take(&mut self.thin_next), std::mem::take(&mut self.thin_held));
        thin(self.part(self.next, hop), self.every, &mut next);
        thin(self.part(low, (high - low) as usize + hop), self.every, &mut near);
        let power = dot(&next, &next);
        let mut best = (middle, f32::MIN);
        if power > QUIET {
            for (at, part) in near.windows(next.len()).step_by(2).enumerate() {
                let place = low + (at * self.every) as i64;
                let far = (place - middle).abs() as f32 / self.reach.max(1) as f32;
                let score = likeness(&next, power, part) - NEAR * far;
                if score > best.1 {
                    best = (place, score);
                }
            }
            best = self.sharpen(best.0, low, high);
        }
        (self.thin_next, self.thin_held) = (next, near);
        best.0
    }

    fn sharpen(&self, around: i64, low: i64, high: i64) -> (i64, f32) {
        let next = self.part(self.next, self.hop);
        let power = dot(next, next);
        let every = self.every as i64;
        let mut best = (around, f32::MIN);
        for place in (around - every).max(low)..=(around + every).min(high) {
            let score = likeness(next, power, self.part(place, self.hop));
            if score > best.1 {
                best = (place, score);
            }
        }
        best
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        self.process(&[], out);
        let goal = out.len() + (self.lag() / self.speed).round().max(0.) as usize * 2;
        while out.len() < goal {
            let short = (self.needs() - self.end()).max(0) as usize;
            self.held.resize(self.held.len() + short * 2, 0.);
            self.step(out);
        }
        out.truncate(goal);
        self.clear();
    }
}

struct Change {
    chain: Chain,
    old: Vec<f32>,
    new: Vec<f32>,
    early: usize,
    at: usize,
}

pub struct Voice {
    rate: u32,
    wish: Settings,
    kind: Kind,
    middle: Middle,
    chain: Chain,
    change: Option<Change>,
    recent: Vec<f32>,
    stretch: Stretch,
    filtered: Vec<f32>,
    taken: u64,
    passed: u64,
}

impl Voice {
    pub fn new(rate: u32) -> Self {
        let rate = rate.clamp(8000, 384000);
        let wish = Settings::default();
        Self {
            rate,
            wish,
            kind: Kind::Two,
            middle: Middle::new(rate),
            chain: Chain::new(rate, wish, Kind::Two),
            change: None,
            recent: Vec::new(),
            stretch: Stretch::new(rate),
            filtered: Vec::new(),
            taken: 0,
            passed: 0,
        }
    }

    pub fn set(&mut self, settings: Settings) {
        self.stretch.speed = settings.sane().speed;
        self.wish = Settings { speed: 1., ..settings };
    }

    pub fn source(&mut self, channels: u32) {
        self.kind = match channels {
            1 => Kind::One,
            0 | 2 => Kind::Two,
            _ => Kind::More,
        };
    }

    pub fn lag(&self) -> f64 {
        ((self.taken - self.passed) as f64 + self.stretch.lag()) / self.rate as f64
    }

    pub fn clear(&mut self) {
        self.chain = Chain::new(self.rate, self.wish, self.kind);
        self.middle = Middle::new(self.rate);
        self.change = None;
        self.recent.clear();
        self.stretch.clear();
        (self.taken, self.passed) = (0, 0);
    }

    pub fn surround(&mut self, stereo: &[f32], centre: &[f32], out: &mut Vec<f32>) {
        if self.kind != Kind::More || centre.len() != stereo.len() / 2 || self.middle.idle(self.wish.dialogue) {
            return self.process(stereo, out);
        }
        self.middle.lift(stereo, centre, self.wish.dialogue);
        let lifted = std::mem::take(&mut self.middle.lifted);
        self.process(&lifted, out);
        self.middle.lifted = lifted;
    }

    pub fn process(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        let stereo = &stereo[..stereo.len() / 2 * 2];
        self.begin_change();
        self.taken += stereo.len() as u64 / 2;
        self.filtered.clear();
        match &mut self.change {
            Some(change) => {
                self.chain.process(stereo, &mut change.old);
                change.chain.process(stereo, &mut change.new);
                self.blend();
            }
            None => self.chain.process(stereo, &mut self.filtered),
        }
        self.passed += self.filtered.len() as u64 / 2;
        self.remember(stereo);
        self.stretch.process(&self.filtered, out);
    }

    pub fn finish(&mut self, out: &mut Vec<f32>) {
        self.filtered.clear();
        if let Some(change) = &mut self.change {
            self.chain.finish(&mut change.old);
            change.chain.finish(&mut change.new);
            self.blend();
        } else {
            self.chain.finish(&mut self.filtered);
        }
        self.stretch.process(&self.filtered, out);
        self.stretch.finish(out);
        self.clear();
    }

    fn remember(&mut self, stereo: &[f32]) {
        let most = (WARM * self.rate as f64) as usize * 2;
        let stereo = &stereo[stereo.len().saturating_sub(most)..];
        let extra = (self.recent.len() + stereo.len()).saturating_sub(most);
        self.recent.drain(..extra);
        self.recent.extend_from_slice(stereo);
    }

    fn begin_change(&mut self) {
        let same = self.chain.wish == self.wish && (self.chain.kind == self.kind || !self.wish.filters());
        if self.change.is_some() || same {
            return;
        }
        if self.taken == 0 {
            self.chain = Chain::new(self.rate, self.wish, self.kind);
            return;
        }
        let mut chain = Chain::new(self.rate, self.wish, self.kind);
        let mut new = Vec::new();
        chain.process(&self.recent, &mut new);
        let early = (self.recent.len() / 2).saturating_sub(self.chain.lag());
        self.change = Some(Change { chain, old: Vec::new(), new, early, at: 0 });
    }

    fn blend(&mut self) {
        let Some(change) = &mut self.change else { return };
        let early = change.early.min(change.new.len() / 2);
        change.new.drain(..early * 2);
        change.early -= early;
        let length = (SWITCH * self.rate as f64) as usize;
        let ready = (change.old.len().min(change.new.len()) / 2).min(length - change.at);
        for (old, new) in pairs(&change.old).iter().zip(pairs(&change.new)).take(ready) {
            change.at += 1;
            let rise = change.at as f32 / length as f32;
            self.filtered.extend([old[0] + (new[0] - old[0]) * rise, old[1] + (new[1] - old[1]) * rise]);
        }
        change.old.drain(..ready * 2);
        change.new.drain(..ready * 2);
        if change.at == length {
            self.filtered.append(&mut change.new);
            if let Some(change) = self.change.take() {
                self.chain = change.chain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 48000;

    fn tone(hertz: f64, level: f64, seconds: f64) -> Vec<f32> {
        let turn = 2. * PI * hertz / RATE as f64;
        let one = |at: usize| {
            let at = at as f64 * turn;
            [(at.sin() * level) as f32, ((at + 0.7).sin() * level) as f32]
        };
        (0..(seconds * RATE as f64) as usize).flat_map(one).collect()
    }

    fn noise(frames: usize, level: f32) -> Vec<f32> {
        let mut seed = 7u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 * 2. - 1.) * level
        };
        (0..frames * 2).map(|_| next()).collect()
    }

    fn run(settings: Settings, input: &[f32], chunk: usize) -> Vec<f32> {
        let mut voice = Voice::new(RATE as u32);
        voice.set(settings);
        let mut out = Vec::new();
        for part in input.chunks(chunk * 2) {
            voice.process(part, &mut out);
        }
        voice.finish(&mut out);
        out
    }

    fn every_filter() -> Vec<Settings> {
        let off = Settings::default();
        vec![
            Settings { dialogue: Boost::Medium, ..off },
            Settings { dialogue: Boost::High, volume: Boost::High, night: true, headphones: true, ..off },
            Settings { volume: Boost::Medium, ..off },
            Settings { night: true, ..off },
            Settings { headphones: true, ..off },
            Settings { mono: true, ..off },
        ]
    }

    fn level(stereo: &[f32]) -> f64 {
        let power: f64 = stereo.iter().map(|&one| (one as f64).powi(2)).sum::<f64>() / stereo.len() as f64;
        10. * power.log10()
    }

    fn change(settings: Settings, input: &[f32]) -> f64 {
        let out = run(settings, input, 1024);
        let middle = out.len() / 4..out.len() / 4 * 3;
        level(&out[middle.clone()]) - level(&input[middle])
    }

    fn roughness(stereo: &[f32], hertz: f64) -> f64 {
        let turn = 2. * (2. * PI * hertz / RATE as f64).cos();
        let left: Vec<f64> = pairs(stereo).iter().map(|both| both[0] as f64).collect();
        left.windows(3).map(|part| (part[0] - turn * part[1] + part[2]).abs()).fold(0., f64::max)
    }

    #[test]
    fn nothing_on_changes_no_bit_and_waits_for_nothing() {
        let mut input = noise(5000, 3.);
        input[100] = f32::NAN;
        let mut voice = Voice::new(48000);
        let mut out = Vec::new();
        for part in input.chunks(700) {
            voice.process(part, &mut out);
            assert_eq!(voice.lag(), 0.);
        }
        assert!(out.iter().zip(&input).all(|(a, b)| a.to_bits() == b.to_bits()) && out.len() == input.len());
        voice.finish(&mut out);
        assert_eq!(out.len(), input.len());
    }

    #[test]
    fn every_filter_keeps_the_length_and_the_place() {
        for settings in every_filter() {
            let mut input = vec![0.; 40000];
            input[20000] = 0.5;
            input[20001] = 0.5;
            let out = run(settings, &input, 333);
            assert_eq!(out.len(), input.len());
            let loudest = (0..out.len()).max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs())).unwrap();
            assert!((20000..20002).contains(&loudest), "{settings:?} at {loudest}");
        }
    }

    #[test]
    fn the_size_of_the_pieces_does_not_matter() {
        let input = noise(30000, 0.4);
        for speed in [1., 1.25] {
            for settings in every_filter() {
                let settings = Settings { speed, ..settings };
                assert!(run(settings, &input, 97) == run(settings, &input, 4096), "{settings:?}");
            }
        }
    }

    #[test]
    fn levels_match_the_ffmpeg_filters() {
        let off = Settings::default();
        let quiet = tone(1000., 0.001, 1.);
        let loud = tone(1000., 0.5, 2.);
        assert!((change(Settings { night: true, ..off }, &quiet) - 6.02).abs() < 0.02);
        let pressed = change(Settings { night: true, ..off }, &loud);
        assert!((pressed + 5.0976).abs() < 0.01, "{pressed}");
        assert!((change(Settings { volume: Boost::Medium, ..off }, &quiet) - 6.).abs() < 0.01);
        assert!((change(Settings { volume: Boost::High, ..off }, &quiet) - 12.).abs() < 0.01);
        let same: Vec<f32> = pairs(&tone(100., 0.1, 1.)).iter().flat_map(|both| [both[0]; 2]).collect();
        assert!((change(Settings { headphones: true, ..off }, &same) + 0.915).abs() < 0.01);
        assert!(change(Settings { mono: true, ..off }, &same).abs() < 0.01);
    }

    #[test]
    fn one_channel_gets_the_plain_lift() {
        let mut voice = Voice::new(48000);
        voice.source(1);
        voice.set(Settings { dialogue: Boost::Medium, ..Settings::default() });
        let input = tone(2500., 0.05, 1.);
        let mut out = Vec::new();
        voice.process(&input, &mut out);
        assert!((voice.lag() - LOOK_AHEAD).abs() < 1e-9);
        voice.finish(&mut out);
        assert!((level(&out[20000..70000]) - level(&input[20000..70000]) - 8.).abs() < 0.05);
    }

    #[test]
    fn surround_sound_lifts_its_own_centre() {
        let sides = tone(300., 0.01, 1.);
        let middle: Vec<f32> = pairs(&tone(2500., 0.01, 1.)).iter().map(|both| both[0]).collect();
        let folded = |gain: f32| -> Vec<f32> {
            pairs(&sides).iter().zip(&middle).flat_map(|(both, one)| both.map(|side| side + one * gain)).collect()
        };
        let hear = |dialogue| {
            let mut voice = Voice::new(48000);
            voice.source(6);
            voice.set(Settings { dialogue, ..Settings::default() });
            let mut out = Vec::new();
            for (part, centre) in folded(1.).chunks(2048).zip(middle.chunks(1024)) {
                voice.surround(part, centre, &mut out);
            }
            voice.finish(&mut out);
            out
        };
        assert!(hear(Boost::Off) == folded(1.));
        for (boost, lift) in [(Boost::Medium, 8.), (Boost::High, 14.)] {
            let (out, right) = (hear(boost), folded(10f32.powf(lift / 20.)));
            assert_eq!(out.len(), right.len());
            let off: Vec<f32> = out.iter().zip(&right).map(|(a, b)| a - b).collect();
            assert!(level(&off[20000..80000]) < level(&right[20000..80000]) - 40., "{boost:?}");
        }
    }

    #[test]
    fn a_boost_never_passes_the_limit() {
        for input in [noise(40000, 1.), tone(60., 1., 1.), tone(5000., 4., 1.)] {
            for settings in every_filter() {
                for speed in [1., 0.75, 2.] {
                    let out = run(Settings { speed, ..settings }, &input, 1024);
                    assert!(out.iter().all(|one| one.abs() <= 0.980001), "{settings:?} {speed}");
                }
            }
        }
    }

    #[test]
    fn broken_samples_do_not_stay() {
        for settings in every_filter() {
            let mut input = noise(30000, 0.2);
            input[5000..5005].copy_from_slice(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, 1e20]);
            let out = run(settings, &input, 1024);
            assert!(out.iter().all(|one| one.is_finite()), "{settings:?}");
        }
    }

    #[test]
    fn changes_while_playing_do_not_click_or_move_the_sound() {
        let input = tone(200., 0.2, 8.);
        let mut voice = Voice::new(48000);
        let mut out = Vec::new();
        let settings = every_filter();
        for (at, part) in input.chunks(1000).enumerate() {
            if at % 23 == 0 {
                let next = settings.get(at / 23 % (settings.len() + 1)).copied().unwrap_or_default();
                voice.set(next);
            }
            voice.process(part, &mut out);
            let held = (voice.lag() * 48000.).round() as usize;
            assert_eq!(out.len() / 2 + held, (at + 1) * 500);
        }
        voice.set(Settings::default());
        voice.finish(&mut out);
        assert_eq!(out.len(), input.len());
        let rough = roughness(&out, 200.);
        assert!(rough < 0.002, "{rough}");
    }

    #[test]
    fn switching_back_off_is_bit_for_bit_again() {
        let input = noise(60000, 0.3);
        let mut voice = Voice::new(48000);
        let mut out = Vec::new();
        for (at, part) in input.chunks(1024).enumerate() {
            let on = (20..40).contains(&at);
            let dialogue = if on { Boost::High } else { Boost::Off };
            voice.set(Settings { dialogue, night: on, ..Settings::default() });
            voice.process(part, &mut out);
        }
        assert_eq!(voice.lag(), 0.);
        assert!(out.len() == input.len() && out[..20480] == input[..20480] && out[50000..] == input[50000..]);
        assert!(out[25000..38000] != input[25000..38000]);
    }

    #[test]
    fn speed_keeps_the_exact_length_and_the_pitch() {
        for speed in [0.5, 0.75, 1.03, 1.25, 1.5, 2.] {
            let input = tone(200., 0.2, 60.);
            let out = run(Settings { speed, ..Settings::default() }, &input, 1021);
            assert_eq!(out.len() / 2, (input.len() as f64 / 2. / speed).round() as usize);
            let rough = roughness(&out[..out.len() - 9600], 200.);
            assert!(rough < 0.002, "{speed}: {rough}");
        }
    }

    #[test]
    fn speed_does_not_drift() {
        let mut input = noise(180 * RATE, 0.001);
        let bursts = noise(2400, 0.8);
        for second in 1..180 {
            input[second * RATE * 2..][..4800].copy_from_slice(&bursts);
        }
        for speed in [0.75, 1.03, 2.] {
            let out = run(Settings { speed, ..Settings::default() }, &input, 4096);
            for second in [1, 60, 120, 179] {
                let near = (second as f64 * RATE as f64 / speed) as usize;
                let from = near - RATE / 10;
                let found = pairs(&out[from * 2..]).iter().position(|both| both[0].abs() > 0.2).unwrap() + from;
                let off = (found as f64 - near as f64) / RATE as f64;
                assert!(off.abs() < 0.035, "{speed} at {second}: {off}");
            }
        }
    }

    #[test]
    fn the_speed_can_change_while_playing() {
        let input = tone(200., 0.2, 20.);
        let mut voice = Voice::new(48000);
        let mut out = Vec::new();
        for (at, part) in input.chunks(1000).enumerate() {
            let speed = [1., 2., 1., 0.5, 1.25, 1., 0.75][at / 37 % 7];
            voice.set(Settings { speed, ..Settings::default() });
            voice.process(part, &mut out);
            assert!(voice.lag() < 0.08);
            assert!(speed != 1. || voice.lag() == 0.);
        }
        voice.finish(&mut out);
        assert!(roughness(&out[..out.len() - 9600], 200.) < 0.002);
    }

    #[test]
    fn odd_settings_and_empty_sound_are_fine() {
        for speed in [f64::NAN, f64::INFINITY, -1., 0., 99.] {
            for settings in every_filter() {
                let settings = Settings { speed, ..settings };
                assert!(run(settings, &[], 10).is_empty());
                assert!(run(settings, &[0.1; 6], 1).len() <= 12);
            }
        }
        for rate in [0, 8000, 11025, 44100, 192000, u32::MAX] {
            let mut voice = Voice::new(rate);
            voice.set(Settings { speed: 1.5, dialogue: Boost::High, night: true, ..Settings::default() });
            let mut out = Vec::new();
            voice.process(&noise(30000, 0.3), &mut out);
            voice.finish(&mut out);
            assert_eq!(out.len(), 40000);
        }
    }

    #[test]
    fn a_jump_forgets_the_old_sound() {
        let settings = Settings { speed: 1.5, dialogue: Boost::High, volume: Boost::High, ..Settings::default() };
        let mut voice = Voice::new(48000);
        voice.set(settings);
        voice.process(&noise(50000, 1.), &mut Vec::new());
        voice.clear();
        assert_eq!(voice.lag(), 0.);
        let mut out = Vec::new();
        voice.process(&[0.; 40000], &mut out);
        assert!(!out.is_empty() && out.iter().all(|&one| one == 0.));
    }

    #[test]
    fn long_sound_does_not_pile_up() {
        let mut voice = Voice::new(48000);
        voice.set(Settings { speed: 0.5, dialogue: Boost::High, volume: Boost::High, ..Settings::default() });
        let (part, mut out) = (noise(1024, 1.), Vec::new());
        for _ in 0..2000 {
            out.clear();
            voice.process(&part, &mut out);
        }
        let held = voice.stretch.held.capacity() + voice.recent.capacity() + voice.chain.limiter.held.capacity();
        assert!(held < 200_000 && voice.chain.limiter.peaks.len() <= 241, "{held}");
    }
}
