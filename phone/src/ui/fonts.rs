use std::borrow::Cow;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use gpui::PlatformTextSystem;

const SYSTEM: [&str; 3] =
    ["/system/fonts/Roboto-Regular.ttf", "/system/fonts/NotoSansCJK-Regular.ttc", "/system/fonts/NotoColorEmoji.ttf"];

fn mapped(path: &Path) -> Result<Cow<'static, [u8]>> {
    let file = File::open(path)?;
    let length = usize::try_from(file.metadata()?.len())?;
    ensure!(length > 0, "the file is empty");
    let start =
        unsafe { libc::mmap(std::ptr::null_mut(), length, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
    ensure!(start != libc::MAP_FAILED, "{}", std::io::Error::last_os_error());
    Ok(Cow::Borrowed(unsafe { std::slice::from_raw_parts(start.cast(), length) }))
}

pub fn load(text: &dyn PlatformTextSystem) -> Result<()> {
    let mut fonts = Vec::new();
    for path in SYSTEM {
        match mapped(Path::new(path)) {
            Ok(font) => fonts.push(font),
            Err(error) => log::warn!("controls: {path} was left out: {error}"),
        }
    }
    ensure!(!fonts.is_empty(), "there is no font at all");
    text.add_fonts(fonts).context("the fonts were refused")?;
    log::info!("controls: fonts {:?}", text.all_font_names());
    Ok(())
}
