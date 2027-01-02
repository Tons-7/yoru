use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{News, Post, post};
use crate::rules::options::newer;

const PORT: u16 = 4321;
const PROGRAM: &str = if cfg!(windows) { "yoru.exe" } else { "yoru" };
const IN_THE_TRAY: &str = "--tray";
const RUNNING: &str = "yoru.running";
const LARGEST_ANSWER: u64 = 64 << 10;

#[derive(Clone, Copy)]
pub(crate) struct Pace {
    pub answer: Duration,
    pub soon: Duration,
    pub later: Duration,
    pub comes_back: Duration,
    pub steady: Duration,
    pub starts: Duration,
}

const PACE: Pace = Pace {
    answer: Duration::from_secs(3),
    soon: Duration::from_millis(250),
    later: Duration::from_secs(3),
    comes_back: Duration::from_secs(90),
    steady: Duration::from_secs(60),
    starts: Duration::from_secs(180),
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Looking,
    Starting,
    Here { version: String, run: u32 },
    Away,
    Missing(Why),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    NoProgram,
    NotStarted(String),
    Stopped(i32),
    NotBack,
    NotReady,
    OneAddress,
}

pub type Run = (u32, u64);

#[derive(Clone, Debug, Default)]
pub struct Home {
    base: String,
    program: Option<PathBuf>,
    only_at: Option<String>,
    mark: Option<PathBuf>,
}

enum Order {
    Start,
    Replace,
    Ended { run: u32, code: Option<i32> },
    Leave,
}

pub struct Server {
    base: String,
    has_own: bool,
    orders: Sender<Order>,
    state: Arc<Mutex<State>>,
    replaces: Arc<AtomicBool>,
    #[cfg(unix)]
    mark: Option<PathBuf>,
}

impl Home {
    pub fn find() -> Self {
        if let Some(base) = std::env::var("YORU_URL").ok().filter(|base| !base.is_empty()) {
            return Self::at(&base);
        }
        let folder = app_folder();
        Self::beside(&folder, own_root(&folder))
    }

    pub fn at(base: &str) -> Self {
        Self { base: base.trim_end_matches('/').into(), ..Self::default() }
    }

    pub fn beside(folder: &Path, root: Option<PathBuf>) -> Self {
        let root = root.filter(|root| !root.as_os_str().is_empty()).unwrap_or_else(|| folder.into());
        let program = Some(folder.join(PROGRAM)).filter(|program| program.is_file());
        let settings = settings_in(&root);
        let address = told(&settings, "addr");
        let data = data_in(&root, &settings, own_home().as_deref(), usual_data());
        let mark = data.filter(|_| cfg!(unix)).map(|data| data.join(RUNNING));
        Self { base: base_of(&address), program, only_at: one_address(&address), mark }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    #[cfg(windows)]
    pub fn run(&self) -> Option<Run> {
        let id = listener::on(place_here(&self.base)?)?;
        Some((id, begun_at(id)?))
    }

    #[cfg(not(windows))]
    pub fn run(&self) -> Option<Run> {
        let mark = self.mark.as_deref()?;
        let id = marked(mark).filter(|id| runs(*id))?;
        let written = std::fs::metadata(mark).ok()?.modified().ok()?;
        let since = written.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some((id as u32, since.as_micros() as u64))
    }
}

#[cfg(windows)]
fn begun_at(id: u32) -> Option<u64> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{FILETIME, HANDLE};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }.ok()?;
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let [mut begun, mut ended, mut inside, mut own] = [FILETIME::default(); 4];
    let handle = HANDLE(process.as_raw_handle());
    unsafe { GetProcessTimes(handle, &mut begun, &mut ended, &mut inside, &mut own) }.ok()?;
    Some(u64::from(begun.dwHighDateTime) << 32 | u64::from(begun.dwLowDateTime))
}

fn in_the_bundle(folder: &Path, home: Option<PathBuf>) -> Option<PathBuf> {
    let contents = folder.parent().filter(|_| folder.file_name().is_some_and(|name| name == "MacOS"))?;
    let app = contents.parent().filter(|_| contents.file_name().is_some_and(|name| name == "Contents"))?;
    app.extension().filter(|kind| *kind == "app")?;
    Some(home?.join("Library").join("Application Support").join("Yoru"))
}

fn app_folder() -> PathBuf {
    std::env::current_exe().ok().and_then(|app| Some(app.parent()?.to_path_buf())).unwrap_or_default()
}

fn own_root(folder: &Path) -> Option<PathBuf> {
    let root = std::env::var_os("YORU_ROOT").filter(|root| !root.is_empty()).map(PathBuf::from);
    root.or_else(|| in_the_bundle(folder, std::env::var_os("HOME").map(PathBuf::from)))
}

fn settings_in(root: &Path) -> String {
    std::fs::read_to_string(root.join("config.toml")).unwrap_or_default()
}

pub fn parts_folders() -> Vec<PathBuf> {
    let folder = app_folder();
    let root = own_root(&folder).unwrap_or(folder);
    parts_in(&root, &settings_in(&root), own_home().as_deref(), usual_data())
}

fn own_home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

fn usual_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|data| !data.is_empty())
        .map(|data| Path::new(&data).join("yoru"))
        .or_else(|| Some(own_home()?.join(".yoru")))
}

fn named(key: &str, root: &Path, settings: &str, home: Option<&Path>) -> Option<PathBuf> {
    let text = told(settings, key);
    let from_home = text.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    match (from_home, home) {
        (Some(rest), Some(home)) => Some(home.join(rest.trim_start_matches(['/', '\\']))),
        _ => Some(text).filter(|text| !text.is_empty()).map(|text| root.join(text)),
    }
}

fn data_in(root: &Path, settings: &str, home: Option<&Path>, data: Option<PathBuf>) -> Option<PathBuf> {
    named("data_dir", root, settings, home).or(data)
}

fn parts_in(root: &Path, settings: &str, home: Option<&Path>, data: Option<PathBuf>) -> Vec<PathBuf> {
    if let Some(own) = named("bin_dir", root, settings, home) {
        return vec![own];
    }
    let data = data_in(root, settings, home, data).map(|data| data.join("bin"));
    [Some(root.join("bin")), data].into_iter().flatten().collect()
}

fn told(settings: &str, wanted: &str) -> String {
    settings
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim().trim_matches(['"', '\'']).eq_ignore_ascii_case(wanted))
        .and_then(|(_, value)| {
            let value = value.trim();
            let mark = value.chars().next().filter(|mark| ['"', '\''].contains(mark))?;
            let text = value[1..].split(mark).next()?;
            Some(if mark == '"' { text.replace(r"\\", r"\") } else { text.into() })
        })
        .unwrap_or_default()
        .trim()
        .into()
}

fn base_of(address: &str) -> String {
    let (host, port) = address.rsplit_once(':').unwrap_or_default();
    let port: u16 = port.parse().unwrap_or(PORT);
    let host = if host == "[::1]" { host } else { "127.0.0.1" };
    format!("http://{host}:{port}")
}

fn one_address(address: &str) -> Option<String> {
    let (host, port) = address.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let everywhere = ["", "localhost", "127.0.0.1", "[::1]", "0.0.0.0", "[::]"];
    (!everywhere.contains(&host)).then(|| format!("http://{host}:{port}"))
}

fn marked(mark: &Path) -> Option<i32> {
    std::fs::read_to_string(mark).ok()?.trim().parse().ok().filter(|id| *id > 1)
}

#[cfg(unix)]
fn runs(id: i32) -> bool {
    let asked = unsafe { libc::kill(id, 0) };
    asked == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(not(unix))]
fn runs(_: i32) -> bool {
    true
}

fn place_here(base: &str) -> Option<SocketAddr> {
    base.strip_prefix("http://")?.parse().ok().filter(|place: &SocketAddr| place.ip().is_loopback())
}

fn asker(wait: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(wait))
        .http_status_as_error(false)
        .user_agent("Yoru")
        .proxy(None)
        .build()
        .new_agent()
}

fn version_at(agent: &ureq::Agent, base: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Health {
        version: String,
    }
    let mut answer = agent.get(format!("{base}/api/health")).call().ok().filter(|answer| answer.status() == 200)?;
    let body = answer.body_mut().with_config().limit(LARGEST_ANSWER).read_to_vec().ok()?;
    let health: Health = serde_json::from_slice(&body).ok()?;
    Some(health.version).filter(|version| !version.is_empty())
}

impl Server {
    pub fn watch(home: Home) -> std::io::Result<(Self, News<State>)> {
        Self::watch_at(home, PACE)
    }

    pub(crate) fn watch_at(home: Home, pace: Pace) -> std::io::Result<(Self, News<State>)> {
        let (orders, queue) = channel();
        let (post, news) = post();
        let state = Arc::new(Mutex::new(State::Looking));
        let base = home.base.clone();
        let has_own = home.program.is_some();
        let replaces = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        let mark = home.mark.clone();
        let keeper = Keeper {
            replaces: replaces.clone(),
            home,
            pace,
            agent: asker(pace.answer),
            orders: orders.clone(),
            state: state.clone(),
            post,
            run: 0,
            child: None,
        };
        std::thread::Builder::new().name("server-watch".into()).spawn(move || keeper.keep(&queue))?;
        let server = Self {
            base,
            has_own,
            orders,
            state,
            replaces,
            #[cfg(unix)]
            mark,
        };
        Ok((server, news))
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn state(&self) -> State {
        self.state.lock().map_or(State::Looking, |state| state.clone())
    }

    pub fn start(&self) {
        let _ = self.orders.send(Order::Start);
    }

    pub fn older(&self, own: &str) -> Option<String> {
        match self.state() {
            State::Here { version, .. } if self.has_own && newer(own, &version) => Some(version),
            _ => None,
        }
    }

    pub fn replace(&self) {
        self.replaces.store(true, Ordering::Release);
        let _ = self.orders.send(Order::Replace);
    }

    pub fn replaces(&self) -> bool {
        self.replaces.load(Ordering::Acquire)
    }

    pub fn end_out_of_reach(&self) {
        #[cfg(unix)]
        if self.state() == State::Missing(Why::OneAddress)
            && let Some(id) = self.mark.as_deref().and_then(marked).filter(|id| runs(*id))
        {
            unsafe { libc::kill(id, libc::SIGTERM) };
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.orders.send(Order::Leave);
    }
}

struct Keeper {
    home: Home,
    pace: Pace,
    agent: ureq::Agent,
    orders: Sender<Order>,
    state: Arc<Mutex<State>>,
    post: Post<State>,
    replaces: Arc<AtomicBool>,
    run: u32,
    child: Option<Child>,
}

enum Next {
    Start,
    Follow(String),
    Wait(State),
    Leave,
}

impl Keeper {
    fn keep(mut self, queue: &Receiver<Order>) {
        let mut next = match self.version() {
            Some(version) => Next::Follow(version),
            None => Next::Start,
        };
        loop {
            next = match next {
                Next::Start => {
                    let next = self.start(queue);
                    self.replaces.store(false, Ordering::Release);
                    next
                }
                Next::Follow(version) => self.follow(version, queue),
                Next::Wait(state) => {
                    self.replaces.store(false, Ordering::Release);
                    self.wait(state, queue)
                }
                Next::Leave => return,
            };
        }
    }

    fn version(&self) -> Option<String> {
        #[cfg(windows)]
        if place_here(&self.home.base).is_some_and(|place| listener::on(place).is_none()) {
            return None;
        }
        version_at(&self.agent, &self.home.base)
    }

    fn send_away(&self, version: &str) -> bool {
        if self.home.program.is_none() {
            return false;
        }
        let asked = self.agent.post(format!("{}/api/app/exit", self.home.base)).send_empty();
        if !asked.is_ok_and(|answer| answer.status().is_success()) {
            return false;
        }
        let since = Instant::now();
        while since.elapsed() < self.pace.comes_back {
            std::thread::sleep(self.pace.soon);
            if self.version().is_none_or(|now| now != version) {
                return true;
            }
        }
        false
    }

    fn tell(&self, state: State) {
        if let Ok(mut now) = self.state.lock() {
            if *now == state {
                return;
            }
            now.clone_from(&state);
        }
        self.post.send(state);
    }

    fn answers_only_elsewhere(&self) -> bool {
        let Some(place) = &self.home.only_at else { return false };
        self.agent.get(format!("{place}/api/health")).call().is_ok() && self.version().is_none()
    }

    fn running(&self) -> Option<i32> {
        marked(self.home.mark.as_deref()?).filter(|id| runs(*id))
    }

    fn crashed(&self, running: Option<i32>) -> bool {
        let mark = self.home.mark.as_deref().filter(|_| self.home.program.is_some());
        running.is_some_and(|id| mark.and_then(marked) == Some(id) && !runs(id))
    }

    fn start(&mut self, queue: &Receiver<Order>) -> Next {
        let Some(program) = &self.home.program else {
            return Next::Wait(State::Missing(Why::NoProgram));
        };
        if self.answers_only_elsewhere() {
            return Next::Wait(State::Missing(Why::OneAddress));
        }
        let before = self.child.take().and_then(|mut child| ended(&mut child).is_none().then_some(child));
        let mut child = match before.map_or_else(|| launch(program), Ok) {
            Ok(child) => child,
            Err(err) => return Next::Wait(State::Missing(Why::NotStarted(err.to_string()))),
        };
        self.tell(State::Starting);
        let since = Instant::now();
        loop {
            let ended = ended(&mut child);
            if let Some(version) = self.version() {
                self.child = Some(child).filter(|_| ended.is_none());
                return Next::Follow(version);
            }
            if self.answers_only_elsewhere() {
                self.child = Some(child).filter(|_| ended.is_none());
                return Next::Wait(State::Missing(Why::OneAddress));
            }
            if let Some(code) = ended {
                return Next::Wait(State::Missing(Why::Stopped(code)));
            }
            if since.elapsed() >= self.pace.starts {
                self.child = Some(child);
                return Next::Wait(State::Missing(Why::NotReady));
            }
            if let Ok(Order::Leave) | Err(RecvTimeoutError::Disconnected) = queue.recv_timeout(self.pace.soon) {
                return Next::Leave;
            }
        }
    }

    fn follow(&mut self, version: String, queue: &Receiver<Order>) -> Next {
        self.run += 1;
        let run = self.run;
        let since = Instant::now();
        let child = self.child.take();
        let watched =
            place_here(&self.home.base).is_some_and(|place| watch_end(place, child, run, self.orders.clone()));
        self.tell(State::Here { version: version.clone(), run });
        let (mut misses, mut running) = (0, self.running());
        loop {
            let order = if watched {
                queue.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                queue.recv_timeout(self.pace.later)
            };
            match order {
                Ok(Order::Leave) | Err(RecvTimeoutError::Disconnected) => return Next::Leave,
                Ok(Order::Ended { run: ended, code }) if ended == run => {
                    if cfg!(unix)
                        && let Some(now) = self.version()
                    {
                        return Next::Follow(now);
                    }
                    let crashed = code.is_some_and(|code| code != 0);
                    return match code {
                        Some(_) if crashed && since.elapsed() >= self.pace.steady => Next::Start,
                        Some(code) if crashed => Next::Wait(State::Missing(Why::Stopped(code))),
                        Some(_) if run == 1 && since.elapsed() < self.pace.later => self.give_a_moment(queue),
                        _ => Next::Wait(State::Away),
                    };
                }
                Ok(Order::Replace) => {
                    if self.send_away(&version) {
                        return Next::Start;
                    }
                    self.replaces.store(false, Ordering::Release);
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => match self.version() {
                    Some(now) if now == version => (misses, running) = (0, self.running()),
                    Some(now) => return Next::Follow(now),
                    None if misses > 0 && self.crashed(running) => {
                        let steady = since.elapsed() >= self.pace.steady;
                        return if steady { Next::Start } else { Next::Wait(State::Missing(Why::Stopped(-1))) };
                    }
                    None if misses > 0 => return Next::Wait(State::Away),
                    None => misses += 1,
                },
            }
        }
    }

    fn give_a_moment(&self, queue: &Receiver<Order>) -> Next {
        let since = Instant::now();
        self.tell(State::Away);
        while since.elapsed() < self.pace.later {
            match queue.recv_timeout(self.pace.soon) {
                Ok(Order::Leave) | Err(RecvTimeoutError::Disconnected) => return Next::Leave,
                Ok(Order::Start) => break,
                Ok(Order::Ended { .. } | Order::Replace) | Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(version) = self.version() {
                return Next::Follow(version);
            }
        }
        Next::Start
    }

    fn wait(&mut self, state: State, queue: &Receiver<Order>) -> Next {
        let since = Instant::now();
        let away = state == State::Away;
        self.tell(state);
        loop {
            let late = !away || since.elapsed() >= self.pace.comes_back;
            if away && late {
                self.tell(State::Missing(Why::NotBack));
            }
            match queue.recv_timeout(if late { self.pace.later } else { self.pace.soon }) {
                Ok(Order::Start) => match self.version() {
                    Some(version) => return Next::Follow(version),
                    None => return Next::Start,
                },
                Ok(Order::Leave) | Err(RecvTimeoutError::Disconnected) => return Next::Leave,
                Ok(Order::Ended { .. } | Order::Replace) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(version) = self.version() {
                        return Next::Follow(version);
                    }
                }
            }
        }
    }
}

fn ended(child: &mut Child) -> Option<i32> {
    match child.try_wait() {
        Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
        _ => None,
    }
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.arg(IN_THE_TRAY).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    command
}

#[cfg(windows)]
fn launch(program: &Path) -> std::io::Result<Child> {
    use std::os::windows::process::CommandExt;

    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};

    match command(program).creation_flags(CREATE_NO_WINDOW.0 | CREATE_BREAKAWAY_FROM_JOB.0).spawn() {
        Err(err) if err.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => {
            command(program).creation_flags(CREATE_NO_WINDOW.0).spawn()
        }
        started => started,
    }
}

#[cfg(unix)]
fn launch(program: &Path) -> std::io::Result<Child> {
    super::apart(&mut command(program)).spawn()
}

#[cfg(windows)]
fn watch_end(place: SocketAddr, _: Option<Child>, run: u32, orders: Sender<Order>) -> bool {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
    };

    struct Process(OwnedHandle);

    let Some(id) = listener::on(place) else { return false };
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let Ok(process) = (unsafe { OpenProcess(access, false, id) }) else { return false };
    let process = Process(unsafe { OwnedHandle::from_raw_handle(process.0) });
    let waiting = std::thread::Builder::new().name("server-end".into()).stack_size(64 << 10).spawn(move || {
        use std::os::windows::io::AsRawHandle;

        let process = process;
        let handle = HANDLE(process.0.as_raw_handle());
        let mut code = 0;
        let code = unsafe {
            let ended = WaitForSingleObject(handle, INFINITE) == WAIT_OBJECT_0;
            (ended && GetExitCodeProcess(handle, &mut code).is_ok()).then_some(code as i32)
        };
        let _ = orders.send(Order::Ended { run, code });
    });
    waiting.is_ok()
}

#[cfg(unix)]
fn watch_end(_: SocketAddr, child: Option<Child>, run: u32, orders: Sender<Order>) -> bool {
    let Some(mut child) = child else { return false };
    let waiting = std::thread::Builder::new().name("server-end".into()).stack_size(64 << 10).spawn(move || {
        let code = child.wait().ok().map(|status| status.code().unwrap_or(-1));
        let _ = orders.send(Order::Ended { run, code });
    });
    waiting.is_ok()
}

#[cfg(windows)]
mod listener {
    use std::net::{IpAddr, SocketAddr};

    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};

    const LARGEST: u32 = 8 << 20;

    pub fn on(place: SocketAddr) -> Option<u32> {
        let four = rows::<MIB_TCPROW_OWNER_PID>(AF_INET)
            .into_iter()
            .map(|row| (IpAddr::from(row.dwLocalAddr.to_ne_bytes()), row.dwLocalPort, row.dwOwningPid));
        let six = rows::<MIB_TCP6ROW_OWNER_PID>(AF_INET6)
            .into_iter()
            .map(|row| (IpAddr::from(row.ucLocalAddr), row.dwLocalPort, row.dwOwningPid));
        four.chain(six)
            .filter(|&(_, port, _)| u16::from_be(port as u16) == place.port())
            .map(|(address, _, id)| (closeness(address, place.ip()), id))
            .filter(|&(close, _)| close > 0)
            .max_by_key(|&(close, _)| close)
            .map(|(_, id)| id)
    }

    fn closeness(listens: IpAddr, asked: IpAddr) -> u8 {
        match listens {
            _ if listens == asked => 3,
            _ if !listens.is_unspecified() => 0,
            _ if listens.is_ipv4() == asked.is_ipv4() => 2,
            IpAddr::V6(_) => 1,
            IpAddr::V4(_) => 0,
        }
    }

    fn rows<T: Copy>(family: ADDRESS_FAMILY) -> Vec<T> {
        let ask = |table, size: &mut u32| unsafe {
            GetExtendedTcpTable(table, size, false, family.0 as u32, TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        let mut size = 0;
        ask(None, &mut size);
        for _ in 0..4 {
            size = size.saturating_add(1024).min(LARGEST);
            let mut table = vec![0u32; size.div_ceil(4) as usize];
            if ask(Some(table.as_mut_ptr().cast()), &mut size) != 0 {
                continue;
            }
            let room = (table.len() - 1) * 4 / size_of::<T>();
            let count = (table[0] as usize).min(room);
            let first = table[1..].as_ptr().cast::<T>();
            return (0..count).map(|n| unsafe { first.add(n).read_unaligned() }).collect();
        }
        Vec::new()
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_program_behind_a_port_is_found() {
            for address in ["127.0.0.1:0", "[::1]:0"] {
                let Ok(open) = std::net::TcpListener::bind(address) else { continue };
                let place = open.local_addr().unwrap();
                assert_eq!(super::on(place), Some(std::process::id()), "{address}");
                drop(open);
                assert_eq!(super::on(place), None, "{address}");
            }
        }

        #[test]
        fn the_closest_listener_answers() {
            let close = |listens: &str, asked: &str| super::closeness(listens.parse().unwrap(), asked.parse().unwrap());
            for (nearer, other, asked) in [
                ("127.0.0.1", "0.0.0.0", "127.0.0.1"),
                ("0.0.0.0", "::", "127.0.0.1"),
                ("::", "::1", "127.0.0.1"),
                ("::", "127.0.0.2", "127.0.0.1"),
                ("::1", "::", "::1"),
                ("::", "0.0.0.0", "::1"),
            ] {
                assert!(close(nearer, asked) > close(other, asked), "{nearer} before {other} for {asked}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_server_is_known_by_its_process_and_when_it_began() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let home = Home::at(&format!("http://{}", listener.local_addr().unwrap()));
        let run = home.run().unwrap();
        assert!(run.0 == std::process::id() && run.1 > 0);
        assert_eq!(home.run(), Some(run));
        drop(listener);
        assert_eq!(home.run(), None);
    }

    #[test]
    fn the_address_is_read_as_the_server_reads_it() {
        for (settings, base) in [
            ("", "http://127.0.0.1:4321"),
            ("# addr = \"127.0.0.1:9\"\naddr = \"127.0.0.1:4555\"", "http://127.0.0.1:4555"),
            ("\u{feff}addr='0.0.0.0:80' # every device\r\n", "http://127.0.0.1:80"),
            ("Addr = \":4400\"", "http://127.0.0.1:4400"),
            ("addr = \"[::1]:4400\"", "http://[::1]:4400"),
            ("addr = \"nonsense\"", "http://127.0.0.1:4321"),
            ("addr = 4400", "http://127.0.0.1:4321"),
            ("addr = \"\"", "http://127.0.0.1:4321"),
            ("addr = \"", "http://127.0.0.1:4321"),
            ("addr = é", "http://127.0.0.1:4321"),
            ("cache_dir = 'D:\\a=b'\naddr = \"127.0.0.1:4402\"", "http://127.0.0.1:4402"),
            ("[torrent]\naddr = \"127.0.0.1:9\"", "http://127.0.0.1:4321"),
        ] {
            assert_eq!(base_of(&told(settings, "addr")), base, "{settings}");
        }
    }

    #[test]
    fn downloaded_parts_are_looked_for_where_the_server_keeps_them() {
        let (root, home, data) = (Path::new("/yoru"), Path::new("/home/a"), Path::new("/data"));
        let usual = vec![root.join("bin"), data.join("bin")];
        for (settings, wanted) in [
            ("", usual.clone()),
            ("# bin_dir = \"bin\"\nbin_dir = \"\"", usual),
            ("bin_dir = 'tools'", vec![root.join("tools")]),
            ("bin_dir = '/opt/tools'", vec![PathBuf::from("/opt/tools")]),
            ("bin_dir = '~/tools'", vec![home.join("tools")]),
            ("data_dir = '/big/data'", vec![root.join("bin"), Path::new("/big/data").join("bin")]),
            ("[torrent]\nbin_dir = 'no'", vec![root.join("bin"), data.join("bin")]),
        ] {
            assert_eq!(parts_in(root, settings, Some(home), Some(data.into())), wanted, "{settings}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_folders_are_read_in_both_kinds_of_quotes() {
        for settings in [r"bin_dir = 'E:\tools\yoru'", r#"bin_dir = "E:\\tools\\yoru""#] {
            assert_eq!(parts_in(Path::new(r"D:\yoru"), settings, None, None), [PathBuf::from(r"E:\tools\yoru")]);
        }
    }

    #[test]
    fn only_a_server_on_this_computer_is_watched_by_its_process() {
        for (base, here) in [
            ("http://127.0.0.1:4321", true),
            ("http://[::1]:4400", true),
            ("http://192.168.1.5:4321", false),
            ("http://localhost:4380", false),
            ("https://yoru.example.org", false),
        ] {
            assert_eq!(place_here(base).is_some(), here, "{base}");
        }
    }

    #[test]
    fn a_server_that_was_just_leaving_is_started_again_soon() {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", free.local_addr().unwrap());
        drop(free);
        let short = Duration::from_millis(20);
        let pace =
            Pace { answer: short, soon: short, later: short * 3, comes_back: short, steady: short, starts: short };
        let (orders, queue) = channel();
        let (post, _news) = post();
        let keeper = Keeper {
            home: Home::at(&base),
            pace,
            agent: asker(short),
            orders: orders.clone(),
            state: Arc::new(Mutex::new(State::Looking)),
            post,
            replaces: Arc::default(),
            run: 1,
            child: None,
        };
        assert!(matches!(keeper.give_a_moment(&queue), Next::Start));
        assert_eq!(*keeper.state.lock().unwrap(), State::Away);
        orders.send(Order::Leave).unwrap();
        assert!(matches!(keeper.give_a_moment(&queue), Next::Leave));
    }

    fn answering(version: &'static str) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Write};

        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", door.local_addr().unwrap());
        let serving = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for visitor in door.incoming() {
                let mut visitor = visitor.unwrap();
                let mut lines = BufReader::new(visitor.try_clone().unwrap()).lines().map_while(Result::ok);
                let first = lines.next().unwrap_or_default();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let body = format!("{{\"version\":\"{version}\"}}");
                let length = body.len();
                let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length:";
                let _ = write!(visitor, "{head} {length}\r\n\r\n{body}");
                let leaves = first.starts_with("POST /api/app/exit");
                asked.push(first);
                if leaves {
                    break;
                }
            }
            asked
        });
        (base, serving)
    }

    #[test]
    fn an_older_yoru_is_asked_to_leave_only_when_this_one_can_take_over() {
        let (base, serving) = answering("2027.01.01");
        let second = Duration::from_secs(1);
        let pace = Pace { answer: second, soon: second / 50, later: second, comes_back: second * 5, ..PACE };
        let (orders, _queue) = channel();
        let (post, _news) = post();
        let state = Arc::new(Mutex::new(State::Looking));
        let mut keeper = Keeper {
            home: Home::at(&base),
            pace,
            agent: asker(pace.answer),
            orders: orders.clone(),
            state: state.clone(),
            post,
            replaces: Arc::default(),
            run: 1,
            child: None,
        };
        let version = keeper.version().unwrap();
        keeper.tell(State::Here { version: version.clone(), run: 1 });
        let mut server = Server {
            base,
            has_own: false,
            orders,
            state,
            replaces: Arc::default(),
            #[cfg(unix)]
            mark: None,
        };
        assert_eq!((server.older("2027.01.02"), keeper.send_away(&version)), (None, false));
        (server.has_own, keeper.home.program) = (true, Some("yoru".into()));
        assert_eq!(server.older("2027.01.02"), Some(version.clone()));
        assert_eq!((server.older("2027.01.01"), server.older("2026.12.31")), (None, None));
        assert!(keeper.send_away(&version));
        assert!(serving.join().unwrap().last().unwrap().starts_with("POST /api/app/exit"));
    }

    fn free_base() -> String {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", free.local_addr().unwrap())
    }

    fn keeper_of(home: Home, starts: Duration) -> Keeper {
        let second = Duration::from_secs(1);
        let pace = Pace { answer: second, soon: second / 50, later: second / 10, starts, ..PACE };
        let state = Arc::new(Mutex::new(State::Looking));
        let replaces = Arc::default();
        let (agent, orders, post) = (asker(second), channel().0, post().0);
        Keeper { home, pace, agent, orders, state, post, replaces, run: 1, child: None }
    }

    #[test]
    fn an_address_that_leaves_this_computer_out_is_known() {
        for (address, place) in [
            ("192.168.1.5:4321", Some("http://192.168.1.5:4321")),
            ("127.0.0.2:4400", Some("http://127.0.0.2:4400")),
            ("[fd00::5]:4400", Some("http://[fd00::5]:4400")),
            ("living-room:4400", Some("http://living-room:4400")),
            ("127.0.0.1:4321", None),
            ("localhost:4321", None),
            ("0.0.0.0:4321", None),
            ("[::]:4321", None),
            ("[::1]:4321", None),
            (":4321", None),
            ("nonsense", None),
            ("", None),
        ] {
            assert_eq!(one_address(address).as_deref(), place, "{address}");
        }
    }

    #[test]
    fn a_server_on_another_address_ends_the_waiting_with_a_reason() {
        let (elsewhere, _serving) = answering("2027.01.01");
        let home = Home { base: free_base(), program: Some("nowhere/yoru".into()), ..Home::default() };
        let (_orders, queue) = channel();
        let mut keeper = keeper_of(Home { only_at: Some(elsewhere.clone()), ..home.clone() }, PACE.starts);
        assert!(matches!(keeper.start(&queue), Next::Wait(State::Missing(Why::OneAddress))));
        let mut keeper = keeper_of(Home { base: elsewhere.clone(), only_at: Some(elsewhere), ..home }, PACE.starts);
        assert!(!keeper.answers_only_elsewhere());
        assert!(matches!(keeper.start(&queue), Next::Wait(State::Missing(Why::NotStarted(_)))));
    }

    #[cfg(unix)]
    #[test]
    fn only_a_server_that_left_its_mark_behind_has_crashed() {
        let mark = std::env::temp_dir().join(format!("yoru-mark-{}", std::process::id()));
        let home = Home { base: free_base(), program: Some("yoru".into()), mark: Some(mark.clone()), only_at: None };
        let mut keeper = keeper_of(home, PACE.starts);
        assert_eq!(keeper.running(), None);
        let mut server = Command::new("sleep").arg("30").spawn().unwrap();
        let id = server.id() as i32;
        std::fs::write(&mark, format!("{id}\n")).unwrap();
        assert_eq!(keeper.running(), Some(id));
        assert!(!keeper.crashed(Some(id)));
        server.kill().unwrap();
        server.wait().unwrap();
        assert_eq!(keeper.running(), None);
        assert!(keeper.crashed(Some(id)) && !keeper.crashed(None) && !keeper.crashed(Some(id + 1)));
        keeper.home.program = None;
        assert!(!keeper.crashed(Some(id)));
        keeper.home.program = Some("yoru".into());
        std::fs::remove_file(&mark).unwrap();
        assert!(!keeper.crashed(Some(id)));
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_start_is_told_and_waited_for_without_a_second_one() {
        use std::os::unix::fs::PermissionsExt;

        let folder = std::env::temp_dir().join(format!("yoru-slow-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join(PROGRAM);
        std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = Home { base: free_base(), program: Some(program), ..Home::default() };
        let mut keeper = keeper_of(home, Duration::from_millis(100));
        let (_orders, queue) = channel();
        let mut ids = Vec::new();
        for _ in 0..2 {
            assert!(matches!(keeper.start(&queue), Next::Wait(State::Missing(Why::NotReady))));
            ids.push(keeper.child.as_ref().unwrap().id());
        }
        assert_eq!(ids[0], ids[1]);
        let mut child = keeper.child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn inside_an_app_bundle_the_settings_live_in_the_library() {
        let home = || Some(PathBuf::from("/Users/a"));
        let library = Path::new("/Users/a").join("Library").join("Application Support").join("Yoru");
        assert_eq!(in_the_bundle(Path::new("/Applications/Yoru.app/Contents/MacOS"), home()), Some(library));
        for folder in ["/opt/yoru", "/opt/Contents/MacOS", "/opt/a.app/MacOS", "/opt/a.app/Contents/Resources", ""] {
            assert_eq!(in_the_bundle(Path::new(folder), home()), None, "{folder}");
        }
        assert_eq!(in_the_bundle(Path::new("/Yoru.app/Contents/MacOS"), None), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_server_stands_apart_from_the_app_and_its_end_is_heard() {
        use std::os::unix::fs::PermissionsExt;

        let folder = std::env::temp_dir().join(format!("yoru-launch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join(PROGRAM);
        std::fs::write(&program, "#!/bin/sh\n[ \"$1\" = --tray ] && sleep 0.3 && exit 7\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(Home::beside(&folder, None).program.as_deref(), Some(program.as_path()));
        let child = launch(&program).unwrap();
        let id = child.id() as i32;
        assert_eq!(unsafe { libc::getsid(id) }, id);
        let (orders, queue) = channel();
        assert!(watch_end("127.0.0.1:1".parse().unwrap(), Some(child), 3, orders));
        let told = queue.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(told, Order::Ended { run: 3, code: Some(7) }));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_without_yoru_has_no_program() {
        let home = Home::beside(Path::new("nowhere"), None);
        assert_eq!((home.base(), &home.program), ("http://127.0.0.1:4321", &None));
        assert_eq!(Home::at("http://127.0.0.1:4380/").base(), "http://127.0.0.1:4380");
    }
}
