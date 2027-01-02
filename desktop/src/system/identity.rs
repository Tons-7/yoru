use std::io;
use std::path::Path;

pub const APP: &str = if cfg!(windows) { "Yoru.Desktop" } else { super::APP_ID };
pub const NAME: &str = "Yoru";

#[cfg(any(windows, target_os = "linux"))]
const PICTURE: &[u8] = include_bytes!("../../assets/yoru.ico");
#[cfg(any(windows, target_os = "linux"))]
const SIDE: usize = 256;

pub fn settle(app: &Path, icon: Option<&Path>) -> io::Result<()> {
    platform::settle(app, icon)
}

#[cfg(any(windows, target_os = "linux"))]
fn largest(icon: &[u8]) -> Option<Vec<u8>> {
    let count = u16::from_le_bytes(icon.get(4..6)?.try_into().ok()?);
    let number = |at: usize| Some(u32::from_le_bytes(icon.get(at..at + 4)?.try_into().ok()?) as usize);
    let entry = (0..usize::from(count)).map(|n| 6 + n * 16).find(|&at| icon.get(at) == Some(&((SIDE % 256) as u8)))?;
    let (size, start) = (number(entry + 8)?, number(entry + 12)?);
    icon.get(start..start.checked_add(size)?).filter(|bytes| bytes.starts_with(b"\x89PNG")).map(<[u8]>::to_vec)
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::path::{Path, PathBuf};

    use windows::Win32::Foundation::WIN32_ERROR;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    use super::super::link::SCHEME;
    use super::{APP, NAME, PICTURE, largest};

    const CLASSES: &str = r"Software\Classes";

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn done(code: WIN32_ERROR) -> io::Result<()> {
        if code.is_ok() { Ok(()) } else { Err(io::Error::from_raw_os_error(code.0 as i32)) }
    }

    pub fn settle(app: &Path, icon: Option<&Path>) -> io::Result<()> {
        let own = icon.is_none().then(|| own_icon().inspect_err(|error| eprintln!("Yoru's picture: {error}")).ok());
        settle_under(HKEY_CURRENT_USER, app, icon.or(own.flatten().as_deref()))
    }

    fn own_icon() -> io::Result<PathBuf> {
        let path = crate::state::folder("yoru.png").ok_or(io::ErrorKind::NotFound)?;
        let picture = largest(PICTURE).ok_or(io::ErrorKind::InvalidData)?;
        if std::fs::metadata(&path).is_ok_and(|file| file.len() == picture.len() as u64) {
            return Ok(path);
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&path, picture)?;
        Ok(path)
    }

    pub(super) fn settle_under(root: HKEY, app: &Path, icon: Option<&Path>) -> io::Result<()> {
        let app = app.to_str().filter(|app| !app.contains('"')).ok_or(io::ErrorKind::InvalidInput)?;
        let alerts = format!(r"{CLASSES}\AppUserModelId\{APP}");
        write(root, &alerts, "DisplayName", NAME)?;
        if let Some(icon) = icon.and_then(Path::to_str) {
            write(root, &alerts, "IconUri", icon)?;
        }
        let links = format!(r"{CLASSES}\{SCHEME}");
        write(root, &links, "", "URL:Yoru")?;
        write(root, &links, "URL Protocol", "")?;
        write(root, &format!(r"{links}\DefaultIcon"), "", &format!("\"{app}\",0"))?;
        write(root, &format!(r"{links}\shell\open\command"), "", &format!("\"{app}\" \"%1\""))
    }

    pub(super) fn value(root: HKEY, path: &str, name: &str) -> Option<String> {
        let (path, name) = (HSTRING::from(path), HSTRING::from(name));
        let mut text = vec![0u16; 2048];
        let mut bytes = (text.len() * 2) as u32;
        let into = Some(text.as_mut_ptr().cast());
        done(unsafe { RegGetValueW(root, &path, &name, RRF_RT_REG_SZ, None, into, Some(&mut bytes)) }).ok()?;
        text.truncate((bytes as usize / 2).saturating_sub(1));
        String::from_utf16(&text).ok()
    }

    fn write(root: HKEY, path: &str, name: &str, text: &str) -> io::Result<()> {
        if value(root, path, name).as_deref() == Some(text) {
            return Ok(());
        }
        let mut key = HKEY::default();
        let access = KEY_SET_VALUE | KEY_QUERY_VALUE;
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        unsafe {
            done(RegCreateKeyExW(
                root,
                &HSTRING::from(path),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut key,
                None,
            ))?;
            let key = Key(key);
            done(RegSetValueExW(key.0, &HSTRING::from(name), None, REG_SZ, Some(&bytes)))
        }
    }

    #[cfg(test)]
    mod tests {
        use windows::Win32::System::Registry::{KEY_ALL_ACCESS, REG_PROCESS_APPKEY, RegLoadAppKeyW};

        use super::*;

        #[test]
        fn the_app_is_written_down_once_and_follows_a_move() {
            let folder = std::env::temp_dir().join(format!("yoru-identity-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let file = HSTRING::from(folder.join("private.hive").as_path());
            let mut root = HKEY::default();
            done(unsafe { RegLoadAppKeyW(&file, &mut root, KEY_ALL_ACCESS.0, REG_PROCESS_APPKEY, None) }).unwrap();
            let root = Key(root);
            let command = r"Software\Classes\yoru\shell\open\command";
            assert_eq!(value(root.0, command, ""), None);
            for app in [r"C:\Yoru\yoru-desktop.exe", r"D:\Neuer Ordner é\yoru-desktop.exe"] {
                settle_under(root.0, Path::new(app), Some(Path::new(r"C:\Yoru\icon.png"))).unwrap();
                assert_eq!(value(root.0, command, ""), Some(format!("\"{app}\" \"%1\"")));
            }
            assert_eq!(value(root.0, r"Software\Classes\yoru", "URL Protocol").as_deref(), Some(""));
            let alerts = r"Software\Classes\AppUserModelId\Yoru.Desktop";
            assert_eq!(value(root.0, alerts, "DisplayName").as_deref(), Some("Yoru"));
            assert_eq!(value(root.0, alerts, "IconUri").as_deref(), Some(r"C:\Yoru\icon.png"));
            assert!(settle_under(root.0, Path::new("a\"b"), None).is_err());
            drop(root);
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "identity/linux.rs"]
mod platform;

#[cfg(target_os = "android")]
mod platform {
    pub fn settle(_: &std::path::Path, _: Option<&std::path::Path>) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::io;
    use std::path::Path;

    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSString, NSURL};

    use super::super::link::SCHEME;

    pub fn settle(_: &Path, _: Option<&Path>) -> io::Result<()> {
        let own = NSBundle::mainBundle();
        if own.bundleIdentifier().is_none() {
            return Err(io::Error::other(format!("{SCHEME}: links open Yoru only from Yoru.app")));
        }
        let link = NSURL::URLWithString(&NSString::from_str(&format!("{SCHEME}://")));
        let opener = link.and_then(|link| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link));
        match opener {
            Some(_) => Ok(()),
            None => Err(io::Error::other(format!("this Mac does not know what opens {SCHEME}: links"))),
        }
    }
}
