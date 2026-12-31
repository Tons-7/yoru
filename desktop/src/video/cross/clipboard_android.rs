use anyhow::{Result, bail};

use super::snapshot_file::Snapshot;

pub fn copy(_: &Snapshot, _: &[u8]) -> Result<()> {
    bail!("this phone keeps no pictures on its clipboard")
}
