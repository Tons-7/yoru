use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::live::{Live, News, Reach, Topic};
use super::room_board::{Board, Event, LineKind, News as RoomNews, Status};
use super::room_feed::{Acts, Feed};
use super::rooms::{Act, RoomLink, Seat};
use super::socket::{Heard, Socket};
use super::*;

thread_local! {
    static LAST: RefCell<(String, Vec<u8>)> = const { RefCell::new((String::new(), Vec::new())) };
}

pub fn heard(route: &str, bytes: &[u8]) {
    LAST.set((route.to_string(), bytes.to_vec()));
}

#[allow(dead_code)]
pub fn last() -> (String, Vec<u8>) {
    LAST.take()
}

fn same(answer: &Value, read: &Value) -> bool {
    match (answer.as_f64(), read.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => answer == read,
    }
}

pub fn unread(answer: &Value, read: &Value, at: &str, left: &mut BTreeSet<String>) {
    match (answer, read) {
        (Value::Null, _) => {}
        (Value::Object(told), Value::Object(kept)) => {
            for (key, value) in told {
                let at = format!("{at}.{key}");
                match kept.get(key) {
                    Some(read) => unread(value, read, &at, left),
                    None if value.is_null() => {}
                    None => drop(left.insert(at)),
                }
            }
        }
        (Value::Array(told), Value::Array(kept)) if told.len() == kept.len() => {
            told.iter().zip(kept).for_each(|(a, b)| unread(a, b, &format!("{at}[]"), left));
        }
        _ if same(answer, read) => {}
        _ => drop(left.insert(format!("{at} = {answer}, read as {read}"))),
    }
}

pub(crate) struct Fake {
    pub(crate) base: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    pub(crate) fn start(answer: impl Fn(usize, &str, &mut TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (heard, answer) = (asked.clone(), Arc::new(answer));
        std::thread::spawn(move || {
            for line in listener.incoming().flatten() {
                let (heard, answer) = (heard.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut line = line;
                    let asked = request(&mut line);
                    let turn = {
                        let mut heard = heard.lock().unwrap();
                        heard.push(asked.clone());
                        heard.len() - 1
                    };
                    answer(turn, &asked, &mut line);
                });
            }
        });
        Self { base, asked }
    }

    fn client(&self) -> Client {
        Client::new(Place::at(&self.base))
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn request(line: &mut TcpStream) -> String {
    let mut held = Vec::new();
    let mut piece = [0; 4096];
    loop {
        let got = line.read(&mut piece).unwrap_or(0);
        held.extend(&piece[..got]);
        let text = String::from_utf8_lossy(&held).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            if got == 0 {
                return text;
            }
            continue;
        };
        let size = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, size)| size.trim().parse().ok())
            .unwrap_or(0);
        if body.len() >= size || got == 0 {
            return text;
        }
    }
}

pub(crate) fn reply(line: &mut TcpStream, status: u16, headers: &str, body: &str) {
    let size = body.len();
    let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {size}\r\nConnection: close\r\n{headers}\r\n{body}");
    if line.write_all(head.as_bytes()).is_ok() {
        let _ = line.shutdown(Shutdown::Write);
        let _ = line.set_read_timeout(Some(Duration::from_millis(500)));
        while line.read(&mut [0; 4096]).is_ok_and(|got| got > 0) {}
    }
}

fn greet(line: &mut TcpStream) {
    let _ = line.write_all(b"HTTP/1.1 101 Switching\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
}

fn tell(line: &mut TcpStream, text: &str) {
    let mut frame = vec![0x81];
    match text.len() {
        n @ 0..=125 => frame.push(n as u8),
        n => {
            frame.push(126);
            frame.extend((n as u16).to_be_bytes());
        }
    }
    frame.extend(text.as_bytes());
    let _ = line.write_all(&frame);
}

fn answer(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(file!()).with_file_name("answers").join(name).with_extension("json")).unwrap()
}

fn left_in<T: DeserializeOwned + serde::Serialize>(name: &str, at: &str) -> (T, Vec<String>) {
    let bytes = answer(name);
    let told: Value = serde_json::from_slice(&bytes).unwrap();
    let told = told.pointer(at).unwrap();
    let kept: T = read(told.to_string().as_bytes()).unwrap_or_else(|err| panic!("{name}: {err}"));
    let mut left = BTreeSet::new();
    unread(told, &serde_json::to_value(&kept).unwrap(), "", &mut left);
    (kept, left.into_iter().collect())
}

fn whole_answer<T: DeserializeOwned + serde::Serialize>(name: &str, at: &str) -> T {
    let (kept, left) = left_in(name, at);
    assert_eq!(left, Vec::<String>::new(), "{name}");
    kept
}

#[test]
fn every_field_of_a_real_answer_is_read() {
    whole_answer::<browse::Card>("card", "");
    whole_answer::<browse::Found>("browse", "");
    whole_answer::<browse::Discover>("discover", "");
    whole_answer::<shows::Franchise>("franchise", "");
    whole_answer::<Vec<shows::Character>>("characters", "/items");
    whole_answer::<shows::Extra>("extra", "");
    whole_answer::<people::Person>("person", "");
    whole_answer::<people::CharacterPage>("character", "");
    whole_answer::<episodes::Episodes>("episodes", "");
    whole_answer::<BTreeMap<String, episodes::ShowFacts>>("episode_facts", "/shows");
    whole_answer::<episodes::Skips>("skips", "");
    whole_answer::<library::Page<library::Shelved>>("library", "");
    whole_answer::<library::Page<library::Shelved>>("continue_watching", "");
    whole_answer::<Vec<library::Shelved>>("search_mine", "/results");
    whole_answer::<library::Page<library::Watched>>("history", "");
    whole_answer::<library::WatchTime>("watch_time", "");
    whole_answer::<library::Stats>("stats", "");
    whole_answer::<Vec<library::Next>>("up_next", "/items");
    whole_answer::<library::After>("after_episode", "");
    whole_answer::<schedule::Schedule>("schedule", "");
    whole_answer::<schedule::Alerts>("alerts", "");
    whole_answer::<schedule::Notes>("notes", "");
    whole_answer::<downloads::Downloads>("downloads", "");
    whole_answer::<settings::Prefs>("prefs", "");
    whole_answer::<Vec<settings::Account>>("trackers", "/trackers");
    whole_answer::<watching::Session>("play", "");
    whole_answer::<stream::Stream>("stream", "");
    whole_answer::<stream::Health>("stream_health", "");
    whole_answer::<stream::Sheet>("thumbnails", "");
    whole_answer::<watch::Opened>("watch", "");
    whole_answer::<watch::Arrived>("watch_arrived", "");
    whole_answer::<Vec<system::Job>>("jobs", "/jobs");
    whole_answer::<system::Update>("update", "");
}

#[test]
fn only_known_fields_are_left_out() {
    assert_eq!(left_in::<shows::Page>("show", "").1, [".anime"]);
    assert_eq!(left_in::<rooms::Room>("room", "").1, [".now", ".type"]);
    assert_eq!(left_in::<downloads::Cache>("cache", "").1, [".entries"]);
}

#[test]
fn real_answers_mean_what_the_pages_expect() {
    let page = shows::read_page(&answer("show")).unwrap();
    assert_eq!((page.id, page.list_status), (127230, Some(shows::ListStatus::Current)));
    assert_eq!((page.facts.studios[0].name.as_str(), page.facts.year), ("MAPPA", Some(2022)));
    assert_eq!(page.sync, Some(shows::Synced { anilist: true, mal: true }));

    let releases: episodes::Releases = whole_answer("releases", "");
    assert_eq!(releases.results.len(), 3);
    let queue: downloads::Queue = whole_answer("queue", "");
    assert_eq!((queue.items.len(), queue.items[0].state), (3, downloads::QueueState::Pending));
    assert!(queue.paused && !queue.busy(now_millis()));
    let downloads: downloads::Downloads = whole_answer("downloads", "");
    assert!(!downloads.busy() && !downloads.finished().is_empty());
    let prefs: settings::Prefs = whole_answer("prefs", "");
    assert!(prefs.effective.keys().all(|key| prefs.defaults.contains_key(key)));
}

#[test]
fn null_and_unknown_fields_never_break_an_answer() {
    let downloads: downloads::Downloads =
        read(br#"{"items":[{"infoHash":"h","parts":null,"title":null,"new":{"a":[null]}},null],"count":1}"#).unwrap();
    assert_eq!(downloads.items.len(), 1);
    assert!(downloads.items[0].parts.is_empty());
    let none: downloads::Downloads = read(br#"{"items":null}"#).unwrap();
    assert!(none.items.is_empty());
    let empty: shows::Done = read(b"").unwrap();
    assert!(!empty.ok);
}

#[test]
fn routes_keep_hard_words_whole() {
    let route = Route::to("/x").with("q", "a b&c=\u{e9}").text("no", "").number("n", 0).flag("f", true, "1");
    assert_eq!(route.as_ref(), "/x?q=a%20b%26c%3D%C3%A9&f=1");
    assert_eq!(Route::to("/x").list("id", &[3, 4]).as_ref(), "/x?id=3%2C4");
}

#[test]
fn home_addresses_are_known() {
    for base in ["http://127.0.0.1:4321", "http://localhost", "http://[::1]:1", "http://192.168.1.4:4321", "http://pc"]
    {
        assert!(at_home(base), "{base}");
    }
    for base in ["https://a.trycloudflare.com", "http://8.8.8.8", "http://127.0.0.1.example.com"] {
        assert!(!at_home(base), "{base}");
    }
    assert!(this_computer("http://127.0.0.1:4321") && !this_computer("http://192.168.1.4"));
}

#[test]
fn faults_say_what_happened() {
    let kinds = [
        (401, "{}", Trouble::NotPaired),
        (403, r#"{"error":"no"}"#, Trouble::NotAllowed),
        (403, r#"{"error":"wait","approval":"pending"}"#, Trouble::NotApproved),
        (404, r#"{"error":"gone"}"#, Trouble::Missing),
        (409, "{}", Trouble::Conflict),
        (503, r#"{"error":"x","anilistDown":true}"#, Trouble::CatalogueDown),
        (507, r#"{"error":"x","fullDrive":"D:"}"#, Trouble::DriveFull),
        (500, "<html>", Trouble::Failed),
        (400, "{}", Trouble::Refused),
    ];
    for (status, body, trouble) in kinds {
        assert_eq!(Fault::answered(status, body.as_bytes()).trouble, trouble, "{status} {body}");
    }
    let odd = Fault::answered(400, br#"{"error":"budget is required","code":7}"#);
    assert_eq!(odd.words, "Budget is required");
    assert_eq!(Fault::answered(500, br#"{"error":"mpv is missing"}"#).words, "mpv is missing");
}

#[test]
fn looking_tries_again_but_changing_does_not() {
    let fake = Fake::start(|turn, _, line| match turn {
        0 => {}
        1 => reply(line, 500, "", "{}"),
        2 => reply(line, 200, "X-Yoru-Live: 1\r\n", r#"{"set":true}"#),
        _ => reply(line, 500, "", r#"{"error":"broken"}"#),
    });
    assert!(fake.client().jimaku_key_set().unwrap());
    assert_eq!(fake.asked().len(), 3);
    assert_eq!(fake.client().set_jimaku_key("k").unwrap_err().words, "Broken");
    assert_eq!(fake.asked().len(), 4);
}

#[test]
fn keys_go_only_to_the_own_server() {
    let fake = Fake::start(|_, _, line| reply(line, 200, "", "{}"));
    let other = Fake::start(|_, _, line| reply(line, 200, "", "{}"));
    let client = Client::new(Place::paired(&fake.base, "secret", "device"));
    client.profile().unwrap();
    client.raw(&format!("{}/x", other.base)).unwrap();
    let sent = fake.asked()[0].to_ascii_lowercase();
    assert!(sent.contains("authorization: bearer secret") && sent.contains("cookie: yoru_device=device"));
    assert!(!sent.contains("origin:") && !sent.contains("sec-fetch"));
    let sent = other.asked()[0].to_ascii_lowercase();
    assert!(!sent.contains("secret") && !sent.contains("yoru_device"));
}

#[test]
fn the_server_on_this_computer_sends_nobody_elsewhere() {
    let other = Fake::start(|_, _, line| reply(line, 200, "", "{}"));
    let away = format!("Location: {}/x\r\n", other.base);
    let fake = Fake::start(move |_, _, line| reply(line, 307, &away, ""));
    let _ = fake.client().once().get::<serde_json::Value>("/x");
    assert_eq!((fake.asked().len(), other.asked().len()), (1, 0));
}

#[test]
fn a_silent_server_is_given_up_on() {
    let fake = Fake::start(|_, _, _| std::thread::sleep(Duration::from_secs(5)));
    let begun = Instant::now();
    let fault = fake.client().within(1).once().profile().unwrap_err();
    assert_eq!(fault.trouble, Trouble::Unreachable);
    assert!(begun.elapsed() < Duration::from_secs(3));
}

#[test]
fn the_catalogue_coming_back_is_counted() {
    let fake = Fake::start(|turn, _, line| {
        reply(line, 200, if turn == 0 { "X-Yoru-Saved: 99\r\n" } else { "X-Yoru-Live: 1\r\n" }, "{}")
    });
    let client = fake.client();
    let look = || client.look::<shows::Done>("/x").unwrap();
    assert_eq!(look().saved, Some(99));
    assert_eq!((client.catalogue_saved(), client.catalogue_returns()), (Some(99), 0));
    assert!(look().live && look().live);
    assert_eq!((client.catalogue_saved(), client.catalogue_returns()), (None, 1));
}

#[test]
fn asking_again_for_the_catalogue_counts_as_its_return() {
    let fake = Fake::start(|turn, _, line| match turn {
        0 => reply(line, 200, "X-Yoru-Saved: 99\r\n", "{}"),
        1 => reply(line, 200, "", r#"{"live":false,"cause":"dns"}"#),
        _ => reply(line, 200, "", r#"{"live":true}"#),
    });
    let client = fake.client();
    client.look::<shows::Done>("/x").unwrap();
    assert_eq!(client.recheck_catalogue().unwrap().cause, "dns");
    assert_eq!((client.catalogue_saved(), client.catalogue_returns()), (Some(99), 0));
    assert!(client.recheck_catalogue().unwrap().live);
    assert_eq!((client.catalogue_saved(), client.catalogue_returns()), (None, 1));
}

#[test]
fn stopping_a_saved_file_leaves_nothing() {
    let fake = Fake::start(|_, _, line| reply(line, 200, "", &"x".repeat(600_000)));
    let to = std::env::temp_dir().join(format!("yoru-client-{}.bin", new_device()));
    let other = to.with_extension("part");
    std::fs::write(&other, "mine").unwrap();
    let fault = fake.client().save("/x", &to, |_| false).unwrap_err();
    assert_eq!(fault.trouble, Trouble::Stopped);
    assert!(!to.exists() && !to.with_added_extension("part").exists());
    assert_eq!(fake.client().save("/x", &to, |_| true).unwrap(), 600_000);
    assert_eq!(std::fs::read(&other).unwrap(), b"mine");
    let _ = (std::fs::remove_file(&to), std::fs::remove_file(&other));
}

#[test]
fn a_file_that_goes_quiet_ends_and_keeps_what_it_has() {
    let fake = Fake::start(|_, _, line| {
        let _ = line.write_all(b"HTTP/1.1 200 X\r\nContent-Length: 600000\r\n\r\nfirst");
        std::thread::sleep(Duration::from_secs(3));
    });
    let to = std::env::temp_dir().join(format!("yoru-quiet-{}.bin", new_device()));
    let part = to.with_added_extension("part");
    let client = fake.client().quiet_for(Duration::from_millis(200));
    assert_eq!(client.save_on("/x", &part, &to, |_| true).unwrap_err().trouble, Trouble::Cut);
    assert_eq!(std::fs::read(&part).unwrap(), b"first");
    assert_eq!(client.save("/x", &to, |_| true).unwrap_err().trouble, Trouble::Cut);
    assert!(!part.exists() && !to.exists());
}

#[test]
fn a_half_saved_file_goes_on_where_it_stopped() {
    let whole: String = (0..600_000).map(|at| char::from(b'a' + (at / 1000 % 26) as u8)).collect();
    let text = whole.clone();
    let fake = Fake::start(move |_, asked, line| {
        let from =
            asked.to_lowercase().split("range: bytes=").nth(1).and_then(|rest| rest.split('-').next()?.parse().ok());
        match from {
            Some(from) if from >= text.len() => {
                reply(line, 416, &format!("Content-Range: bytes */{}\r\n", text.len()), "");
            }
            Some(from) => {
                let range = format!("Content-Range: bytes {from}-{}/{}\r\n", text.len() - 1, text.len());
                reply(line, 206, &range, &text[from..]);
            }
            None => reply(line, 200, "", &text),
        }
    });
    let to = std::env::temp_dir().join(format!("yoru-half-{}.bin", new_device()));
    let part = to.with_added_extension("part");
    let save = |arrived: &mut dyn FnMut(u64) -> bool| fake.client().save_on("/x", &part, &to, arrived);
    let fault = save(&mut |bytes| bytes == 0).unwrap_err();
    assert_eq!(fault.trouble, Trouble::Stopped);
    let had = std::fs::metadata(&part).unwrap().len();
    assert!(had > 0 && had < 600_000 && !to.exists());
    let mut first = None;
    let saved = save(&mut |bytes| {
        first.get_or_insert(bytes);
        true
    });
    assert_eq!((saved.unwrap(), first), (600_000, Some(had)));
    assert!(std::fs::read(&to).unwrap() == whole.as_bytes() && !part.exists());
    for text in [whole.clone(), "y".repeat(600_001)] {
        std::fs::write(&part, text).unwrap();
        assert_eq!(save(&mut |_| true).unwrap(), 600_000);
        assert!(std::fs::read(&to).unwrap() == whole.as_bytes());
    }
    let _ = std::fs::remove_file(&to);
}

#[test]
fn a_socket_hears_split_frames_and_answers_pings() {
    let (heard, hears) = mpsc::channel();
    let fake = Fake::start(move |_, _, line| {
        greet(line);
        let _ = line.write_all(&[0x01, 2, b'h', b'e']);
        let _ = line.write_all(&[0x89, 1, b'p']);
        std::thread::sleep(Duration::from_millis(50));
        let _ = line.write_all(&[0x80, 3, b'l', b'l', b'o']);
        let mut pong = [0; 7];
        let _ = line.read_exact(&mut pong);
        let _ = heard.send(pong);
        let _ = line.write_all(&[0x88, 0]);
    });
    let mut socket = Socket::open(&format!("{}/a?b=1", fake.base)).unwrap();
    assert_eq!(socket.hear(Duration::from_secs(3)).unwrap(), Heard::Text("hello".into()));
    let pong = hears.recv().unwrap();
    assert_eq!((pong[0], pong[1], pong[6] ^ pong[2]), (0x8A, 0x81, b'p'));
    assert_eq!(socket.hear(Duration::from_secs(3)).unwrap(), Heard::Closed);
    assert!(fake.asked()[0].starts_with("GET /a?b=1 HTTP/1.1\r\n"));
}

#[test]
fn the_phones_key_reaches_its_own_server_and_no_other() {
    let greets = |_: usize, _: &str, line: &mut TcpStream| greet(line);
    let (own, friend) = (Fake::start(greets), Fake::start(greets));
    owner::expect(&own.base);
    let early = Client::new(Place::at(&own.base)).get::<serde_json::Value>("/early");
    assert!(early.unwrap_err().away() && Socket::open(&format!("{}/early", own.base)).is_err());
    assert!(own.asked().is_empty());
    owner::hold(&own.base, "secret");
    drop(Socket::open(&format!("{}/a", own.base)));
    drop(Socket::open(&format!("{}/a", friend.base)));
    let _ = Client::new(Place::at(&own.base)).get::<serde_json::Value>("/b");
    let _ = Client::new(Place::at(&friend.base)).get::<serde_json::Value>("/b");
    owner::hold("", "");
    let carries = |fake: &Fake| fake.asked().iter().map(|ask| ask.contains("secret")).collect::<Vec<_>>();
    let (ours, theirs) = (carries(&own), carries(&friend));
    assert!(ours.len() >= 2 && ours.iter().all(|carried| *carried));
    assert!(theirs.len() >= 2 && theirs.iter().all(|carried| !carried));
}

#[test]
fn a_quiet_socket_gives_the_turn_back() {
    let fake = Fake::start(|_, _, line| {
        greet(line);
        std::thread::sleep(Duration::from_secs(3));
    });
    let mut socket = Socket::open(&fake.base).unwrap();
    let begun = Instant::now();
    assert_eq!(socket.hear(Duration::from_millis(200)).unwrap(), Heard::Nothing);
    assert!(begun.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_refused_socket_is_a_fault() {
    let fake = Fake::start(|_, _, line| reply(line, 403, "", "{}"));
    let fault = Socket::open(&fake.base).err().unwrap();
    assert_eq!((fault.status, fault.trouble), (403, Trouble::NotAllowed));
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert!(Socket::open(&format!("http://{gone}")).err().unwrap().away());
}

const FEED: &str = r#"{"items":[],"unread":0,"checking":true,"releases":"R","list":"L","files":"F","alerts":"A"}"#;

#[test]
fn live_news_survive_an_outage_and_stop_at_once() {
    let fake = Fake::start(|turn, asked, line| match turn {
        0 => reply(line, 200, "", &FEED.replace("\"R\"", "\"old\"")),
        1..=3 => {}
        _ if asked.contains("limit=1 ") => reply(line, 200, "", "{}"),
        _ => reply(line, 200, "", FEED),
    });
    let (told, news) = mpsc::channel();
    let live = Live::start(fake.client(), move |n| drop(told.send(n)));
    let next = || news.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(matches!(next(), News::Notes(_)));
    assert!(matches!(next(), News::Reach(Reach::Away)));
    assert!(matches!(next(), News::Reach(Reach::Fine)));
    let News::Stale(stale) = next() else { panic!("not stale") };
    assert!(stale.touches(Topic::Person, None));
    assert!(matches!(next(), News::Notes(_)));
    let News::Stale(stale) = next() else { panic!("not stale") };
    assert!(stale.touches(Topic::Episodes, Some(1)) && !stale.touches(Topic::Library, None));
    live.stop();
    let begun = Instant::now();
    assert!(matches!(news.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected)));
    assert!(begun.elapsed() < Duration::from_millis(500));
}

#[test]
fn what_another_device_changes_is_heard() {
    let marks = |up_next: &str, settings: &str| {
        format!(
            r#"{{"mark":"{up_next}{settings}","marks":{{"upNext":"{up_next}","settings":"{settings}","list":"L"}}}}"#
        )
    };
    let asked_settings = std::sync::atomic::AtomicUsize::new(0);
    let fake = Fake::start(move |_, asked, line| {
        let answer = match asked {
            asked if asked.contains("/api/notifications") => return reply(line, 200, "", FEED),
            asked if asked.contains("/api/prefs") => {
                let first = asked_settings.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0;
                let way = if first { "show" } else { "hide" };
                format!(r#"{{"effective":{{"display.spoilers":"{way}","display.speed":"mb"}}}}"#)
            }
            asked if asked.contains("since=ab") => marks("c", "b"),
            asked if asked.contains("since=cb") => marks("c", "d"),
            asked if asked.contains("since=cd") => return reply(line, 404, "", "{}"),
            _ => marks("a", "b"),
        };
        reply(line, 200, "", &answer);
    });
    let (told, news) = mpsc::channel();
    let live = Live::start(fake.client(), |_| {});
    live.follow_changes(fake.client(), move |n| drop(told.send(n)));
    let next = || match news.recv_timeout(Duration::from_secs(8)) {
        Ok(News::Stale(stale)) => stale,
        other => panic!("{other:?}"),
    };
    let stale = next();
    assert!(stale.touches(Topic::UpNext, None) && !stale.touches(Topic::Prefs, None));
    let stale = next();
    assert!(stale.touches(Topic::Prefs, None) && stale.touches(Topic::Episodes, None));
    assert!(!stale.touches(Topic::Library, None));
    assert!(matches!(news.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected)));
}

#[test]
fn a_gateway_answering_for_an_absent_yoru_is_away() {
    let fake = Fake::start(|turn, _, line| match turn {
        0 => reply(line, 200, "", FEED),
        1..=3 => {}
        4 => reply(line, 502, "", "<html>Bad gateway</html>"),
        _ => reply(line, 503, "", r#"{"error":"busy"}"#),
    });
    let (told, news) = mpsc::channel();
    let asked = fake.asked.clone();
    let _live = Live::start(fake.client(), move |n| drop(told.send((asked.lock().unwrap().len(), n))));
    let next = || news.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(matches!(next(), (1, News::Notes(_))));
    assert!(matches!(next(), (4, News::Reach(Reach::Away))));
    assert!(matches!(next(), (6, News::Reach(Reach::Fine))));
}

fn seat() -> Seat {
    Seat { member: "a".into(), token: "t".into(), invite: String::new() }
}

fn room_link(base: &str) -> RoomLink {
    RoomLink::read(&format!("{base}/together/ab12cd?k=key")).unwrap()
}

const ROOM: &str = r#"{"type":"room","code":"ab12cd","title":"T","said":5,
    "state":{"playing":true,"position":1},"members":[{"id":"a","name":"Ann","connected":true}],"now":1}"#;

#[test]
fn a_room_feed_comes_back_where_it_was() {
    let fake = Fake::start(|_, asked, line| {
        if !asked.contains("/socket?") {
            return reply(line, 200, "", ROOM);
        }
        greet(line);
        tell(line, ROOM);
        tell(line, r#"{"type":"chat","from":"Bo","member":"b","text":"hi","id":6}"#);
        if asked.contains("said=6") {
            tell(line, r#"{"type":"tick","now":2}"#);
            let mut answer = [0; 7];
            if line.read_exact(&mut answer).is_ok() && answer[6] ^ answer[2] == b'1' {
                tell(line, r#"{"type":"refused"}"#);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let (told, news) = mpsc::channel();
    let feed = Feed::start(room_link(&fake.base), seat(), move |n| drop(told.send(n)));
    let mut board = Board::new(&seat());
    let mut statuses = vec![board.status];
    while let Ok(news) = news.recv_timeout(Duration::from_secs(8)) {
        board.apply(news);
        if statuses.last() != Some(&board.status) {
            statuses.push(board.status);
        }
    }
    drop(feed);
    assert_eq!(statuses, [Status::Connecting, Status::In, Status::Connecting, Status::In, Status::Refused]);
    assert_eq!(board.lines.iter().filter(|l| l.kind == LineKind::Chat).count(), 2);
    assert!(board.room.is_some());
}

#[test]
fn a_closed_room_ends_and_a_stopped_feed_is_silent() {
    let fake = Fake::start(|_, _, line| reply(line, 404, "", r#"{"error":"gone"}"#));
    let (told, news) = mpsc::channel();
    let _feed = Feed::start(room_link(&fake.base), seat(), move |n| drop(told.send(n)));
    assert_eq!(news.recv_timeout(Duration::from_secs(5)), Ok(RoomNews::Status(Status::Ended)));

    let quiet = Fake::start(|_, _, line| {
        greet(line);
        (0..20).for_each(|_| {
            std::thread::sleep(Duration::from_millis(100));
            tell(line, r#"{"type":"tick","now":2}"#);
        });
    });
    let (told, news) = mpsc::channel();
    let feed = Feed::start(room_link(&quiet.base), seat(), move |n| drop(told.send(n)));
    assert!(matches!(news.recv_timeout(Duration::from_secs(5)), Ok(RoomNews::Event(Event::Tick, Some(_)))));
    feed.stop();
    let begun = Instant::now();
    while !matches!(news.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected)) {}
    assert!(begun.elapsed() < Duration::from_millis(1500));
}

#[test]
fn acts_arrive_in_order_with_the_seat() {
    let fake = Fake::start(|turn, _, line| {
        std::thread::sleep(Duration::from_millis(if turn == 0 { 200 } else { 0 }));
        reply(line, if turn == 2 { 403 } else { 200 }, "", r#"{"error":"Not in this room."}"#);
    });
    let acts = Acts::start(room_link(&fake.base), seat());
    let (told, answers) = mpsc::channel();
    for act in [Act::Pause(3.5), Act::Browsing(true), Act::Leave] {
        let told = told.clone();
        acts.act(act, move |answer| drop(told.send(answer)));
    }
    let words: Vec<_> = (0..3).map(|_| answers.recv().unwrap().err().map(|f| f.words)).collect();
    assert_eq!(words, [None, None, Some("Not in this room.".into())]);
    let asked = fake.asked();
    assert!(asked[0].starts_with("POST /api/together/ab12cd/act?k=key "));
    assert!(asked[0].contains(r#""position":3.5"#) && asked[0].contains(r#""member":"a""#));
    assert!(asked[1].contains("browsing") && asked[2].contains("leave"));
}
