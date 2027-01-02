use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use super::News;

const LONGEST: usize = 256 << 10;
const TAKEN: u8 = b'+';
const LEAVING: u8 = b'-';

static LEAVES: AtomicBool = AtomicBool::new(false);

pub fn leaving() {
    LEAVES.store(true, Ordering::Release);
}

fn answer_when_leaving(args: &[String]) -> Option<u8> {
    let answer = if quits(args) { TAKEN } else { LEAVING };
    LEAVES.load(Ordering::Acquire).then_some(answer)
}

fn quits(args: &[String]) -> bool {
    args.iter().any(|arg| arg.starts_with("--quit"))
}

pub enum Entry {
    First(Door, News<Vec<String>>),
    HandedOver,
}

pub use platform::Door;

pub fn enter(name: &str, args: &[String]) -> io::Result<Entry> {
    platform::enter(name, args)
}

pub fn is_free(name: &str) -> bool {
    platform::is_free(name)
}

pub fn name() -> String {
    let folder = ["LOCALAPPDATA", "HOME"].iter().find_map(std::env::var_os).unwrap_or_default();
    let app = if cfg!(windows) { "yoru-desktop" } else { super::APP_ID };
    format!("{app}-{:016x}", mark(&folder.to_string_lossy().to_lowercase()))
}

#[cfg(target_os = "linux")]
pub const ACTIVATION: &str = "XDG_ACTIVATION_TOKEN";
#[cfg(any(test, target_os = "linux"))]
const GIVEN: &str = "--activation=";

#[cfg(any(test, target_os = "linux"))]
fn given(args: &[String]) -> Option<&str> {
    args.iter().find_map(|arg| arg.strip_prefix(GIVEN)).filter(|token| !token.is_empty())
}

#[cfg(target_os = "linux")]
pub fn pass_on(mut args: Vec<String>) -> Vec<String> {
    args.extend(std::env::var(ACTIVATION).ok().map(|token| format!("{GIVEN}{token}")));
    args
}

#[cfg(target_os = "linux")]
pub fn may_come_forward(args: &[String]) {
    if let Some(token) = given(args) {
        gpui_platform_linux::allow_activation(token.into());
    }
}

fn mark(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |mark, byte| (mark ^ byte as u64).wrapping_mul(0x100_0000_01b3))
}

fn written(args: &[String]) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(args)?;
    line.push(b'\n');
    if line.len() > LONGEST { Err(io::ErrorKind::InvalidInput.into()) } else { Ok(line) }
}

fn read(line: &[u8]) -> Option<Vec<String>> {
    serde_json::from_slice(line.strip_suffix(b"\n")?).ok()
}

#[cfg(windows)]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::IO::CancelSynchronousIo;
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
    };
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    use windows::core::HSTRING;

    use super::super::{Post, post};
    use super::{Entry, LEAVING, LONGEST, TAKEN, answer_when_leaving, read, written};

    const BUFFER: u32 = 64 << 10;
    const PATIENCE: Duration = Duration::from_secs(3);
    const WHILE_LEAVING: Duration = Duration::from_secs(12);
    const CALLER: Duration = Duration::from_secs(1);
    const LOOK: Duration = Duration::from_millis(10);

    pub struct Door {
        stop: Arc<AtomicBool>,
        keeper: Option<JoinHandle<()>>,
    }

    pub fn enter(name: &str, args: &[String]) -> io::Result<Entry> {
        let path = format!(r"\\.\pipe\{name}");
        let begun = Instant::now();
        let mut until = begun + PATIENCE;
        loop {
            if let Some(pipe) = claim(&path)? {
                let (post, news) = post();
                let stop = Arc::new(AtomicBool::new(false));
                let keeper = std::thread::Builder::new().name("single".into()).spawn({
                    let stop = stop.clone();
                    move || keep(pipe, &post, &stop)
                })?;
                return Ok(Entry::First(Door { stop, keeper: Some(keeper) }, news));
            }
            match hand_over(&path, args, until) {
                Ok(true) => return Ok(Entry::HandedOver),
                Ok(false) => {
                    until = begun + WHILE_LEAVING;
                    if Instant::now() >= until {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(LOOK * 5);
                }
                Err(err) if Instant::now() >= until => return Err(err),
                Err(_) => std::thread::sleep(LOOK),
            }
        }
    }

    pub fn is_free(name: &str) -> bool {
        claim(&format!(r"\\.\pipe\{name}")).is_ok_and(|pipe| pipe.is_some())
    }

    fn claim(path: &str) -> io::Result<Option<File>> {
        let path = HSTRING::from(path);
        let pipe = unsafe {
            CreateNamedPipeW(
                &path,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                BUFFER,
                BUFFER,
                0,
                None,
            )
        };
        if !pipe.is_invalid() {
            return Ok(Some(File::from(unsafe { OwnedHandle::from_raw_handle(pipe.0) })));
        }
        let err = io::Error::last_os_error();
        let held = [ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY].iter().any(|code| err.raw_os_error() == Some(code.0 as i32));
        if held { Ok(None) } else { Err(err) }
    }

    fn handle(pipe: &File) -> HANDLE {
        HANDLE(pipe.as_raw_handle())
    }

    fn arrived(pipe: &File) -> io::Result<usize> {
        let mut bytes = 0;
        unsafe { PeekNamedPipe(handle(pipe), None, 0, None, Some(&mut bytes), None)? };
        Ok(bytes as usize)
    }

    fn hand_over(path: &str, args: &[String], until: Instant) -> io::Result<bool> {
        let mut pipe = OpenOptions::new().read(true).write(true).open(path)?;
        let mut first = 0;
        unsafe {
            if GetNamedPipeServerProcessId(handle(&pipe), &mut first).is_ok() {
                let _ = AllowSetForegroundWindow(first);
            }
        }
        pipe.write_all(&written(args)?)?;
        while arrived(&pipe)? == 0 {
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(LOOK);
        }
        let mut answer = [0];
        pipe.read_exact(&mut answer)?;
        match answer[0] {
            TAKEN => Ok(true),
            LEAVING => Ok(false),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    fn take(args: Vec<String>, post: &Post<Vec<String>>) -> Option<u8> {
        answer_when_leaving(&args).or_else(|| post.send(args).then_some(TAKEN))
    }

    fn keep(mut pipe: File, post: &Post<Vec<String>>, stop: &AtomicBool) {
        while !stop.load(Ordering::Acquire) {
            let early = ERROR_PIPE_CONNECTED.to_hresult();
            let here = match unsafe { ConnectNamedPipe(handle(&pipe), None) } {
                Ok(()) => true,
                Err(err) => err.code() == early,
            };
            if !here && !stop.load(Ordering::Acquire) {
                std::thread::sleep(LOOK);
            }
            if here
                && let Some(args) = listen(&mut pipe, stop)
                && let Some(answer) = take(args, post)
                && pipe.write_all(&[answer]).is_ok()
            {
                let until = Instant::now() + CALLER;
                while arrived(&pipe).is_ok() && Instant::now() < until && !stop.load(Ordering::Acquire) {
                    std::thread::sleep(LOOK);
                }
            }
            unsafe {
                let _ = DisconnectNamedPipe(handle(&pipe));
            }
        }
    }

    fn listen(pipe: &mut File, stop: &AtomicBool) -> Option<Vec<String>> {
        let until = Instant::now() + CALLER;
        let mut line = Vec::new();
        while !line.ends_with(b"\n") {
            if Instant::now() >= until || stop.load(Ordering::Acquire) {
                return None;
            }
            let bytes = arrived(pipe).ok()?;
            if bytes == 0 {
                std::thread::sleep(LOOK);
                continue;
            }
            let old = line.len();
            if old + bytes > LONGEST {
                return None;
            }
            line.resize(old + bytes, 0);
            pipe.read_exact(&mut line[old..]).ok()?;
        }
        read(&line)
    }

    impl Drop for Door {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let Some(keeper) = self.keeper.take() else { return };
            while !keeper.is_finished() {
                unsafe {
                    let _ = CancelSynchronousIo(HANDLE(keeper.as_raw_handle()));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = keeper.join();
        }
    }
}

#[cfg(unix)]
#[path = "single/unix.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_the_trip() {
        let args = ["yoru://watch/1/2", "a \"quoted\" one\nwith a line", "日本語", ""].map(String::from).to_vec();
        assert_eq!(read(&written(&args).unwrap()), Some(args));
    }

    #[test]
    fn the_right_to_come_forward_travels_with_the_link() {
        let args = ["yoru://anime/3", "--activation=kwin-7"].map(String::from);
        assert_eq!(given(&args), Some("kwin-7"));
        assert_eq!((given(&args[..1]), given(&["--activation=".into()])), (None, None));
    }

    #[test]
    fn broken_and_endless_messages_are_refused() {
        for line in ["", "\n", "[\"a\"", "{}\n", "[1]\n"] {
            assert_eq!(read(line.as_bytes()), None, "{line:?}");
        }
        assert!(written(&["a".repeat(LONGEST)]).is_err());
    }
}
