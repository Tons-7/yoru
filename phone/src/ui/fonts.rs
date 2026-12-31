use std::borrow::Cow;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use gpui::PlatformTextSystem;

const SYSTEM: [&str; 2] = ["/system/fonts/Roboto-Regular.ttf", "/system/fonts/NotoSansCJK-Regular.ttc"];

fn mapped(path: &Path) -> Result<Cow<'static, [u8]>> {
    let file = File::open(path)?;
    let length = usize::try_from(file.metadata()?.len())?;
    ensure!(length > 0, "the file is empty");
    let start =
        unsafe { libc::mmap(std::ptr::null_mut(), length, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
    ensure!(start != libc::MAP_FAILED, "{}", std::io::Error::last_os_error());
    Ok(Cow::Borrowed(unsafe { std::slice::from_raw_parts(start.cast(), length) }))
}

fn ours(folder: &Path) -> Vec<PathBuf> {
    let is_font = |path: &PathBuf| path.extension().is_some_and(|kind| kind == "ttf" || kind == "otf");
    let mut files: Vec<_> = match fs::read_dir(folder) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).filter(is_font).collect(),
        Err(error) => {
            log::warn!("controls: no fonts in {}: {error}", folder.display());
            Vec::new()
        }
    };
    files.sort();
    files
}

pub fn load(folder: Option<&Path>, text: &dyn PlatformTextSystem) -> Result<()> {
    let files = folder.map(ours).unwrap_or_default().into_iter().chain(SYSTEM.map(PathBuf::from));
    let mut fonts = Vec::new();
    for path in files {
        match mapped(&path) {
            Ok(font) => fonts.push(font),
            Err(error) => log::warn!("controls: {} was left out: {error}", path.display()),
        }
    }
    ensure!(!fonts.is_empty(), "there is no font at all");
    text.add_fonts(fonts).context("the fonts were refused")?;
    log::info!("controls: fonts {:?}", text.all_font_names());
    Ok(())
}
