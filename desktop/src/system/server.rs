use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{News, Post, post};

const PORT: u16 = 4321;
const PROGRAM: &str = if cfg!(windows) { "yoru.exe" } else { "yoru" };
const IN_THE_TRAY: &str = "--tray";
const LARGEST_ANSWER: u64 = 64 << 10;

#[derive(Clone, Copy)]
pub(crate) struct Pace {
    pub answer: Duration,
    pub soon: Duration,
    pub later: Duration,
    pub comes_back: Duration,
    pub steady: Duration,
}

const PACE: Pace = Pace {
    answer: Duration::from_secs(3),
    soon: Duration::from_millis(250),
    later: Duration::from_secs(3),
    comes_back: Duration::from_secs(90),
    steady: Duration::from_secs(60),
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
}

#[derive(Clone, Debug)]
pub struct Home {
    base: String,
    program: Option<PathBuf>,
}

enum Order {
    Start,
    Ended { run: u32, code: Option<i32> },
    Leave,
}

pub struct Server {
    base: String,
    orders: Sender<Order>,
    state: Arc<Mutex<State>>,
}

impl Home {
    pub fn find() -> Self {
        if let Some(base) = std::env::var("YORU_URL").ok().filter(|base| !base.is_empty()) {
            return Self::at(&base);
        }
        let folder = std::env::current_exe().ok().and_then(|app| Some(app.parent()?.to_path_buf()));
        Self::beside(&folder.unwrap_or_default(), std::env::var_os("YORU_ROOT").map(PathBuf::from))
    }

    pub fn at(base: &str) -> Self {
        Self { base: base.trim_end_matches('/').into(), program: None }
    }

    pub fn beside(folder: &Path, root: Option<PathBuf>) -> Self {
        let settings = root.filter(|root| !root.as_os_str().is_empty()).unwrap_or_else(|| folder.into());
        let settings = std::fs::read_to_string(settings.join("config.toml")).unwrap_or_default();
        let program = Some(folder.join(PROGRAM)).filter(|program| program.is_file());
        Self { base: base_of(&address_in(&settings)), program }
    }

    pub fn base(&self) -> &str {
        &self.base
    }
}

fn address_in(settings: &str) -> String {
    settings
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim().trim_matches(['"', '\'']).eq_ignore_ascii_case("addr"))
        .and_then(|(_, value)| {
            let value = value.trim();
            let mark = value.chars().next().filter(|mark| ['"', '\''].contains(mark))?;
            value[1..].split(mark).next()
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
        let keeper = Keeper {
            home,
            pace,
            agent: asker(pace.answer),
            orders: orders.clone(),
            state: state.clone(),
            post,
            run: 0,
        };
        std::thread::Builder::new().name("server-watch".into()).spawn(move || keeper.keep(&queue))?;
        Ok((Self { base, orders, state }, news))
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
    run: u32,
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
                Next::Start => self.start(queue),
                Next::Follow(version) => self.follow(version, queue),
                Next::Wait(state) => self.wait(state, queue),
                Next::Leave => return,
            };
        }
    }

    fn version(&self) -> Option<String> {
        version_at(&self.agent, &self.home.base)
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

    fn start(&mut self, queue: &Receiver<Order>) -> Next {
        let Some(program) = &self.home.program else {
            return Next::Wait(State::Missing(Why::NoProgram));
        };
        let mut child = match launch(program) {
            Ok(child) => child,
            Err(err) => return Next::Wait(State::Missing(Why::NotStarted(err.to_string()))),
        };
        self.tell(State::Starting);
        loop {
            let ended = ended(&mut child);
            if let Some(version) = self.version() {
                return Next::Follow(version);
            }
            if let Some(code) = ended {
                return Next::Wait(State::Missing(Why::Stopped(code)));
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
        let watched = place_here(&self.home.base).is_some_and(|place| watch_end(place, run, self.orders.clone()));
        self.tell(State::Here { version: version.clone(), run });
        let mut misses = 0;
        loop {
            let order = if watched {
                queue.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                queue.recv_timeout(self.pace.later)
            };
            match order {
                Ok(Order::Leave) | Err(RecvTimeoutError::Disconnected) => return Next::Leave,
                Ok(Order::Ended { run: ended, code }) if ended == run => {
                    let crashed = code.is_some_and(|code| code != 0);
                    return match code {
                        Some(_) if crashed && since.elapsed() >= self.pace.steady => Next::Start,
                        Some(code) if crashed => Next::Wait(State::Missing(Why::Stopped(code))),
                        Some(_) if run == 1 && since.elapsed() < self.pace.later => self.give_a_moment(queue),
                        _ => Next::Wait(State::Away),
                    };
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => match self.version() {
                    Some(now) if now == version => misses = 0,
                    Some(now) => return Next::Follow(now),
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
                Ok(Order::Ended { .. }) | Err(RecvTimeoutError::Timeout) => {}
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
                Ok(Order::Ended { .. }) => {}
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

#[cfg(not(windows))]
fn launch(program: &Path) -> std::io::Result<Child> {
    command(program).spawn()
}

#[cfg(windows)]
fn watch_end(place: SocketAddr, run: u32, orders: Sender<Order>) -> bool {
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

#[cfg(not(windows))]
fn watch_end(_: SocketAddr, _: u32, _: Sender<Order>) -> bool {
    false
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
            assert_eq!(base_of(&address_in(settings)), base, "{settings}");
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
        let pace = Pace { answer: short, soon: short, later: short * 3, comes_back: short, steady: short };
        let (orders, queue) = channel();
        let (post, _news) = post();
        let keeper = Keeper {
            home: Home::at(&base),
            pace,
            agent: asker(short),
            orders: orders.clone(),
            state: Arc::new(Mutex::new(State::Looking)),
            post,
            run: 1,
        };
        assert!(matches!(keeper.give_a_moment(&queue), Next::Start));
        assert_eq!(*keeper.state.lock().unwrap(), State::Away);
        orders.send(Order::Leave).unwrap();
        assert!(matches!(keeper.give_a_moment(&queue), Next::Leave));
    }

    #[test]
    fn a_folder_without_yoru_has_no_program() {
        let home = Home::beside(Path::new("nowhere"), None);
        assert_eq!((home.base(), &home.program), ("http://127.0.0.1:4321", &None));
        assert_eq!(Home::at("http://127.0.0.1:4380/").base(), "http://127.0.0.1:4380");
    }
}
