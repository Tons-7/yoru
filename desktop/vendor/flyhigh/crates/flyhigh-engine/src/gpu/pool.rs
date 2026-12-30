//! Moves a session's plan-only tensors into a few shared buffers, placed by the steps that use them.
//!
//! The build's arena reuses whole buffers, so a tensor keeps a buffer from its creation to the end of the build's
//! bookkeeping and a small tensor can hold a large buffer. Here the finished plans decide: a tensor needs its bytes
//! from the step that first writes it to the step that last reads it, and tensors that are never needed at the same
//! time share bytes. Only tensors that nothing but the plans can reach are moved, so no other code sees a change.

use super::memory::{Buffer, Charge};
use crate::ops::step::{Binding, StepMeta};
use crate::{Gpu, Step};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Access {
    Read,
    ReadWrite,
    Other,
}

// storage access by binding number; WebGPU forbids one buffer bound read-only and read-write in the same dispatch,
// even at disjoint ranges, so such tensors must sit in different shared buffers
fn bindings_access(src: &str) -> Vec<Access> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find("@binding(") {
        rest = &rest[at + "@binding(".len()..];
        let Some(close) = rest.find(')') else { break };
        let Ok(n) = rest[..close].trim().parse::<usize>() else { continue };
        let decl = rest[close + 1..].trim_start();
        let access = match decl.strip_prefix("var<").and_then(|d| d.split_once('>')) {
            Some((space, _)) if space.contains("read_write") => Access::ReadWrite,
            Some((space, _)) if space.contains("storage") => Access::Read,
            _ => Access::Other,
        };
        if out.len() <= n {
            out.resize(n + 1, Access::Other);
        }
        out[n] = access;
    }
    out
}

// a few hundred items at most; the library sorts would add more to the browser module than this whole file
fn insertion_sort<T, K: Ord>(v: &mut [T], key: impl Fn(&T) -> K) {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && key(&v[j - 1]) > key(&v[j]) {
            v.swap(j - 1, j);
            j -= 1;
        }
    }
}

pub(crate) struct Item {
    pub size: u64,
    pub first: usize,
    pub last: usize,
}

/// Places items (byte ranges needed over step intervals) into shared buffers: largest first, each at the lowest
/// offset free over its interval in the buffer that grows least, never beside an item it conflicts with
/// (`conflicts`: pairs, lower index first). Returns the buffer sizes and each item's (buffer, offset).
pub(crate) fn pack(
    items: &[Item],
    conflicts: &[(usize, usize)],
    align: u64,
    max: u64,
) -> (Vec<u64>, Vec<(usize, u64)>) {
    let mut order: Vec<usize> = (0..items.len()).collect();
    insertion_sort(&mut order, |&i| (std::cmp::Reverse(items[i].size), items[i].first));
    let mut tops: Vec<u64> = Vec::new();
    let mut placed: Vec<Vec<(usize, u64, u64)>> = Vec::new();
    let mut at = vec![(usize::MAX, 0u64); items.len()];
    for i in order {
        let it = &items[i];
        let size = it.size.next_multiple_of(align);
        let mut best: Option<(u64, usize, u64)> = None;
        for (c, members) in placed.iter().enumerate() {
            if members.iter().any(|&(j, ..)| conflicts.contains(&(i.min(j), i.max(j)))) {
                continue;
            }
            let mut busy: Vec<(u64, u64)> = members
                .iter()
                .filter(|&&(j, ..)| !(items[j].last < it.first || it.last < items[j].first))
                .map(|&(_, o, s)| (o, o + s))
                .collect();
            insertion_sort(&mut busy, |&b| b);
            let mut off = 0;
            for (a, b) in busy {
                if off + size <= a {
                    break;
                }
                off = off.max(b);
            }
            let top = tops[c].max(off + size);
            if top > max {
                continue;
            }
            let grow = top - tops[c];
            if best.is_none_or(|(g, ..)| grow < g) {
                best = Some((grow, c, off));
            }
        }
        let (c, off) = match best {
            Some((_, c, off)) => (c, off),
            None => {
                tops.push(0);
                placed.push(Vec::new());
                (tops.len() - 1, 0)
            }
        };
        tops[c] = tops[c].max(off + size);
        placed[c].push((i, off, size));
        at[i] = (c, off);
    }
    (tops, at)
}

// one allocation the plans bind, with its uses in plan order (the pair's steps, then the mid's)
struct Alloc {
    charge: Rc<Charge>,
    held: usize,
    fixed: bool,
    first: usize,
    last: usize,
    written_first: bool,
    in_pair: bool,
    in_mid: bool,
}

fn key<T>(p: *const T) -> usize {
    p as usize
}

fn note(
    ids: &mut HashMap<usize, usize>,
    allocs: &mut Vec<Alloc>,
    charge: &Rc<Charge>,
    i: usize,
    np: usize,
    write: bool,
) -> usize {
    let a = *ids.entry(key(Rc::as_ptr(charge))).or_insert_with(|| {
        allocs.push(Alloc {
            charge: charge.clone(),
            held: 0,
            fixed: false,
            first: i,
            last: i,
            written_first: write,
            in_pair: false,
            in_mid: false,
        });
        allocs.len() - 1
    });
    let u = &mut allocs[a];
    u.last = i;
    if i < np {
        u.in_pair = true;
    } else {
        u.in_mid = true;
    }
    a
}

enum Place {
    Kept(Buffer),
    Shared(usize, u64, u64),
}

enum Recipe {
    Compute {
        pipe: &'static str,
        groups: (u32, u32, u32),
        key: usize,
        bindings: Vec<Binding>,
        params: Vec<u8>,
        params_buffer: Option<Rc<Buffer>>,
        buffers: Vec<Place>,
    },
    Copy {
        src: Place,
        so: u64,
        dst: Place,
        dof: u64,
        size: u64,
    },
}

/// Rebinds the plans' plan-only tensors to shared buffers. `skip`: pair steps a carried pair leaves out; what they
/// touch stays where it is.
pub(crate) fn compact(gpu: &Gpu, pair: &mut [Step], mid: &mut [Step], skip: Option<&[bool]>) {
    let np = pair.len();
    let skipped = |i: usize| skip.is_some_and(|s| s.get(i).copied().unwrap_or(false));
    let mut ids: HashMap<usize, usize> = HashMap::new();
    let mut allocs: Vec<Alloc> = Vec::new();
    // step metadata and copied buffers already counted, by address; for a copied buffer, its entry in `copied`
    let mut seen: HashMap<usize, usize> = HashMap::new();
    let mut copied: Vec<(usize, usize, usize)> = Vec::new();
    let mut access: HashMap<usize, usize> = HashMap::new();
    let mut kernels: Vec<Vec<Access>> = Vec::new();
    let mut conflicts: Vec<(usize, usize)> = Vec::new();
    for (i, st) in pair.iter().chain(mid.iter()).enumerate() {
        match st {
            Step::Compute { pipe, meta, .. } => {
                let first_time = seen.insert(key(Rc::as_ptr(meta)), usize::MAX).is_none();
                let k = *access.entry(key(pipe.as_ptr())).or_insert_with(|| {
                    kernels.push(
                        super::pipeline::kernel_source(pipe).map(|(src, _)| bindings_access(&src)).unwrap_or_default(),
                    );
                    kernels.len() - 1
                });
                let out = meta.bindings.iter().position(|b| matches!(b, Binding::Params)).map(|p| p - 1);
                let mut bufs = meta.buffers.iter();
                let (mut rw, mut ro) = (Vec::new(), Vec::new());
                for (n, b) in meta.bindings.iter().enumerate() {
                    if !matches!(b, Binding::Buffer(_)) {
                        continue;
                    }
                    let Some(buf) = bufs.next() else { break };
                    let mode = kernels[k].get(n).copied().unwrap_or(Access::Other);
                    // a kernel's read-write scratch (split-K partials) is written before it is read, like the output
                    let writes = Some(n) == out || (mode == Access::ReadWrite && out.is_some_and(|o| n > o));
                    let a = note(&mut ids, &mut allocs, &buf.charge, i, np, writes);
                    let u = &mut allocs[a];
                    if first_time {
                        // references the plans hold; any other holder keeps the tensor in place
                        u.held += 1;
                    }
                    u.fixed |= !meta.rebindable || skipped(i) || mode == Access::Other;
                    match mode {
                        Access::ReadWrite => rw.push(a),
                        Access::Read => ro.push(a),
                        Access::Other => {}
                    }
                }
                for &a in &rw {
                    conflicts.extend(ro.iter().filter(|&&b| a != b).map(|&b| (a.min(b), a.max(b))));
                }
            }
            Step::Copy { src, dst, .. } => {
                let s = note(&mut ids, &mut allocs, &src.charge, i, np, false);
                let d = note(&mut ids, &mut allocs, &dst.charge, i, np, true);
                if s != d {
                    conflicts.push((s.min(d), s.max(d)));
                }
                for (b, a) in [(src, s), (dst, d)] {
                    allocs[a].fixed |= skipped(i);
                    let c = *seen.entry(key(Rc::as_ptr(b))).or_insert_with(|| {
                        copied.push((a, 0, Rc::strong_count(b)));
                        copied.len() - 1
                    });
                    copied[c].1 += 1;
                }
            }
        }
    }
    for (a, uses, count) in copied {
        allocs[a].held += 1;
        allocs[a].fixed |= uses != count;
    }
    let mut slot = vec![usize::MAX; allocs.len()];
    let mut items = Vec::new();
    for (a, u) in allocs.iter().enumerate() {
        // the plans' own references, plus the one in `allocs`
        let only_plans = Rc::strong_count(&u.charge) == u.held + 1;
        if !u.charge.is_tensor() || u.fixed || !u.written_first || !only_plans {
            continue;
        }
        // the mid stage runs again after the pair without it: what the pair hands over must last through every mid
        let last = if u.in_pair && u.in_mid { np + mid.len() } else { u.last };
        slot[a] = items.len();
        items.push(Item { size: u.charge.bytes, first: u.first, last });
    }
    drop(allocs);
    if items.len() < 2 {
        return;
    }
    let conflicts: Vec<(usize, usize)> = conflicts
        .into_iter()
        .filter(|&(a, b)| slot[a] != usize::MAX && slot[b] != usize::MAX)
        .map(|(a, b)| (slot[a].min(slot[b]), slot[a].max(slot[b])))
        .collect();
    let limits = gpu.device.limits();
    let align = limits.min_storage_buffer_offset_alignment.max(256) as u64;
    let (sizes, at) = pack(&items, &conflicts, align, limits.max_buffer_size);
    if sizes.iter().sum::<u64>() >= items.iter().map(|i| i.size).sum::<u64>() {
        return;
    }
    let moved = |b: &Buffer| ids.get(&key(Rc::as_ptr(&b.charge))).map(|&a| slot[a]).filter(|&s| s != usize::MAX);
    let spec = |b: &Buffer| match moved(b) {
        Some(s) => Place::Shared(at[s].0, at[s].1, b.size()),
        None => Place::Kept(b.clone()),
    };
    // the old steps go first: freed before the shared buffers are made, the build's tensors leave whole allocator
    // blocks behind instead of holes around the new buffers
    let placeholder = || Step::Copy { src: gpu.zero.clone(), so: 0, dst: gpu.zero.clone(), dof: 0, size: 0 };
    let mut recipes = Vec::new();
    for (i, st) in pair.iter_mut().chain(mid.iter_mut()).enumerate() {
        let touched = match &*st {
            Step::Compute { meta, .. } => meta.buffers.iter().any(|b| moved(b).is_some()),
            Step::Copy { src, dst, .. } => moved(src).is_some() || moved(dst).is_some(),
        };
        if !touched {
            continue;
        }
        let recipe = match std::mem::replace(st, placeholder()) {
            Step::Compute { pipe, groups, meta, .. } => Recipe::Compute {
                pipe,
                groups,
                key: key(Rc::as_ptr(&meta)),
                bindings: meta.bindings.clone(),
                params: meta.params.clone(),
                params_buffer: meta.params_buffer.clone(),
                buffers: meta.buffers.iter().map(spec).collect(),
            },
            Step::Copy { src, so, dst, dof, size } => Recipe::Copy { src: spec(&src), so, dst: spec(&dst), dof, size },
        };
        recipes.push((i, recipe));
    }
    super::readback::quiet_wait(&gpu.device, &gpu.queue);
    let shared: Vec<Rc<Buffer>> = sizes.iter().map(|&s| gpu.alloc_shared(s)).collect();
    let make = |p: Place| match p {
        Place::Kept(b) => b,
        Place::Shared(s, off, len) => shared[s].view(off, len),
    };
    seen.clear();
    let mut rebuilt: Vec<(wgpu::BindGroup, Rc<StepMeta>)> = Vec::new();
    for (i, recipe) in recipes {
        let step = match recipe {
            Recipe::Compute { pipe, groups, key, bindings, params, params_buffer, buffers } => {
                let r = *seen.entry(key).or_insert_with(|| {
                    let buffers: Vec<Buffer> = buffers.into_iter().map(make).collect();
                    let bg = gpu.rebind(pipe, &bindings, &buffers, params_buffer.as_deref());
                    rebuilt
                        .push((bg, Rc::new(StepMeta { bindings, params, params_buffer, buffers, rebindable: true })));
                    rebuilt.len() - 1
                });
                let (bg, meta) = rebuilt[r].clone();
                Step::Compute { pipe, bg, groups, meta }
            }
            Recipe::Copy { src, so, dst, dof, size } => {
                Step::Copy { src: Rc::new(make(src)), so, dst: Rc::new(make(dst)), dof, size }
            }
        };
        if i < np {
            pair[i] = step;
        } else {
            mid[i - np] = step;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_access_is_read_per_binding() {
        let src = "@group(0) @binding(0) var<storage, read> a: array<f16>;
@group(0) @binding(1)
var<storage, read_write> o: array<f16>;
@group(0) @binding(2) var<uniform> p: P;
@group(0) @binding(3) var t: texture_2d<f32>;
@group(0) @binding(4) var<storage> d: array<f32>;";
        let m = bindings_access(src);
        assert!(m[0] == Access::Read && m[1] == Access::ReadWrite && m[4] == Access::Read);
        assert!(m[2] == Access::Other && m[3] == Access::Other);
    }

    #[test]
    fn packed_items_overlap_only_when_never_needed_together() {
        let items = [
            Item { size: 1000, first: 0, last: 3 },
            Item { size: 600, first: 4, last: 6 },
            Item { size: 300, first: 2, last: 5 },
            Item { size: 900, first: 7, last: 9 },
            Item { size: 100, first: 5, last: 5 },
        ];
        let conflicts = [(1, 4)];
        let (sizes, at) = pack(&items, &conflicts, 256, 1 << 20);
        for i in 0..items.len() {
            assert_eq!(at[i].1 % 256, 0);
            assert!(at[i].1 + items[i].size <= sizes[at[i].0]);
            for j in i + 1..items.len() {
                let together = !(items[i].last < items[j].first || items[j].last < items[i].first);
                let same = at[i].0 == at[j].0;
                assert!(!(same && conflicts.contains(&(i, j))), "{i} and {j} conflict but share a buffer");
                let (a, b) = ((at[i].1, at[i].1 + items[i].size), (at[j].1, at[j].1 + items[j].size));
                assert!(!(same && together && a.0 < b.1 && b.0 < a.1), "{i} and {j} overlap while both needed");
            }
        }
        assert!(sizes.iter().sum::<u64>() < items.iter().map(|i| i.size.next_multiple_of(256)).sum::<u64>());
    }
}
