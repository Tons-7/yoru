use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::State;
use super::av::{Fed, Feed, Media, Read};
use super::engine::{Film, Place, Source};
use super::own::{Own, Shot, Wall};
use super::phone::Taken;
use super::rules::{FilmShape, Kind};
use super::stage::{DEEP, Desk, FILM, HEVC, Loud, Quiet, Screen, Sounding, ffmpeg, folder};

const FRAME: f64 = 1001. / 24000.;
const ROUNDED: f64 = 0.0025;

fn wait<S: Sounding>(film: &Film<Desk<S>>, most: f64, until: impl Fn(&State) -> bool) -> State {
    let start = Instant::now();
    loop {
        let state = film.state();
        if until(&state) {
            return state;
        }
        assert!(start.elapsed().as_secs_f64() < most, "waited too long: {state:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn opened<S: Sounding>() -> (Film<Desk<S>>, Screen, Screen) {
    let (screen, paper) = (Screen::new(), Screen::new());
    let film = Film::open(FILM.clone(), Some(screen.clone()), Some(paper.clone()));
    (film, screen, paper)
}

fn plays_in_step<S: Sounding>() {
    let (film, screen, _) = opened::<S>();
    let start = Instant::now();
    wait(&film, 8., |state| state.at_ms > 0);
    println!("moving after {:.0} ms", start.elapsed().as_secs_f64() * 1000.);
    let before = std::cell::Cell::new((Instant::now(), film.state().at_ms));
    let state = wait(&film, 6., |state| {
        let (instant, at) = before.replace((Instant::now(), state.at_ms));
        let off = (state.at_ms - at) as f64 - instant.elapsed().as_secs_f64() * 1000.;
        if off.abs() > 10. {
            println!("at {at} ms the clock was {off:.0} ms off, waiting {}", state.waiting);
        }
        assert!(state.at_ms > at - 60, "back from {at} to {}", state.at_ms);
        state.at_ms > 3500
    });
    println!("3.5 s of film took {:.0} ms", start.elapsed().as_secs_f64() * 1000.);
    assert_eq!((state.length_ms / 100, state.title.as_str()), (200, "A test film"));
    assert!(state.playing && !state.waiting && state.trouble.is_none());
    let shown = screen.shown();
    assert!(shown.len() > 75, "{}", shown.len());
    let steps = shown.windows(2).all(|two| (two[1].0 - two[0].0 - FRAME).abs() < 0.002);
    assert!(steps && state.dropped == 0, "{} dropped", state.dropped);
    let calm = &shown[24..];
    let off = |shown: &(f64, Instant)| shown.1.duration_since(calm[0].1).as_secs_f64() - (shown.0 - calm[0].0);
    let worst = calm.iter().map(off).map(f64::abs).fold(0., f64::max);
    println!("worst step {:.1} ms, {} late", worst * 1000., state.late);
    assert!(worst < 0.03, "{worst}");
}

#[test]
fn it_plays_in_step_without_a_speaker() {
    plays_in_step::<Quiet>();
}

#[test]
fn it_plays_in_step_with_the_sound_clock() {
    plays_in_step::<Loud>();
}

#[test]
fn a_speaker_that_takes_nothing_holds_the_film_and_is_given_up() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| state.at_ms > 1000);
    film.core.sound.absent.store(false, Ordering::Release);
    std::thread::sleep(Duration::from_millis(400));
    let (held, count) = (film.state(), screen.shown().len());
    assert!(held.waiting && held.at_ms < 1250, "{held:?}");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!((film.state().at_ms, screen.shown().len()), (held.at_ms, count));
    let on = wait(&film, 6., |state| state.at_ms > held.at_ms);
    assert!(on.at_ms < held.at_ms + 200, "{} {}", held.at_ms, on.at_ms);
    wait(&film, 3., |state| state.at_ms > held.at_ms + 1000 && !state.waiting);
}

#[test]
fn a_pause_holds_and_a_seek_while_paused_shows_the_right_picture() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| state.at_ms > 500);
    film.play(false);
    std::thread::sleep(Duration::from_millis(100));
    let (state, count) = (film.state(), screen.shown().len());
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!((film.state().at_ms, screen.shown().len()), (state.at_ms, count));
    assert!(!state.playing && !state.waiting);
    for target in [12.345, 1.5, 7., 0., 19.9] {
        film.seek((target * 1000.) as i64);
        let state = wait(&film, 2., |state| !state.waiting);
        assert!((state.at_ms as f64 / 1000. - target).abs() < 0.002 && !state.playing);
        let last = screen.last().unwrap();
        assert!(last <= target + ROUNDED && last + FRAME > target - ROUNDED, "{last} for {target}");
    }
    film.play(true);
    wait(&film, 2., |state| !state.playing);
}

#[test]
fn twenty_jumps_land_quickly() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| !state.waiting);
    let mut slowest: f64 = 0.;
    for turn in 0..20 {
        let target = (turn * 7919 % 199) as f64 / 10.;
        let start = Instant::now();
        film.seek((target * 1000.) as i64);
        wait(&film, 2., |state| !state.waiting);
        slowest = slowest.max(start.elapsed().as_secs_f64());
        let shown = screen.shown();
        let landed = shown.iter().any(|(at, _)| *at <= target + ROUNDED && at + FRAME > target - ROUNDED);
        assert!(landed, "{target}");
    }
    println!("slowest jump {:.0} ms", slowest * 1000.);
    for target in 0..60 {
        film.seek(target * 300);
        std::thread::sleep(Duration::from_millis(5));
    }
    let state = wait(&film, 2., |state| !state.waiting);
    assert!(state.at_ms >= 59 * 300 && state.playing);
}

#[test]
fn a_hidden_film_gives_the_speaker_back_and_goes_on_from_its_place() {
    let (film, ..) = opened::<Loud>();
    wait(&film, 8., |state| state.at_ms > 1000);
    film.play(false);
    film.rest(true);
    std::thread::sleep(Duration::from_millis(400));
    assert!(film.core.sound.absent.load(Ordering::Acquire));
    let place = film.state().at_ms;
    film.rest(false);
    std::thread::sleep(Duration::from_millis(600));
    assert!(!film.core.sound.absent.load(Ordering::Acquire));
    let state = wait(&film, 2., |state| !state.waiting);
    assert!((state.at_ms - place).abs() < 60 && !state.playing, "{place} {}", state.at_ms);
    film.play(true);
    wait(&film, 5., |state| state.at_ms > place + 500 && !state.waiting);
}

#[test]
fn it_ends_and_starts_again() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| !state.waiting);
    film.seek(19_000);
    let state = wait(&film, 4., |state| !state.playing);
    assert_eq!(state.at_ms, state.length_ms);
    assert!(!state.waiting && screen.last().unwrap() > 19.9);
    film.seek(5_000);
    let state = wait(&film, 2., |state| !state.waiting);
    assert_eq!((state.at_ms, state.playing), (5_000, false));
    film.seek(99_000_000);
    wait(&film, 2., |state| !state.waiting);
    film.play(true);
    wait(&film, 2., |state| !state.playing);
    film.play(true);
    let state = wait(&film, 2., |state| state.playing && !state.waiting);
    assert!(state.at_ms < 500, "{}", state.at_ms);
}

#[test]
fn a_lost_surface_is_let_go_and_the_place_is_kept() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| state.at_ms > 1000);
    let start = Instant::now();
    film.set_film(None);
    println!("let go in {:.0} ms", start.elapsed().as_secs_f64() * 1000.);
    assert_eq!(screen.0.opened.load(Ordering::Relaxed), screen.0.closed.load(Ordering::Relaxed));
    let gone = film.state().at_ms;
    std::thread::sleep(Duration::from_millis(500));
    assert!((film.state().at_ms - gone).abs() < 60, "{gone} {}", film.state().at_ms);
    film.play(false);
    let other = Screen::new();
    film.set_film(Some(other.clone()));
    film.set_film(Some(other.clone()));
    let state = wait(&film, 2., |state| other.last().is_some() && !state.waiting);
    assert!((state.at_ms - gone).abs() < 60 && other.0.opened.load(Ordering::Relaxed) == 1);
    film.play(true);
    wait(&film, 2., |state| state.at_ms > gone + 500);
    drop(film);
    assert_eq!(other.0.closed.load(Ordering::Relaxed), 1);
}

#[test]
fn a_broken_decoder_heals_and_a_missing_one_says_so() {
    let (film, screen, _) = opened::<Quiet>();
    wait(&film, 5., |state| state.at_ms > 500);
    screen.0.breaks.store(1, Ordering::Relaxed);
    wait(&film, 3., |state| state.at_ms > 1500);
    assert_eq!(screen.0.opened.load(Ordering::Relaxed), 2);
    assert!(!screen.0.own.load(Ordering::Relaxed));
    screen.0.breaks.store(1, Ordering::Relaxed);
    wait(&film, 3., |state| state.at_ms > 2500);
    assert!(screen.0.own.load(Ordering::Relaxed));
    screen.0.breaks.store(1000, Ordering::Relaxed);
    let trouble = wait(&film, 3., |state| state.trouble.is_some());
    assert!(!trouble.playing && !trouble.waiting && trouble.open);
    drop(film);
    let bad = Screen::new();
    bad.0.fails_to_open.store(true, Ordering::Relaxed);
    let film = Film::<Desk<Quiet>>::open(FILM.clone(), Some(bad), None);
    let state = wait(&film, 3., |state| state.trouble.is_some());
    assert_eq!(state.trouble.unwrap(), "This phone can't play this video.");
}

#[test]
fn bad_files_are_explained() {
    let rubbish = folder().join("rubbish.mkv");
    std::fs::write(&rubbish, vec![7; 100_000]).unwrap();
    let cases = [("Z:/none.mkv".to_string(), "didn't open"), (rubbish.to_str().unwrap().to_string(), "didn't open")];
    for (source, words) in cases {
        let film = Film::<Desk<Quiet>>::open(source, Some(Screen::new()), None);
        let trouble = wait(&film, 5., |state| state.trouble.is_some()).trouble.unwrap();
        println!("{trouble}");
        assert!(trouble.contains(words), "{trouble}");
        film.play(true);
        film.seek(5);
        assert!(!film.state().playing);
    }
}

#[test]
fn subtitles_come_and_go_with_the_picture() {
    let (film, _, paper) = opened::<Quiet>();
    wait(&film, 5., |state| state.at_ms > 1000);
    assert_eq!(paper.ink(), 0);
    wait(&film, 5., |state| state.at_ms > 3000);
    let ink = paper.ink();
    assert!(ink > 1000, "{ink}");
    let paints = paper.0.paints.load(Ordering::Relaxed);
    wait(&film, 5., |state| state.at_ms > 3700);
    assert_eq!(paper.0.paints.load(Ordering::Relaxed), paints);
    wait(&film, 5., |state| state.at_ms > 4300);
    assert_eq!(paper.ink(), 0);
    film.play(false);
    film.seek(11_000);
    wait(&film, 2., |state| !state.waiting);
    std::thread::sleep(Duration::from_millis(300));
    assert!(paper.ink() > 1000);
    let other = Screen::sized(800, 800);
    film.set_titles(Some(other.clone()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(other.ink() > 1000);
    let pixels = other.0.paper.lock().unwrap().clone();
    let rows = pixels.chunks(800 * 4).enumerate().filter(|(_, row)| row.iter().any(|byte| *byte > 0));
    let rows: Vec<usize> = rows.map(|(row, _)| row).collect();
    assert!(rows[0] >= 175 + 60 && *rows.last().unwrap() < 625, "{rows:?}");
    drop(film);
    assert_eq!((paper.ink() > 0, other.ink()), (true, 0));
}

#[test]
fn closing_while_opening_is_quick() {
    for _ in 0..10 {
        let (film, ..) = opened::<Quiet>();
        let start = Instant::now();
        drop(film);
        assert!(start.elapsed().as_secs_f64() < 0.3);
    }
}

fn fed(source: &str, kind: Kind, name: &str) -> usize {
    let mut media = Media::open(source, "", Arc::new(AtomicI32::new(0))).unwrap();
    let shape = media.shape(0).unwrap();
    assert_eq!((shape.kind, shape.size, shape.refused()), (kind, (640, 360), None));
    assert!((shape.rate - 24000. / 1001.).abs() < 0.001);
    let mut feed = media.feed(0).unwrap();
    let mut stream = feed.setup();
    assert!(stream.starts_with(&[0, 0, 0, 1]));
    media.want(0);
    let (mut count, mut keys) = (0, 0);
    loop {
        let over = match media.read().unwrap() {
            Read::Packet(packet, 0) => !feed.send(Some(&packet)),
            Read::End => feed.send(None),
            _ => panic!("another track"),
        };
        while let Some(fed) = feed.next() {
            assert!(fed.bytes.starts_with(&[0, 0, 0, 1]) || fed.bytes.starts_with(&[0, 0, 1]));
            assert!(count > 0 || (fed.key && fed.at.abs() < 0.05));
            (count, keys) = (count + 1, keys + fed.key as usize);
            stream.extend(fed.bytes);
        }
        if over {
            break;
        }
    }
    assert!(keys >= 10);
    let file = folder().join(name);
    std::fs::write(&file, stream).unwrap();
    let done = ffmpeg(&["-xerror", "-i", file.to_str().unwrap(), "-f", "framecrc", "-"]);
    let frames = String::from_utf8_lossy(&done.stdout).lines().filter(|line| line.starts_with('0')).count();
    assert_eq!(frames, count);
    count
}

fn asked_with(pass: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/api/local/7/stream", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let asked: Vec<_> =
            BufReader::new(&stream).lines().map(|line| line.unwrap()).take_while(|line| !line.is_empty()).collect();
        write!(&stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        asked.join("\n")
    });
    assert!(Media::open(&address, pass, Arc::new(AtomicI32::new(0))).is_err());
    server.join().unwrap()
}

#[test]
fn a_film_from_the_server_is_asked_for_with_the_pass() {
    assert!(asked_with("X-Yoru-Owner: abc\r\n").contains("X-Yoru-Owner: abc"));
    assert!(!asked_with("").contains("X-Yoru-Owner"));
}

#[test]
fn the_decoder_gets_a_stream_others_can_read() {
    assert_eq!(fed(&FILM, Kind::H264, "fed.h264"), 480);
    assert_eq!(fed(&HEVC, Kind::Hevc, "fed.hevc"), 480);
}

const SIZE: (u32, u32) = (640, 360);
const WHOLE: usize = (SIZE.0 * SIZE.1) as usize * 4;

type Hung = Arc<Mutex<Vec<(Vec<u8>, Instant, Instant)>>>;

struct Gallery(Hung);

impl Wall for Gallery {
    fn hang(&mut self, shot: &Shot, at: Instant) {
        let mut pixels = vec![7; WHOLE + 64 * SIZE.1 as usize];
        assert!(shot.draw(&mut pixels, SIZE.0 as usize + 16, SIZE));
        let rows = pixels.chunks((SIZE.0 as usize + 16) * 4);
        assert!(rows.clone().all(|row| row[SIZE.0 as usize * 4..].iter().all(|byte| *byte == 7)));
        let tight = rows.flat_map(|row| &row[..SIZE.0 as usize * 4]).copied().collect();
        self.0.lock().unwrap().push((tight, at, Instant::now()));
    }
}

fn next_of(media: &mut Media, feed: &mut Feed, waiting: &mut VecDeque<Fed>) -> bool {
    while waiting.is_empty() {
        match media.read().unwrap() {
            Read::Packet(packet, 0) => assert!(feed.send(Some(&packet))),
            Read::Packet(..) => {}
            _ => return false,
        }
        waiting.extend(std::iter::from_fn(|| feed.next()));
    }
    true
}

fn seen(source: &str, picture: usize) -> Vec<u8> {
    let filter =
        format!("select=eq(n\\,{picture}),scale=in_color_matrix=bt601:flags=bilinear+accurate_rnd,format=rgba");
    ffmpeg(&["-i", source, "-map", "0:v:0", "-vf", &filter, "-frames:v", "1", "-f", "rawvideo", "-"]).stdout
}

fn plays_by_itself(source: &str) {
    let mut media = Media::open(source, "", Arc::new(AtomicI32::new(0))).unwrap();
    let mut shape = media.shape(0).unwrap();
    let mut feed = media.feed(0).unwrap();
    shape.setup = feed.setup();
    media.want(0);
    let hung = Hung::default();
    let mut own = Own::open(&shape, Gallery(hung.clone())).unwrap();
    let (mut waiting, mut times, mut shown, mut over) = (VecDeque::new(), Vec::new(), Vec::new(), false);
    let mut turned = false;
    loop {
        if !over && !next_of(&mut media, &mut feed, &mut waiting) {
            over = own.finish().unwrap();
        }
        while let Some(fed) = waiting.pop_front() {
            if !own.feed(&fed).unwrap() {
                waiting.push_front(fed);
                break;
            }
        }
        match own.take().unwrap() {
            Taken::Picture { id, at } => {
                if times.len() % 100 == 7 {
                    own.show(id, 0.).unwrap();
                    shown.push(times.len());
                } else {
                    own.skip(id).unwrap();
                }
                times.push(at);
            }
            Taken::Nothing => assert!(!over || own.finish().is_ok()),
            Taken::End if turned => break,
            Taken::End => {
                assert_eq!(times.len(), 480);
                turned = true;
                over = false;
                waiting.clear();
                feed.flush();
                media.seek(10.).unwrap();
                own.flush().unwrap();
            }
        }
    }
    drop(own);
    let (first, again) = times.split_at(480);
    assert!(first.iter().enumerate().all(|(index, at)| (at - index as f64 * FRAME).abs() < ROUNDED));
    assert!((200..300).contains(&again.len()) && again[0] <= 10. + ROUNDED, "{} from {}", again.len(), again[0]);
    let hung = hung.lock().unwrap();
    assert_eq!(hung.len(), shown.len());
    for (picture, (pixels, ..)) in shown.iter().zip(hung.iter()).take(5) {
        let wanted = seen(source, *picture);
        assert_eq!(wanted.len(), pixels.len());
        let off: Vec<u32> = wanted.iter().zip(pixels).map(|(one, two)| one.abs_diff(*two) as u32).collect();
        let mean = off.iter().sum::<u32>() as f64 / off.len() as f64;
        let same = off.iter().filter(|off| **off <= 2).count() as f64 / off.len() as f64;
        println!("picture {picture} is {mean:.2} off, {:.1} % the same", same * 100.);
        assert!(mean < 1.5 && same > 0.9, "picture {picture} is {mean} off, {same} the same");
    }
}

#[test]
fn our_own_decoder_shows_every_picture_in_its_colors() {
    for source in [&FILM, &DEEP, &HEVC] {
        plays_by_itself(source);
    }
}

#[test]
fn our_own_decoder_says_what_it_can_not_do() {
    let shape = FilmShape { kind: Kind::Av1, size: SIZE, ..FilmShape::default() };
    let why = Own::open(&shape, Gallery(Hung::default())).err().unwrap();
    assert_eq!(why, "Yoru has no decoder for AV1 video.");
}

struct Shop {
    address: String,
    open: Arc<AtomicBool>,
}

fn sell(stream: TcpStream, goods: &[u8], key: &str, open: &AtomicBool) {
    let lines: Vec<_> =
        BufReader::new(&stream).lines().map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
    let after = |name: &str| lines.iter().find_map(|line| line.strip_prefix(name));
    if after("X-Yoru-Owner: ") != Some(key) {
        let _ = write!(&stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let from = after("Range: bytes=").and_then(|range| range.trim_end_matches('-').parse().ok()).unwrap_or(0);
    let (left, size) = (goods.len() - from, goods.len());
    let range = format!("Content-Range: bytes {from}-{}/{size}\r\nAccept-Ranges: bytes", size - 1);
    let head =
        format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {left}\r\n{range}\r\nConnection: close\r\n\r\n");
    let mut sent = (&stream).write_all(head.as_bytes());
    for piece in goods[from..].chunks(size / 200 + 1) {
        if sent.is_err() || !open.load(Ordering::Relaxed) {
            return;
        }
        sent = (&stream).write_all(piece);
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn shop(key: &'static str) -> Shop {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/api/local/7/stream", listener.local_addr().unwrap());
    let open = Arc::new(AtomicBool::new(true));
    let door = open.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let door = door.clone();
            if door.load(Ordering::Relaxed) {
                std::thread::spawn(move || sell(stream, &std::fs::read(FILM.as_str()).unwrap(), key, &door));
            }
        }
    });
    Shop { address, open }
}

#[test]
fn a_new_server_takes_over_a_film_where_the_old_one_died() {
    let (old, new) = (shop("one"), shop("two"));
    let place =
        |shop: &Shop, key: &str| Place { address: shop.address.clone(), pass: format!("X-Yoru-Owner: {key}\r\n") };
    let next = place(&new, "two");
    let source = Source { place: place(&old, "one"), again: Box::new(move || Some(next.clone())) };
    let screen = Screen::new();
    let film = Film::<Desk<Quiet>>::open(source, Some(screen.clone()), None);
    wait(&film, 8., |state| state.at_ms > 1000);
    old.open.store(false, Ordering::Relaxed);
    let state = wait(&film, 25., |state| state.trouble.is_some() || state.at_ms > 15_000);
    assert!(state.trouble.is_none(), "{state:?}");
    let shown = screen.shown();
    assert!(shown.windows(2).all(|two| two[1].0 > two[0].0 - 0.5), "jumped back");
    assert!(shown.windows(2).all(|two| two[1].0 < two[0].0 + 0.5), "jumped ahead");
}

#[test]
fn a_server_that_stays_away_ends_the_film_with_words() {
    let only = shop("one");
    let place = Place { address: only.address.clone(), pass: "X-Yoru-Owner: one\r\n".to_string() };
    let film = Film::<Desk<Quiet>>::open(Source { place, again: Box::new(|| None) }, Some(Screen::new()), None);
    wait(&film, 8., |state| state.at_ms > 500);
    only.open.store(false, Ordering::Relaxed);
    let state = wait(&film, 25., |state| state.trouble.is_some());
    assert_eq!(state.trouble.unwrap(), "The film stopped loading. Go back and open it again.");
}
