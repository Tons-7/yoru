use anyhow::{Result, ensure};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
use objc2_foundation::NSData;

use super::snapshot_file::Snapshot;

pub fn copy(_: &Snapshot, file: &[u8]) -> Result<()> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        let taken = board.setData_forType(Some(&NSData::with_bytes(file)), unsafe { NSPasteboardTypePNG });
        ensure!(taken, "the clipboard refused the picture");
        Ok(())
    })
}
