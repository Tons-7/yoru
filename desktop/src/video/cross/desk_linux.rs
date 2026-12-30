use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::color_management::v1::client::wp_color_management_output_v1::{
    self as colored, WpColorManagementOutputV1,
};
use wayland_protocols::wp::color_management::v1::client::wp_color_manager_v1::{
    self as manager, TransferFunction, WpColorManagerV1,
};
use wayland_protocols::wp::color_management::v1::client::wp_image_description_info_v1::{
    self as about, WpImageDescriptionInfoV1,
};
use wayland_protocols::wp::color_management::v1::client::wp_image_description_v1::{
    self as description, WpImageDescriptionV1,
};

use super::super::super::monitor_facts::{Hdr, Monitor, PAPER, USUAL_PEAK};

const CARDS: &str = "/sys/class/drm";
const BRIGHTER: f64 = 1.05;
const BLOCK: usize = 128;
const NAMED: u32 = 4;
const CLOSE: f32 = 2.;

static DESK: Mutex<Option<Told>> = Mutex::new(None);

type Place = [f32; 4];
type Connect = Box<dyn Fn() -> Option<Connection> + Send>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Glow {
    bright_curve: bool,
    most: f64,
    paper: f64,
    target: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lit {
    place: Place,
    monitor: Monitor,
}

#[derive(Debug, Default)]
struct Seen {
    screens: Vec<Lit>,
    over: bool,
}

#[derive(Clone, Default)]
pub struct Told(Arc<Mutex<Seen>>);

struct Output {
    line: WlOutput,
    name: String,
    place: Place,
    rate: f64,
    colors: Option<WpColorManagementOutputV1>,
    draft: Glow,
    glow: Option<Glow>,
}

struct Desk {
    colors: bool,
    manager: Option<WpColorManagerV1>,
    outputs: BTreeMap<u32, Output>,
}

impl Glow {
    fn headroom(&self) -> Option<f64> {
        let paper = if self.paper > 0. { self.paper } else { PAPER };
        let usual = if self.bright_curve { USUAL_PEAK * paper / PAPER } else { self.most };
        let room = self.target.filter(|target| *target > 0.).unwrap_or(usual) / paper;
        (self.bright_curve || room > BRIGHTER).then_some(room.max(1.))
    }
}

impl Output {
    fn lit(&self, cards: &Path) -> Lit {
        let monitor = match self.glow.map(|glow| glow.headroom()) {
            Some(Some(headroom)) => Monitor::over_paper(self.rate, headroom),
            Some(None) => Monitor { hdr: why_not(cards, &self.name), ..Monitor::plain(self.rate) },
            None => Monitor::plain(self.rate),
        };
        Lit { place: self.place, monitor }
    }
}

impl Desk {
    fn follow(&mut self, queue: &QueueHandle<Self>) {
        let Some(manager) = &self.manager else { return };
        for (name, output) in &mut self.outputs {
            if output.colors.is_none() {
                let colors = manager.get_output(&output.line, queue, *name);
                colors.get_image_description(queue, *name);
                output.colors = Some(colors);
            }
        }
    }
}

impl Dispatch<WlRegistry, ()> for Desk {
    fn event(
        desk: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == WlOutput::interface().name => {
                let line = registry.bind(name, version.min(NAMED), queue, name);
                let (place, draft) = ([0.; 4], Glow::default());
                let output = Output { line, name: String::new(), place, rate: 0., colors: None, draft, glow: None };
                desk.outputs.insert(name, output);
            }
            wl_registry::Event::Global { name, interface, version }
                if desk.colors && interface == WpColorManagerV1::interface().name =>
            {
                let version = version.min(WpColorManagerV1::interface().version);
                desk.manager = Some(registry.bind(name, version, queue, ()));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(output) = desk.outputs.remove(&name) {
                    if let Some(colors) = output.colors {
                        colors.destroy();
                    }
                    if output.line.version() >= 3 {
                        output.line.release();
                    }
                }
            }
            _ => {}
        }
        desk.follow(queue);
    }
}

impl Dispatch<WlOutput, u32> for Desk {
    fn event(
        desk: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = desk.outputs.get_mut(name) else { return };
        match event {
            wl_output::Event::Geometry { x, y, .. } => [output.place[0], output.place[1]] = [x as f32, y as f32],
            wl_output::Event::Mode { flags: WEnum::Value(flags), width, height, refresh }
                if flags.contains(wl_output::Mode::Current) =>
            {
                [output.place[2], output.place[3]] = [width as f32, height as f32];
                output.rate = refresh as f64 / 1000.;
            }
            wl_output::Event::Name { name } => output.name = name,
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagerV1, ()> for Desk {
    fn event(_: &mut Self, _: &WpColorManagerV1, _: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WpColorManagementOutputV1, u32> for Desk {
    fn event(
        _: &mut Self,
        colors: &WpColorManagementOutputV1,
        event: colored::Event,
        name: &u32,
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let colored::Event::ImageDescriptionChanged = event {
            colors.get_image_description(queue, *name);
        }
    }
}

impl Dispatch<WpImageDescriptionV1, u32> for Desk {
    fn event(
        _: &mut Self,
        described: &WpImageDescriptionV1,
        event: description::Event,
        name: &u32,
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let description::Event::Ready { .. } | description::Event::Ready2 { .. } = event {
            described.get_information(queue, *name);
        }
        described.destroy();
    }
}

impl Dispatch<WpImageDescriptionInfoV1, u32> for Desk {
    fn event(
        desk: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: about::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = desk.outputs.get_mut(name) else { return };
        match event {
            about::Event::TfNamed { tf: WEnum::Value(curve) } => {
                output.draft.bright_curve = matches!(curve, TransferFunction::St2084Pq | TransferFunction::Hlg);
            }
            about::Event::Luminances { max_lum, reference_lum, .. } => {
                (output.draft.most, output.draft.paper) = (max_lum as f64, reference_lum as f64);
            }
            about::Event::TargetLuminance { max_lum, .. } => output.draft.target = Some(max_lum as f64),
            about::Event::Done => output.glow = Some(std::mem::take(&mut output.draft)),
            _ => {}
        }
    }
}

impl Told {
    pub fn get() -> Self {
        let mut desk = DESK.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(told) = desk.as_ref().filter(|told| !told.read(|seen| seen.over)) {
            return told.clone();
        }
        desk.insert(Self::start(Box::new(|| Connection::connect_to_env().ok()))).clone()
    }

    fn start(connect: Connect) -> Self {
        let told = Self::default();
        let asking = std::thread::Builder::new().name("screen facts".into()).spawn({
            let told = told.clone();
            move || {
                for colors in [true, false] {
                    if let Some(line) = connect() {
                        told.listen(&line, colors);
                    }
                    told.read(|seen| seen.screens.clear());
                }
                told.read(|seen| seen.over = true);
            }
        });
        if let Err(error) = asking {
            eprintln!("asking about the screens: {error}");
            told.read(|seen| seen.over = true);
        }
        told
    }

    fn listen(&self, line: &Connection, colors: bool) {
        let mut queue = line.new_event_queue();
        line.display().get_registry(&queue.handle(), ());
        let mut desk = Desk { colors, manager: None, outputs: BTreeMap::new() };
        while queue.blocking_dispatch(&mut desk).is_ok() {
            let known = desk.outputs.values().filter(|output| output.place[2] > 0.);
            let screens: Vec<Lit> = known.map(|output| output.lit(Path::new(CARDS))).collect();
            self.read(|seen| seen.screens = screens);
        }
    }

    fn read<T>(&self, work: impl FnOnce(&mut Seen) -> T) -> T {
        work(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn at(&self, spot: Option<Place>) -> Option<Monitor> {
        self.read(|seen| pick(&seen.screens, spot))
    }
}

fn same(spot: Place, place: Place) -> bool {
    let scale = place[2] / spot[2];
    scale.is_finite() && spot.iter().zip(place).all(|(one, other)| (one * scale - other).abs() <= CLOSE * scale.max(1.))
}

fn pick(screens: &[Lit], spot: Option<Place>) -> Option<Monitor> {
    let under = spot.and_then(|spot| screens.iter().find(|screen| same(spot, screen.place)));
    let bright = || screens.iter().find(|screen| screen.monitor.hdr == Hdr::On);
    let fastest = || screens.iter().max_by(|one, other| one.monitor.rate.total_cmp(&other.monitor.rate));
    under.or_else(bright).or_else(fastest).map(|screen| screen.monitor)
}

fn can_hdr(about: &[u8]) -> Option<bool> {
    let mut sure = about.len() >= BLOCK;
    for block in about.chunks_exact(BLOCK).skip(1) {
        match block[0] {
            0x02 => {
                let end = (block[2] as usize).min(BLOCK - 1);
                let mut at = 4;
                while at < end {
                    let (kind, long) = (block[at] >> 5, block[at] as usize & 31);
                    let next = at + 1 + long;
                    let told = &block[at + 1..next.min(end)];
                    if kind == 7 && told.first() == Some(&6) && told.get(1).is_some_and(|curves| curves & 12 != 0) {
                        return Some(true);
                    }
                    at = next;
                }
            }
            0x70 => sure = false,
            _ => {}
        }
    }
    sure.then_some(false)
}

fn why_not(cards: &Path, name: &str) -> Hdr {
    let ending = format!("-{name}");
    let mut all = std::fs::read_dir(cards).into_iter().flatten().flatten();
    let own = all.find(|card| !name.is_empty() && card.file_name().to_string_lossy().ends_with(&ending));
    let about = own.and_then(|card| std::fs::read(card.path().join("edid")).ok());
    if about.and_then(|about| can_hdr(&about)) == Some(false) { Hdr::Cannot } else { Hdr::Off }
}

#[cfg(test)]
#[path = "desk_linux_tests.rs"]
mod tests;
