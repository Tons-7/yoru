use std::fs::{DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::super::{Post, post};
use super::{Entry, LEAVING, LONGEST, TAKEN, answer_when_leaving, read, written};

const PATIENCE: Duration = Duration::from_secs(3);
const WHILE_LEAVING: Duration = Duration::from_secs(12);
const CALLER: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(10);
const LONGEST_PATH: usize = 100;
const OWN_FOLDER: u32 = 0o700;
const OWN_FILE: u32 = 0o600;

pub struct Door {
    stop: Option<UnixStream>,
    keeper: Option<JoinHandle<()>>,
}

pub fn enter(name: &str, args: &[String]) -> io::Result<Entry> {
    enter_in(&folder(name)?, name, args)
}

fn folder(name: &str) -> io::Result<PathBuf> {
    let session = dirs::runtime_dir().filter(|folder| folder.is_dir());
    let own = session.or_else(|| Some(dirs::data_dir()?.join("yoru-desktop")));
    let short = |folder: &PathBuf| folder.join(name).as_os_str().len() + ".sock".len() <= LONGEST_PATH;
    let folder = own.filter(short).unwrap_or_else(|| Path::new("/tmp").join(name));
    own_folder(&folder)?;
    Ok(folder)
}

fn own_folder(folder: &Path) -> io::Result<()> {
    if let Some(above) = folder.parent() {
        std::fs::create_dir_all(above)?;
    }
    match DirBuilder::new().mode(OWN_FOLDER).create(folder) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let about = std::fs::symlink_metadata(folder)?;
    if !about.is_dir() || about.uid() != unsafe { libc::geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if about.mode() & 0o077 != 0 {
        std::fs::set_permissions(folder, Permissions::from_mode(OWN_FOLDER))?;
    }
    Ok(())
}

fn enter_in(folder: &Path, name: &str, args: &[String]) -> io::Result<Entry> {
    let (lock, socket) = (folder.join(format!("{name}.lock")), folder.join(format!("{name}.sock")));
    let begun = Instant::now();
    let mut until = begun + PATIENCE;
    loop {
        if let Some(lock) = claim(&lock)? {
            return open(lock, socket);
        }
        match hand_over(&socket, args, until) {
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
    folder(name).and_then(|folder| claim(&folder.join(format!("{name}.lock")))).is_ok_and(|lock| lock.is_some())
}

fn claim(path: &Path) -> io::Result<Option<File>> {
    let lock = OpenOptions::new().write(true).create(true).truncate(false).mode(OWN_FILE).open(path)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn open(lock: File, socket: PathBuf) -> io::Result<Entry> {
    match std::fs::remove_file(&socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, Permissions::from_mode(OWN_FILE))?;
    listener.set_nonblocking(true)?;
    let (stop, stopped) = UnixStream::pair()?;
    let (post, news) = post();
    let keeper = std::thread::Builder::new().name("single".into()).spawn(move || {
        while waits(&listener, &stopped) {
            if let Ok((caller, _)) = listener.accept() {
                let _ = answer(caller, &post);
            }
        }
        let _ = std::fs::remove_file(&socket);
        drop(lock);
    })?;
    Ok(Entry::First(Door { stop: Some(stop), keeper: Some(keeper) }, news))
}

fn waits(listener: &UnixListener, stopped: &UnixStream) -> bool {
    let ready = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let mut doors = [ready(listener.as_raw_fd()), ready(stopped.as_raw_fd())];
    loop {
        let heard = unsafe { libc::poll(doors.as_mut_ptr(), doors.len() as libc::nfds_t, -1) };
        if heard < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return heard > 0 && doors[1].revents == 0;
    }
}

fn hand_over(socket: &Path, args: &[String], until: Instant) -> io::Result<bool> {
    let mut first = UnixStream::connect(socket)?;
    let left = until.saturating_duration_since(Instant::now()).max(LOOK);
    first.set_write_timeout(Some(left))?;
    first.set_read_timeout(Some(left))?;
    first.write_all(&written(args)?)?;
    let mut answer = [0];
    first.read_exact(&mut answer)?;
    match answer[0] {
        TAKEN => Ok(true),
        LEAVING => Ok(false),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn take(args: Vec<String>, post: &Post<Vec<String>>) -> Option<u8> {
    answer_when_leaving(&args).or_else(|| post.send(args).then_some(TAKEN))
}

fn answer(mut caller: UnixStream, post: &Post<Vec<String>>) -> io::Result<()> {
    caller.set_nonblocking(false)?;
    caller.set_write_timeout(Some(CALLER))?;
    match listen(&mut caller)?.and_then(|args| take(args, post)) {
        Some(answer) => caller.write_all(&[answer]),
        None => Ok(()),
    }
}

fn listen(caller: &mut UnixStream) -> io::Result<Option<Vec<String>>> {
    let until = Instant::now() + CALLER;
    let mut line = Vec::new();
    let mut part = [0; 16 << 10];
    while !line.ends_with(b"\n") {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || line.len() > LONGEST {
            return Ok(None);
        }
        caller.set_read_timeout(Some(left))?;
        match caller.read(&mut part)? {
            0 => return Ok(None),
            bytes => line.extend_from_slice(&part[..bytes]),
        }
    }
    Ok(read(&line).filter(|_| line.len() <= LONGEST))
}

impl Drop for Door {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(keeper) = self.keeper.take() {
            let _ = keeper.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("yoru-{name}-{}", std::process::id()));
            own_folder(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn args(link: &str) -> Vec<String> {
        vec![link.into()]
    }

    #[test]
    fn a_second_start_hands_its_link_to_the_first() {
        let home = Home::new("second");
        let Ok(Entry::First(door, mut news)) = enter_in(&home.0, "one", &args("a")) else { panic!("not the first") };
        for link in ["yoru://watch/1/2", "yoru://anime/3"] {
            assert!(matches!(enter_in(&home.0, "one", &args(link)), Ok(Entry::HandedOver)));
            assert_eq!(news.try_recv().ok(), Some(args(link)));
        }
        drop(door);
        assert!(!home.0.join("one.sock").exists());
        assert!(matches!(enter_in(&home.0, "one", &args("b")), Ok(Entry::First(..))));
    }

    #[test]
    fn what_a_crash_left_behind_does_not_keep_yoru_out() {
        let home = Home::new("crash");
        drop(UnixListener::bind(home.0.join("one.sock")).unwrap());
        std::fs::write(home.0.join("one.lock"), "").unwrap();
        let Ok(Entry::First(_door, mut news)) = enter_in(&home.0, "one", &args("a")) else { panic!("kept out") };
        assert!(matches!(enter_in(&home.0, "one", &args("b")), Ok(Entry::HandedOver)));
        assert_eq!(news.try_recv().ok(), Some(args("b")));
    }

    #[test]
    fn a_silent_caller_does_not_block_the_next_one() {
        let home = Home::new("silent");
        let Ok(Entry::First(_door, _news)) = enter_in(&home.0, "one", &args("a")) else { panic!("not the first") };
        let _silent = UnixStream::connect(home.0.join("one.sock")).unwrap();
        assert!(matches!(enter_in(&home.0, "one", &args("b")), Ok(Entry::HandedOver)));
    }

    #[test]
    fn only_this_user_can_reach_the_door() {
        let home = Home::new("private");
        std::fs::set_permissions(&home.0, Permissions::from_mode(0o755)).unwrap();
        own_folder(&home.0).unwrap();
        let _entry = enter_in(&home.0, "one", &args("a")).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().mode() & 0o777;
        assert_eq!((mode(&home.0), mode(&home.0.join("one.sock"))), (OWN_FOLDER, OWN_FILE));
        let link = home.0.join("link");
        std::os::unix::fs::symlink(&home.0, &link).unwrap();
        assert!(own_folder(&link).is_err());
    }
}
