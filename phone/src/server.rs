use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Deserialize;

const PORT: u16 = 4396;
const PROGRAM: &str = "libyoru.so";
const ANSWER: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(45);
const SCAN: Duration = Duration::from_secs(60);
const LEAVE: Duration = Duration::from_secs(15);
const SOON: Duration = Duration::from_millis(150);
const PER_PAGE: usize = 200;
const LARGEST_ANSWER: u64 = 8 << 20;
const LOG_TAIL: usize = 5;

pub struct Home {
    program: PathBuf,
    files: PathBuf,
    port: u16,
}

struct Running {
    home: Option<Home>,
    child: Option<Child>,
}

#[derive(Deserialize)]
struct Health {
    ok: bool,
    version: String,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    error: String,
    #[serde(default)]
    paths: HashMap<String, String>,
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

static RUNNING: Mutex<Running> = Mutex::new(Running { home: None, child: None });

impl Home {
    pub fn inside(native: &Path, files: &Path) -> Self {
        Self { program: native.join(PROGRAM), files: files.into(), port: PORT }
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

    fn launch(&self) -> io::Result<Child> {
        Command::new(&self.program)
            .arg("--no-window")
            .env("YORU_NO_WINDOW", "1")
            .env("YORU_ROOT", self.root())
            .env("LOCALAPPDATA", self.data())
            .env("HOME", &self.files)
            .env("TMPDIR", self.temporary())
            .env("SSL_CERT_DIR", "/apex/com.android.conscrypt/cacerts:/system/etc/security/cacerts")
            .current_dir(self.root())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }

    fn last_words(&self) -> String {
        let log = fs::read(self.data().join("yoru/yoru.log")).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let lines: Vec<_> = log.lines().collect();
        lines[lines.len().saturating_sub(LOG_TAIL)..].join("\n")
    }
}

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn begin(home: Home) {
    running().home = Some(home);
}

pub fn ready() -> Result<(), String> {
    running().ready().map(drop)
}

pub fn stream(path: &str) -> Result<String, String> {
    let base = running().ready()?;
    let path = fs::canonicalize(path).map_err(|err| format!("{path}: {err}"))?;
    stream_at(&base, &path)
}

pub fn stop() {
    running().stop();
}

impl Running {
    fn ready(&mut self) -> Result<String, String> {
        let home = self.home.as_ref().ok_or("The server has no home yet")?;
        let base = home.base();
        if healthy(&base) {
            return Ok(base);
        }
        if let Some(mut old) = self.child.take() {
            let _ = old.kill();
            let _ = old.wait();
        }
        home.prepare().map_err(|err| format!("The server's folder can't be written: {err}"))?;
        let mut child = home.launch().map_err(|err| format!("The server didn't start: {err}"))?;
        log::info!("server started as {}", child.id());
        let since = Instant::now();
        loop {
            if healthy(&base) {
                log::info!("server answered after {} ms", since.elapsed().as_millis());
                self.child = Some(child);
                return Ok(base);
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("The server stopped ({status})\n{}", home.last_words()));
            }
            if since.elapsed() > START {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("The server didn't answer\n{}", home.last_words()));
            }
            sleep(SOON);
        }
    }

    fn stop(&mut self) {
        let Some(home) = &self.home else { return };
        let base = home.base();
        let asked = healthy(&base) && ask("POST", &format!("{base}/api/app/exit"), None).is_ok();
        let Some(mut child) = self.child.take() else { return };
        let since = Instant::now();
        while asked && since.elapsed() < LEAVE {
            if let Ok(Some(status)) = child.try_wait() {
                log::info!("server left ({status})");
                return;
            }
            sleep(SOON);
        }
        let _ = child.kill();
        let _ = child.wait();
        log::warn!("server was stopped by force");
    }
}

fn stream_at(base: &str, path: &Path) -> Result<String, String> {
    let folder = path.parent().and_then(Path::to_str).ok_or("This folder can't be read")?;
    let folders = serde_json::json!({ "paths": [folder] }).to_string();
    ask("POST", &format!("{base}/api/local/paths"), Some(&folders))?;
    let since = Instant::now();
    loop {
        if let Some(id) = find(base, path)? {
            return Ok(format!("{base}/api/local/{id}/stream"));
        }
        if since.elapsed() > SCAN {
            return Err(format!("The server didn't find {}", path.display()));
        }
        sleep(SOON);
    }
}

fn find(base: &str, path: &Path) -> Result<Option<u64>, String> {
    for page in 1.. {
        let answer = ask("GET", &format!("{base}/api/local/files?page={page}&perPage={PER_PAGE}"), None)?;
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

fn healthy(base: &str) -> bool {
    ask("GET", &format!("{base}/api/health"), None)
        .ok()
        .and_then(|answer| serde_json::from_slice::<Health>(&answer).ok())
        .is_some_and(|health| health.ok && !health.version.is_empty())
}

fn asker() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(ANSWER))
        .http_status_as_error(false)
        .user_agent("Yoru")
        .proxy(None)
        .build()
        .new_agent()
}

fn ask(method: &str, address: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let agent = asker();
    let sent = match method {
        "POST" => agent.post(address).header("Content-Type", "application/json").send(body.unwrap_or_default()),
        _ => agent.get(address).call(),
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
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;

    use super::*;

    const HEALTH: &str = r#"{"ok":true,"settings":0,"anilist":false,"version":"dev"}"#;

    type Asked = Arc<Mutex<Vec<String>>>;

    fn folder(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-files").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn serve(answer: impl Fn(&str, usize) -> (u16, String) + Send + 'static) -> (u16, Asked) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Asked::default();
        let seen = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let line = read(&stream);
                let mut seen = seen.lock().unwrap();
                let times = seen.iter().filter(|old| **old == line).count();
                seen.push(line.clone());
                let (status, body) = answer(&line, times);
                write!(
                    &stream,
                    "HTTP/1.1 {status} Said\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (port, asked)
    }

    fn read(stream: &TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                length = size.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        format!("{} {}", first.trim_end_matches(" HTTP/1.1\r\n"), String::from_utf8(body).unwrap()).trim().into()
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
        let (port, asked) = serve(move |line, times| match line {
            line if line.starts_with("GET /api/local/files") && times == 0 => {
                (200, list(&[(3, Path::new("other.mkv"))]))
            }
            line if line.starts_with("GET /api/local/files") => {
                (200, list(&[(3, Path::new("other.mkv")), (7, &listed)]))
            }
            _ => (200, "{}".into()),
        });
        let base = format!("http://127.0.0.1:{port}");
        assert_eq!(stream_at(&base, &path), Ok(format!("{base}/api/local/7/stream")));
        let asked = asked.lock().unwrap();
        let folders = serde_json::json!({ "paths": [path.parent().unwrap()] });
        assert_eq!(asked[0], format!("POST /api/local/paths {folders}"));
        assert_eq!(asked.len(), 3);
    }

    #[test]
    fn a_refused_folder_says_why() {
        let (port, _) =
            serve(|_, _| (400, r#"{"error":"unusable paths","paths":{"/x":"this folder doesn't exist"}}"#.into()));
        let refused = stream_at(&format!("http://127.0.0.1:{port}"), Path::new("/x/Show - 01.mkv"));
        assert_eq!(refused, Err("The server answered 400: unusable paths; /x: this folder doesn't exist".into()));
    }

    #[test]
    fn a_server_that_answers_is_used_again() {
        let (port, _) = serve(|_, _| (200, HEALTH.into()));
        let home = Home { program: "missing".into(), files: folder("again"), port };
        let mut running = Running { home: Some(home), child: None };
        assert_eq!(running.ready(), Ok(format!("http://127.0.0.1:{port}")));
        assert!(running.child.is_none());
    }

    #[test]
    fn a_missing_program_is_reported_and_its_folders_are_ready() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let files = folder("missing");
        let home = Home { program: files.join(PROGRAM), files: files.clone(), port };
        let mut running = Running { home: Some(home), child: None };
        assert!(running.ready().unwrap_err().starts_with("The server didn't start"));
        let settings = fs::read_to_string(files.join("app/config.toml")).unwrap();
        assert!(settings.starts_with(&format!("addr = \"127.0.0.1:{port}\"\n")));
        assert!(files.join("data").is_dir() && files.join("tmp").is_dir());
    }

    #[test]
    fn another_program_on_the_port_is_not_yoru() {
        let (port, _) = serve(|_, _| (200, "<html>".into()));
        assert!(!healthy(&format!("http://127.0.0.1:{port}")));
    }

    #[test]
    fn a_server_that_was_not_started_here_is_asked_to_leave() {
        let (port, asked) =
            serve(|line, _| if line.contains("health") { (200, HEALTH.into()) } else { (202, "{}".into()) });
        let home = Home { program: "missing".into(), files: folder("leave"), port };
        Running { home: Some(home), child: None }.stop();
        assert_eq!(asked.lock().unwrap().last().unwrap(), "POST /api/app/exit");
    }
}
