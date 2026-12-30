use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
};
use windows::core::HSTRING;

const FILES: &str = env!("YORU_FFMPEG_FILES");
pub const MISSING: &str = "Yoru's player isn't installed yet. Get it in Settings, About, under Programs Yoru uses.";

fn complete(folder: &Path) -> bool {
    FILES.split(';').all(|file| folder.join(file).is_file())
}

fn places(app: Option<PathBuf>, path: Option<&OsStr>) -> Vec<PathBuf> {
    let global = path.map(|path| std::env::split_paths(path).collect::<Vec<_>>()).unwrap_or_default();
    let own = app.map(|app| vec![app.clone(), app.join("bin")]).unwrap_or_default();
    global.into_iter().chain(own).filter(|folder| folder.is_absolute()).collect()
}

fn load() -> Result<(), String> {
    let app = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let folder =
        places(app, std::env::var_os("PATH").as_deref()).into_iter().find(|folder| complete(folder)).ok_or(MISSING)?;
    for file in FILES.split(';') {
        let whole = HSTRING::from(folder.join(file).as_path());
        unsafe { LoadLibraryExW(&whole, None, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR) }
            .map_err(|error| format!("{file} didn't load: {}", error.message()))?;
    }
    if super::av::fits() { Ok(()) } else { Err("FFmpeg is the wrong version".to_string()) }
}

pub fn ready() -> Result<(), String> {
    static LOADED: Mutex<bool> = Mutex::new(false);
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if !*loaded {
        load()?;
        *loaded = true;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_global_copy_comes_first() {
        let path = std::env::join_paths([r"C:\tools\ffmpeg\bin", "relative"]).unwrap();
        let places = places(Some(r"D:\yoru".into()), Some(&path));
        assert_eq!(places, [r"C:\tools\ffmpeg\bin", r"D:\yoru", r"D:\yoru\bin"].map(PathBuf::from));
    }
}
