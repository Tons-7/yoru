use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use image::ImageFormat;

use super::board::{Answer, Board, News};
use super::decode::tests::{packed, sample};
use super::fetch::Place;
use super::shelf::Shelf;
use super::shelf::tests::Folder;
use super::want::{Fit, Turn, Want};

#[derive(Default)]
pub struct Heard(Mutex<HashMap<String, Vec<String>>>);

impl Heard {
    pub fn times(&self, path: &str) -> usize {
        self.0.lock().unwrap().get(path).map_or(0, Vec::len)
    }

    pub fn last(&self, path: &str) -> String {
        self.0.lock().unwrap().get(path).and_then(|all| all.last().cloned()).unwrap_or_default()
    }
}

fn answer(path: &str, turn: usize, asked: &str) -> (String, Vec<u8>) {
    let picture = || packed(&sample(230, 325, path.len() as u32 + turn as u32 / 100).into(), ImageFormat::Jpeg);
    let ok = |lines: &str| format!("200 OK\r\n{lines}");
    match path.split('/').nth(1).unwrap_or_default() {
        "flaky" if turn == 1 => ("503 Busy\r\nRetry-After: 1\r\n".into(), b"busy".to_vec()),
        "gone" => ("404 Not Found\r\n".into(), b"no".to_vec()),
        "down" => ("500 Oops\r\n".into(), b"no".to_vec()),
        "slow" => {
            std::thread::sleep(Duration::from_millis(300));
            (ok(""), picture())
        }
        "heavy" => {
            static HEAVY: LazyLock<Vec<u8>> = LazyLock::new(|| {
                let mut picture = packed(&sample(3000, 2000, 1).into(), ImageFormat::Jpeg);
                picture.resize(18 << 20, 0);
                picture
            });
            (ok("Cache-Control: no-store\r\n"), HEAVY.clone())
        }
        "portal" if turn > 1 => (ok(""), b"<html>please log in</html>".to_vec()),
        "portal" => (ok("Cache-Control: max-age=0\r\n"), picture()),
        "text" => (ok(""), b"<html>not a picture</html>".to_vec()),
        "bomb" => (ok(""), vec![0; 21 << 20]),
        "private" => (ok("Cache-Control: no-store\r\n"), picture()),
        "stale" if asked.contains("if-none-match: \"v1\"") => {
            ("304 Not Modified\r\nCache-Control: max-age=600\r\n".into(), Vec::new())
        }
        "stale" => (ok("Cache-Control: max-age=0\r\nETag: \"v1\"\r\n"), picture()),
        "changed" => {
            let picture = packed(&sample(230, 325, 40 + turn as u32).into(), ImageFormat::Jpeg);
            (ok(&format!("Cache-Control: no-cache\r\nETag: \"v{turn}\"\r\n")), picture)
        }
        "away" => ("302 Found\r\nLocation: /cover/away\r\n".into(), Vec::new()),
        _ => (ok("Cache-Control: max-age=600\r\n"), picture()),
    }
}

fn talk(stream: TcpStream, heard: &Heard) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut out = stream.try_clone()?;
    let mut lines = BufReader::new(stream).lines();
    while let Some(first) = lines.next() {
        let first = first?;
        let mut asked = String::new();
        for line in lines.by_ref() {
            let line = line?;
            if line.is_empty() {
                break;
            }
            asked.push_str(&line.to_ascii_lowercase());
            asked.push('\n');
        }
        let path = first.split(' ').nth(1).unwrap_or("/").to_string();
        let turn = {
            let mut all = heard.0.lock().unwrap();
            let before = all.entry(path.clone()).or_default();
            before.push(asked.clone());
            before.len()
        };
        let (head, body) = answer(&path, turn, &asked);
        write!(out, "HTTP/1.1 {head}Content-Length: {}\r\n\r\n", body.len())?;
        out.write_all(&body)?;
    }
    Ok(())
}

pub fn serve() -> (String, Arc<Heard>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let heard: Arc<Heard> = Arc::default();
    let told = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let told = told.clone();
            std::thread::spawn(move || talk(stream, &told));
        }
    });
    (base, heard)
}

struct Lab {
    base: String,
    heard: Arc<Heard>,
    board: Arc<Board>,
    news: UnboundedReceiver<News>,
    folder: Folder,
}

impl Lab {
    fn new(name: &str) -> Self {
        let (base, heard) = serve();
        let folder = Folder::new(name);
        let (board, news) = board(&base, &folder);
        Self { base, heard, board, news, folder }
    }

    fn again(&mut self) {
        self.board.close();
        (self.board, self.news) = board(&self.base, &self.folder);
    }

    fn ask(&self, path: &str) -> u64 {
        self.board.ask(want(path, 160), Turn::Seen)
    }

    fn next(&mut self, longest: Duration) -> Option<News> {
        let begun = Instant::now();
        while begun.elapsed() < longest {
            if let Ok(news) = self.news.try_recv() {
                return Some(news);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }

    fn ready(&mut self) -> (u64, [u8; 3]) {
        let news = self.next(Duration::from_secs(10)).expect("an answer");
        match news.answer {
            Answer::Ready(ready) => (news.id, ready.colour),
            Answer::Missing { .. } => panic!("{} is missing", news.want.url),
        }
    }

    fn missing(&mut self) {
        let news = self.next(Duration::from_secs(10)).expect("an answer");
        assert!(matches!(news.answer, Answer::Missing { .. }), "{}", news.want.url);
    }

    fn done(&self) {
        let begun = Instant::now();
        while self.board.waiting() > 0 {
            assert!(begun.elapsed() < Duration::from_secs(20), "a picture never got its answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn quiet(&mut self) {
        assert!(self.next(Duration::from_millis(400)).is_none());
        assert_eq!(self.board.waiting(), 0);
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.board.close();
    }
}

fn board(base: &str, folder: &Folder) -> (Arc<Board>, UnboundedReceiver<News>) {
    let (tell, news) = unbounded();
    let place = Place { base: base.into(), headers: vec![("Authorization".into(), "Bearer secret".into())] };
    (Board::start(Shelf::open(&folder.0, 1 << 28).ok(), place, tell), news)
}

fn want(path: &str, width: u32) -> Want {
    Want { url: path.to_string().into(), width, height: width / 2 * 3, fit: Fit::Fill, soft: false }
}

#[cfg(feature = "driver")]
mod windows {
    use gpui::prelude::*;
    use gpui::{AnyWindowHandle, Context, Entity, SharedString, TestAppContext, Window, div, px, size};
    use gpui_kit::test::TestWindowExt;

    use super::*;
    use crate::images::{Pictures, Report, Setup, State, colour, picture};

    struct Wall {
        base: String,
        paths: Vec<String>,
        wide: f32,
    }

    impl Render for Wall {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let wide = self.wide;
            let pictures = self.paths.iter().map(|path| {
                picture(SharedString::from(format!("{}{path}", self.base)))
                    .w(px(wide))
                    .h(px(wide * 1.5))
                    .missing(|_, _| div().id("letter").size_full())
            });
            div().size_full().flex().flex_col().children(pictures)
        }
    }

    struct Room<'a> {
        cx: &'a mut TestAppContext,
        window: AnyWindowHandle,
        wall: Entity<Wall>,
        base: String,
        heard: Arc<Heard>,
        _folder: Folder,
    }

    impl<'a> Room<'a> {
        fn new(name: &str, room: usize, cx: &'a mut TestAppContext) -> Self {
            cx.executor().allow_parking();
            let (base, heard) = serve();
            let folder = Folder::new(name);
            cx.update(gpui_kit::init);
            let setup = Setup { folder: Some(folder.0.clone()), room, ..Setup::default() };
            cx.update(|cx| Pictures::install(setup, cx));
            let wall = cx.new(|_| Wall { base: base.clone(), paths: Vec::new(), wide: 100. });
            let ours = wall.clone();
            let window = cx.open_window(size(px(400.), px(700.)), |_, cx| Outer { wall: ours, _cx: cx.entity_id() });
            Self { window: window.into(), cx, wall, base, heard, _folder: folder }
        }

        fn show(&mut self, paths: &[&str], wide: f32) {
            let paths = paths.iter().map(ToString::to_string).collect();
            self.wall.update(self.cx, |wall, cx| {
                (wall.paths, wall.wide) = (paths, wide);
                cx.notify();
            });
            self.draw();
        }

        fn draw(&mut self) {
            self.cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        }

        fn settle(&mut self) -> Report {
            let begun = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(5));
                self.cx.run_until_parked();
                let report = self.report();
                if report.waiting == 0 || begun.elapsed() > Duration::from_secs(10) {
                    std::thread::sleep(Duration::from_millis(5));
                    self.cx.run_until_parked();
                    self.draw();
                    return self.report();
                }
            }
        }

        fn report(&mut self) -> Report {
            self.cx.update(Pictures::report)
        }

        fn link(&self, path: &str) -> SharedString {
            format!("{}{path}", self.base).into()
        }
    }

    struct Outer {
        wall: Entity<Wall>,
        _cx: gpui::EntityId,
    }

    impl Render for Outer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.wall.clone()
        }
    }

    #[gpui_kit::test]
    fn leaving_cancels_and_coming_back_is_ready(cx: &mut TestAppContext) {
        let mut room = Room::new("window-cancel", 64 << 20, cx);
        room.show(&["/slow/1", "/slow/2"], 100.);
        assert_eq!(room.report().waiting, 2);
        room.show(&["/cover/1"], 100.);
        room.draw();
        assert_eq!(room.report().waiting, 1);
        assert_eq!(room.settle().held, 1);
        room.show(&[], 100.);
        room.draw();
        assert_eq!(room.report().held, 1);
        room.show(&["/cover/1"], 100.);
        let report = room.report();
        assert_eq!((report.held, report.waiting), (1, 0));
        assert_eq!(room.heard.times("/cover/1"), 1);
    }

    #[gpui_kit::test]
    fn a_new_size_keeps_the_old_one_meanwhile(cx: &mut TestAppContext) {
        let mut room = Room::new("window-size", 64 << 20, cx);
        room.show(&["/cover/1"], 60.);
        room.settle();
        let link = room.link("/cover/1");
        let small = room.cx.update(|cx| Pictures::best(&link, cx)).unwrap();
        room.show(&["/cover/1"], 200.);
        let during = room.cx.update(|cx| Pictures::best(&link, cx)).unwrap();
        assert_eq!(small.id, during.id);
        room.settle();
        let after = room.cx.update(|cx| Pictures::best(&link, cx)).unwrap();
        assert!(after.size(0).width > small.size(0).width);
        assert_eq!(room.heard.times("/cover/1"), 1);
        assert!(room.cx.update(|cx| Pictures::colour(&link, cx)).is_some_and(|colour| colour != [0, 0, 0]));
        assert!(colour::read("#102030").is_some());
    }

    #[gpui_kit::test]
    fn what_is_on_screen_is_never_thrown_out(cx: &mut TestAppContext) {
        const LIMIT: usize = 1_500_000;
        let mut room = Room::new("window-room", LIMIT, cx);
        let first = ["/cover/1", "/cover/2", "/cover/3", "/cover/4"];
        room.show(&first, 100.);
        assert_eq!(room.settle().held, 4);
        for n in 10..40 {
            let more = format!("/cover/{n}");
            room.show(&[first[0], first[1], first[2], first[3], &more], 100.);
            let report = room.settle();
            assert!(report.held >= 5 && report.bytes <= LIMIT, "{report:?}");
        }
        for path in first {
            assert_eq!(room.heard.times(path), 1);
        }
        room.show(&["/cover/1", "/cover/2"], 100.);
        assert_eq!(room.report().waiting, 0);
    }

    #[gpui_kit::test]
    fn a_missing_picture_shows_what_the_page_gave(cx: &mut TestAppContext) {
        let mut room = Room::new("window-missing", 64 << 20, cx);
        room.show(&["/gone/1"], 100.);
        room.settle();
        let shown = room.cx.update_window(room.window, |_, window, cx| {
            window.render_frame(cx);
            Pictures::report(cx)
        });
        assert_eq!(shown.unwrap().waiting, 0);
        let link = room.link("/gone/1");
        assert!(room.cx.update(|cx| Pictures::failed(&link, cx)));
        room.cx.update(Pictures::try_again);
        room.draw();
        assert_eq!(room.report().waiting, 1);
    }

    fn check_books(room: &mut Room) {
        let store = room.cx.update(|cx| Pictures::of(cx).0.clone());
        let store = store.borrow();
        let ready = store.held.values().filter_map(|held| match held.state {
            State::Ready { bytes, .. } => Some(bytes),
            State::Waiting { .. } => None,
        });
        assert_eq!(ready.sum::<usize>(), store.bytes);
        let sizes: Vec<_> = store.known.values().flat_map(|known| &known.sizes).collect();
        assert_eq!(sizes.len(), store.held.len());
        assert!(sizes.into_iter().all(|size| store.held.contains_key(size)));
    }

    #[gpui_kit::test]
    fn the_books_stay_right_whatever_happens(cx: &mut TestAppContext) {
        let mut room = Room::new("window-churn", 1_500_000, cx);
        let kinds = ["cover", "private", "changed", "stale", "gone", "slow", "text", "flaky"];
        let mut seed = 0x9e37_79b9usize;
        for turn in 0..500 {
            let mut next = |most: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) % most
            };
            let count = next(7);
            let paths: Vec<String> = (0..count).map(|_| format!("/{}/{}", kinds[next(8)], next(6))).collect();
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            let wide = [30., 60., 100., 200.][next(4)];
            room.show(&paths, wide);
            match next(12) {
                0 => room.cx.update(Pictures::try_again),
                1 => room.cx.update(|cx| Pictures::move_to(Default::default(), cx)),
                2 => room.cx.update(Pictures::clear_disk),
                _ => std::thread::sleep(Duration::from_millis(next(12) as u64)),
            }
            room.cx.run_until_parked();
            check_books(&mut room);
            assert!(room.report().known <= 60, "{turn}");
        }
        room.show(&[], 60.);
        room.draw();
        room.settle();
        check_books(&mut room);
        assert_eq!(room.report().waiting, 0);
    }

    #[gpui_kit::test]
    fn thousands_of_addresses_stay_bounded(cx: &mut TestAppContext) {
        let mut room = Room::new("window-many", 8 << 20, cx);
        for part in 0..60 {
            let paths: Vec<String> = (0..50).map(|n| format!("/gone/{}", part * 50 + n)).collect();
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            room.show(&paths, 40.);
            room.settle();
        }
        let report = room.report();
        assert!(report.known <= 2000, "{report:?}");
        assert_eq!((report.held, report.waiting), (0, 0));
    }
}

#[test]
fn a_picture_is_loaded_once_and_then_comes_from_disk() {
    let mut lab = Lab::new("once");
    let id = lab.ask("/cover/1");
    assert_eq!(lab.ready().0, id);
    lab.ask("/cover/1");
    lab.ready();
    lab.again();
    lab.ask("/cover/1");
    lab.ready();
    lab.quiet();
    assert_eq!(lab.heard.times("/cover/1"), 1);
    assert!(lab.heard.last("/cover/1").contains("authorization: bearer secret"));
}

#[test]
fn two_sizes_need_one_download() {
    let mut lab = Lab::new("sizes");
    for width in [64, 96, 128, 160] {
        lab.board.ask(want("/slow/1", width), Turn::Seen);
    }
    for _ in 0..4 {
        lab.ready();
    }
    assert_eq!(lab.heard.times("/slow/1"), 1);
}

#[test]
fn a_failed_picture_is_asked_for_once_more() {
    let mut lab = Lab::new("retry");
    let begun = Instant::now();
    lab.ask("/flaky/1");
    lab.ready();
    assert!(begun.elapsed() >= Duration::from_millis(990));
    lab.ask("/down/1");
    lab.missing();
    lab.ask("/gone/1");
    lab.missing();
    lab.ask("/text/1");
    lab.missing();
    lab.quiet();
    let times = ["/flaky/1", "/down/1", "/gone/1", "/text/1"].map(|path| lab.heard.times(path));
    assert_eq!(times, [2, 2, 1, 2]);
}

#[test]
fn downloads_wait_for_the_readers() {
    let mut lab = Lab::new("heavy");
    for n in 0..60 {
        lab.ask(&format!("/heavy/{n}"));
    }
    let mut most = 0;
    for read in 0..60 {
        let asked: usize = (0..60).map(|n| lab.heard.times(&format!("/heavy/{n}"))).sum();
        most = most.max(asked - read);
        lab.ready();
    }
    assert!(most <= 24, "{most}");
}

#[test]
fn a_web_page_in_place_of_a_picture_spoils_nothing() {
    let mut lab = Lab::new("portal");
    lab.ask("/portal/1");
    lab.ready();
    lab.again();
    lab.ask("/portal/1");
    lab.ready();
    lab.done();
    lab.quiet();
    assert_eq!(lab.heard.times("/portal/1"), 3);
    lab.again();
    lab.ask("/portal/1");
    lab.ready();
}

#[test]
fn a_huge_answer_is_refused() {
    let mut lab = Lab::new("bomb");
    lab.ask("/bomb/1");
    lab.missing();
    assert_eq!(lab.heard.times("/bomb/1"), 1);
}

#[test]
fn an_old_picture_is_shown_at_once_and_checked() {
    let mut lab = Lab::new("stale");
    lab.ask("/stale/1");
    lab.ready();
    lab.again();
    lab.ask("/stale/1");
    lab.ready();
    lab.quiet();
    assert_eq!(lab.heard.times("/stale/1"), 2);
    lab.again();
    lab.ask("/stale/1");
    lab.ready();
    lab.quiet();
    assert_eq!(lab.heard.times("/stale/1"), 2);
}

#[test]
fn a_changed_picture_takes_the_old_ones_place() {
    let mut lab = Lab::new("changed");
    lab.ask("/changed/1");
    let first = lab.ready();
    lab.again();
    let id = lab.ask("/changed/1");
    assert_eq!(lab.ready(), (id, first.1));
    let after = lab.ready();
    assert_eq!(after.0, id);
    assert_ne!(after.1, first.1);
    lab.quiet();
}

#[test]
fn private_pictures_stay_off_the_disk() {
    let mut lab = Lab::new("private");
    lab.ask("/private/1");
    lab.ready();
    lab.again();
    lab.ask("/private/1");
    lab.ready();
    assert_eq!(lab.heard.times("/private/1"), 2);
}

#[test]
fn our_server_never_sends_us_elsewhere() {
    let mut lab = Lab::new("away");
    lab.ask("/away/1");
    lab.missing();
    assert_eq!(lab.heard.times("/cover/away"), 0);
}

#[test]
fn the_key_goes_only_to_our_server() {
    let mut lab = Lab::new("key");
    let (other, heard) = serve();
    lab.board.ask(want(&format!("{other}/cover/1"), 160), Turn::Seen);
    lab.ready();
    assert_eq!(heard.times("/cover/1"), 1);
    assert!(!heard.last("/cover/1").contains("secret"));
}

#[test]
fn what_scrolled_away_is_not_loaded() {
    let mut lab = Lab::new("cancel");
    let ids: Vec<u64> = (0..60).map(|n| lab.ask(&format!("/slow/{n}"))).collect();
    std::thread::sleep(Duration::from_millis(100));
    for id in &ids[..50] {
        lab.board.cancel(*id);
    }
    let mut came: Vec<u64> = (0..10).map(|_| lab.ready().0).collect();
    came.sort_unstable();
    assert_eq!(came, ids[50..]);
    lab.quiet();
    let asked = (0..50).filter(|n| lab.heard.times(&format!("/slow/{n}")) > 0).count();
    assert!(asked <= 8, "{asked}");
}

#[test]
#[ignore]
fn how_long_a_full_screen_takes() {
    let mut lab = Lab::new("screen");
    for name in ["from the server", "from disk", "from disk again"] {
        let begun = Instant::now();
        for n in 0..56 {
            lab.board.ask(want(&format!("/cover/{n}"), 160), Turn::Seen);
        }
        lab.ready();
        let first = begun.elapsed();
        for _ in 1..56 {
            lab.ready();
        }
        println!("56 covers {name}: first after {first:.1?}, all after {:.1?}", begun.elapsed());
        lab.again();
    }
}

#[test]
fn what_is_seen_overtakes_what_is_ahead() {
    let mut lab = Lab::new("order");
    for n in 0..40 {
        lab.board.ask(want(&format!("/slow/{n}"), 160), Turn::Ahead);
    }
    std::thread::sleep(Duration::from_millis(100));
    let seen: Vec<u64> = (100..108).map(|n| lab.ask(&format!("/slow/{n}"))).collect();
    let came: Vec<u64> = (0..16).map(|_| lab.ready().0).collect();
    assert!(seen.iter().all(|id| came.contains(id)), "{came:?}");
}
