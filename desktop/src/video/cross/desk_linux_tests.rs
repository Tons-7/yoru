use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::*;

const PATIENCE: Duration = Duration::from_secs(5);
const LEFT: Place = [0., 0., 2560., 1440.];
const RIGHT: Place = [2560., 0., 3840., 2160.];
const PLAIN: Glow = Glow { bright_curve: false, most: 200., paper: 200., target: Some(200.) };
const BRIGHT: Glow = Glow { bright_curve: true, most: 10000., paper: 203., target: Some(812.) };

#[derive(Clone, Copy, Debug, PartialEq)]
enum Thing {
    Display,
    Registry,
    Output(usize),
    Manager,
    Colored(usize),
    Described(usize, bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mood {
    Good,
    WithoutColors,
    Complains,
    Leaves,
    Silent,
    Refuses,
}

struct World {
    mood: Mood,
    version: u32,
    glows: [Glow; 2],
    colored: Vec<(usize, u32)>,
    wrong: Vec<String>,
}

struct Server {
    line: UnixStream,
    things: HashMap<u32, Thing>,
    world: Arc<Mutex<World>>,
}

fn text(said: &str) -> Vec<u8> {
    let mut out = (said.len() as u32 + 1).to_ne_bytes().to_vec();
    out.extend_from_slice(said.as_bytes());
    out.resize(4 + (said.len() + 1).next_multiple_of(4), 0);
    out
}

fn numbers(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|number| number.to_ne_bytes()).collect()
}

fn say(line: &mut UnixStream, to: u32, event: u32, rest: &[u8]) {
    let head = ((8 + rest.len() as u32) << 16) | event;
    let _ = line.write_all(&[&to.to_ne_bytes()[..], &head.to_ne_bytes(), rest].concat());
}

impl Server {
    fn forget(&mut self, id: u32) {
        self.things.remove(&id);
        say(&mut self.line, 1, 1, &numbers(&[id]));
    }

    fn name_all(&mut self, registry: u32, world: &World) {
        let mut all = vec![("wl_output", 4), ("wl_output", 2)];
        if world.mood != Mood::WithoutColors {
            all.push(("wp_color_manager_v1", world.version));
        }
        for (name, (kind, version)) in all.into_iter().enumerate() {
            let about = [numbers(&[name as u32]), text(kind), numbers(&[version])].concat();
            say(&mut self.line, registry, 0, &about);
        }
    }

    fn show(&mut self, id: u32, at: usize) {
        let place = [LEFT, RIGHT][at].map(|side| side as u32);
        let about = [numbers(&[place[0], place[1], 600, 340, 0]), text("Maker"), text("Model"), numbers(&[0])].concat();
        say(&mut self.line, id, 0, &about);
        say(&mut self.line, id, 1, &numbers(&[0, 640, 480, 240_000]));
        say(&mut self.line, id, 1, &numbers(&[1, place[2], place[3], [60_000, 143_998][at]]));
        if at == 0 {
            say(&mut self.line, id, 4, &text("DP-1"));
        }
        say(&mut self.line, id, 2, &[]);
    }

    fn describe(&mut self, to: u32, glow: Glow) {
        say(&mut self.line, to, 3, &numbers(&[1]));
        say(&mut self.line, to, 5, &numbers(&[if glow.bright_curve { 11 } else { 2 }]));
        say(&mut self.line, to, 6, &numbers(&[50, glow.most as u32, glow.paper as u32]));
        if let Some(target) = glow.target {
            say(&mut self.line, to, 8, &numbers(&[50, target as u32]));
        }
        say(&mut self.line, to, 0, &[]);
        self.forget(to);
    }

    fn answer(&mut self, id: u32, request: u32, rest: &[u8]) {
        let word = |at: usize| u32::from_ne_bytes(rest[at * 4..at * 4 + 4].try_into().unwrap());
        let world = self.world.clone();
        let mut world = world.lock().unwrap();
        match (self.things.get(&id).copied(), request) {
            _ if world.mood == Mood::Silent => {}
            (Some(Thing::Display), 1) => {
                self.things.insert(word(0), Thing::Registry);
                self.name_all(word(0), &world);
            }
            (Some(Thing::Registry), 0) => {
                let new = u32::from_ne_bytes(rest[rest.len() - 4..].try_into().unwrap());
                if word(0) == 2 {
                    self.things.insert(new, Thing::Manager);
                    say(&mut self.line, new, 4, &[]);
                } else {
                    self.things.insert(new, Thing::Output(word(0) as usize));
                    self.show(new, word(0) as usize);
                }
            }
            (Some(Thing::Manager), 1) => {
                let Some(Thing::Output(at)) = self.things.get(&word(1)).copied() else {
                    return world.wrong.push("colours of something that is no screen".into());
                };
                self.things.insert(word(0), Thing::Colored(at));
                world.colored.push((at, word(0)));
            }
            (Some(Thing::Colored(at)), 1) => {
                let ready = world.mood != Mood::Refuses;
                self.things.insert(word(0), Thing::Described(at, ready));
                match (ready, world.version) {
                    (false, _) => say(&mut self.line, word(0), 0, &[numbers(&[0]), text("too old")].concat()),
                    (true, 1) => say(&mut self.line, word(0), 1, &numbers(&[7])),
                    (true, _) => say(&mut self.line, word(0), 2, &numbers(&[0, 7])),
                }
            }
            (Some(Thing::Described(..)), 0) => self.forget(id),
            (Some(Thing::Described(at, true)), 1) => match world.mood {
                Mood::Complains => say(&mut self.line, 1, 0, &[numbers(&[id, 1]), text("not allowed")].concat()),
                Mood::Leaves => {
                    say(&mut self.line, word(0), 5, &numbers(&[11]));
                    let _ = self.line.shutdown(Shutdown::Both);
                }
                _ => self.describe(word(0), world.glows[at]),
            },
            (thing, request) => world.wrong.push(format!("{thing:?} was asked {request}")),
        }
    }

    fn run(mut self) {
        let mut head = [0; 8];
        while self.line.read_exact(&mut head).is_ok() {
            let [id, size] = [0, 4].map(|at| u32::from_ne_bytes(head[at..at + 4].try_into().unwrap()));
            let mut rest = vec![0; (size >> 16) as usize - 8];
            if self.line.read_exact(&mut rest).is_err() {
                return;
            }
            self.answer(id, size & 0xffff, &rest);
        }
    }
}

fn world(mood: Mood, version: u32) -> Arc<Mutex<World>> {
    let glows = [PLAIN, BRIGHT];
    Arc::new(Mutex::new(World { mood, version, glows, colored: Vec::new(), wrong: Vec::new() }))
}

fn asked(worlds: &[&Arc<Mutex<World>>]) -> (Told, Vec<UnixStream>) {
    let (mut windows, mut speakers) = (VecDeque::new(), Vec::new());
    for world in worlds {
        let (window, line) = UnixStream::pair().unwrap();
        windows.push_back(window);
        speakers.push(line.try_clone().unwrap());
        let things = HashMap::from([(1, Thing::Display)]);
        let server = Server { line, things, world: (*world).clone() };
        std::thread::spawn(move || server.run());
    }
    let windows = Mutex::new(windows);
    let connect = move || Connection::from_socket(windows.lock().unwrap().pop_front()?).ok();
    (Told::start(Box::new(connect)), speakers)
}

fn until<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(done) = ready() {
            return done;
        }
        assert!(start.elapsed() < PATIENCE, "nothing came");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn settled(told: &Told, spot: Place, hdr: Hdr) -> Monitor {
    until(|| told.at(Some(spot)).filter(|screen| screen.hdr == hdr))
}

#[test]
fn every_screen_answers_for_itself_and_changes_are_heard() {
    for version in [1, 2, 3] {
        let world = world(Mood::Good, version);
        let (told, mut speakers) = asked(&[&world]);
        let (left, right) = (settled(&told, LEFT, Hdr::Off), settled(&told, RIGHT, Hdr::On));
        assert_eq!((left.rate, right.rate), (60., 143.998));
        assert_eq!((left.bright(), right.peak, right.white), (None, 812., 203.));
        assert_eq!(told.at(Some(RIGHT.map(|side| side / 1.5))), Some(right));
        assert_eq!(told.at(None), Some(right));
        let ids: HashMap<usize, u32> = world.lock().unwrap().colored.iter().copied().collect();
        for (at, spot, glow, hdr) in [
            (0, LEFT, BRIGHT, Hdr::On),
            (1, RIGHT, PLAIN, Hdr::Off),
            (0, LEFT, PLAIN, Hdr::Off),
            (1, RIGHT, Glow { target: Some(600.), ..PLAIN }, Hdr::On),
        ] {
            world.lock().unwrap().glows[at] = glow;
            say(&mut speakers[0], ids[&at], 0, &[]);
            settled(&told, spot, hdr);
        }
        assert_eq!(world.lock().unwrap().wrong, Vec::<String>::new());
    }
}

#[test]
fn a_desktop_without_colours_still_tells_how_fast_its_screens_are() {
    for mood in [Mood::WithoutColors, Mood::Refuses] {
        let world = world(mood, 2);
        let (told, _speakers) = asked(&[&world]);
        let screen = settled(&told, RIGHT, Hdr::Unsure);
        assert_eq!((screen.rate, screen.bright()), (143.998, None));
        assert_eq!(world.lock().unwrap().wrong, Vec::<String>::new());
    }
}

#[test]
fn a_desktop_that_complains_or_leaves_is_asked_again_only_for_the_rate() {
    for mood in [Mood::Complains, Mood::Leaves] {
        let (first, second) = (world(mood, 2), world(Mood::Good, 2));
        let (told, speakers) = asked(&[&first, &second]);
        until(|| (second.lock().unwrap().mood == Mood::Good && told.at(Some(LEFT)).is_some()).then_some(()));
        let screen = settled(&told, LEFT, Hdr::Unsure);
        assert_eq!((screen.rate, screen.bright()), (60., None));
        assert!(second.lock().unwrap().colored.is_empty());
        assert!(!told.read(|seen| seen.over));
        speakers[1].shutdown(Shutdown::Both).unwrap();
        until(|| told.read(|seen| seen.over && seen.screens.is_empty()).then_some(()));
        assert_eq!(told.at(Some(LEFT)), None);
    }
}

#[test]
fn a_desktop_that_never_answers_holds_nobody_up() {
    let world = world(Mood::Silent, 2);
    let start = Instant::now();
    let (told, speakers) = asked(&[&world]);
    for _ in 0..100 {
        assert_eq!(told.at(Some(LEFT)), None);
    }
    assert!(start.elapsed() < Duration::from_secs(1));
    speakers[0].shutdown(Shutdown::Both).unwrap();
    until(|| told.read(|seen| seen.over).then_some(()));
}

#[test]
fn no_desktop_at_all_is_no_trouble() {
    let (told, _) = asked(&[]);
    until(|| told.read(|seen| seen.over).then_some(()));
    assert_eq!(told.at(None), None);
}

fn told(kind: u8, blocks: &[&[u8]]) -> Vec<u8> {
    let mut about = vec![0; 2 * BLOCK];
    about[BLOCK] = kind;
    let told = blocks.concat();
    about[BLOCK + 2] = 4 + told.len() as u8;
    about[BLOCK + 4..BLOCK + 4 + told.len()].copy_from_slice(&told);
    about
}

#[test]
fn a_screen_tells_in_its_own_data_whether_it_can_show_hdr() {
    let sound = [0x23, 0x09, 0x07, 0x07];
    let colors = [0xe3, 0x05, 0xc0, 0x00];
    let hdr = [0xe3, 0x06, 0x05, 0x01];
    let plain_only = [0xe3, 0x06, 0x01, 0x01];
    assert_eq!(can_hdr(&told(2, &[&sound, &colors, &hdr])), Some(true));
    assert_eq!(can_hdr(&told(2, &[&sound, &colors, &plain_only])), Some(false));
    assert_eq!(can_hdr(&told(2, &[&sound])), Some(false));
    assert_eq!(can_hdr(&[0; BLOCK]), Some(false));
    assert_eq!(can_hdr(&told(0x70, &[])), None);
    assert_eq!(can_hdr(&[]), None);
    assert_eq!(can_hdr(&told(2, &[&[0xff; 100]])), Some(false));
}

#[test]
fn yoru_says_a_screen_cannot_only_when_that_screen_said_so() {
    let cards = std::env::temp_dir().join(format!("yoru-cards-{}", std::process::id()));
    for (name, about) in
        [("card1-DP-1", vec![0; BLOCK]), ("card1-DP-2", told(2, &[&[0xe3, 6, 5, 1]])), ("card1-eDP-3", vec![])]
    {
        std::fs::create_dir_all(cards.join(name)).unwrap();
        std::fs::write(cards.join(name).join("edid"), about).unwrap();
    }
    let answers = ["DP-1", "DP-2", "eDP-3", "HDMI-A-1", ""].map(|name| why_not(&cards, name));
    std::fs::remove_dir_all(&cards).unwrap();
    assert_eq!(answers, [Hdr::Cannot, Hdr::Off, Hdr::Off, Hdr::Off, Hdr::Off]);
}

#[test]
fn the_desktop_tells_how_much_brighter_than_paper_the_screen_goes() {
    assert_eq!(PLAIN.headroom(), None);
    assert_eq!(Glow { target: Some(203.), paper: 203., ..PLAIN }.headroom(), None);
    assert_eq!(Glow { target: Some(600.), ..PLAIN }.headroom(), Some(3.));
    assert_eq!(BRIGHT.headroom(), Some(4.));
    assert_eq!(Glow { target: Some(100.), ..BRIGHT }.headroom(), Some(1.));
    assert!((Glow { target: None, ..BRIGHT }.headroom().unwrap() - USUAL_PEAK / PAPER).abs() < 1e-9);
    assert_eq!(Glow { paper: 0., target: Some(406.), ..BRIGHT }.headroom(), Some(2.));
}

#[test]
fn the_screen_the_window_is_on_counts() {
    let lit = |place, hdr, rate| Lit { place, monitor: Monitor { hdr, ..Monitor::plain(rate) } };
    let two = [lit(LEFT, Hdr::Off, 144.), lit(RIGHT, Hdr::On, 60.)];
    let rate = |spot| pick(&two, spot).unwrap().rate;
    assert_eq!([rate(Some(LEFT)), rate(Some(RIGHT)), rate(None), rate(Some([0.; 4]))], [144., 60., 60., 60.]);
    let plain = [lit(LEFT, Hdr::Off, 60.), lit(RIGHT, Hdr::Off, 144.)];
    assert_eq!(pick(&plain, None).unwrap().rate, 144.);
    assert_eq!(pick(&[], None), None);
}
