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

    fn inside(self) -> &'static str {
        match self {
            Self::Chrome => "Google/Chrome/Application/chrome.exe",
            Self::Edge => "Microsoft/Edge/Application/msedge.exe",
        }
    }
}

fn homes() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(Into::into).collect()
}

fn find(homes: &[PathBuf], there: impl Fn(&Path) -> bool) -> Option<(Browser, PathBuf)> {
    [Browser::Chrome, Browser::Edge].into_iter().find_map(|browser| {
        let path = homes.iter().map(|home| home.join(browser.inside())).find(|path| there(path))?;
        Some((browser, path))
    })
}

pub fn that_casts() -> Option<(Browser, PathBuf)> {
    find(&homes(), Path::is_file)
}

pub fn open(program: &Path, address: &str) -> std::io::Result<()> {
    Command::new(program).arg(address).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_comes_before_edge() {
        let homes = [PathBuf::from("a"), PathBuf::from("b")];
        let only = |name: &'static str| move |path: &Path| path.starts_with("b") && path.ends_with(name);
        assert_eq!(find(&homes, |_| true).map(|(browser, _)| browser), Some(Browser::Chrome));
        assert_eq!(find(&homes, only("chrome.exe")).map(|(_, path)| path.starts_with("b")), Some(true));
        assert_eq!(find(&homes, only("msedge.exe")).map(|(browser, _)| browser), Some(Browser::Edge));
        assert_eq!(find(&homes, |_| false), None);
    }
}
