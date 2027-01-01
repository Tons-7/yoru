use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer};
use sha2::Sha256;

const PORT: u16 = 4396;
const PROGRAM: &str = "libyoru.so";
const OWNER: &str = "X-Yoru-Owner";
const ASK: &str = "X-Yoru-Ask";
const PROOF: &str = "X-Yoru-Answer";
const ASKED: &str = "yoru health ";
const KEY_BYTES: usize = 32;
const QUESTION_BYTES: usize = 16;
const ANSWER: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(45);
const SCAN: Duration = Duration::from_secs(60);
const LEAVE: Duration = Duration::from_secs(15);
const SOON: Duration = Duration::from_millis(150);
const LOSSES: usize = 3;
const LOSSES_WITHIN: Duration = Duration::from_secs(60);
const ON_MOBILE: &str = "downloads.on_mobile_data";
const PER_PAGE: usize = 200;
const LARGEST_ANSWER: u64 = 8 << 20;
const LOG_TAIL: usize = 5;

pub struct Home {
    program: PathBuf,
    files: PathBuf,
    zone: String,
    port: u16,
}

#[derive(Clone, PartialEq)]
struct Door {
    base: String,
    owner: String,
}

struct Server {
    child: Child,
    door: Door,
}

pub type Hold = fn(base: &str, key: &str);

struct Running {
    home: Option<Home>,
    server: Option<Server>,
    lost: Vec<Instant>,
    hold: Option<Hold>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    error: String,
    #[serde(default)]
    paths: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Library {
    #[serde(default)]
    scanning: bool,
}

#[derive(Deserialize)]
struct Files {
    items: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    id: u64,
    path: PathBuf,
}

#[derive(Deserialize)]
struct Downloads {
    #[serde(deserialize_with = "or_nothing")]
    items: Vec<Download>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Download {
    title: String,
    episode: String,
    #[serde(deserialize_with = "or_nothing")]
    episodes: Vec<String>,
    paused: bool,
    percent: f64,
    mbps: f64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Queue {
    #[serde(deserialize_with = "or_nothing")]
    items: Vec<Wish>,
    paused: bool,
    mobile: bool,
    short: Option<IgnoredAny>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Wish {
    state: String,
    retry_at: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Prefs {
    effective: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Nothing,
    Waiting,
    Looking,
    Moving,
}

static MOBILE: AtomicBool = AtomicBool::new(false);
static RUNNING: Mutex<Running> = Mutex::new(Running { home: None, server: None, lost: Vec::new(), hold: None });
static ON_LOSS: OnceLock<fn(again: bool)> = OnceLock::new();
static BASE: OnceLock<String> = OnceLock::new();

impl Home {
    pub fn inside(native: &Path, files: &Path, zone: String) -> Self {
        Self { program: native.join(PROGRAM), files: files.into(), zone, port: PORT }
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn root(&self) -> PathBuf {
        self.files.join("app")
    }

    fn data(&self) -> PathBuf {
        self.files.join("data")
    }

    fn temporary(&self) -> PathBuf {
        self.files.join("tmp")
    }

    fn prepare(&self) -> io::Result<()> {
        for folder in [self.root(), self.data(), self.temporary()] {
            fs::create_dir_all(folder)?;
        }
        let settings = format!("addr = \"127.0.0.1:{}\"\n\n[torrent]\nupnp = false\n", self.port);
        let place = self.root().join("config.toml");
        if fs::read_to_string(&place).is_ok_and(|now| now == settings) { Ok(()) } else { fs::write(place, settings) }
    }

    fn launch(&self) -> io::Result<Server> {
        let owner = random::<KEY_BYTES>()?;
        let child = Command::new(&self.program)
            .arg("--no-window")
            .env("YORU_NO_WINDOW", "1")
            .env("YORU_ROOT", self.root())
            .env("YORU_OWNER_SECRET", &owner)
            .env("YORU_MOBILE_DATA", if MOBILE.load(Ordering::Acquire) { "1" } else { "0" })
            .env("LOCALAPPDATA", self.data())
            .env("HOME", &self.files)
            .env("TMPDIR", self.temporary())
            .env("TZ", &self.zone)
            .env("SSL_CERT_DIR", "/apex/com.android.conscrypt/cacerts:/system/etc/security/cacerts")
            .current_dir(self.root())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Server { child, door: Door { base: self.base(), owner } })
    }

    fn last_words(&self) -> String {
        let log = fs::read(self.data().join("yoru/yoru.log")).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let lines: Vec<_> = log.lines().collect();
        lines[lines.len().saturating_sub(LOG_TAIL)..].join("\n")
    }
}

fn random<const BYTES: usize>() -> io::Result<String> {
    let mut bytes = [0; BYTES];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn begin(home: Home, on_loss: fn(again: bool), hold: Hold) {
    let _ = (ON_LOSS.set(on_loss), BASE.set(home.base()));
    let mut running = running();
    (running.home, running.hold) = (Some(home), Some(hold));
}

#[cfg(target_os = "android")]
fn watch(pid: u32) {
    let waits = move || {
        loop {
            let mut told = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            let how = libc::WEXITED | libc::WNOWAIT;
            let ended = unsafe { libc::waitid(libc::P_PID, pid, told.as_mut_ptr(), how) } == 0;
            if ended || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
        let again = running().lose(pid, Instant::now());
        if let (Some(again), Some(on_loss)) = (again, ON_LOSS.get()) {
            on_loss(again);
        }
    };
    if let Err(err) = std::thread::Builder::new().name("server-watch".into()).spawn(waits) {
        log::warn!("nobody watches the server: {err}");
    }
}

#[cfg(not(target_os = "android"))]
fn watch(_: u32) {}

pub fn whereabouts() -> Option<(String, PathBuf)> {
    running().home.as_ref().map(|home| (home.base(), home.files.clone()))
}

pub fn ready() -> Result<(), String> {
    running().ready().map(drop)
}

pub fn is_ours(link: &str) -> bool {
    place_in(link).is_some()
}

fn place_in(link: &str) -> Option<String> {
    link.strip_prefix(BASE.get()?).filter(|place| place.starts_with('/')).map(str::to_string)
}

pub fn leads_to(link: &str) -> Result<String, String> {
    let place = place_in(link).ok_or("This is not the phone's own page")?;
    let door = running().ready()?;
    leads_from(&door, &place)
}

fn leads_from(door: &Door, place: &str) -> Result<String, String> {
    let address = format!("{}{place}", door.base);
    let answer = asker().get(&address).header(OWNER, &door.owner).call();
    let mut answer = answer.map_err(|err| format!("{address}: {err}"))?;
    if answer.status().is_redirection() {
        let to = answer.headers().get("location").and_then(|to| to.to_str().ok()).unwrap_or_default();
        let outside = to.starts_with("https://");
        return if outside { Ok(to.into()) } else { Err("This page doesn't lead out of Yoru".into()) };
    }
    let content = answer.body_mut().with_config().limit(LARGEST_ANSWER).read_to_vec().unwrap_or_default();
    Err(refusal(answer.status().as_u16(), &content))
}

pub fn stream(path: &str) -> Result<(String, String), String> {
    let door = running().ready()?;
    let path = fs::canonicalize(path).map_err(|err| format!("{path}: {err}"))?;
    Ok((stream_at(&door, &path)?, format!("{OWNER}: {}\r\n", door.owner)))
}

pub fn stop() {
    running().stop();
}

pub fn set_mobile(mobile: bool) {
    MOBILE.store(mobile, Ordering::Release);
}

pub fn tell_mobile() {
    let mut running = running();
    let Some(server) = running.server.as_mut() else { return };
    if !server.lives() {
        return;
    }
    let mobile = MOBILE.load(Ordering::Acquire);
    let body = format!("{{\"mobile\":{mobile}}}");
    match ask("POST", &server.door, "/api/network/mobile", Some(&body)) {
        Ok(_) => log::info!("mobile data {mobile}"),
        Err(why) => log::warn!("the server wasn't told about mobile data: {why}"),
    }
}

pub fn downloads() -> String {
    let door = {
        let mut running = running();
        if running.server.as_mut().is_some_and(|server| !server.lives()) && running.may_return(Instant::now()) {
            let _ = running.ready().inspect_err(|err| log::warn!("{err}"));
        }
        running.server.as_mut().filter(|server| proves(&server.door)).map(|server| server.door.clone())
    };
    door.map(|door| downloads_at(&door)).unwrap_or_default()
}

fn downloads_at(door: &Door) -> String {
    let Some(queue) = read::<Queue>(door, "/api/download/queue") else { return String::new() };
    let now = read::<Downloads>(door, "/api/downloads").map(|now| now.items).unwrap_or_default();
    let anywhere = read::<Prefs>(door, "/api/prefs")
        .is_some_and(|prefs| prefs.effective.get(ON_MOBILE).is_some_and(|value| value != "wait"));
    let moving: Vec<_> = now.iter().filter(|one| !one.paused && one.percent < 100. && one.mbps > 0.).collect();
    let percent = moving.iter().map(|one| one.percent).sum::<f64>() / moving.len().max(1) as f64;
    let doing = match doing(&queue, !moving.is_empty()) {
        Doing::Nothing => "nothing",
        Doing::Waiting => "waiting",
        Doing::Looking => "looking",
        Doing::Moving => "moving",
    };
    format!("{doing}\n{}\n{}\n{}", percent as u8, if anywhere { "anywhere" } else { "" }, words_for(&moving))
}

fn or_nothing<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(from: D) -> Result<T, D::Error> {
    Option::deserialize(from).map(Option::unwrap_or_default)
}

fn read<T: DeserializeOwned>(door: &Door, place: &str) -> Option<T> {
    ask("GET", door, place, None).ok().and_then(|answer| serde_json::from_slice(&answer).ok())
}

fn doing(queue: &Queue, moving: bool) -> Doing {
    let wanted = |wish: &&Wish| matches!(wish.state.as_str(), "pending" | "active");
    let mut wanted = queue.items.iter().filter(wanted);
    if moving {
        Doing::Moving
    } else if queue.paused || queue.short.is_some() {
        Doing::Nothing
    } else if queue.mobile {
        if wanted.next().is_some() { Doing::Waiting } else { Doing::Nothing }
    } else if wanted.any(|wish| wish.retry_at == 0) {
        Doing::Looking
    } else {
        Doing::Nothing
    }
}

fn words_for(moving: &[&Download]) -> String {
    match moving {
        [] => "Looking for episodes".into(),
        [one] if one.episodes.len() > 1 || one.episode.is_empty() => one.title.replace('\n', " "),
        [one] => format!("{} · Ep {}", one.title.replace('\n', " "), one.episode),
        more => format!("{} downloads", more.len()),
    }
}

impl Server {
    fn lives(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn answers(&mut self) -> bool {
        proves(&self.door) && self.lives()
    }

    fn end(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    fn ready(&mut self) -> Result<Door, String> {
        let home = self.home.as_ref().ok_or("The server has no home yet")?;
        if let Some(mut old) = self.server.take() {
            if old.answers() {
                return Ok(self.server.insert(old).door.clone());
            }
            old.end();
            self.tell(&home.base(), "");
        }
        end_leftovers();
        home.prepare().map_err(|err| format!("The server's folder can't be written: {err}"))?;
        let mut server = home.launch().map_err(|err| format!("The server didn't start: {err}"))?;
        log::info!("server started as {}", server.child.id());
        let since = Instant::now();
        loop {
            if server.answers() {
                log::info!("server answered after {} ms", since.elapsed().as_millis());
                watch(server.child.id());
                self.tell(&server.door.base, &server.door.owner);
                return Ok(self.server.insert(server).door.clone());
            }
            if let Ok(Some(status)) = server.child.try_wait() {
                return Err(format!("The server stopped ({status})\n{}", home.last_words()));
            }
            if since.elapsed() > START {
                server.end();
                return Err(format!("The server didn't answer\n{}", home.last_words()));
            }
            sleep(SOON);
        }
    }

    fn tell(&self, base: &str, key: &str) {
        if let Some(hold) = self.hold {
            hold(base, key);
        }
    }

    fn lose(&mut self, pid: u32, now: Instant) -> Option<bool> {
        let server = self.server.as_ref().filter(|server| server.child.id() == pid)?;
        log::warn!("the server was lost");
        self.tell(&server.door.base, "");
        Some(self.may_return(now))
    }

    fn may_return(&mut self, now: Instant) -> bool {
        self.lost.retain(|then| now.duration_since(*then) < LOSSES_WITHIN);
        self.lost.push(now);
        self.lost.len() <= LOSSES
    }

    fn stop(&mut self) {
        let Some(mut server) = self.server.take() else { return };
        self.tell(&server.door.base, "");
        let asked = server.answers() && ask("POST", &server.door, "/api/app/exit", None).is_ok();
        let since = Instant::now();
        while asked && since.elapsed() < LEAVE {
            if let Ok(Some(status)) = server.child.try_wait() {
                log::info!("server left ({status})");
                return;
            }
            sleep(SOON);
        }
        server.end();
        log::warn!("server was stopped by force");
    }
}

#[cfg(target_os = "android")]
fn leftovers() -> Vec<libc::pid_t> {
    let Ok(all) = fs::read_dir("/proc") else { return Vec::new() };
    let is_server = |folder: &Path| {
        fs::read_link(folder.join("exe"))
            .is_ok_and(|exe| exe.file_name().is_some_and(|name| name.to_string_lossy().starts_with(PROGRAM)))
    };
    all.flatten()
        .filter(|entry| is_server(&entry.path()))
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

#[cfg(target_os = "android")]
fn end_leftovers() {
    let since = Instant::now();
    let mut asked = false;
    loop {
        let left = leftovers();
        if left.is_empty() {
            return;
        }
        let late = since.elapsed() > LEAVE;
        for pid in left {
            if late || !asked {
                log::warn!("ending an old server, {pid}");
                unsafe { libc::kill(pid, if late { libc::SIGKILL } else { libc::SIGTERM }) };
            }
        }
        if late {
            return;
        }
        asked = true;
        sleep(SOON);
    }
}

#[cfg(not(target_os = "android"))]
fn end_leftovers() {}

fn stream_at(door: &Door, path: &Path) -> Result<String, String> {
    let folder = path.parent().and_then(Path::to_str).ok_or("This folder can't be read")?;
    let folders = serde_json::json!({ "paths": [folder] }).to_string();
    ask("POST", door, "/api/local/paths", Some(&folders))?;
    if let Some(id) = find(door, path)? {
        return Ok(stream_of(door, id));
    }
    ask("POST", door, "/api/local/scan", None)?;
    let since = Instant::now();
    loop {
        let over = !scans(door)? || since.elapsed() > SCAN;
        if let Some(id) = find(door, path)? {
            return Ok(stream_of(door, id));
        }
        if over {
            return Err(format!("The server didn't take {}", path.display()));
        }
        sleep(SOON);
    }
}

fn stream_of(door: &Door, id: u64) -> String {
    format!("{}/api/local/{id}/stream", door.base)
}

fn scans(door: &Door) -> Result<bool, String> {
    let answer = ask("GET", door, "/api/local", None)?;
    let library: Library = serde_json::from_slice(&answer).map_err(|err| format!("The library is broken: {err}"))?;
    Ok(library.scanning)
}

fn find(door: &Door, path: &Path) -> Result<Option<u64>, String> {
    for page in 1.. {
        let answer = ask("GET", door, &format!("/api/local/files?page={page}&perPage={PER_PAGE}"), None)?;
        let files: Files = serde_json::from_slice(&answer).map_err(|err| format!("The file list is broken: {err}"))?;
        let last = files.items.len() < PER_PAGE;
        if let Some(file) = files.items.into_iter().find(|file| same(&file.path, path)) {
            return Ok(Some(file.id));
        }
        if last {
            break;
        }
    }
    Ok(None)
}

fn same(listed: &Path, path: &Path) -> bool {
    listed == path || fs::canonicalize(listed).is_ok_and(|listed| listed == path)
}

fn proves(door: &Door) -> bool {
    let Ok(question) = random::<QUESTION_BYTES>() else { return false };
    let Ok(answer) = asker().get(format!("{}/api/health", door.base)).header(ASK, &question).call() else {
        return false;
    };
    answer.headers().get(PROOF).is_some_and(|said| is_answer(&door.owner, &question, said.as_bytes()))
}

fn is_answer(owner: &str, question: &str, said: &[u8]) -> bool {
    let Ok(mut sum) = Hmac::<Sha256>::new_from_slice(owner.as_bytes()) else { return false };
    sum.update(ASKED.as_bytes());
    sum.update(question.as_bytes());
    bytes_of(said).is_some_and(|said| sum.verify_slice(&said).is_ok())
}

fn bytes_of(letters: &[u8]) -> Option<Vec<u8>> {
    let digit = |letter: u8| char::from(letter).to_digit(16);
    let (pairs, rest) = letters.as_chunks::<2>();
    let bytes = pairs.iter().map(|[high, low]| Some((digit(*high)? * 16 + digit(*low)?) as u8)).collect();
    if rest.is_empty() { bytes } else { None }
}

fn asker() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(ANSWER))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("Yoru")
        .proxy(None)
        .build()
        .new_agent()
}

fn ask(method: &str, door: &Door, place: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let (agent, address) = (asker(), format!("{}{place}", door.base));
    let sent = match method {
        "POST" => agent
            .post(&address)
            .header(OWNER, &door.owner)
            .header("Content-Type", "application/json")
            .send(body.unwrap_or_default()),
        _ => agent.get(&address).header(OWNER, &door.owner).call(),
    };
    let mut answer = sent.map_err(|err| format!("{address}: {err}"))?;
    let status = answer.status();
    let content = answer
        .body_mut()
        .with_config()
        .limit(LARGEST_ANSWER)
        .read_to_vec()
        .map_err(|err| format!("{address}: {err}"))?;
    if status.is_success() { Ok(content) } else { Err(refusal(status.as_u16(), &content)) }
}

fn refusal(status: u16, content: &[u8]) -> String {
    let Ok(problem) = serde_json::from_slice::<Problem>(content) else {
        return format!("The server answered {status}");
    };
    let paths = problem.paths.into_iter().map(|(path, why)| format!("; {path}: {why}")).collect::<String>();
    format!("The server answered {status}: {}{paths}", problem.error)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;

    use super::*;

    const MINE: &str = "0123456789abcdef0123456789abcdef";
    const QUESTION: &str = "00112233445566778899aabbccddeeff";
    const RIGHT: &str = "027798418a4dfcc90e23908eac1e1393f9040b3144c3a6b53472474a9935b8fa";

    type Asked = Arc<Mutex<Vec<(String, String)>>>;

    fn folder(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-files").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn right(question: &str) -> String {
        let mut sum = Hmac::<Sha256>::new_from_slice(MINE.as_bytes()).unwrap();
        sum.update(format!("yoru health {question}").as_bytes());
        sum.finalize().into_bytes().iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn serve(answer: impl Fn(&str, usize) -> (u16, String) + Send + 'static) -> (Door, Asked) {
        serve_with(right, answer)
    }

    fn serve_with(
        proof: impl Fn(&str) -> String + Send + 'static,
        answer: impl Fn(&str, usize) -> (u16, String) + Send + 'static,
    ) -> (Door, Asked) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Asked::default();
        let seen = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (line, owner, question) = read(&stream);
                let proof = proof(&question);
                let mut seen = seen.lock().unwrap();
                let times = seen.iter().filter(|(old, _)| *old == line).count();
                seen.push((line.clone(), owner));
                let (status, body) = answer(&line, times);
                write!(
                    &stream,
                    "HTTP/1.1 {status} Said\r\n{PROOF}: {proof}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (Door { base, owner: MINE.into() }, asked)
    }

    fn read(stream: &TcpStream) -> (String, String, String) {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let (mut length, mut owner, mut question) = (0, String::new(), String::new());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case(OWNER) {
                owner = value.trim().into();
            } else if name.eq_ignore_ascii_case(ASK) {
                question = value.trim().into();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        (format!("{} {body}", first.trim_end_matches(" HTTP/1.1\r\n")).trim().into(), owner, question)
    }

    fn list(files: &[(u64, &Path)]) -> String {
        let items: Vec<_> = files.iter().map(|(id, path)| serde_json::json!({ "id": id, "path": path })).collect();
        serde_json::json!({ "items": items, "page": 1 }).to_string()
    }

    #[test]
    fn an_episode_gets_its_stream_once_the_scan_finds_it() {
        let place = folder("scan");
        let path = place.join("Show - 01.mkv");
        fs::write(&path, "film").unwrap();
        let path = fs::canonicalize(path).unwrap();
        let listed = path.clone();
        let (door, asked) = serve(move |line, times| match line {
            line if line.starts_with("GET /api/local/files") && times == 0 => {
                (200, list(&[(3, Path::new("other.mkv"))]))
            }
            line if line.starts_with("GET /api/local/files") => {
                (200, list(&[(3, Path::new("other.mkv")), (7, &listed)]))
            }
            _ => (200, "{}".into()),
        });
        assert_eq!(stream_at(&door, &path), Ok(format!("{}/api/local/7/stream", door.base)));
        let asked = asked.lock().unwrap();
        let folders = serde_json::json!({ "paths": [path.parent().unwrap()] });
        assert_eq!(asked[0].0, format!("POST /api/local/paths {folders}"));
        assert_eq!(asked[2].0, "POST /api/local/scan");
        assert_eq!(asked.len(), 5);
        assert!(asked.iter().all(|(_, owner)| owner == MINE));
    }

    #[test]
    fn a_file_the_scan_leaves_out_is_not_waited_for() {
        let place = folder("small");
        let path = place.join("Clip.mkv");
        fs::write(&path, "clip").unwrap();
        let path = fs::canonicalize(path).unwrap();
        let (door, asked) = serve(|line, times| match line {
            "GET /api/local" => (200, format!(r#"{{"scanning":{}}}"#, times < 2)),
            line if line.starts_with("GET") => (200, list(&[])),
            _ => (200, "{}".into()),
        });
        let since = Instant::now();
        assert!(stream_at(&door, &path).is_err_and(|why| why.starts_with("The server didn't take")));
        assert!(since.elapsed() < ANSWER);
        assert_eq!(asked.lock().unwrap().iter().filter(|(line, _)| line == "GET /api/local").count(), 3);
    }

    #[test]
    fn a_refused_folder_says_why() {
        let (door, _) =
            serve(|_, _| (400, r#"{"error":"unusable paths","paths":{"/x":"this folder doesn't exist"}}"#.into()));
        let refused = stream_at(&door, Path::new("/x/Show - 01.mkv"));
        assert_eq!(refused, Err("The server answered 400: unusable paths; /x: this folder doesn't exist".into()));
    }

    #[test]
    fn an_answer_fits_one_question_and_one_secret() {
        assert!(is_answer(MINE, QUESTION, RIGHT.as_bytes()));
        assert!(!is_answer(MINE, &QUESTION.replace('0', "1"), RIGHT.as_bytes()));
        assert!(!is_answer(&MINE.replace('0', "1"), QUESTION, RIGHT.as_bytes()));
        for wrong in ["", "it is me", &RIGHT[2..], &RIGHT[1..], &format!("{RIGHT}00"), &RIGHT.replace('0', "g")] {
            assert!(!is_answer(MINE, QUESTION, wrong.as_bytes()), "{wrong}");
        }
    }

    #[test]
    fn a_server_proves_itself_without_being_told_the_secret() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let questions = heard.clone();
        let proof = move |question: &str| {
            questions.lock().unwrap().push(question.to_string());
            right(question)
        };
        let (door, asked) = serve_with(proof, |_, _| (403, "{}".into()));
        assert!(proves(&door) && proves(&door));
        let heard = heard.lock().unwrap();
        assert!(heard[0] != heard[1] && heard.iter().all(|question| question.len() == 32));
        assert!(asked.lock().unwrap().iter().all(|(line, owner)| line == "GET /api/health" && owner.is_empty()));
    }

    #[test]
    fn another_program_on_the_port_is_not_yoru_and_learns_nothing() {
        for proof in [|_: &str| String::new(), |_: &str| "f".repeat(64), |_: &str| RIGHT.to_string()] {
            let (door, asked) = serve_with(proof, |_, _| (200, r#"{"ok":true,"version":"dev"}"#.into()));
            assert!(!proves(&door));
            assert!(asked.lock().unwrap().iter().all(|(_, owner)| owner.is_empty()));
        }
    }

    #[test]
    fn a_redirect_does_not_carry_the_secret_away() {
        let (other, asked) = serve(|_, _| (200, "{}".into()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            read(&stream);
            let place = format!("{}/api/downloads", other.base);
            write!(
                &stream,
                "HTTP/1.1 302 Moved\r\nLocation: {place}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });
        assert!(ask("GET", &Door { base, owner: MINE.into() }, "/api/downloads", None).is_err());
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn every_key_is_long_and_new() {
        let (one, two) = (random::<KEY_BYTES>().unwrap(), random::<KEY_BYTES>().unwrap());
        assert!(one != two && one.len() == 64 && one.bytes().all(|letter| letter.is_ascii_hexdigit()));
    }

    #[test]
    fn a_missing_program_is_reported_and_its_folders_are_ready() {
        let files = folder("missing");
        let home = Home { program: files.join(PROGRAM), files: files.clone(), zone: "Asia/Tokyo".into(), port: 1 };
        let mut running = Running { home: Some(home), server: None, lost: Vec::new(), hold: None };
        assert!(running.ready().is_err_and(|why| why.starts_with("The server didn't start")));
        let settings = fs::read_to_string(files.join("app/config.toml")).unwrap();
        assert!(settings.starts_with("addr = \"127.0.0.1:1\"\n"));
        assert!(files.join("data").is_dir() && files.join("tmp").is_dir());
    }

    #[test]
    fn a_server_that_keeps_stopping_is_left_alone_for_a_minute() {
        let mut running = Running { home: None, server: None, lost: Vec::new(), hold: None };
        let first = Instant::now();
        let after = |seconds| first + Duration::from_secs(seconds);
        let tries = [0, 5, 10, 15, 90].map(|seconds| running.may_return(after(seconds)));
        assert_eq!(tries, [true, true, true, false, true]);
        assert_eq!(running.lose(1, first), None);
    }

    #[test]
    fn the_key_is_forgotten_when_the_server_is_gone() {
        thread_local!(static TOLD: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) });
        let hold: Hold = |base, key| TOLD.with_borrow_mut(|told| told.push((base.into(), key.into())));
        let files = folder("forgotten");
        let home = Home { program: files.join(PROGRAM), files, zone: "Asia/Tokyo".into(), port: 1 };
        let started = || {
            let child = Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(Stdio::null()).spawn();
            Server { child: child.unwrap(), door: Door { base: "http://127.0.0.1:1".into(), owner: MINE.into() } }
        };
        let gone = vec![("http://127.0.0.1:1".to_string(), String::new())];
        let mut running = Running { home: Some(home), server: Some(started()), lost: Vec::new(), hold: Some(hold) };
        let pid = running.server.as_ref().unwrap().child.id();
        assert_eq!(running.lose(pid + 1, Instant::now()), None);
        assert!(TOLD.take().is_empty());
        assert_eq!(running.lose(pid, Instant::now()), Some(true));
        assert_eq!(TOLD.take(), gone);
        assert!(running.ready().is_err());
        assert_eq!(TOLD.take(), gone);
        running.server = Some(started());
        running.stop();
        assert_eq!(TOLD.take(), gone);
    }

    #[test]
    fn the_sign_in_is_asked_for_by_the_app_and_opens_outside() {
        let leads = |answer: &'static str| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let asked = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let (line, owner, _) = read(&stream);
                write!(&stream, "{answer}\r\nConnection: close\r\n\r\n").unwrap();
                assert_eq!((line.as_str(), owner.as_str()), ("GET /api/auth/login?from=app", MINE));
            });
            let to = leads_from(&Door { base, owner: MINE.into() }, "/api/auth/login?from=app");
            asked.join().unwrap();
            to
        };
        let out =
            "HTTP/1.1 302 Found\r\nLocation: https://anilist.co/api/v2/oauth/authorize?state=a\r\nContent-Length: 0";
        assert_eq!(leads(out), Ok("https://anilist.co/api/v2/oauth/authorize?state=a".into()));
        for inside in ["http://127.0.0.1:1/", "intent://anything", "/settings"] {
            let inside: &'static str = format!("HTTP/1.1 302 Found\r\nLocation: {inside}\r\nContent-Length: 0").leak();
            assert!(leads(inside).is_err());
        }
        let refused = "HTTP/1.1 412 No\r\nContent-Length: 27\r\n\r\n{\"error\":\"add your client\"}";
        assert!(leads(refused).is_err_and(|why| why.contains("412")));
    }

    #[test]
    fn the_background_job_hears_what_downloads_do() {
        let said = |items: &'static str, queue: &'static str, mobile: &'static str| {
            let (door, _) = serve(move |line, _| {
                let answer = if line.contains("/api/downloads") {
                    format!(r#"{{"items":{items}}}"#)
                } else if line.contains("/api/prefs") {
                    format!(r#"{{"effective":{{"downloads.on_mobile_data":"{mobile}"}}}}"#)
                } else {
                    queue.into()
                };
                (200, answer)
            });
            downloads_at(&door)
        };
        let one = r#"[{"title":"Frieren","episode":"3","episodes":["3"],"percent":40.5,"mbps":1.5},{"paused":true,"mbps":2}]"#;
        assert_eq!(said(one, r#"{"items":[]}"#, "wait"), "moving\n40\n\nFrieren · Ep 3");
        let pack = r#"[{"title":"Conan","episode":"3","episodes":["3","4"],"percent":10,"mbps":1}]"#;
        assert_eq!(said(pack, r#"{"items":null}"#, "allow"), "moving\n10\nanywhere\nConan");
        let still = r#"[{"title":"Conan","episodes":null,"percent":10},{"percent":100,"mbps":1}]"#;
        assert_eq!(said(still, r#"{"items":[]}"#, "wait"), "nothing\n0\n\nLooking for episodes");
        assert_eq!(said("null", r#"{"items":[{"state":"active"}]}"#, "wait"), "looking\n0\n\nLooking for episodes");
    }

    #[test]
    fn a_held_queue_waits_only_with_something_in_it() {
        let wish = |state: &str, retry_at| Wish { state: state.into(), retry_at };
        let queue = |items, mobile, paused| Queue { items, mobile, paused, short: None };
        assert_eq!(doing(&queue(vec![wish("pending", 0)], true, false), false), Doing::Waiting);
        assert_eq!(doing(&queue(vec![wish("failed", 0)], true, false), false), Doing::Nothing);
        assert_eq!(doing(&queue(vec![wish("pending", 0)], false, true), false), Doing::Nothing);
        assert_eq!(doing(&queue(vec![wish("pending", 9)], false, false), false), Doing::Nothing);
        assert_eq!(doing(&queue(vec![wish("pending", 9)], false, true), true), Doing::Moving);
    }
}
