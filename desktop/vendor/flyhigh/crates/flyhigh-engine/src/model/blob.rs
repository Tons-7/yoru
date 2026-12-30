//! The weight blob (`flyhighfg.bin`) and its manifest (`flyhighfg.json`).

use anyhow::{Context, Result};
use serde_json::Value;

pub struct Blob {
    pub bytes: Vec<u8>,
    pub man: Value,
    pub render_cubic: bool,
    /// meta `vis_classes` 4: a fourth visibility class, the pixel in place in both sources (FlyHighFG2)
    pub vis4: bool,
    /// meta `lifted_iterations`: the most fine iterations to run on a lifted level, past which the model drifts
    /// instead of refining; 0 = the model has no lifted level (`lifts`); None = no limit
    pub lifted_iterations: Option<u32>,
    /// meta `default_K`: the refinement passes the model is made for; `k` auto runs no more
    pub default_k: Option<u32>,
    /// meta `K_range`: the refinement passes the model accepts; a `k` outside is refused
    pub k_range: Option<(u32, u32)>,
}
impl Blob {
    pub fn load(dir: &std::path::Path) -> Result<Blob> {
        Blob::from_parts(
            std::fs::read(dir.join("flyhighfg.bin")).context("read .bin")?,
            &std::fs::read(dir.join("flyhighfg.json"))?,
        )
    }
    pub fn from_parts(bytes: Vec<u8>, manifest_json: &[u8]) -> Result<Blob> {
        let man: Value = serde_json::from_slice(manifest_json).context("parse manifest")?;
        anyhow::ensure!(man["tensors"].is_object(), "manifest has no tensors");
        let meta = &man["meta"];
        // a key of the wrong type is an error, never read as absent: "1" or 1.0 would lift a limit
        let uint = |key: &str| -> Result<Option<u32>> {
            match &meta[key] {
                Value::Null => Ok(None),
                v => v
                    .as_u64()
                    .map(|n| Some(n.min(u32::MAX as u64) as u32))
                    .with_context(|| format!("manifest: meta.{key} is not an unsigned integer")),
            }
        };
        let render_cubic = match &meta["render_sampling"] {
            Value::Null => false,
            v => v.as_str().context("manifest: meta.render_sampling is not a string")? == "bicubic",
        };
        let vis4 = match uint("vis_classes")? {
            None | Some(3) => false,
            Some(4) => true,
            Some(n) => anyhow::bail!("manifest: meta.vis_classes is {n}, not 3 or 4"),
        };
        let lifted_iterations = uint("lifted_iterations")?;
        let default_k = uint("default_K")?.map(|n| n.clamp(1, 3));
        let k_range = match &meta["K_range"] {
            Value::Null => None,
            v => {
                let r: Vec<Option<u64>> = v.as_array().map_or(Vec::new(), |a| a.iter().map(Value::as_u64).collect());
                match r[..] {
                    [Some(lo), Some(hi)] if 1 <= lo && lo <= hi && hi <= 3 => Some((lo as u32, hi as u32)),
                    _ => anyhow::bail!("manifest: meta.K_range is {v}, not [lo, hi] with 1 <= lo <= hi <= 3"),
                }
            }
        };
        Ok(Blob { bytes, man, render_cubic, vis4, lifted_iterations, default_k, k_range })
    }
    /// Whether the model has a lifted level: precise motion runs its fine block a second time there.
    pub fn lifts(&self) -> bool {
        self.lifted_iterations != Some(0)
    }
    // `shape` and `weight` index without checks: `Model::from_shared` validated every tensor
    pub fn shape(&self, name: &str) -> Vec<usize> {
        self.man["tensors"][name]["shape"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect()
    }
    pub fn weight(&self, name: &str) -> Vec<f32> {
        let off = self.man["tensors"][name]["offset"].as_u64().unwrap() as usize;
        let n = self.shape(name).iter().product::<usize>();
        (0..n)
            .map(|i| {
                let b = (off + i) * 2;
                half::f16::from_bits(u16::from_le_bytes([self.bytes[b], self.bytes[b + 1]])).to_f32()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Blob;

    fn blob(meta: &str) -> Blob {
        Blob::from_parts(Vec::new(), format!(r#"{{"tensors": {{}}, "meta": {meta}}}"#).as_bytes()).unwrap()
    }

    #[test]
    fn lifted_iterations_come_from_the_meta() {
        assert_eq!(blob(r#"{"lifted_iterations": 2}"#).lifted_iterations, Some(2));
        assert_eq!(blob(r#"{"lifted_iterations": 0}"#).lifted_iterations, Some(0));
        assert!(!blob(r#"{"lifted_iterations": 0}"#).lifts() && blob("{}").lifts());
        assert_eq!(blob("{}").lifted_iterations, None);
    }

    #[test]
    fn default_k_comes_from_the_meta() {
        assert_eq!(blob(r#"{"default_K": 1}"#).default_k, Some(1));
        assert_eq!(blob(r#"{"default_K": 7}"#).default_k, Some(3));
        assert_eq!(blob("{}").default_k, None);
    }

    #[test]
    fn k_range_comes_from_the_meta() {
        assert_eq!(blob(r#"{"K_range": [1, 2]}"#).k_range, Some((1, 2)));
        assert_eq!(blob("{}").k_range, None);
    }

    #[test]
    fn a_meta_key_of_the_wrong_type_is_an_error() {
        for meta in [
            r#"{"default_K": "1"}"#,
            r#"{"default_K": 1.0}"#,
            r#"{"lifted_iterations": -1}"#,
            r#"{"vis_classes": 5}"#,
            r#"{"render_sampling": 2}"#,
            r#"{"K_range": [2, 1]}"#,
            r#"{"K_range": [1, 2, 3]}"#,
            r#"{"K_range": "1..2"}"#,
        ] {
            let r = Blob::from_parts(Vec::new(), format!(r#"{{"tensors": {{}}, "meta": {meta}}}"#).as_bytes());
            assert!(r.is_err(), "{meta} loads");
        }
    }
}
