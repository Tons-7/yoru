pub const MISSING: &str = "Yoru's player isn't installed yet. Get it in Settings, About, under Programs Yoru uses.";

pub fn ready() -> Result<(), String> {
    #[cfg(windows)]
    loading::once()?;
    if super::av::fits() { Ok(()) } else { Err("FFmpeg is the wrong version".to_string()) }
}

#[cfg(windows)]
mod loading {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
    };
    use windows::core::HSTRING;

    use super::MISSING;
    use crate::system::server::parts_folders;

    const FILES: &str = env!("YORU_FFMPEG_FILES");

    fn complete(folder: &Path) -> bool {
        FILES.split(';').all(|file| folder.join(file).is_file())
    }

    fn places(app: Option<PathBuf>, got: Vec<PathBuf>, path: Option<&OsStr>) -> Vec<PathBuf> {
        let global = path.map(|path| std::env::split_paths(path).collect::<Vec<_>>()).unwrap_or_default();
        global.into_iter().chain(app).chain(got).filter(|folder| folder.is_absolute()).collect()
    }

    fn load() -> Result<(), String> {
        let app = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        let mut why = MISSING.to_string();
        for folder in places(app, parts_folders(), std::env::var_os("PATH").as_deref()) {
            if !complete(&folder) {
                continue;
            }
            match load_from(&folder) {
                Ok(()) => return Ok(()),
                Err(error) => why = error,
            }
        }
        Err(why)
    }

    fn load_from(folder: &Path) -> Result<(), String> {
        let how = LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR;
        let mut loaded = Vec::new();
        for file in FILES.split(';') {
            let whole = HSTRING::from(folder.join(file).as_path());
            match unsafe { LoadLibraryExW(&whole, None, how) } {
                Ok(library) => loaded.push(library),
                Err(error) => {
                    for library in loaded.into_iter().rev() {
                        let _ = unsafe { FreeLibrary(library) };
                    }
                    return Err(format!("{file} didn't load: {}", error.message()));
                }
            }
        }
        Ok(())
    }

    pub fn once() -> Result<(), String> {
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
            let got = vec![r"D:\yoru\bin".into(), r"C:\data\bin".into()];
            let places = places(Some(r"D:\yoru".into()), got, Some(&path));
            let wanted = [r"C:\tools\ffmpeg\bin", r"D:\yoru", r"D:\yoru\bin", r"C:\data\bin"];
            assert_eq!(places, wanted.map(PathBuf::from));
        }
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    #[test]
    fn the_player_has_its_libraries() {
        assert_eq!(super::ready(), Ok(()));
    }
}
