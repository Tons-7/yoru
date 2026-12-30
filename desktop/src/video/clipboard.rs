use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::core::w;

use super::snapshot_file::Snapshot;

const TRIES: usize = 15;
const WAIT: Duration = Duration::from_millis(20);
const DIB: u32 = 8;
const DIB_HEAD: u32 = 40;

fn dib(snapshot: &Snapshot) -> Vec<u8> {
    let stride = (snapshot.width as usize * 3).next_multiple_of(4);
    let size = stride * snapshot.height as usize;
    let mut made = Vec::with_capacity(DIB_HEAD as usize + size);
    for part in [DIB_HEAD, snapshot.width, snapshot.height, 1 | 24 << 16, 0, size as u32, 0, 0, 0, 0] {
        made.extend(part.to_le_bytes());
    }
    for row in snapshot.pixels.chunks_exact(snapshot.width as usize * 3).rev() {
        made.extend(row.as_chunks::<3>().0.iter().flat_map(|[red, green, blue]| [*blue, *green, *red]));
        made.resize(made.len().next_multiple_of(4), 0);
    }
    made
}

fn hand_over(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let place = GlobalLock(memory);
        if place.is_null() {
            let _ = GlobalFree(Some(memory));
            bail!("no memory for the clipboard");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(error.into());
        }
    }
    Ok(())
}

struct Clipboard;

impl Clipboard {
    fn open() -> Result<Self> {
        for _ in 0..TRIES {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(WAIT);
        }
        Err(anyhow!("another app is using the clipboard"))
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn copy(snapshot: &Snapshot, file: &[u8]) -> Result<()> {
    let plain = dib(snapshot);
    let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let _open = Clipboard::open()?;
    unsafe { EmptyClipboard()? };
    if format != 0 {
        hand_over(format, file)?;
    }
    hand_over(DIB, &plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_apps_get_the_picture_upside_down_in_blue_green_red() {
        let pixels: Vec<u8> = (0..5 * 3 * 3).map(|at| (at * 5) as u8).collect();
        let snapshot = Snapshot { width: 5, height: 3, pixels };
        let plain = dib(&snapshot);
        assert_eq!(plain.len(), 40 + 16 * 3);
        assert_eq!(plain[40..43], [snapshot.pixels[32], snapshot.pixels[31], snapshot.pixels[30]]);
    }
}
