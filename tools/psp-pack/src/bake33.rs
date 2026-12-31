// SPDX-License-Identifier: Apache-2.0
//! s33 bake33: the player's two collision maps (ground.pak 0.25 m, stilwater.pak 2 m), city-wide.
//! USER: "a shitload of invisible colliders", bridge not crossable, tunnel solid. Causes in the old
//! bakers (fine.rs build_block, pak.rs LayerMap): every layer below -5.7 m dropped (the highway tunnel
//! road is at -13.2), every roofed layer under a 2 m-map roof dropped (underpasses), flood seeds only on
//! the lowest layer and per 64 m block, and the drawbridge leaves have no collision in the retail MOPP
//! data (movers) -> `mover_floor`.
//! New: layers per 0.25 m cell as before (retail collision, gap >= HEAD), then ONE city-wide flood from
//! the retail traffic lanes + sidewalks with the player's body width. Roofed layers stay when they are
//! joined to the outside by an opening wider than ~2.25 m, open along >= 30 % of their edge, or carry a
//! lane / sidewalk; rooms behind doors stay solid (the PSP draws none). The 2 m map is made from the
//! kept fine layers; samples without any keep the old value (roofs, sea floor).
//! Same algorithm as the offline checker _engine_scratch/psp/s33/bake33/tools/bake.cpp.
//! PSP_BAKE33=0 = the old maps.
use crate::fine::{CELL, TILE_N, clip, encode_tile, pack, q};
use crate::pak::HeightMap;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};

const BN: usize = 256; // cells per 64 m block side
const BLOCK: f32 = 64.0;
const WALL_INSET: f32 = 0.06;
const HEAD: i32 = 24; // 1.5 m, also the smallest gap between two stacks
const JUMP: i32 = 21;
const STEP: i32 = 9;
const WATER: i32 = -91; // -5.7 m
const MAXL: usize = 8;
const KEEP: usize = 4; // world.rs FINE_LAYERS (s33 walk33)
const INF: i16 = i16::MAX;
const WR: i32 = 4; // cells: half width of an opening that joins a roofed place to the outside
const FIT: u8 = 1;
const REACH: u8 = 2;
const KEPT: u8 = 4;
const SEED: u8 = 8;
const OPEN: u8 = 16;
const SEEN: u8 = 32;
const WIDE: u8 = 64;
const DROP: u8 = 128;
const D8: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

type Tri3 = [[f32; 3]; 3];

/// The new 2 m map (lower, upper), left here by ground_maps for main.rs' stilwater.pak writer (the
/// other users of the height maps keep the old ones).
pub static NEW2M: Mutex<Option<(HeightMap, HeightMap)>> = Mutex::new(None);

pub fn on() -> bool {
    std::env::var("PSP_BAKE33").map_or(true, |v| v.trim() != "0")
}

/// Retail movers with a drawn deck and no usable collision: the two drawbridge leaves (at rest = down).
const MOVERS: &[(&str, &str)] = &[("sr_chunk07", "dbridgerlcombob"), ("sr_chunk31", "dbridgedtcombob")];

/// vis33: colliders retail shows nothing for either: (chunk, instance).
const SKIP: &[(&str, u32)] = &[("sr_chunk12", 1229)]; // 20 m high invisible wall at (-227, 1.7, 348)

pub fn skipped(base: &str, inst: u32) -> bool {
    SKIP.iter().any(|s| s.0 == base && s.1 == inst) && on()
}

/// Render triangles of the movers of chunk `base` (their deck becomes solid in both maps).
pub fn mover_floor(base: &str, data: &[u8]) -> Vec<Tri3> {
    let mut out = Vec::new();
    if !on() || !MOVERS.iter().any(|m| m.0 == base) {
        return out;
    }
    let (Ok(l), Ok(chunk)) = (sr_chunk::layout::walk(data), sr_chunk::parse(data)) else { return out };
    for s in &l.static_records {
        let n = s.name.to_ascii_lowercase();
        if !MOVERS.iter().any(|m| m.0 == base && m.1 == n) {
            continue;
        }
        let Some(b) = data.get(s.at + 60..s.at + 64) else { continue };
        let i = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        for m in chunk.meshes.iter().filter(|m| m.instance as i64 == i as i64) {
            for sm in &m.submeshes {
                let r = sm.first_index as usize..(sm.first_index + sm.index_count) as usize;
                for t in m.indices[r].chunks_exact(3) {
                    out.push([0, 1, 2].map(|k| m.positions[t[k] as usize]));
                }
            }
        }
    }
    println!("bake33: {base}: {} mover triangles (drawbridge deck)", out.len());
    out
}

#[derive(Default)]
struct Blk {
    /// per row: BN + 1 running layer counts, + where the row starts
    off: Vec<u16>,
    row: Vec<u32>,
    l: Vec<(i16, i16)>,
    s: Vec<AtomicU8>,
}

struct City {
    ox: f32,
    oz: f32,
    bx: usize,
    bz: usize,
    blk: Vec<Blk>,
    /// 4 m grid: height of a lane / sidewalk below the water level near by (NAN = none)
    dry: Vec<f32>,
}

#[derive(Clone, Copy)]
struct Cell<'a> {
    l: &'a [(i16, i16)],
    s: &'a [AtomicU8],
}

impl Cell<'_> {
    fn has(&self, k: usize, f: u8) -> bool {
        self.s[k].load(Relaxed) & f != 0
    }
    fn set(&self, k: usize, f: u8) {
        self.s[k].fetch_or(f, Relaxed);
    }
    fn roofed(&self, k: usize) -> bool {
        self.l[k].1 != INF
    }
    /// The layer the player's feet at `f` find with step / jump `st` (world.rs Fine::pick).
    fn pick(&self, f: i32, st: i32) -> Option<usize> {
        (0..self.l.len()).rev().find(|&k| self.l[k].0 as i32 <= f + st && self.l[k].1 as i32 >= f.max(self.l[k].0 as i32) + HEAD)
    }
    /// The kept layer that continues a floor at height `t`.
    fn same(&self, t: i16) -> Option<usize> {
        (0..self.l.len()).find(|&k| (self.l[k].0 as i32 - t as i32).abs() <= JUMP && self.has(k, KEPT))
    }
}

type Node = (i32, i32, u8);

impl City {
    fn cell(&self, x: i32, z: i32) -> Cell<'_> {
        let none = Cell { l: &[], s: &[] };
        if x < 0 || z < 0 {
            return none;
        }
        let (bx, bz) = (x as usize / BN, z as usize / BN);
        if bx >= self.bx || bz >= self.bz {
            return none;
        }
        let b = &self.blk[bz * self.bx + bx];
        if b.off.is_empty() {
            return none;
        }
        let (i, j) = (x as usize % BN, z as usize % BN);
        let r = b.row[j] as usize;
        let (a, e) = (r + b.off[j * (BN + 1) + i] as usize, r + b.off[j * (BN + 1) + i + 1] as usize);
        Cell { l: &b.l[a..e], s: &b.s[a..e] }
    }

    fn dry_at(&self, x: f32, z: f32) -> Option<f32> {
        let (i, j) = (((x - self.ox) / 4.0) as usize, ((z - self.oz) / 4.0) as usize);
        self.dry.get(j * self.bx * 16 + i).copied().filter(|h| !h.is_nan())
    }

    /// Inside the church (USER s10: enter it; church.pak draws the interior, missions tss01 / tss02 play there).
    fn church(&self, x: i32, z: i32) -> bool {
        let (x, z) = (self.ox + (x as f32 + 0.5) * CELL, self.oz + (z as f32 + 0.5) * CELL);
        (726.0..=780.0).contains(&x) && (54.0..=104.0).contains(&z)
    }

    /// Every cell with layers, in parallel.
    fn each(&self, f: impl Fn(i32, i32, Cell) + Sync) {
        par(self.bx * self.bz, |b| {
            if self.blk[b].off.is_empty() {
                return;
            }
            self.each_in(b, &f);
        });
    }
    /// Every cell with layers, in order (deterministic).
    fn each_seq(&self, mut f: impl FnMut(i32, i32, Cell)) {
        for b in 0..self.bx * self.bz {
            if !self.blk[b].off.is_empty() {
                self.each_in(b, &mut f);
            }
        }
    }
    fn each_in(&self, b: usize, mut f: impl FnMut(i32, i32, Cell)) {
        let (x0, z0) = ((b % self.bx * BN) as i32, (b / self.bx * BN) as i32);
        for j in 0..BN as i32 {
            for i in 0..BN as i32 {
                let c = self.cell(x0 + i, z0 + j);
                if !c.l.is_empty() {
                    f(x0 + i, z0 + j, c);
                }
            }
        }
    }
}

fn par(n: usize, f: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Relaxed);
                    if k >= n {
                        break;
                    }
                    f(k);
                }
            });
        }
    });
}

/// The standable layers of one 64 m block (stack top, bottom of the next stack).
fn layers(tris: &[Tri3], idx: &[u32], rx: f32, rz: f32, city: &City) -> Blk {
    let rn = BN;
    let mut ent: Vec<(u32, i16, i16, u8)> = Vec::new(); // cell, bottom, top, 0 floor / 1 underside / 2 wall
    let range = |mn: f32, mx: f32, r: f32| {
        let a = ((mn - r) / CELL).floor().max(0.0) as usize;
        let b = (((mx - r) / CELL).floor() as i64).clamp(0, rn as i64 - 1) as usize;
        (a, b)
    };
    for &ti in idx {
        let [a, b, c] = tris[ti as usize];
        let (mnx, mxx) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
        let (mnz, mxz) = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
        if mxx < rx || mnx >= rx + BLOCK || mxz < rz || mnz >= rz + BLOCK {
            continue;
        }
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-9 {
            continue;
        }
        let ny = n[1] / l;
        let ((i0, i1), (j0, j1)) = (range(mnx, mxx, rx), range(mnz, mxz, rz));
        if ny.abs() < 0.35 {
            for j in j0..=j1 {
                let z0 = rz + j as f32 * CELL;
                let pz = clip(&[a, b, c], 2, z0, z0 + CELL - 1e-3);
                if pz.is_empty() {
                    continue;
                }
                for i in i0..=i1 {
                    let x0 = rx + i as f32 * CELL;
                    let p = clip(&pz, 0, x0, x0 + CELL - 1e-3);
                    if p.is_empty() {
                        continue;
                    }
                    let ext = |k: usize| p.iter().fold((1e9f32, -1e9f32), |(a, b), q| (a.min(q[k]), b.max(q[k])));
                    let ((ax, bx), (az, bz), (lo, hi)) = (ext(0), ext(2), ext(1));
                    // only grazing a cell corner: not blocked (s10)
                    if (bx <= x0 + WALL_INSET || ax >= x0 + CELL - WALL_INSET) && (bz <= z0 + WALL_INSET || az >= z0 + CELL - WALL_INSET) {
                        continue;
                    }
                    ent.push(((j * rn + i) as u32, q(lo), q(hi), 2));
                }
            }
            continue;
        }
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-7 {
            continue;
        }
        let kind = (ny < 0.0) as u8;
        let mut hit = false;
        for j in j0..=j1 {
            let pz = rz + (j as f32 + 0.5) * CELL;
            for i in i0..=i1 {
                let px = rx + (i as f32 + 0.5) * CELL;
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                let w0 = 1.0 - w1 - w2;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let h = q(a[1] * w0 + b[1] * w1 + c[1] * w2);
                    ent.push(((j * rn + i) as u32, h, h, kind));
                    hit = true;
                }
            }
        }
        if !hit {
            let (gx, gz) = ((a[0] + b[0] + c[0]) / 3.0, (a[2] + b[2] + c[2]) / 3.0);
            let (i, j) = (((gx - rx) / CELL).floor(), ((gz - rz) / CELL).floor());
            if i >= 0.0 && j >= 0.0 && (i as usize) < rn && (j as usize) < rn {
                let h = q((a[1] + b[1] + c[1]) / 3.0);
                ent.push(((j as usize * rn + i as usize) as u32, h, h, kind));
            }
        }
    }
    ent.sort_unstable();
    let mut out = Blk { off: Vec::with_capacity(BN * (BN + 1)), row: Vec::with_capacity(BN), l: Vec::new(), s: Vec::new() };
    let mut k = 0;
    let (mut spans, mut st): (Vec<(i16, i16)>, Vec<(i16, i16)>) = (Vec::new(), Vec::new());
    for j in 0..BN {
        out.row.push(out.l.len() as u32);
        let start = out.l.len();
        for i in 0..BN {
            out.off.push((out.l.len() - start) as u16);
            let cell = (j * rn + i) as u32;
            let mut e = k;
            while e < ent.len() && ent[e].0 == cell {
                e += 1;
            }
            if e == k {
                continue;
            }
            let here = &ent[k..e];
            k = e;
            spans.clear();
            // an underside is solid up to the next floor above it
            spans.extend(here.iter().map(|x| if x.3 == 1 { (x.1, here.iter().filter(|u| u.3 == 0 && u.1 >= x.1).map(|u| u.1).min().unwrap_or(x.1)) } else { (x.1, x.2) }));
            spans.sort_unstable();
            st.clear();
            let (mut b0, mut g) = spans[0];
            for &(b1, t1) in &spans[1..] {
                if (b1 as i32 - g as i32) < HEAD {
                    g = g.max(t1);
                } else {
                    st.push((b0, g));
                    (b0, g) = (b1, t1);
                }
            }
            st.push((b0, g));
            // below the water level only near a lane / sidewalk down there (the highway tunnel)
            let dry = city.dry_at(rx + (i as f32 + 0.5) * CELL, rz + (j as f32 + 0.5) * CELL);
            let mut m = 0;
            for s in 0..st.len() {
                let t = st[s].1;
                if m == MAXL {
                    break;
                }
                if t as i32 <= WATER && !dry.is_some_and(|d| (t as f32 / 16.0 - d).abs() < 6.0) {
                    continue;
                }
                out.l.push((t, st.get(s + 1).map_or(INF, |n| n.0)));
                m += 1;
            }
            if m == 0 && dry.is_none() {
                out.l.push((st[st.len() - 1].1, INF)); // the sea floor
            }
        }
        out.off.push((out.l.len() - start) as u16);
    }
    out.l.shrink_to_fit();
    out.s = out.l.iter().map(|_| AtomicU8::new(0)).collect();
    out
}

/// Build ground.pak at `out_path` and the new 2 m map (lower, upper). `lanes` / `sides`: points on the
/// retail lanes (feet height) and sidewalks; `hm` / `upper`: the old 2 m map.
pub fn build(tris: &[Tri3], lanes: &[[f32; 3]], sides: &[[f32; 3]], hm: &HeightMap, upper: Option<&HeightMap>, out_path: &str) -> (HeightMap, HeightMap) {
    let t0 = std::time::Instant::now();
    let sec = || t0.elapsed().as_secs_f32();
    let (bx, bz) = (hm.tx, hm.tz);
    let mut city = City { ox: hm.ox, oz: hm.oz, bx, bz, blk: Vec::new(), dry: vec![f32::NAN; bx * bz * 256] };
    let (dw, dh) = (bx as i32 * 16, bz as i32 * 16);
    let mut dd = vec![1e9f32; city.dry.len()];
    for p in lanes.iter().chain(sides).filter(|p| p[1] < -4.5) {
        let (cx, cz) = (((p[0] - city.ox) / 4.0) as i32, ((p[2] - city.oz) / 4.0) as i32);
        for z in (cz - 6).max(0)..=(cz + 6).min(dh - 1) {
            for x in (cx - 6).max(0)..=(cx + 6).min(dw - 1) {
                let (d, k) = ((((x - cx).pow(2) + (z - cz).pow(2)) as f32).sqrt(), (z * dw + x) as usize);
                if d <= 6.0 && d < dd[k] {
                    dd[k] = d;
                    city.dry[k] = p[1];
                }
            }
        }
    }
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); bx * bz];
    for (k, t) in tris.iter().enumerate() {
        let b = |v: f32, o: f32, n: usize| (((v - o) / BLOCK).floor() as i64).clamp(0, n as i64 - 1) as usize;
        let ext = |c: usize| (t[0][c].min(t[1][c]).min(t[2][c]), t[0][c].max(t[1][c]).max(t[2][c]));
        let ((x0, x1), (z0, z1)) = (ext(0), ext(2));
        for z in b(z0, city.oz, bz)..=b(z1, city.oz, bz) {
            for x in b(x0, city.ox, bx)..=b(x1, city.ox, bx) {
                buckets[z * bx + x].push(k as u32);
            }
        }
    }
    let slots: Vec<Mutex<Blk>> = (0..bx * bz).map(|_| Mutex::new(Blk::default())).collect();
    par(bx * bz, |i| {
        if !buckets[i].is_empty() {
            *slots[i].lock().unwrap() = layers(tris, &buckets[i], city.ox + (i % bx) as f32 * BLOCK, city.oz + (i / bx) as f32 * BLOCK, &city);
        }
    });
    drop(buckets);
    city.blk = slots.into_iter().map(|m| m.into_inner().unwrap()).collect();
    println!("bake33: {:.1}M layers, {:.1}s", city.blk.iter().map(|b| b.l.len()).sum::<usize>() as f64 / 1e6, sec());

    // the body fits: the 4 probes of game.rs (0.25 m) find a floor
    city.each(|x, z, c| {
        for k in 0..c.l.len() {
            let t = c.l[k].0 as i32;
            if c.l[k].1 as i32 >= t + HEAD && D8[..4].iter().all(|d| city.cell(x + d.0, z + d.1).pick(t, STEP).is_some()) {
                c.set(k, FIT);
            }
        }
    });
    let mut queue: VecDeque<Node> = VecDeque::new();
    let mut miss = [0usize; 2];
    for (p, lane) in lanes.iter().map(|p| (p, true)).chain(sides.iter().map(|p| (p, false))) {
        let (x, z) = (((p[0] - city.ox) / CELL).floor() as i32, ((p[2] - city.oz) / CELL).floor() as i32);
        let (y, c) = ((p[1] * 16.0).round() as i32, city.cell(x, z));
        let (mut best, mut bd) = (None, if lane { 24 } else { 20 });
        for k in 0..c.l.len() {
            let d = (c.l[k].0 as i32 - y).abs();
            if d <= bd && c.l[k].1 as i32 - c.l[k].0 as i32 >= HEAD {
                (best, bd) = (Some(k), d);
            }
        }
        let Some(k) = best else {
            miss[lane as usize] += 1;
            continue;
        };
        if !c.has(k, REACH) {
            c.set(k, REACH | KEPT);
            queue.push_back((x, z, k as u8));
        }
        c.set(k, SEED);
    }
    println!("bake33: {} seeds, without a floor: {} lane, {} sidewalk points", queue.len(), miss[1], miss[0]);
    while let Some((x, z, k)) = queue.pop_front() {
        let f = city.cell(x, z).l[k as usize].0 as i32;
        for (n, d) in D8.iter().enumerate() {
            let m = city.cell(x + d.0, z + d.1);
            for st in [STEP, JUMP] {
                let Some(t) = m.pick(f, st) else { continue };
                m.set(t, KEPT);
                if n < 4 && m.has(t, FIT) && !m.has(t, REACH) {
                    m.set(t, REACH);
                    queue.push_back((x + d.0, z + d.1, t as u8));
                }
            }
        }
    }
    println!("bake33: flood {:.1}s", sec());

    // which roofed layers belong to the outside
    city.each(|x, z, c| {
        for k in (0..c.l.len()).filter(|&k| c.has(k, KEPT) && c.roofed(k)) {
            if (-WR..=WR).all(|a| (-WR..=WR).all(|b| (a, b) == (0, 0) || city.cell(x + a, z + b).same(c.l[k].0).is_some())) {
                c.set(k, WIDE);
            }
        }
    });
    city.each_seq(|x, z, c| {
        for k in (0..c.l.len()).filter(|&k| c.has(k, KEPT)) {
            if c.roofed(k) {
                if c.has(k, SEED) || city.church(x, z) {
                    c.set(k, OPEN);
                    queue.push_back((x, z, k as u8));
                }
                continue;
            }
            c.set(k, OPEN);
            if D8[..4].iter().any(|d| {
                let m = city.cell(x + d.0, z + d.1);
                m.same(c.l[k].0).is_some_and(|t| m.roofed(t))
            }) {
                queue.push_back((x, z, k as u8));
            }
        }
    });
    while let Some((x, z, k)) = queue.pop_front() {
        let t = city.cell(x, z).l[k as usize].0;
        for d in &D8[..4] {
            let m = city.cell(x + d.0, z + d.1);
            if let Some(n) = m.same(t).filter(|&n| !m.has(n, OPEN) && m.has(n, WIDE)) {
                m.set(n, OPEN);
                queue.push_back((x + d.0, z + d.1, n as u8));
            }
        }
    }
    // the narrow rest along walls and round posts, and 1 m in from the open sky
    let mut grow: VecDeque<(Node, i32)> = VecDeque::new();
    city.each_seq(|x, z, c| {
        for k in (0..c.l.len()).filter(|&k| c.has(k, KEPT) && c.has(k, OPEN)) {
            if D8[..4].iter().any(|d| {
                let m = city.cell(x + d.0, z + d.1);
                m.same(c.l[k].0).is_some_and(|t| !m.has(t, OPEN))
            }) {
                grow.push_back(((x, z, k as u8), if c.roofed(k) { WR + 2 } else { 4 }));
            }
        }
    });
    while let Some(((x, z, k), n)) = grow.pop_front() {
        if n == 0 {
            continue;
        }
        let t = city.cell(x, z).l[k as usize].0;
        for d in &D8[..4] {
            let m = city.cell(x + d.0, z + d.1);
            if let Some(s) = m.same(t).filter(|&s| !m.has(s, OPEN)) {
                m.set(s, OPEN);
                grow.push_back(((x + d.0, z + d.1, s as u8), n - 1));
            }
        }
    }
    // pavilions / stations on posts: closed parts open along >= 30 % of their edge
    let mut part: Vec<Node> = Vec::new();
    city.each_seq(|x, z, c| {
        for k in 0..c.l.len() {
            if !c.has(k, KEPT) || c.has(k, OPEN | DROP) {
                continue;
            }
            c.set(k, DROP);
            part.clear();
            part.push((x, z, k as u8));
            let (mut edge, mut open, mut a) = (0usize, 0usize, 0);
            while a < part.len() {
                let (px, pz, pk) = part[a];
                a += 1;
                let t = city.cell(px, pz).l[pk as usize].0;
                for d in &D8[..4] {
                    let m = city.cell(px + d.0, pz + d.1);
                    match m.same(t) {
                        None => edge += 1,
                        Some(n) if m.has(n, OPEN) => {
                            edge += 1;
                            open += 1;
                        }
                        Some(n) if !m.has(n, DROP) => {
                            m.set(n, DROP);
                            part.push((px + d.0, pz + d.1, n as u8));
                        }
                        _ => {}
                    }
                }
            }
            if open * 10 >= edge * 3 {
                for &(px, pz, pk) in &part {
                    city.cell(px, pz).set(pk as usize, SEEN);
                }
            }
        }
    });
    city.each(|_, _, c| {
        for k in 0..c.l.len() {
            if c.has(k, SEEN) {
                c.set(k, OPEN);
            }
        }
    });
    println!("bake33: roofs {:.1}s", sec());
    write_fine(&city, out_path);
    let r = coarse(&city, &hm.flatten_spikes(), upper);
    println!("bake33: done {:.1}s", sec());
    r
}

fn kept(c: &Cell, k: usize) -> bool {
    c.has(k, KEPT) && c.has(k, OPEN)
}

/// The raw ground.pak tile (tx, tz), None = nothing to stand on. + cells that had more than KEEP layers
fn tile(city: &City, tx: usize, tz: usize) -> (Option<Vec<u8>>, usize) {
    let mut cells: Vec<Vec<(i16, i16)>> = vec![Vec::new(); TILE_N * TILE_N];
    let (mut land, mut over) = (false, 0);
    for j in 0..TILE_N {
        for i in 0..TILE_N {
            let c = city.cell((tx * TILE_N + i) as i32, (tz * TILE_N + j) as i32);
            let mut ks: Vec<usize> = (0..c.l.len()).filter(|&k| kept(&c, k)).collect();
            over += (ks.len() > KEEP) as usize;
            while ks.len() > KEEP {
                // the highest one without a lane / sidewalk goes first
                let d = ks.iter().rposition(|&k| !c.has(k, SEED)).unwrap_or(ks.len() - 1);
                ks.remove(d);
            }
            land |= ks.iter().any(|&k| c.l[k].0 as i32 > WATER) || !ks.is_empty() && !city.dry[(tz * 4 + j / 16) * city.bx * 16 + tx * 4 + i / 16].is_nan();
            cells[j * TILE_N + i] = ks.iter().map(|&k| c.l[k]).collect();
        }
    }
    (land.then(|| encode_tile(&cells)), over)
}

fn write_fine(city: &City, path: &str) {
    let (tx_n, tz_n) = (city.bx * 4, city.bz * 4);
    let slots: Vec<Mutex<Option<(usize, Vec<u8>)>>> = (0..tx_n * tz_n).map(|_| Mutex::new(None)).collect();
    let over = AtomicUsize::new(0);
    par(tx_n * tz_n, |i| {
        let (tx, tz) = (i % tx_n, i / tx_n);
        if !city.blk[tz / 4 * city.bx + tx / 4].off.is_empty() {
            let (raw, o) = tile(city, tx, tz);
            over.fetch_add(o, Relaxed);
            *slots[i].lock().unwrap() = raw.map(|r| (r.len(), pack(&r)));
        }
    });
    let mut tiles: Vec<Option<(usize, Vec<u8>)>> = slots.into_iter().map(|m| m.into_inner().unwrap()).collect();
    // solid land tiles next to used ones are written too (all cells empty): no fallback to the 2 m map there
    let solid: Vec<usize> = (0..tiles.len())
        .filter(|&i| {
            let (tx, tz) = ((i % tx_n) as i32, (i / tx_n) as i32);
            let at = |x: i32, z: i32| x >= 0 && z >= 0 && x < tx_n as i32 && z < tz_n as i32 && tiles[z as usize * tx_n + x as usize].is_some();
            tiles[i].is_none()
                && D8.iter().any(|d| at(tx + d.0, tz + d.1))
                && (0..TILE_N as i32).step_by(4).any(|j| (0..TILE_N as i32).step_by(4).any(|k| city.cell(tx * TILE_N as i32 + k, tz * TILE_N as i32 + j).l.last().is_some_and(|l| l.0 as i32 > WATER)))
        })
        .collect();
    for &i in &solid {
        let mut raw = vec![255u8; 8 + 2 * TILE_N * TILE_N];
        raw[..8].copy_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
        tiles[i] = Some((raw.len(), pack(&raw)));
    }
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(b"SWF1");
    b.extend_from_slice(&1u32.to_le_bytes());
    for v in [city.ox, city.oz, CELL] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [TILE_N, tx_n, tz_n] {
        b.extend_from_slice(&(v as u32).to_le_bytes());
    }
    let table = b.len();
    b.resize(table + tiles.len() * 12, 0);
    let (mut raw_total, mut max_raw, mut used) = (0usize, 0usize, 0usize);
    for (i, t) in tiles.iter().enumerate() {
        let Some((raw, p)) = t else { continue };
        while b.len() % 4 != 0 {
            b.push(0);
        }
        let off = b.len() as u32;
        b.extend_from_slice(p);
        for (k, v) in [off, p.len() as u32, *raw as u32].iter().enumerate() {
            b[table + i * 12 + k * 4..table + i * 12 + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        (raw_total, max_raw, used) = (raw_total + raw, max_raw.max(*raw), used + 1);
    }
    std::fs::write(path, &b).expect("write ground.pak");
    println!(
        "bake33: {path}: {used} tiles ({} solid border), {} cells with more than {KEEP} layers, raw {:.1} MiB (max tile {max_raw} B), file {:.1} MiB",
        solid.len(),
        over.load(Relaxed),
        raw_total as f64 / 1048576.0,
        b.len() as f64 / 1048576.0
    );
}

/// The 2 m map (fallback of the player / cars, camera, peds) from the kept fine layers.
fn coarse(city: &City, hm: &HeightMap, upper: Option<&HeightMap>) -> (HeightMap, HeightMap) {
    let n = crate::pak::TILE_N;
    let blank = || HeightMap { ox: hm.ox, oz: hm.oz, tx: hm.tx, tz: hm.tz, tiles: vec![None; hm.tx * hm.tz], lowest: false };
    let (mut lo, mut hi) = (blank(), blank());
    let (mut old, mut two, mut more) = (0usize, 0usize, 0usize);
    for sz in 0..hm.tz * n {
        for sx in 0..hm.tx * n {
            let mut v: Vec<(i16, bool)> = Vec::new();
            for j in 0..8 {
                for i in 0..8 {
                    let c = city.cell((sx * 8 + i) as i32, (sz * 8 + j) as i32);
                    v.extend((0..c.l.len()).filter(|&k| kept(&c, k)).map(|k| (c.l[k].0, c.has(k, SEED))));
                }
            }
            v.sort_unstable();
            // levels: (median height, cells, carries a lane / sidewalk)
            let mut lv: Vec<(i16, usize, bool)> = Vec::new();
            let mut a = 0;
            while a < v.len() {
                let mut b = a + 1;
                while b < v.len() && v[b].0 as i32 - (v[b - 1].0 as i32) < 20 {
                    b += 1;
                }
                lv.push((v[(a + b) / 2].0, b - a, v[a..b].iter().any(|x| x.1)));
                a = b;
            }
            let need = if lv.len() > 1 { 16 } else { 28 };
            lv.retain(|l| l.2 || l.1 >= need);
            let mut put = |m: &mut HeightMap, h: i16| {
                let t = m.tiles[(sz / n) * hm.tx + sx / n].get_or_insert_with(|| vec![i16::MIN; n * n]);
                t[(sz % n) * n + sx % n] = h;
            };
            if lv.is_empty() {
                let raw = |m: &HeightMap| m.tiles[(sz / n) * hm.tx + sx / n].as_ref().map(|t| t[(sz % n) * n + sx % n]).filter(|&h| h != i16::MIN);
                if let Some(h) = raw(hm) {
                    put(&mut lo, h);
                }
                if let Some(h) = upper.and_then(raw) {
                    put(&mut hi, h);
                }
                old += 1;
                continue;
            }
            if lv.len() > 2 {
                more += 1;
                lv.sort_by_key(|l| !l.2); // stable: lanes / sidewalks first, then the lowest
                lv.truncate(2);
                lv.sort_by_key(|l| l.0);
            }
            put(&mut lo, lv[0].0);
            if let Some(l) = lv.get(1) {
                put(&mut hi, l.0);
                two += 1;
            }
        }
    }
    println!("bake33: 2 m map: {two} samples with two levels, {more} had more, {old} without a kept layer (old value)");
    (lo, hi)
}

/// The new 2 m map as raw i16 rows (lower, then upper; i16::MIN = none) for the offline tools.
pub fn dump2m(lo: &HeightMap, up: &HeightMap, path: &str) {
    let n = crate::pak::TILE_N;
    let mut b = Vec::new();
    for m in [lo, up] {
        for sz in 0..m.tz * n {
            for sx in 0..m.tx * n {
                let v = m.tiles[(sz / n) * m.tx + sx / n].as_ref().map_or(i16::MIN, |t| t[(sz % n) * n + sx % n]);
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    std::fs::write(path, &b).expect("write 2 m dump");
}
