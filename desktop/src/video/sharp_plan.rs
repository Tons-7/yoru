use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

pub const WEIGHTS: &[u8] = include_bytes!("sharp.weights");
pub const CLOCKS: usize = 4;
const WEIGHT: usize = 16;
const WORTH_GROWING: f64 = 1.2;
const WORTH_SHRINKING: f64 = 0.85;
const LAYERS: usize = 7;
const GROUP: u32 = 8;
const MOST_TAPS: u32 = 8;
const TIMES: usize = 24;
const ENOUGH_TIMES: usize = 8;

pub type Size = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    A,
    B,
    C,
    AA,
    BB,
    CA,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Light,
    Balanced,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Net {
    Restore,
    RestoreSoft,
    RestoreSmall,
    RestoreSoftSmall,
    Grow,
    GrowClean,
    GrowSmall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Shrink(Size),
    Resize(Size),
    Lines,
    Net(Net),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    steps: Vec<Step>,
    calm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shader {
    pub entry: &'static str,
    pub wide: usize,
    pub layers: usize,
    pub weights: usize,
    pub calm: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub source: [f32; 2],
    pub made: [f32; 2],
    pub taps: [u32; 2],
    pub unused: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub size: Size,
    pub gray: bool,
}

#[derive(Debug)]
pub struct Pass {
    pub shader: Shader,
    pub frame: Frame,
    pub weights: Option<Range<usize>>,
    pub picture: Option<usize>,
    pub peaks: Option<usize>,
    pub layers: Vec<usize>,
    pub targets: Vec<usize>,
    pub groups: Size,
}

pub struct Script {
    pub pages: Vec<Page>,
    pub passes: Vec<Pass>,
    pub output: Option<usize>,
    pub size: Size,
}

#[derive(Default)]
pub struct Times {
    all: Vec<Duration>,
    next: usize,
}

struct Work {
    pages: Vec<Page>,
    layers: Vec<(Size, Vec<usize>)>,
    peaks: Option<usize>,
    passes: Vec<Pass>,
}

impl Net {
    fn wide(self) -> usize {
        match self {
            Net::RestoreSmall | Net::RestoreSoftSmall | Net::GrowSmall => 1,
            _ => 2,
        }
    }

    fn grows(self) -> bool {
        matches!(self, Net::Grow | Net::GrowClean | Net::GrowSmall)
    }

    fn colors(self) -> usize {
        if self.grows() { colors(self.wide()) } else { 1 }
    }

    fn thinking(self) -> usize {
        if !self.grows() && self.wide() == 2 { LAYERS } else { LAYERS - 1 }
    }

    fn weights(self) -> [usize; 3] {
        let (wide, colors) = (self.wide(), self.colors());
        [28 * wide, 72 * wide * wide + wide, LAYERS * wide * colors * 8 + colors]
    }

    fn total(self) -> usize {
        let [begin, think, end] = self.weights();
        begin + think * self.thinking() + end
    }

    fn start(self) -> usize {
        let order = [
            Net::Restore,
            Net::RestoreSoft,
            Net::RestoreSmall,
            Net::RestoreSoftSmall,
            Net::Grow,
            Net::GrowClean,
            Net::GrowSmall,
        ];
        order.into_iter().take_while(|net| *net != self).map(Net::total).sum()
    }
}

pub fn colors(wide: usize) -> usize {
    if wide == 2 { 3 } else { 1 }
}

fn grows(size: Size, shown: Size) -> bool {
    shown.0 as f64 > size.0 as f64 * WORTH_GROWING && shown.1 as f64 > size.1 as f64 * WORTH_GROWING
}

fn within(size: Size, shown: Size, most: u32) -> bool {
    shown.0 < size.0 * most && shown.1 < size.1 * most
}

fn doubled(size: Size) -> Size {
    (size.0 * 2, size.1 * 2)
}

pub fn plan(mode: Mode, level: Level, source: Size, shown: Size) -> Plan {
    let mut steps = Vec::new();
    let mut start = source;
    if (shown.0 as f64) < source.0 as f64 * WORTH_SHRINKING {
        steps.push(Step::Shrink(shown));
        start = shown;
    }
    let (first, again) = restores(mode, level);
    if level == Level::Light {
        steps.push(Step::Lines);
    }
    steps.extend(first.map(Step::Net));
    let mut size = start;
    let mut fitted = None;
    if grows(start, shown) {
        steps.push(Step::Net(match (level, mode) {
            (Level::Full, Mode::C | Mode::CA) => Net::GrowClean,
            (Level::Full, _) => Net::Grow,
            _ => Net::GrowSmall,
        }));
        size = doubled(start);
        let half = (shown.0.div_ceil(2), shown.1.div_ceil(2));
        if within(start, shown, 2) {
            fitted = Some(shown);
        } else if grows(size, shown) && within(size, shown, 2) {
            fitted = Some(half);
        }
    }
    let early = level == Level::Full && mode == Mode::AA;
    if early {
        steps.extend(again.map(Step::Net));
    }
    if let Some(fitted) = fitted {
        steps.push(Step::Resize(fitted));
        size = fitted;
    }
    if !early {
        steps.extend(again.map(Step::Net));
    }
    if grows(size, shown) {
        steps.push(Step::Net(Net::GrowSmall));
    }
    while matches!(steps.last(), Some(Step::Shrink(_) | Step::Resize(_))) {
        steps.pop();
    }
    Plan { calm: level != Level::Light && !steps.is_empty(), steps }
}

fn restores(mode: Mode, level: Level) -> (Option<Net>, Option<Net>) {
    let full = level == Level::Full;
    let (hard, soft) = if full { (Net::Restore, Net::RestoreSoft) } else { (Net::RestoreSmall, Net::RestoreSoftSmall) };
    match mode {
        _ if level == Level::Light => (None, None),
        Mode::A => (Some(hard), None),
        Mode::B => (Some(soft), None),
        Mode::C => (None, None),
        Mode::AA => (Some(hard), Some(Net::RestoreSmall)),
        Mode::BB => (Some(soft), Some(Net::RestoreSoftSmall)),
        Mode::CA => (None, Some(Net::RestoreSmall)),
    }
}

fn taps(source: u32, made: u32) -> u32 {
    (source * 2).div_ceil(made).clamp(1, MOST_TAPS)
}

impl Shader {
    fn plain(entry: &'static str) -> Self {
        Self { entry, wide: 1, layers: 1, weights: 1, calm: false }
    }

    fn net(net: Net, calm: bool) -> [Self; 3] {
        let (wide, [begin, think, end]) = (net.wide(), net.weights());
        let last = if net.grows() { "grow" } else { "restore" };
        [
            Self { entry: "begin", wide, layers: 1, weights: begin, calm: false },
            Self { entry: "think", wide, layers: wide, weights: think, calm: false },
            Self { entry: last, wide, layers: LAYERS * wide, weights: end, calm },
        ]
    }
}

impl Plan {
    fn calms(&self, at: usize) -> bool {
        self.calm && at + 1 == self.steps.len()
    }

    pub fn shaders(&self) -> Vec<Shader> {
        let mut all = Vec::new();
        if self.calm {
            all.extend(["brightest_across", "brightest_down"].map(Shader::plain));
        }
        for (at, step) in self.steps.iter().enumerate() {
            match step {
                Step::Shrink(_) => all.push(Shader::plain("shrink")),
                Step::Resize(_) => all.push(Shader::plain("resize")),
                Step::Lines => all.extend(["lines_across", "lines_down"].map(Shader::plain)),
                Step::Net(net) => all.extend(Shader::net(*net, self.calms(at))),
            }
        }
        let mut seen = HashSet::new();
        all.retain(|shader| seen.insert(*shader));
        all
    }

    pub fn script(&self, source: Size) -> Script {
        let mut work = Work { pages: Vec::new(), layers: Vec::new(), peaks: None, passes: Vec::new() };
        let (output, size) = work.build(self, source);
        Script { pages: work.pages, passes: work.passes, output, size }
    }
}

impl Work {
    fn page(&mut self, size: Size, gray: bool) -> usize {
        self.pages.push(Page { size, gray });
        self.pages.len() - 1
    }

    fn layers(&mut self, size: Size, count: usize) -> Vec<usize> {
        let at = match self.layers.iter().position(|(held, _)| *held == size) {
            Some(at) => at,
            None => {
                self.layers.push((size, Vec::new()));
                self.layers.len() - 1
            }
        };
        while self.layers[at].1.len() < count {
            let page = self.page(size, false);
            self.layers[at].1.push(page);
        }
        self.layers[at].1[..count].to_vec()
    }

    fn pass(
        &mut self,
        shader: Shader,
        weights: Option<Range<usize>>,
        (source, made): (Size, Size),
        picture: Option<usize>,
        layers: &[usize],
        targets: &[usize],
    ) {
        let frame = Frame {
            source: [1. / source.0 as f32, 1. / source.1 as f32],
            made: [1. / made.0 as f32, 1. / made.1 as f32],
            taps: [taps(source.0, made.0), taps(source.1, made.1)],
            unused: [0; 2],
        };
        let area = if shader.entry == "grow" { source } else { made };
        self.passes.push(Pass {
            shader,
            frame,
            weights,
            picture,
            peaks: self.peaks.filter(|_| shader.calm),
            layers: layers.to_vec(),
            targets: targets.to_vec(),
            groups: (area.0.div_ceil(GROUP), area.1.div_ceil(GROUP)),
        });
    }

    fn two(&mut self, entries: [&'static str; 2], picture: Option<usize>, size: Size, target: usize) {
        let between = self.layers(size, 1);
        self.pass(Shader::plain(entries[0]), None, (size, size), picture, &[], &between);
        self.pass(Shader::plain(entries[1]), None, (size, size), picture, &between, &[target]);
    }

    fn net(&mut self, net: Net, calm: bool, picture: Option<usize>, size: Size) -> (usize, Size) {
        let (wide, [begin, think, end]) = (net.wide(), net.weights());
        let shaders = Shader::net(net, calm);
        let layers = self.layers(size, LAYERS * wide);
        let slot = |at: usize| &layers[at % LAYERS * wide..][..wide];
        let mut from = net.start() * WEIGHT;
        let mut weights = |rows: usize| {
            from += rows * WEIGHT;
            Some(from - rows * WEIGHT..from)
        };
        self.pass(shaders[0], weights(begin), (size, size), picture, &[], slot(0));
        for at in 0..net.thinking() {
            self.pass(shaders[1], weights(think), (size, size), None, slot(at), slot(at + 1));
        }
        let read: Vec<_> = (0..LAYERS).flat_map(|at| slot(at + net.thinking() + 1 - LAYERS)).copied().collect();
        let made = if net.grows() { doubled(size) } else { size };
        let page = self.page(made, false);
        self.pass(shaders[2], weights(end), (size, made), picture, &read, &[page]);
        (page, made)
    }

    fn build(&mut self, plan: &Plan, source: Size) -> (Option<usize>, Size) {
        let (mut picture, mut size): (Option<usize>, Size) = (None, source);
        let mut calm = plan.calm;
        for (at, step) in plan.steps.iter().enumerate() {
            if calm && !matches!(step, Step::Shrink(_)) {
                calm = false;
                let peaks = self.page(size, true);
                self.two(["brightest_across", "brightest_down"], picture, size, peaks);
                self.peaks = Some(peaks);
            }
            picture = Some(match *step {
                Step::Shrink(made) | Step::Resize(made) => {
                    let page = self.page(made, false);
                    let entry = if matches!(step, Step::Shrink(_)) { "shrink" } else { "resize" };
                    self.pass(Shader::plain(entry), None, (size, made), picture, &[], &[page]);
                    size = made;
                    page
                }
                Step::Lines => {
                    let page = self.page(size, false);
                    self.two(["lines_across", "lines_down"], picture, size, page);
                    page
                }
                Step::Net(net) => {
                    let (page, made) = self.net(net, plan.calms(at), picture, size);
                    size = made;
                    page
                }
            });
        }
        (picture, size)
    }
}

impl Times {
    pub fn add(&mut self, time: Duration) {
        if self.all.len() < TIMES {
            self.all.push(time);
        } else {
            self.all[self.next] = time;
        }
        self.next = (self.next + 1) % TIMES;
    }

    pub fn middle(&self) -> Option<Duration> {
        if self.all.len() < ENOUGH_TIMES {
            return None;
        }
        let mut times = self.all.clone();
        times.sort();
        Some(times[times.len() / 2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Size = (1920, 1080);

    fn steps(mode: Mode, level: Level, source: Size, shown: Size) -> Vec<Step> {
        plan(mode, level, source, shown).steps
    }

    #[test]
    fn the_weights_are_all_there() {
        assert_eq!(WEIGHTS.len(), (Net::GrowSmall.start() + Net::GrowSmall.total()) * WEIGHT);
    }

    #[test]
    fn a_bigger_screen_doubles_once() {
        let full = |mode, shown| steps(mode, Level::Full, HD, shown);
        let (restore, grow) = (Step::Net(Net::Restore), Step::Net(Net::Grow));
        assert_eq!(full(Mode::A, (2560, 1440)), [restore, grow]);
        assert_eq!(full(Mode::A, (3840, 2160)), [restore, grow]);
        assert_eq!(full(Mode::C, (3840, 2160)), [Step::Net(Net::GrowClean)]);
        assert_eq!(full(Mode::AA, (2560, 1440)), [restore, grow, Step::Net(Net::RestoreSmall)]);
        assert_eq!(
            full(Mode::BB, (2560, 1440)),
            [Step::Net(Net::RestoreSoft), grow, Step::Resize((2560, 1440)), Step::Net(Net::RestoreSoftSmall),]
        );
    }

    #[test]
    fn a_small_video_doubles_twice() {
        assert_eq!(
            steps(Mode::A, Level::Full, (640, 480), (1920, 1440)),
            [Step::Net(Net::Restore), Step::Net(Net::Grow), Step::Resize((960, 720)), Step::Net(Net::GrowSmall),]
        );
        assert_eq!(
            steps(Mode::C, Level::Full, (640, 480), (2880, 2160)),
            [Step::Net(Net::GrowClean), Step::Net(Net::GrowSmall)]
        );
        assert_eq!(steps(Mode::C, Level::Full, (1280, 720), (2816, 1584)), [Step::Net(Net::GrowClean)]);
    }

    #[test]
    fn the_same_size_only_restores() {
        assert_eq!(steps(Mode::A, Level::Full, HD, HD), [Step::Net(Net::Restore)]);
        assert_eq!(steps(Mode::B, Level::Balanced, HD, HD), [Step::Net(Net::RestoreSoftSmall)]);
        assert_eq!(steps(Mode::A, Level::Light, HD, HD), [Step::Lines]);
        assert!(steps(Mode::C, Level::Full, HD, HD).is_empty());
    }

    #[test]
    fn a_small_window_shrinks_first() {
        let small = (1280, 720);
        assert_eq!(steps(Mode::A, Level::Full, HD, small), [Step::Shrink(small), Step::Net(Net::Restore)]);
        assert!(steps(Mode::C, Level::Balanced, HD, small).is_empty());
    }

    #[test]
    fn shrinking_a_lot_averages() {
        assert_eq!(taps(1920, 1280), 3);
        assert_eq!(taps(3840, 1280), 6);
        assert_eq!(taps(3840, 1), MOST_TAPS);
    }

    #[test]
    fn a_pass_never_reads_what_it_writes() {
        for mode in [Mode::A, Mode::B, Mode::C, Mode::AA, Mode::BB, Mode::CA] {
            for level in [Level::Light, Level::Balanced, Level::Full] {
                for (source, shown) in [(HD, (2560, 1440)), ((640, 480), (1920, 1440)), (HD, HD), (HD, (1280, 720))] {
                    let script = plan(mode, level, source, shown).script(source);
                    for pass in &script.passes {
                        let mut reads = pass.layers.iter().chain(&pass.picture).chain(&pass.peaks);
                        assert!(reads.all(|page| !pass.targets.contains(page)), "{pass:?}");
                        assert_eq!(pass.weights.as_ref().map_or(1, |from| from.len() / WEIGHT), pass.shader.weights);
                        assert!(pass.weights.as_ref().is_none_or(|from| from.end <= WEIGHTS.len()));
                    }
                    assert_eq!(script.output.map(|page| script.pages[page].size).unwrap_or(source), script.size);
                }
            }
        }
    }

    #[test]
    fn the_cost_is_the_middle_of_enough_times() {
        let mut times = Times::default();
        let ms = Duration::from_millis;
        for at in 0..7 {
            times.add(ms(at));
        }
        assert_eq!(times.middle(), None);
        times.add(ms(100));
        assert_eq!(times.middle(), Some(ms(4)));
        for _ in 0..TIMES {
            times.add(ms(2));
        }
        assert_eq!((times.middle(), times.all.len()), (Some(ms(2)), TIMES));
    }
}
