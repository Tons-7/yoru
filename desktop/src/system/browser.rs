use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Edge,
}

impl Browser {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
        }
    }

    #[cfg(windows)]
    fn inside(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["Google/Chrome/Application/chrome.exe"],
            Self::Edge => &["Microsoft/Edge/Application/msedge.exe"],
        }
    }

    #[cfg(target_os = "macos")]
    fn inside(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["Google Chrome.app/Contents/MacOS/Google Chrome"],
            Self::Edge => &["Microsoft Edge.app/Contents/MacOS/Microsoft Edge"],
        }
    }

    #[cfg(target_os = "linux")]
    fn inside(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["google-chrome", "google-chrome-stable"],
            Self::Edge => &["microsoft-edge", "microsoft-edge-stable"],
        }
    }

    #[cfg(target_os = "android")]
    fn inside(self) -> &'static [&'static str] {
        &[]
    }
}

#[cfg(target_os = "android")]
fn homes() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(windows)]
fn homes() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(Into::into).collect()
}

#[cfg(target_os = "macos")]
fn homes() -> Vec<PathBuf> {
    let own = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
    [Some("/Applications".into()), own].into_iter().flatten().collect()
}

#[cfg(target_os = "linux")]
fn homes() -> Vec<PathBuf> {
    std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default()
}

fn find(homes: &[PathBuf], there: impl Fn(&Path) -> bool) -> Option<(Browser, PathBuf)> {
    [Browser::Chrome, Browser::Edge].into_iter().find_map(|browser| {
        let mut paths = browser.inside().iter().flat_map(|inside| homes.iter().map(move |home| home.join(inside)));
        paths.find(|path| there(path)).map(|path| (browser, path))
    })
}

pub fn that_casts() -> Option<(Browser, PathBuf)> {
    find(&homes(), Path::is_file)
}

#[cfg(target_os = "macos")]
pub fn open_in_safari(address: &str) -> std::io::Result<()> {
    let done = Command::new("/usr/bin/open").args(["-a", "Safari", address]).status()?;
    if done.success() { Ok(()) } else { Err(std::io::Error::other(format!("open ended with {done}"))) }
}

#[cfg(windows)]
pub fn open(program: &Path, address: &str) -> std::io::Result<()> {
    Command::new(program).arg(address).spawn().map(|_| ())
}

#[cfg(unix)]
pub fn open(program: &Path, address: &str) -> std::io::Result<()> {
    use std::process::Stdio;

    let mut command = Command::new(program);
    command.arg(address).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    super::apart(&mut command).spawn().map(super::let_go)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_comes_before_edge() {
        let homes = [PathBuf::from("a"), PathBuf::from("b")];
        let only = |name: &'static str| move |path: &Path| path.starts_with("b") && path.ends_with(name);
        let (chrome, edge) = (Browser::Chrome.inside()[0], Browser::Edge.inside()[0]);
        assert_eq!(find(&homes, |_| true).map(|(browser, _)| browser), Some(Browser::Chrome));
        assert_eq!(find(&homes, only(chrome)).map(|(_, path)| path.starts_with("b")), Some(true));
        assert_eq!(find(&homes, only(edge)).map(|(browser, _)| browser), Some(Browser::Edge));
        assert_eq!(find(&homes, |_| false), None);
    }
}
