use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"yorupic1";
const HEAD: usize = 32;
const NAME: usize = 32;
const LARGEST_FILE: u64 = 24 << 20;
const LONGEST_TEXT: usize = 4096;
const TOUCH_AFTER: Duration = Duration::from_secs(12 * 3600);
const LEFT_OVER: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    pub tag: String,
    pub changed: String,
    pub until: u64,
}

#[derive(Debug, PartialEq)]
pub struct Kept {
    pub bytes: Vec<u8>,
    pub stamp: Stamp,
}

pub struct Shelf {
    folder: PathBuf,
    room: u64,
    held: AtomicU64,
    parts: AtomicU64,
    tidying: Mutex<()>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

pub fn mark(bytes: &[u8]) -> u128 {
    bytes.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |mark, byte| {
        (mark ^ *byte as u128).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
    })
}

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "a broken picture file")
}

fn number<const N: usize>(head: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&head[at..at + N]);
    out
}

fn text(file: &mut File, length: usize) -> io::Result<String> {
    if length > LONGEST_TEXT {
        return Err(broken());
    }
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| broken())
}

fn load(path: &Path, url: &str) -> io::Result<Kept> {
    let mut file = File::open(path)?;
    let about = file.metadata()?;
    let mut head = [0; HEAD];
    file.read_exact(&mut head)?;
    if head[..8] != *MAGIC || about.len() > LARGEST_FILE {
        return Err(broken());
    }
    let until = u64::from_le_bytes(number(&head, 8));
    let body = u32::from_le_bytes(number(&head, 16)) as usize;
    let lengths = [20, 22, 24].map(|at| u16::from_le_bytes(number(&head, at)) as usize);
    if HEAD + lengths.iter().sum::<usize>() + body != about.len() as usize {
        return Err(broken());
    }
    if text(&mut file, lengths[0])? != url {
        return Err(io::ErrorKind::NotFound.into());
    }
    let stamp = Stamp { tag: text(&mut file, lengths[1])?, changed: text(&mut file, lengths[2])?, until };
    let mut bytes = vec![0; body];
    file.read_exact(&mut bytes)?;
    if about.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > TOUCH_AFTER) {
        let _ = File::options().write(true).open(path).and_then(|file| file.set_modified(SystemTime::now()));
    }
    Ok(Kept { bytes, stamp })
}

fn ours(name: &str) -> bool {
    let name = name.split_once('.').map_or(name, |(name, _)| name);
    name.len() == NAME && name.bytes().all(|letter| letter.is_ascii_hexdigit())
}

impl Shelf {
    pub fn open(folder: &Path, room: u64) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        Ok(Self {
            folder: folder.to_path_buf(),
            room,
            held: AtomicU64::new(0),
            parts: AtomicU64::new(0),
            tidying: Mutex::new(()),
        })
    }

    fn path(&self, url: &str) -> PathBuf {
        self.folder.join(format!("{:032x}", mark(url.as_bytes())))
    }

    pub fn read(&self, url: &str) -> Option<Kept> {
        let path = self.path(url);
        match load(&path, url) {
            Ok(kept) => Some(kept),
            Err(err) if matches!(err.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => {
                let _ = fs::remove_file(path);
                None
            }
            Err(_) => None,
        }
    }

    pub fn save(&self, url: &str, bytes: &[u8], stamp: &Stamp) -> io::Result<()> {
        let texts = [url, &stamp.tag, &stamp.changed];
        let size = (HEAD + texts.iter().map(|text| text.len()).sum::<usize>() + bytes.len()) as u64;
        if texts.iter().any(|text| text.len() > LONGEST_TEXT) || size > LARGEST_FILE.min(self.room / 4) {
            return Ok(());
        }
        let mut head = Vec::with_capacity(size as usize);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&stamp.until.to_le_bytes());
        head.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        for text in texts {
            head.extend_from_slice(&(text.len() as u16).to_le_bytes());
        }
        head.resize(HEAD, 0);
        for text in texts {
            head.extend_from_slice(text.as_bytes());
        }
        head.extend_from_slice(bytes);
        let path = self.path(url);
        let part = path.with_extension(format!("{:x}", self.parts.fetch_add(1, Ordering::Relaxed)));
        let before = fs::metadata(&path).map_or(0, |about| about.len());
        let wrote = File::create(&part).and_then(|mut file| file.write_all(&head));
        if let Err(err) = wrote.and_then(|()| fs::rename(&part, &path)) {
            let _ = fs::remove_file(&part);
            return Err(err);
        }
        let held = self.held.fetch_add(size, Ordering::Relaxed) + size;
        if held > self.room + before {
            self.tidy();
        }
        Ok(())
    }

    pub fn refresh(&self, url: &str, until: u64) {
        let write = || -> io::Result<()> {
            let mut file = File::options().read(true).write(true).open(self.path(url))?;
            let mut magic = [0; 8];
            file.read_exact(&mut magic)?;
            if magic != *MAGIC {
                return Err(broken());
            }
            file.seek(SeekFrom::Start(8))?;
            file.write_all(&until.to_le_bytes())
        };
        let _ = write();
    }

    pub fn forget(&self, url: &str) {
        let _ = fs::remove_file(self.path(url));
    }

    fn files(&self) -> Vec<(SystemTime, u64, PathBuf)> {
        let Ok(entries) = fs::read_dir(&self.folder) else { return Vec::new() };
        entries
            .flatten()
            .filter(|entry| entry.file_name().to_str().is_some_and(ours))
            .filter_map(|entry| {
                let about = entry.metadata().ok().filter(fs::Metadata::is_file)?;
                Some((about.modified().unwrap_or(UNIX_EPOCH), about.len(), entry.path()))
            })
            .collect()
    }

    pub fn tidy(&self) {
        let Ok(_alone) = self.tidying.try_lock() else { return };
        let mut files = self.files();
        files.retain(|(changed, _, path)| {
            let left_over = path.extension().is_some();
            if left_over && changed.elapsed().is_ok_and(|age| age > LEFT_OVER) {
                let _ = fs::remove_file(path);
            }
            !left_over
        });
        let mut held: u64 = files.iter().map(|(_, size, _)| size).sum();
        if held > self.room {
            files.sort_unstable_by_key(|(changed, _, _)| *changed);
            for (_, size, path) in files {
                if held <= self.room / 10 * 9 {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    held -= size;
                }
            }
        }
        self.held.store(held, Ordering::Relaxed);
    }

    pub fn clear(&self) {
        let _alone = self.tidying.lock().unwrap_or_else(PoisonError::into_inner);
        for (_, _, path) in self.files() {
            let _ = fs::remove_file(path);
        }
        self.held.store(0, Ordering::Relaxed);
    }

    pub fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("yoru-pictures-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stamp(until: u64) -> Stamp {
        Stamp { tag: "\"a1\"".into(), changed: "Mon, 28 Dec 2026 10:00:00 GMT".into(), until }
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        let folder = Folder::new("back");
        let shelf = Shelf::open(&folder.0, 1 << 20).unwrap();
        assert_eq!(shelf.read("http://a/1"), None);
        shelf.save("http://a/1", b"picture", &stamp(77)).unwrap();
        assert_eq!(shelf.read("http://a/1"), Some(Kept { bytes: b"picture".to_vec(), stamp: stamp(77) }));
        shelf.refresh("http://a/1", 99);
        assert_eq!(shelf.read("http://a/1").unwrap().stamp.until, 99);
        shelf.save("http://a/1", b"newer", &Stamp::default()).unwrap();
        assert_eq!(shelf.read("http://a/1"), Some(Kept { bytes: b"newer".to_vec(), stamp: Stamp::default() }));
        shelf.forget("http://a/1");
        assert_eq!(shelf.read("http://a/1"), None);
        shelf.refresh("http://a/1", 5);
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
    }

    #[test]
    fn broken_files_are_thrown_away() {
        let folder = Folder::new("broken");
        let shelf = Shelf::open(&folder.0, 1 << 20).unwrap();
        for turn in 0..200usize {
            shelf.save("http://a/1", &[7; 300], &stamp(9)).unwrap();
            let path = shelf.path("http://a/1");
            let mut bytes = fs::read(&path).unwrap();
            if turn % 2 == 0 {
                bytes.truncate(turn);
            } else {
                bytes[turn % 40] ^= 0xff;
            }
            fs::write(&path, bytes).unwrap();
            if let Some(kept) = shelf.read("http://a/1") {
                assert_eq!(kept.bytes, [7; 300]);
            }
        }
        fs::write(shelf.path("http://a/2"), [0u8; 400]).unwrap();
        assert_eq!(shelf.read("http://a/2"), None);
        assert!(!shelf.path("http://a/2").exists());
    }

    #[test]
    fn another_address_with_the_same_name_is_not_shown() {
        let folder = Folder::new("same");
        let shelf = Shelf::open(&folder.0, 1 << 20).unwrap();
        shelf.save("http://a/1", b"one", &stamp(9)).unwrap();
        fs::rename(shelf.path("http://a/1"), shelf.path("http://a/2")).unwrap();
        assert_eq!(shelf.read("http://a/2"), None);
    }

    #[test]
    fn the_oldest_leave_when_it_is_full() {
        let folder = Folder::new("full");
        let shelf = Shelf::open(&folder.0, 100_000).unwrap();
        fs::write(folder.0.join("notes.txt"), "mine").unwrap();
        for n in 0..90u64 {
            shelf.save(&format!("http://a/{n}"), &[1; 1000], &stamp(9)).unwrap();
            let at = SystemTime::now() - Duration::from_secs(10_000 - n * 100);
            File::options().write(true).open(shelf.path(&format!("http://a/{n}"))).unwrap().set_modified(at).unwrap();
        }
        for n in 90..150 {
            shelf.save(&format!("http://a/{n}"), &[1; 1000], &stamp(9)).unwrap();
        }
        assert!(shelf.held() <= 101_100, "{}", shelf.held());
        shelf.tidy();
        assert!(shelf.held() <= 100_000, "{}", shelf.held());
        assert!(shelf.read("http://a/0").is_none());
        assert!(shelf.read("http://a/149").is_some());
        assert!(folder.0.join("notes.txt").exists());
        shelf.clear();
        assert_eq!((shelf.held(), fs::read_dir(&folder.0).unwrap().count()), (0, 1));
    }

    #[test]
    fn a_picture_too_big_for_the_shelf_is_not_kept() {
        let folder = Folder::new("big");
        let shelf = Shelf::open(&folder.0, 100_000).unwrap();
        shelf.save("http://a/1", &[1; 30_000], &stamp(9)).unwrap();
        shelf.save(&"a".repeat(5000), &[1; 30], &stamp(9)).unwrap();
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
    }
}
