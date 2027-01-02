use std::path::Path;

pub fn room(folder: &Path) -> Option<u64> {
    platform::room(folder.ancestors().find(|folder| folder.is_dir())?)
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::HSTRING;

    pub fn room(folder: &Path) -> Option<u64> {
        let mut free = 0;
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
}

#[cfg(unix)]
mod platform {
    use std::ffi::CString;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    #[allow(clippy::unnecessary_cast)]
    pub fn room(folder: &Path) -> Option<u64> {
        let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
        let mut told = MaybeUninit::<libc::statvfs>::uninit();
        if unsafe { libc::statvfs(path.as_ptr(), told.as_mut_ptr()) } != 0 {
            return None;
        }
        let told = unsafe { told.assume_init() };
        Some(told.f_bavail as u64 * told.f_frsize as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_not_made_yet_has_the_room_of_the_one_above() {
        let folder = std::env::temp_dir();
        assert!(room(&folder).is_some_and(|free| free > 0));
        assert!(room(&folder.join("yoru-not-here").join("deeper")).is_some());
    }
}
