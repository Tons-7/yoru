//! Helpers over the operation graph (`graph.json`): operand names, read counts, the pair / mid boundary.

use serde_json::{Map, Value};
use std::collections::HashMap;

/// The operand names under `key` of an op. A graph that passed `validate` has only strings there.
pub fn names(op: &Value, key: &str) -> Vec<String> {
    op[key].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

const FILM_WEIGHTS: [&str; 4] = ["film.film.0.weight", "film.film.0.bias", "film.film.2.weight", "film.film.2.bias"];
const UPSAMPLE_WEIGHTS: [&str; 2] = ["up.w.weight", "up.w.bias"];

struct OpShape {
    ins: usize,
    outs: usize,
    weights: usize,
    integers: &'static [&'static str],
    numbers: &'static [&'static str],
}

const fn shape(ins: usize, outs: usize, weights: usize) -> OpShape {
    OpShape { ins, outs, weights, integers: &[], numbers: &[] }
}

fn op_shape(name: &str) -> Option<OpShape> {
    let one = shape(1, 1, 0);
    Some(match name {
        "repeat" => shape(0, 0, 0),
        "film_mlp" => shape(0, 1, 0),
        "copy" | "neg" | "luma" | "luma_grad" | "mul_t" | "affine_out" | "zeros_like" | "concat" | "interpolate" => one,
        "conv" => shape(1, 1, 3),
        "conv2d" => shape(1, 1, 2),
        "avgpool" => OpShape { integers: &["k"], ..one },
        "slice" => OpShape { integers: &["a", "b"], ..one },
        "zeros" => OpShape { integers: &["ch"], ..one },
        "scale" => OpShape { numbers: &["factor"], ..one },
        "clamp" => OpShape { numbers: &["lo", "hi"], ..one },
        "warp" | "add" | "mul" | "film_modulate" | "convex_upsample" => shape(2, 1, 0),
        "sad_volume" => OpShape { integers: &["radius"], ..shape(2, 1, 0) },
        "render_pix" => shape(4, 1, 0),
        "gmatch" => shape(2, 1, 1),
        "fill_t" | "contrail_feats" | "contrail_plane" => one,
        "blend_weights" => shape(1, 2, 0),
        _ => return None,
    })
}

/// Checks what the builder takes for granted, so that a model that loads builds without a panic.
pub(crate) fn validate(ops: &[Value], tensors: &Map<String, Value>) -> anyhow::Result<()> {
    for (i, op) in ops.iter().enumerate() {
        let name = op["op"].as_str().ok_or_else(|| anyhow::anyhow!("graph.json: op {i} has no name"))?;
        for key in ["in", "out", "w"] {
            if let Some(list) = op.get(key) {
                let list = list.as_array().ok_or_else(|| anyhow::anyhow!("graph.json: {name}.{key} is not a list"))?;
                anyhow::ensure!(list.iter().all(Value::is_string), "graph.json: {name}.{key} has a non-string entry");
            }
        }
        let weights = names(op, "w");
        for w in &weights {
            anyhow::ensure!(tensors.contains_key(w), "graph.json: {name} reads tensor {w}, which the manifest lacks");
        }
        let need =
            op_shape(name).ok_or_else(|| anyhow::anyhow!("graph.json: op {i} is {name}, which this engine lacks"))?;
        for (key, have, least) in [
            ("in", names(op, "in").len(), need.ins),
            ("out", names(op, "out").len(), need.outs),
            ("w", weights.len(), need.weights),
        ] {
            anyhow::ensure!(have >= least, "graph.json: {name}.{key} has {have} entries, the op reads {least}");
        }
        for key in need.integers {
            anyhow::ensure!(op[*key].is_u64(), "graph.json: {name}.{key} is not an unsigned integer");
        }
        for key in need.numbers {
            anyhow::ensure!(op[*key].is_number(), "graph.json: {name}.{key} is not a number");
        }
        // the builder divides by a stride or a pool size and sizes buffers and loops by the rest; `times` may be "K"
        for (of, key, lo, hi) in [
            ("conv", "stride", 1, 2),
            ("conv2d", "stride", 1, 2),
            ("avgpool", "k", 1, 64),
            ("repeat", "times", 1, 64),
            ("zeros", "ch", 1, 4096),
            ("sad_volume", "radius", 0, 16),
        ] {
            let v = &op[key];
            if name == of && !v.is_null() && !(key == "times" && v.is_string()) {
                anyhow::ensure!(
                    v.as_u64().is_some_and(|v| (lo..=hi).contains(&v)),
                    "graph.json: {name}.{key} is {v}, not a whole number from {lo} to {hi}"
                );
            }
        }
        if !op["phase"].is_null() {
            anyhow::ensure!(
                matches!(name, "mul_t" | "contrail_plane") && op["phase"].as_str() == Some("middle"),
                "graph.json: {name}.phase is {}, and only mul_t and contrail_plane take \"middle\"",
                op["phase"]
            );
        }
        match name {
            "repeat" => {
                let body = op["body"].as_array().ok_or_else(|| anyhow::anyhow!("graph.json: repeat without a body"))?;
                validate(body, tensors)?;
            }
            "interpolate" if op["size"].as_str() != Some("HW") => {
                let s = op["scale"].as_f64();
                anyhow::ensure!(s.is_some(), "graph.json: interpolate has neither a size nor a scale");
                anyhow::ensure!(
                    s.is_some_and(|s| (1.0 / 64.0..=64.0).contains(&s)),
                    "graph.json: interpolate.scale is {}, not from 1/64 to 64",
                    op["scale"]
                );
            }
            "conv" | "conv2d" => {
                let dims = tensors[&weights[0]]["shape"].as_array().map_or(0, Vec::len);
                anyhow::ensure!(dims >= 2, "graph.json: {name} weight {} has {dims} dimensions", weights[0]);
            }
            "convex_upsample" if weights.len() == 2 => {}
            "fill_t" => {
                anyhow::ensure!(
                    op["value"].as_str() == Some("t") || op["value"].is_number(),
                    "graph.json: fill_t.value is neither \"t\" nor a number"
                );
            }

            "render_pix" if names(op, "in").len() == 4 => {
                anyhow::ensure!(
                    op["classes"].as_u64() == Some(4),
                    "graph.json: render_pix without a residual reads four classes"
                );
            }
            "film_mlp" | "convex_upsample" => {
                let fixed: &[&str] = if name == "film_mlp" { &FILM_WEIGHTS } else { &UPSAMPLE_WEIGHTS };
                for w in fixed {
                    anyhow::ensure!(
                        tensors.contains_key(*w),
                        "graph.json: {name} needs tensor {w}, which the manifest lacks"
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Ops that only format 2 knows.
const FORMAT_2_OPS: [&str; 4] = ["gmatch", "fill_t", "contrail_feats", "contrail_plane"];

/// What [`validate`] cannot see without following the tensors: every tensor an op reads is a graph input or made
/// before, it has the channels the op's kernel reads, and the weights have the shapes the builder packs. A graph that
/// passes builds plans whose kernels read only their own planes. Channels are counted from `A` and `B` (3 each) and the
/// weight shapes; `t` is read only by `film_mlp`.
pub(crate) fn check_channels(ops: &[Value], tensors: &Map<String, Value>, format_version: u32) -> anyhow::Result<()> {
    let mut c: HashMap<String, u64> = HashMap::from([("A".to_string(), 3), ("B".to_string(), 3)]);
    channels(ops, tensors, format_version, &mut c)?;
    // the builder takes the render's tensors by these names
    let last = ops.last().unwrap_or(&Value::Null);
    let ins = names(last, "in");
    anyhow::ensure!(
        last["op"] == "render_pix"
            && names(last, "out") == ["render"]
            && ins[..4] == ["A", "B", "flow_tq", "vis_tq"]
            && (ins.len() == 4 || ins[4..] == ["R_t"]),
        "graph.json: the last op is not render_pix of A, B, flow_tq, vis_tq (and R_t) into render"
    );
    Ok(())
}

fn dims(tensors: &Map<String, Value>, name: &str) -> Vec<u64> {
    tensors[name]["shape"].as_array().map_or(Vec::new(), |s| s.iter().filter_map(Value::as_u64).collect())
}

fn channels(
    ops: &[Value],
    tensors: &Map<String, Value>,
    format_version: u32,
    c: &mut HashMap<String, u64>,
) -> anyhow::Result<()> {
    let count = |n: &str| dims(tensors, n).iter().product::<u64>();
    for op in ops {
        let name = op["op"].as_str().unwrap_or_default();
        let (ins, outs, w) = (names(op, "in"), names(op, "out"), names(op, "w"));
        let label = format!("graph.json: {name} -> {}", outs.first().map_or("", String::as_str));
        anyhow::ensure!(
            format_version >= 2 || !FORMAT_2_OPS.contains(&name),
            "{label}: the op needs format_version 2, the manifest says {format_version}"
        );
        // an engine that does not know `phase` would scale such a model's motion twice off the middle
        anyhow::ensure!(
            format_version >= 3 || op["phase"].is_null(),
            "{label}: `phase` needs format_version 3, the manifest says {format_version}"
        );
        if name == "repeat" {
            // twice: the second pass reads what the first one carried
            let body = op["body"].as_array().map_or(&[][..], Vec::as_slice);
            channels(body, tensors, format_version, c)?;
            channels(body, tensors, format_version, c)?;
            continue;
        }
        if name != "film_mlp" {
            for n in &ins {
                anyhow::ensure!(c.contains_key(n), "{label}: reads {n}, which no op before it makes");
            }
        }
        let at = |i: usize| ins.get(i).and_then(|n| c.get(n)).copied().unwrap_or(0);
        let want = |i: usize, n: u64| -> anyhow::Result<()> {
            anyhow::ensure!(at(i) == n, "{label}: {} has {} channels, the op reads {n}", ins[i], at(i));
            Ok(())
        };
        let out = match name {
            "copy" | "neg" | "scale" | "clamp" | "affine_out" | "mul_t" | "interpolate" | "avgpool" | "zeros_like" => {
                at(0)
            }
            "fill_t" | "contrail_plane" => 1,
            "luma" | "luma_grad" => {
                want(0, 3)?;
                1
            }
            "conv" | "conv2d" => {
                let sh = dims(tensors, &w[0]);
                anyhow::ensure!(
                    sh.len() == 4 && sh[2..] == [3, 3],
                    "{label}: weight {} is {sh:?}, a conv weight is [cout, cin, 3, 3]",
                    w[0]
                );
                want(0, sh[1])?;
                for b in &w[1..if name == "conv" { 3 } else { 2 }] {
                    anyhow::ensure!(count(b) == sh[0], "{label}: {b} has {} values for {} outputs", count(b), sh[0]);
                }
                sh[0]
            }
            "concat" => (0..ins.len()).map(at).sum(),
            "slice" => {
                let (a, b) = (op["a"].as_u64().unwrap_or(0), op["b"].as_u64().unwrap_or(0));
                anyhow::ensure!(a < b && b <= at(0), "{label}: channels {a}..{b} of {} with {}", ins[0], at(0));
                b - a
            }
            "zeros" => op["ch"].as_u64().unwrap_or(0),
            "warp" => {
                want(1, 2)?;
                at(0)
            }
            "add" | "mul" => {
                anyhow::ensure!(
                    at(1) == at(0) || at(1) == 1,
                    "{label}: {} has {} channels against {} of {}",
                    ins[1],
                    at(1),
                    at(0),
                    ins[0]
                );
                at(0)
            }
            "film_mlp" => {
                anyhow::ensure!(
                    count(FILM_WEIGHTS[0]) >= 64 && count(FILM_WEIGHTS[1]) >= 64,
                    "{label}: the first FiLM layer has fewer than 64 units"
                );
                let n = count(FILM_WEIGHTS[3]);
                anyhow::ensure!(count(FILM_WEIGHTS[2]) >= 64 * n, "{label}: {} is short of {n} x 64", FILM_WEIGHTS[2]);
                n
            }
            "film_modulate" => {
                want(1, 2 * at(0))?;
                at(0)
            }
            "convex_upsample" => {
                let (wn, bn) = match &w[..] {
                    [a, b] => (a.as_str(), b.as_str()),
                    _ => (UPSAMPLE_WEIGHTS[0], UPSAMPLE_WEIGHTS[1]),
                };
                let sh = dims(tensors, wn);
                anyhow::ensure!(
                    sh == [36, at(0), 3, 3] && count(bn) == 36,
                    "{label}: {wn} is {sh:?} and {bn} has {} values, the op needs [36, {}, 3, 3] and 36",
                    count(bn),
                    at(0)
                );
                at(1)
            }
            "sad_volume" => {
                want(0, 1)?;
                want(1, 1)?;
                (2 * op["radius"].as_u64().unwrap_or(0) + 1).pow(2)
            }
            "render_pix" => {
                want(0, 3)?;
                want(1, 3)?;
                want(2, 4)?;
                want(3, if op["classes"].as_u64() == Some(4) { 4 } else { 3 })?;
                if ins.len() > 4 {
                    want(4, 3)?;
                }
                3
            }
            "gmatch" => {
                anyhow::ensure!(
                    at(0) == at(1) && at(0) <= 64 && at(0) % 4 == 0 && at(0) > 0,
                    "{label}: features of {} and {} channels, the op takes equal counts, a multiple of 4 up to 64",
                    at(0),
                    at(1)
                );
                6
            }
            "contrail_feats" => {
                want(0, 4)?;
                12
            }
            "blend_weights" => {
                want(0, 3)?;
                for o in &outs {
                    c.insert(o.clone(), 1);
                }
                continue;
            }
            _ => 0,
        };
        for o in outs {
            c.insert(o, out);
        }
    }
    Ok(())
}

// reads per tensor name, repeat bodies counted once
pub(crate) fn count_uses(ops: &[Value], uses: &mut HashMap<String, usize>) {
    for op in ops {
        for n in names(op, "in") {
            *uses.entry(n).or_insert(0) += 1;
        }
        if op["op"].as_str() == Some("repeat") {
            if let Some(b) = op["body"].as_array() {
                count_uses(b, uses);
            }
        }
    }
}
// reads per name over the unrolled plan (repeat bodies K times): buffer liveness
pub(crate) fn count_uses_unrolled(ops: &[Value], k: u32, uses: &mut HashMap<String, usize>) {
    for op in ops {
        for n in names(op, "in") {
            *uses.entry(n).or_insert(0) += 1;
        }
        if op["op"].as_str() == Some("repeat") {
            if let Some(b) = op["body"].as_array() {
                for _ in 0..repeat_times(op, k) {
                    count_uses_unrolled(b, k, uses);
                }
            }
        }
    }
}
/// How often a repeat op runs its body: its own number, or the session's K where the graph says "K".
pub fn repeat_times(op: &Value, k: u32) -> u32 {
    op["times"].as_u64().map_or(k, |n| n as u32)
}

fn renamed(op: &Value, suffix: &str) -> Value {
    let mut op = op.clone();
    if suffix.is_empty() {
        return op;
    }
    for key in ["in", "out", "carry"] {
        if let Some(list) = op.get_mut(key).and_then(Value::as_array_mut) {
            for v in list {
                if let Some(n) = v.as_str() {
                    *v = Value::String(format!("{n}{suffix}"));
                }
            }
        }
    }
    if let Some(body) = op.get_mut("body").and_then(Value::as_array_mut) {
        for b in body {
            *b = renamed(b, suffix);
        }
    }
    op
}

/// The cascade form of a graph: the pair stage runs whole at the coarsest of `levels` pyramid levels (each half the
/// size of the one before), then at every finer level the encoders run again and the fine block (the graph's repeat
/// body) continues from the flow, visibility and hidden state of the level below, upsampled: `fine_iters[i]` times
/// at the i-th level above the coarsest (the last entry repeats).
/// The coarse level keeps the motion range of a low internal size; the fine levels give the flow the precision of the
/// frame's own resolution, which a low internal size alone lacks.
/// The mid stage is unchanged and reads the finest level under the graph's own names. `None` when the graph has no
/// repeat with carried tensors before its mid stage.
pub fn cascade(ops: &[Value], levels: u32, fine_iters: &[u32]) -> Option<Vec<Value>> {
    use std::collections::HashSet;
    let ms = mid_start(ops);
    let rep = ops[..ms].iter().position(|o| o["op"] == "repeat")?;
    let carry = names(&ops[rep], "carry");
    if levels < 2 || carry.is_empty() || fine_iters.is_empty() {
        return None;
    }
    let produced_before: HashSet<String> = ops[..rep].iter().flat_map(|o| names(o, "out")).collect();
    // the closure of `seed` over the ops before the repeat, stopping at carried tensors and graph inputs
    let closure = |seed: &[String]| -> Vec<bool> {
        let mut need: HashSet<String> =
            seed.iter().filter(|n| produced_before.contains(*n) && !carry.contains(*n)).cloned().collect();
        let mut keep = vec![false; rep];
        for i in (0..rep).rev() {
            if names(&ops[i], "out").iter().any(|o| need.contains(o)) {
                keep[i] = true;
                need.extend(names(&ops[i], "in").into_iter().filter(|n| !carry.contains(n)));
            }
        }
        keep
    };
    let mut reads = HashMap::new();
    count_uses(ops[rep]["body"].as_array()?, &mut reads);
    let body_reads: Vec<String> = reads.into_keys().collect();
    // the finest level also feeds every op after the repeat whose result is read at all
    let mut used = HashMap::new();
    count_uses(ops, &mut used);
    let mut tail_reads = body_reads.clone();
    for o in &ops[rep + 1..] {
        if o["op"] == "render_pix" || names(o, "out").iter().any(|n| used.contains_key(n)) {
            tail_reads.extend(names(o, "in"));
        }
    }
    let sfx = |l: u32| if l == 0 { String::new() } else { format!("#{l}") };
    let up = |src: String, dst: String| serde_json::json!({"op": "interpolate", "in": [src], "out": [dst], "scale": 2, "mode": "bilinear", "align_corners": false});
    let mut out = Vec::new();
    for l in 1..levels {
        for img in ["A", "B"] {
            out.push(serde_json::json!({"op": "interpolate", "in": [format!("{img}{}", sfx(l - 1))], "out": [format!("{img}{}", sfx(l))],
                "scale": 0.5, "mode": "bilinear", "align_corners": false, "antialias": true}));
        }
    }
    let top = levels - 1;
    out.extend(ops[..=rep].iter().map(|o| renamed(o, &sfx(top))));
    for l in (0..top).rev() {
        let keep = closure(if l == 0 { &tail_reads } else { &body_reads });
        out.extend(ops[..rep].iter().zip(&keep).filter(|(_, k)| **k).map(|(o, _)| renamed(o, &sfx(l))));
        for n in &carry {
            let (below, here) = (format!("{n}{}", sfx(l + 1)), format!("{n}{}", sfx(l)));
            if n == "flow" {
                // flow is in pixels of its own level: twice the grid, twice the value
                out.push(up(below, format!("{here}:up")));
                out.push(
                    serde_json::json!({"op": "scale", "in": [format!("{here}:up")], "out": [here], "factor": 2.0}),
                );
            } else {
                out.push(up(below, here));
            }
        }
        let mut r = renamed(&ops[rep], &sfx(l));
        let step = (top - 1 - l) as usize;
        // the bound `validate` puts on a graph's own repeats
        r["times"] = Value::from(fine_iters[step.min(fine_iters.len() - 1)].clamp(1, 64));
        out.push(r);
    }
    out.extend(ops[rep + 1..].iter().cloned());
    Some(out)
}

/// What the pair stage computes from frame A alone, and where the same thing was computed from frame B.
#[derive(Default)]
pub(crate) struct FrameCarry {
    /// outputs of the ops that read nothing but frame A and have a twin on frame B
    pub skip: std::collections::HashSet<String>,
    /// (tensor of frame A, its twin of frame B) for every such tensor that anything else reads
    pub pairs: Vec<(String, String)>,
}

/// Frame B of one pair is frame A of the next, so what the encoder made of it can be taken over. Twins
/// are found by structure (the same ops and attributes down to the frame), not by name.
pub(crate) fn frame_carry<'a>(pair: &[Value], rest: impl Iterator<Item = &'a Value>) -> FrameCarry {
    use std::collections::HashSet;
    fn all_outs(ops: &[Value], f: &mut dyn FnMut(String)) {
        for o in ops {
            names(o, "out").into_iter().for_each(&mut *f);
            if let Some(b) = o["body"].as_array() {
                all_outs(b, f);
            }
        }
    }
    fn readers(ops: &[Value], f: &mut dyn FnMut(&Value, String)) {
        for o in ops {
            names(o, "in").into_iter().for_each(|n| f(o, n));
            if let Some(b) = o["body"].as_array() {
                readers(b, f);
            }
        }
    }
    const A: u8 = 1;
    const B: u8 = 2;
    let mut side: HashMap<String, u8> = HashMap::from([("A".into(), A), ("B".into(), B)]);
    let mut sig: HashMap<String, String> = HashMap::from([("A".into(), "F".into()), ("B".into(), "F".into())]);
    for op in pair {
        if op["op"] == "repeat" {
            all_outs(std::slice::from_ref(op), &mut |n| {
                side.insert(n, A | B);
            });
            continue;
        }
        let ins = names(op, "in");
        let from =
            if ins.is_empty() { A | B } else { ins.iter().fold(0, |m, n| m | side.get(n).copied().unwrap_or(A | B)) };
        let mut attrs = op.clone();
        if let Some(m) = attrs.as_object_mut() {
            m.remove("in");
            m.remove("out");
        }
        let chain: Vec<&str> = ins.iter().map(|n| sig.get(n).map_or("?", String::as_str)).collect();
        let s = format!("{attrs}({})", chain.join(","));
        for (i, out) in names(op, "out").into_iter().enumerate() {
            side.insert(out.clone(), from);
            sig.insert(out, format!("{s}#{i}"));
        }
    }
    let twin_of: HashMap<&str, &str> =
        side.iter().filter(|(_, s)| **s == B).map(|(n, _)| (sig[n].as_str(), n.as_str())).collect();
    let twin = |n: &str| (side.get(n) == Some(&A)).then(|| twin_of.get(sig[n].as_str()).copied()).flatten();
    let own = |op: &Value| {
        let outs = names(op, "out");
        op["op"] != "repeat" && !outs.is_empty() && outs.iter().all(|o| twin(o).is_some())
    };
    let skip: HashSet<String> = pair.iter().filter(|o| own(o)).flat_map(|o| names(o, "out")).collect();
    let mut read_elsewhere: Vec<String> = vec!["A".into()];
    let mut note = |op: &Value, n: String| {
        if (n == "A" || skip.contains(&n)) && !own(op) && !read_elsewhere.contains(&n) {
            read_elsewhere.push(n);
        }
    };
    readers(pair, &mut note);
    for op in rest {
        readers(std::slice::from_ref(op), &mut note);
    }
    let pairs = read_elsewhere.into_iter().filter_map(|n| twin(&n).map(|t| (n.clone(), t.to_string()))).collect();
    FrameCarry { skip, pairs }
}

/// The index of the first op that depends on the phase: the ops before it are the pair stage, run once a pair.
pub fn mid_start(ops: &[Value]) -> usize {
    ops.iter()
        .position(|o| {
            o["op"] == "mul_t"
                || o["op"] == "film_mlp"
                || (o["op"] == "fill_t" && o["value"].as_str() == Some("t"))
                || o["op"] == "contrail_plane"
                || names(o, "in").iter().any(|n| n == "t")
        })
        .unwrap_or(ops.len())
}
