//! The stage a Stream's warm-up kept on this device (`Stream::open_ladder`), and with a tune cache directory
//! (`EngineOptions::tune_cache`) on disk beside the autotune table, for the next process.

use crate::Gpu;
use std::collections::HashMap;

/// Kept stages by the hash of their key: the length of the stage list they index and the index.
#[derive(Default)]
pub struct KeptStages {
    read: bool,
    stages: HashMap<u64, (usize, usize)>,
}

/// The entries of a file of kept stages ("key count index" a line); a line that does not read so is left out.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse(text: &str) -> HashMap<u64, (usize, usize)> {
    let mut stages = HashMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if let [k, n, i] = f[..] {
            if let (Ok(k), Ok(n), Ok(i)) = (u64::from_str_radix(k, 16), n.parse(), i.parse()) {
                stages.entry(k).or_insert((n, i));
            }
        }
    }
    stages
}

fn hash(key: &str) -> u64 {
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

impl Gpu {
    /// The file of kept stages: the tune table's name with `stages` for `tune`, the same device, driver, kernel class
    /// and engine version.
    #[cfg(not(target_arch = "wasm32"))]
    fn kept_file(&self) -> Option<std::path::PathBuf> {
        let tune = self.tune_file.as_ref()?;
        let name = tune.file_name()?.to_str()?.strip_prefix("tune-")?;
        Some(tune.with_file_name(format!("stages-{name}")))
    }

    /// The index a warm-up with `key` kept in a list of `count` stages; None when none is known or it was kept in a
    /// list of another length.
    pub(crate) fn kept_stage(&self, key: &str, count: usize) -> Option<usize> {
        let mut kept = self.kept_stages.borrow_mut();
        if !kept.read {
            kept.read = true;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(text) = self.kept_file().and_then(|f| std::fs::read_to_string(f).ok()) {
                kept.stages = parse(&text);
            }
        }
        kept.stages.get(&hash(key)).filter(|&&(n, i)| n == count && i < count).map(|&(_, i)| i)
    }

    /// Remembers that a warm-up with `key` kept stage `index` of `count`; written out when it is new.
    pub(crate) fn keep_stage(&self, key: &str, count: usize, index: usize) {
        let _ = self.kept_stage(key, count);
        let mut kept = self.kept_stages.borrow_mut();
        let known = kept.stages.insert(hash(key), (count, index)) == Some((count, index));
        #[cfg(not(target_arch = "wasm32"))]
        if let (false, Some(f)) = (known, self.kept_file()) {
            let mut lines: Vec<String> = kept.stages.iter().map(|(k, (n, i))| format!("{k:016x} {n} {i}")).collect();
            lines.sort();
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, lines.join("\n"));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = known;
    }
}

#[cfg(test)]
mod tests {
    use super::{hash, parse};

    #[test]
    fn a_damaged_file_of_kept_stages_keeps_only_its_whole_lines() {
        let k = hash("a key");
        let text = format!("{k:016x} 9 4\nnot a line\n{:016x} 7\nzz 9 4\n{:016x} 9 x\n\u{0}\u{1}", k ^ 1, k ^ 2);
        let stages = parse(&text);
        assert_eq!(stages.len(), 1, "{stages:?}");
        assert_eq!(stages.get(&k), Some(&(9, 4)));
        assert!(parse("").is_empty() && parse("\u{feff}garbage").is_empty());
    }
}
