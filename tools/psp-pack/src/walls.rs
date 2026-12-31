// SPDX-License-Identifier: Apache-2.0
//! s31 bld31: full-detail near walls.
//! `psp-pack <packfiles> walldump <out.bin> x,z,r [x,z,r ..]`: every `_al` (kind 0) and full-chunk (kind 1
//! building / ground, 2 prop) triangle round the points + their textures, for the offline python checks.
use crate::{V, lower, stem};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use std::io::Write;

pub fn walldump(packs: &PackSet, out: &str, pts: &[[f32; 3]]) {
    let read = |n: &str| packs.read(&lower(n)).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    let mut files: Vec<(String, String, u8)> = Vec::new();
    for c in city.exterior_chunks() {
        let Some(al) = &c.distant else { continue };
        files.push((lower(al), lower(&c.name), 0));
        files.push((lower(&c.name), lower(&c.name), 1));
    }
    files.sort();
    files.dedup();
    let all: Vec<String> = files.iter().filter(|f| f.2 == 1).map(|f| f.0.clone()).collect();
    let (_, low, _) = crate::ground_maps(packs, &all, [-3000.0, -3000.0], [3000.0, 3000.0]);
    let mut names: Vec<(String, Vec<String>)> = Vec::new();
    let mut index: HashMap<String, u16> = HashMap::new();
    let mut b: Vec<u8> = Vec::new();
    let mut census: HashMap<(i32, i32), [usize; 4]> = HashMap::new();
    let mut n = 0u32;
    for (f, base, full) in &files {
        let Some(d) = read(&format!("{f}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let pegs = if *full == 1 { vec![format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()] } else { vec!["sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned(), format!("{base}.peg_xbox2")] };
        for (mi, m) in ch.meshes.iter().enumerate() {
            if m.uvs.len() != m.positions.len() {
                continue;
            }
            let ground = crate::ground_under(&low, m.bounds_min, m.bounds_max);
            for (si, sm) in m.submeshes.iter().enumerate() {
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                if sm.flags & skip != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let name = lower(&ch.textures[ti]);
                let kind = if *full == 0 { 0u8 } else if crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name) { 2 } else { 1 };
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                    let tv = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] });
                    if tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) {
                        continue;
                    }
                    let c = [(tv[0].p[0] + tv[1].p[0] + tv[2].p[0]) / 3.0, (tv[0].p[1] + tv[1].p[1] + tv[2].p[1]) / 3.0, (tv[0].p[2] + tv[1].p[2] + tv[2].p[2]) / 3.0];
                    if kind < 2 && crate::church::is_wall(&tv) {
                        let e = census.entry(((c[0] / 64.0).floor() as i32, (c[2] / 64.0).floor() as i32)).or_default();
                        e[kind as usize] += 1;
                        if low.get(c[0], c[2]).is_some_and(|g| c[1] - g < 8.0) {
                            e[2 + kind as usize] += 1;
                        }
                    }
                    if !pts.iter().any(|p| tv.iter().any(|v| (v.p[0] - p[0]).abs() < p[2] && (v.p[2] - p[1]).abs() < p[2])) {
                        continue;
                    }
                    let key = format!("{}{name}", if *full == 0 { "al:" } else { "" });
                    let id = *index.entry(key.clone()).or_insert_with(|| {
                        names.push((key, pegs.clone()));
                        (names.len() - 1) as u16
                    });
                    b.extend_from_slice(&id.to_le_bytes());
                    b.push(kind);
                    b.push((sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0) as u8);
                    b.extend_from_slice(&((mi as u32) << 8 | si as u32 & 255).to_le_bytes());
                    for v in &tv {
                        for x in v.p.iter().chain(&v.n).chain(&v.uv) {
                            b.extend_from_slice(&x.to_le_bytes());
                        }
                    }
                    n += 1;
                }
            }
        }
    }
    std::fs::write(out, &b).expect("write");
    let mut t = Vec::new();
    let mut cache35: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new(); // s35 build35
    for (key, pegs) in &names {
        let name = key.strip_prefix("al:").unwrap_or(key);
        let mut found = None;
        for p in pegs {
            let Some((d, es)) = cache35.entry(p.clone()).or_insert_with(|| { let d = read(p)?; let es = sr_formats::peg::entries(&d).ok()?; Some((d, es)) }) else { continue };
            let e = es.iter().find(|e| lower(&e.name) == *name).or_else(|| es.iter().find(|e| stem(&lower(&e.name)) == stem(name) && !lower(&e.name).ends_with(".tgn")));
            if let Some(Ok(x)) = e.map(|e| sr_formats::peg::decode(d, e)) {
                found = Some(x);
                break;
            }
        }
        let (w, h, px) = found.map_or((1, 1, vec![255, 0, 255, 255]), |x| (x.width, x.height, x.rgba));
        println!("tex {key} {w}x{h}");
        t.extend_from_slice(&(w as u32).to_le_bytes());
        t.extend_from_slice(&(h as u32).to_le_bytes());
        t.extend_from_slice(&(key.len() as u32).to_le_bytes());
        t.extend_from_slice(key.as_bytes());
        t.extend_from_slice(&px);
    }
    std::fs::File::create(format!("{out}.tex")).and_then(|mut f| f.write_all(&t)).expect("write tex");
    let mut c: Vec<_> = census.into_iter().collect();
    c.sort();
    for (k, e) in c {
        println!("cell {} {} al {} full {} al8 {} full8 {}", k.0, k.1, e[0], e[1], e[2], e[3]);
    }
    println!("walldump: {n} tris, {} textures", names.len());
}

// ---------------------------------------------------------------------------------------------
// s31 bld31: walls.pak. The city the PSP draws is retail's distant `_al` layer: one 128 px atlas per building =
// ~2.8 texels per metre, magnified 40-80x when the camera stands at a wall (tss_intro alley, every street walk).
// Retail swaps in the full chunk there: a few big quads with tiling brick / window / door textures. walls.pak holds
// exactly those full-chunk triangles a street-level eye can see within RANGE (marked by casting rays from a grid of
// outdoor eyes), in TILE m tiles; src/walls.rs streams and draws them near the camera. `push_al` moves the `_al`
// walls of stilwater.pak's fine records behind them.
//
// File (LE): 0 "SWW1", 4 version 1, 8 tex count, 12 tex table off, 16 tile count, 20 tile table off, 24 f32 tile m, 28 0.
//   texture (16 B): u16 w, u16 h, u8 levels, u8 flags (1 alpha, 2 = 4-bit), u16 0, u32 off, u32 bytes
//     (at off: the CLUT (64 B / 1024 B), then the swizzled levels, each 16-aligned)
//   tile (16 B, sorted by key): u32 key ((iz + 4096) << 16 | (ix + 4096)), u32 off, u32 bytes, u32 triangles
//   tile blob: f32 centre[3], f32 half[3], u32 verts, u32 batches, u32 index offset, u32 tris, pad to 48;
//     vertices (12 B, as stilwater.pak) at 48; indices u16; batches at the end (4-aligned): u16 tex, u16 flags
//     (1 alpha), f32 uv scale, u32 first index, u32 index count.
// ---------------------------------------------------------------------------------------------
use crate::pak::HeightMap;
use crate::texture;
pub use crate::wallmerge::{TILE, WTri};

/// Streets with a bigger budget (x, z, radius, factor): the tss_intro alley, the church / spawn streets.
const FIRST: [[f32; 4]; 2] = [[560.0, 280.0, 45.0, 2.6], [700.0, 90.0, 60.0, 1.6]];
/// How far an eye looks for walls (m).
const RANGE: f32 = 26.0;
/// Nothing higher than this above the street.
const BAND: f32 = 15.0;

pub fn on() -> bool {
    std::env::var("PSP_BLD31").map_or(true, |v| v != "0")
}

fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

pub struct Sel {
    pub tris: Vec<WTri>,
    names: Vec<(String, Vec<String>)>,
}

const SKIP: u32 = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;

pub(crate) fn bad_name(n: &str) -> bool {
    ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| n.starts_with(p))
}

/// Compact source triangle: corners + chunk / running number inside the chunk.
struct P {
    p: [[f32; 3]; 3],
    id: u32,
    chunk: u16,
    /// 0 can be marked, 1 only blocks (props), 2 see-through (marked, does not block)
    kind: u8,
}

/// Walk every usable triangle of a full chunk: f(running number, corners, texture index, alpha, is prop).
pub(crate) fn each(ch: &sr_chunk::Chunk, low: &HeightMap, mut f: impl FnMut(u32, [V; 3], usize, bool, bool)) {
    let mut n = 0u32;
    for m in &ch.meshes {
        if m.uvs.len() != m.positions.len() {
            continue;
        }
        let ground = crate::ground_under(low, m.bounds_min, m.bounds_max);
        for sm in &m.submeshes {
            if sm.flags & SKIP != 0 {
                continue;
            }
            let Some(ti) = sm.texture else { continue };
            let name = lower(&ch.textures[ti]);
            let prop = crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name);
            let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
            if bad_name(&name) {
                continue;
            }
            for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                let tv = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] });
                n += 1;
                if tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) {
                    continue;
                }
                f(n - 1, tv, ti, alpha, prop);
            }
        }
    }
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// Moeller-Trumbore: (distance, hit the front face).
pub(crate) fn ray(o: [f32; 3], d: [f32; 3], t: &[[f32; 3]; 3]) -> Option<(f32, bool)> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let q = cross(d, e2);
    let det = dot(e1, q);
    if det.abs() < 1e-9 {
        return None;
    }
    let i = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, q) * i;
    let r = cross(s, e1);
    let v = dot(d, r) * i;
    if u < -1e-5 || v < -1e-5 || u + v > 1.00002 {
        return None;
    }
    let k = dot(e2, r) * i;
    (k > 1e-3).then_some((k, det > 0.0))
}

/// Triangles in a voxel grid (CSR).
pub(crate) struct Grid {
    o: [f32; 3],
    n: [usize; 3],
    start: Vec<u32>,
    items: Vec<u32>,
}
const VOX: f32 = 2.0;
impl Grid {
    pub(crate) fn new(lo: [f32; 3], hi: [f32; 3], n_tris: usize, tri: impl Fn(usize) -> [[f32; 3]; 3]) -> Self {
        let n = [0, 1, 2].map(|k| ((hi[k] - lo[k]) / VOX).ceil().max(1.0) as usize);
        let boxes = |i: usize| {
            let t = tri(i);
            let mut a = [0usize; 3];
            let mut b = [0usize; 3];
            for k in 0..3 {
                let (mn, mx) = (t[0][k].min(t[1][k]).min(t[2][k]), t[0][k].max(t[1][k]).max(t[2][k]));
                if mx < lo[k] || mn > hi[k] {
                    return None;
                }
                a[k] = (((mn - 0.01 - lo[k]) / VOX).floor().max(0.0) as usize).min(n[k] - 1);
                b[k] = (((mx + 0.01 - lo[k]) / VOX).floor().max(0.0) as usize).min(n[k] - 1);
            }
            Some((a, b))
        };
        let mut start = vec![0u32; n[0] * n[1] * n[2] + 1];
        let mut items = Vec::new();
        for pass in 0..2 {
            for i in 0..n_tris {
                let Some((a, b)) = boxes(i) else { continue };
                for y in a[1]..=b[1] {
                    for z in a[2]..=b[2] {
                        for x in a[0]..=b[0] {
                            let c = (y * n[2] + z) * n[0] + x;
                            if pass == 0 {
                                start[c + 1] += 1;
                            } else {
                                items[start[c] as usize] = i as u32;
                                start[c] += 1;
                            }
                        }
                    }
                }
            }
            if pass == 0 {
                for c in 1..start.len() {
                    start[c] += start[c - 1];
                }
                items = vec![0u32; *start.last().unwrap() as usize];
            } else {
                for c in (1..start.len()).rev() {
                    start[c] = start[c - 1];
                }
                start[0] = 0;
            }
        }
        Self { o: lo, n, start, items }
    }
    /// 3D DDA: f(cell items, distance at which the ray leaves the cell) -> stop?
    pub(crate) fn walk(&self, o: [f32; 3], d: [f32; 3], max: f32, mut f: impl FnMut(&[u32], f32) -> bool) {
        let mut c = [0i64; 3];
        let (mut t, mut dt, mut st) = ([0f32; 3], [0f32; 3], [0i64; 3]);
        for k in 0..3 {
            let g = (o[k] - self.o[k]) / VOX;
            c[k] = g.floor() as i64;
            if d[k].abs() < 1e-9 {
                t[k] = f32::MAX;
                dt[k] = f32::MAX;
            } else {
                st[k] = if d[k] > 0.0 { 1 } else { -1 };
                let edge = if d[k] > 0.0 { c[k] as f32 + 1.0 - g } else { g - c[k] as f32 };
                t[k] = edge * VOX / d[k].abs();
                dt[k] = VOX / d[k].abs();
            }
        }
        loop {
            if (0..3).any(|k| c[k] < 0 || c[k] >= self.n[k] as i64) {
                return;
            }
            let k = if t[0] <= t[1] && t[0] <= t[2] { 0 } else if t[1] <= t[2] { 1 } else { 2 };
            let i = (c[1] as usize * self.n[2] + c[2] as usize) * self.n[0] + c[0] as usize;
            if f(&self.items[self.start[i] as usize..self.start[i + 1] as usize], t[k]) || t[k] > max {
                return;
            }
            c[k] += st[k];
            t[k] += dt[k];
        }
    }
}

/// Every full-chunk triangle a street-level eye sees within RANGE (props and the full-detail ground excluded).
pub(crate) fn select(packs: &PackSet, bases: &[String], hm: &HeightMap, low: &HeightMap, al: &[crate::Tri]) -> Sel {
    let t0 = std::time::Instant::now();
    let read = |n: &str| packs.read(&lower(n)).ok();
    let mut all: Vec<P> = Vec::new();
    for (ci, b) in bases.iter().enumerate() {
        let Some(ch) = read(&format!("{b}.bbchunk_xbox2")).and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        each(&ch, low, |id, v, _, alpha, prop| {
            let p = v.map(|x| x.p);
            let c = [0, 1, 2].map(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0);
            // only what can matter: near the street level under it
            let base = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min);
            if low.get(c[0], c[2]).is_some_and(|g| base > g + BAND + 8.0) {
                return;
            }
            all.push(P { p, id, chunk: ci as u16, kind: if alpha { if prop { return } else { 2 } } else { prop as u8 } });
        });
    }
    println!("walls: {} source triangles, {:.1}s", all.len(), t0.elapsed().as_secs_f32());
    const BLK: f32 = 96.0;
    let mut blocks: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, t) in all.iter().enumerate() {
        let f = |k: usize, hi: bool| {
            let (mn, mx) = (t.p[0][k].min(t.p[1][k]).min(t.p[2][k]), t.p[0][k].max(t.p[1][k]).max(t.p[2][k]));
            ((if hi { mx + RANGE } else { mn - RANGE }) / BLK).floor() as i32
        };
        for bz in f(2, false)..=f(2, true) {
            for bx in f(0, false)..=f(0, true) {
                blocks.entry((bx, bz)).or_default().push(i as u32);
            }
        }
    }
    let mut keys: Vec<_> = blocks.keys().copied().collect();
    keys.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let marks = std::sync::Mutex::new(vec![0u32; all.len()]);
    let (eyes, rays) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let step = env_f("PSP_WALL_EYE", 4.0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    use std::sync::atomic::Ordering::Relaxed;
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Relaxed);
                let Some(key) = keys.get(k) else { break };
                let list = &blocks[key];
                let (x0, z0) = (key.0 as f32 * BLK, key.1 as f32 * BLK);
                // outdoor eyes: the walkable surface is the lowest one (no roof / deck over it)
                let n = (BLK / step) as i32;
                let mut ev: Vec<[f32; 3]> = Vec::new();
                for j in 0..n {
                    for i in 0..n {
                        let (x, z) = (x0 + (i as f32 + 0.5) * step, z0 + (j as f32 + 0.5) * step);
                        let (Some(h), Some(g)) = (hm.get(x, z), low.get(x, z)) else { continue };
                        if (h - g).abs() < 0.7 && h > -5.7 {
                            ev.push([x, h + if (i + j) % 2 == 0 { 1.7 } else { 2.6 }, z]);
                        }
                    }
                }
                if ev.is_empty() || !list.iter().any(|&i| all[i as usize].kind != 1) {
                    continue;
                }
                let (mut y0, mut y1) = (f32::MAX, f32::MIN);
                for e in &ev {
                    y0 = y0.min(e[1]);
                    y1 = y1.max(e[1]);
                }
                let lo = [x0 - RANGE, y0 - 6.0, z0 - RANGE];
                let hi = [x0 + BLK + RANGE, y1 + BAND + 2.0, z0 + BLK + RANGE];
                let g = Grid::new(lo, hi, list.len(), |i| all[list[i] as usize].p);
                let mut hit = vec![0u32; list.len()];
                let mut seen: Vec<u32> = Vec::new();
                let mut nr = 0;
                for (ei, e) in ev.iter().enumerate() {
                    let jit = (ei as f32 * 0.618).fract();
                    for el in 0..14 {
                        let a = (-28.0 + (el as f32 + jit) * 6.6f32).to_radians();
                        let na = (84.0 * a.cos()).round().max(8.0) as usize;
                        for az in 0..na {
                            let b = (az as f32 + ((ei + el) as f32 * 0.382).fract()) / na as f32 * std::f32::consts::TAU;
                            let d = [a.cos() * b.sin(), a.sin(), a.cos() * b.cos()];
                            nr += 1;
                            let (mut best, mut who) = (RANGE, u32::MAX);
                            seen.clear();
                            g.walk(*e, d, RANGE, |items, exit| {
                                for &i in items {
                                    let t = &all[list[i as usize] as usize];
                                    if let Some((k, front)) = ray(*e, d, &t.p) {
                                        if t.kind == 2 {
                                            if k < best {
                                                seen.push(i);
                                            }
                                        } else if front && k < best {
                                            best = k;
                                            who = i;
                                        }
                                    }
                                }
                                best <= exit
                            });
                            if who != u32::MAX {
                                hit[who as usize] += 1;
                            }
                            seen.sort_unstable();
                            seen.dedup();
                            for &i in &seen {
                                if ray(*e, d, &all[list[i as usize] as usize].p).is_some_and(|r| r.0 <= best + 0.02) {
                                    hit[i as usize] += 1;
                                }
                            }
                        }
                    }
                }
                eyes.fetch_add(ev.len(), Relaxed);
                rays.fetch_add(nr, Relaxed);
                let mut m = marks.lock().unwrap();
                for (i, h) in hit.iter().enumerate() {
                    m[list[i] as usize] += h;
                }
            });
        }
    });
    let marks = marks.into_inner().unwrap();
    println!("walls: {} eyes, {:.1}M rays, {:.1}s", eyes.load(Relaxed), rays.load(Relaxed) as f32 / 1e6, t0.elapsed().as_secs_f32());
    let mut want: HashMap<(u16, u32), u32> = HashMap::new();
    for (t, &h) in all.iter().zip(&marks) {
        if h > 0 && t.kind != 1 {
            want.insert((t.chunk, t.id), h);
        }
    }
    drop(all);
    let mut sel = Sel { tris: Vec::new(), names: Vec::new() };
    let mut index: HashMap<String, u16> = HashMap::new();
    let (mut ground, mut hidden) = (0usize, 0usize);
    for (ci, b) in bases.iter().enumerate() {
        let Some(ch) = read(&format!("{b}.bbchunk_xbox2")).and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        each(&ch, low, |id, v, ti, alpha, _| {
            let Some(&hits) = want.get(&(ci as u16, id)) else { return };
            let c = [0, 1, 2].map(|k| (v[0].p[k] + v[1].p[k] + v[2].p[k]) / 3.0);
            // the fine records of stilwater.pak have the full-detail ground already (incl. low curb faces)
            let ys = v.map(|x| x.p[1]);
            let span = ys[0].max(ys[1]).max(ys[2]) - ys[0].min(ys[1]).min(ys[2]);
            if crate::is_ground_ex(&v, low, false) || span < 0.6 && low.get(c[0], c[2]).is_some_and(|g| (c[1] - g).abs() < 0.75) && !crate::church::is_wall(&v) {
                ground += 1;
                return;
            }
            if crate::church::in_hide(c[0], c[1], c[2]) || crate::interiors::hide_id(c[0], c[1], c[2]) != 0 {
                hidden += 1;
                return;
            }
            let name = lower(&ch.textures[ti]);
            let tex = *index.entry(name.clone()).or_insert_with(|| {
                sel.names.push((name, vec![format!("{b}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()]));
                (sel.names.len() - 1) as u16
            });
            sel.tris.push(WTri { v, tex, alpha, hits });
        });
    }
    println!("walls: {} triangles seen, {} textures ({ground} ground, {hidden} in church / store rectangles left out), {:.1}s", sel.tris.len(), sel.names.len(), t0.elapsed().as_secs_f32());
    let n = sel.tris.len();
    let grid = al_grid(al);
    sel.tris.retain(|t| anchored(al, &grid, &t.v));
    println!("walls: {} triangles of buildings the `_al` layer does not have left out (they would float / pop up)", n - sel.tris.len());
    // budget (wallmerge.rs), then only the textures still used
    let names: Vec<String> = sel.names.iter().map(|n| n.0.clone()).collect();
    let budget = crate::wallmerge::Budget { tris: env_f("PSP_WALL_TRIS", 200.0) as usize, tex: env_f("PSP_WALL_TEX", 9.0) as usize, tex_total: env_f("PSP_WALL_TEXN", 1000.0) as usize };
    let mut tris = crate::wallmerge::refine(std::mem::take(&mut sel.tris), &names, &budget, &FIRST);
    let mut map: HashMap<u16, u16> = HashMap::new();
    let mut used = Vec::new();
    for t in tris.iter_mut() {
        t.tex = *map.entry(t.tex).or_insert_with(|| {
            used.push(sel.names[t.tex as usize].clone());
            (used.len() - 1) as u16
        });
    }
    println!("walls: {} triangles, {} textures kept, {:.1}s", tris.len(), used.len(), t0.elapsed().as_secs_f32());
    sel.tris = tris;
    sel.names = used;
    sel
}

const AG: f32 = 4.0;
fn al_grid(al: &[crate::Tri]) -> HashMap<(i32, i32), Vec<u32>> {
    let mut g: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, t) in al.iter().enumerate() {
        if !crate::church::is_wall(&t.v) {
            continue;
        }
        let f = |k: usize| (t.v.iter().map(|v| v.p[k]).fold(f32::MAX, f32::min), t.v.iter().map(|v| v.p[k]).fold(f32::MIN, f32::max));
        let ((x0, x1), (z0, z1)) = (f(0), f(2));
        for iz in (z0 / AG).floor() as i32..=(z1 / AG).floor() as i32 {
            for ix in (x0 / AG).floor() as i32..=(x1 / AG).floor() as i32 {
                g.entry((ix, iz)).or_default().push(i as u32);
            }
        }
    }
    g
}
/// Is there an `_al` wall within ANCHOR m of the triangle's centre (4 points tried, 2 must be near one)?
fn anchored(al: &[crate::Tri], grid: &HashMap<(i32, i32), Vec<u32>>, t: &[V; 3]) -> bool {
    const ANCHOR: f32 = 3.0;
    let c = crate::church::centroid(t);
    let pts = [c, t[0].p, t[1].p, t[2].p].map(|p| [0, 1, 2].map(|k| p[k] * 0.8 + c[k] * 0.2));
    let near = |p: &[f32; 3]| {
        let k = |v: f32| (v / AG).floor() as i32;
        (k(p[2] - ANCHOR)..=k(p[2] + ANCHOR)).any(|iz| {
            (k(p[0] - ANCHOR)..=k(p[0] + ANCHOR)).any(|ix| {
                grid.get(&(ix, iz)).is_some_and(|l| l.iter().any(|&i| {
                    let w = al[i as usize].v.map(|v| v.p);
                    dist_tri(*p, &w) < ANCHOR
                }))
            })
        })
    };
    pts.iter().filter(|p| near(p)).count() >= 2
}
/// Distance point - triangle.
pub(crate) fn dist_tri(p: [f32; 3], t: &[[f32; 3]; 3]) -> f32 {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let l2 = dot(n, n);
    if l2 > 1e-12 {
        let inside = (0..3).all(|k| dot(cross(sub(t[(k + 1) % 3], t[k]), sub(p, t[k])), n) >= 0.0);
        if inside {
            return dot(sub(p, t[0]), n).abs() / l2.sqrt();
        }
    }
    (0..3)
        .map(|k| {
            let (a, e) = (t[k], sub(t[(k + 1) % 3], t[k]));
            let s = (dot(sub(p, a), e) / dot(e, e).max(1e-12)).clamp(0.0, 1.0);
            let d = sub(p, [a[0] + e[0] * s, a[1] + e[1] * s, a[2] + e[2] * s]);
            dot(d, d).sqrt()
        })
        .fold(f32::MAX, f32::min)
}

/// Write walls.pak (+ `<out>.dbg` = the triangles for tools/*.py when PSP_WALL_DBG is set).
pub fn write(packs: &PackSet, sel: &Sel, out: &str) {
    if std::env::var("PSP_WALL_DBG").is_ok() {
        let mut b = Vec::new();
        for t in &sel.tris {
            b.extend_from_slice(&t.tex.to_le_bytes());
            b.push(1);
            b.push(t.alpha as u8);
            b.extend_from_slice(&t.hits.to_le_bytes());
            for v in &t.v {
                for x in v.p.iter().chain(&v.n).chain(&v.uv) {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
        std::fs::write(format!("{out}.dbg"), &b).expect("dbg");
        std::fs::write(format!("{out}.txt"), sel.names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join("\n")).expect("dbg names");
    }
    // the biggest materials of the tss_intro alley (2-5 m from a 26 degree lens) keep 256 rows
    let mut close: HashMap<u16, u64> = HashMap::new();
    for t in &sel.tris {
        let c = crate::church::centroid(&t.v);
        if (c[0] - FIRST[0][0]).hypot(c[2] - FIRST[0][1]) < 25.0 {
            *close.entry(t.tex).or_default() += t.hits as u64;
        }
    }
    let mut close: Vec<(u64, u16)> = close.into_iter().map(|(t, h)| (h, t)).collect();
    close.sort_unstable_by(|a, b| b.cmp(a));
    close.truncate(6);
    println!("walls: 128 x 256 textures: {:?}", close.iter().map(|c| sel.names[c.1 as usize].0.as_str()).collect::<Vec<_>>());
    let mut pegs: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new();
    let mut tex: Vec<(texture::PspTexture, bool)> = Vec::new();
    let mut missing = 0;
    for (ti, (name, ps)) in sel.names.iter().enumerate() {
        let mut found = None;
        for p in ps {
            let e = pegs.entry(p.clone()).or_insert_with(|| {
                let d = packs.read(&lower(p)).ok()?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((d, es)) = e else { continue };
            let e = es.iter().find(|e| lower(&e.name) == *name).or_else(|| es.iter().find(|e| stem(&lower(&e.name)) == stem(name) && !lower(&e.name).ends_with(".tgn")));
            if let Some(Ok(x)) = e.map(|e| sr_formats::peg::decode(d, e)) {
                found = Some(x);
                break;
            }
        }
        match found {
            Some(d) => tex.push((texture::convert4_wh(d.width, d.height, &d.rgba, 128, if close.iter().any(|c| c.1 as usize == ti) { 256 } else { 128 }), d.has_cutout)),
            None => {
                missing += 1;
                tex.push((texture::convert4(4, 4, &[110u8, 105, 100, 255].repeat(16), 32), false));
            }
        }
    }
    let align = |b: &mut Vec<u8>, n: usize| while b.len() % n != 0 { b.push(0) };
    let u32le = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let mut b = vec![0u8; 32];
    let mut tt = Vec::new();
    for (t, _) in &tex {
        align(&mut b, 64);
        let off = b.len();
        for c in t.clut.iter().take(16) {
            u32le(&mut b, *c);
        }
        for l in &t.levels {
            align(&mut b, 16);
            b.extend_from_slice(l);
        }
        tt.push((off as u32, (b.len() - off) as u32));
    }
    let tex_bytes = b.len();
    // tiles
    let mut tiles: std::collections::BTreeMap<(i32, i32), Vec<(usize, [V; 3])>> = std::collections::BTreeMap::new();
    let mut n_split = 0usize;
    for (i, t) in sel.tris.iter().enumerate() {
        let mut a = Vec::new();
        // 11 m pieces (GE guard band, 60 degree view); 4.5 m in the tss_intro alley: with its 26 degree lens a piece that
        // crosses the camera plane is dropped, and one this short is then out of the picture anyway
        let c = crate::church::centroid(&t.v);
        let cs = (c[0] - FIRST[0][0]).hypot(c[2] - FIRST[0][1]) < FIRST[0][2];
        crate::subdivide(t.v, &mut a, 0, if cs { 4.5 } else { 11.0 });
        for p in crate::split_tall_all(a) {
            n_split += 1;
            let c = crate::church::centroid(&p);
            tiles.entry(((c[2] / TILE).floor() as i32, (c[0] / TILE).floor() as i32)).or_default().push((i, p));
        }
    }
    let mut table = Vec::new();
    let (mut n_bat, mut max_tile) = (0usize, 0usize);
    for (key, list) in &tiles {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (_, t) in list {
            for v in t {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.p[k]);
                    hi[k] = hi[k].max(v.p[k]);
                }
            }
        }
        let cen = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
        let half = [0, 1, 2].map(|k| ((hi[k] - lo[k]) * 0.5).max(0.01));
        let mut groups: std::collections::BTreeMap<(bool, u16), Vec<&[V; 3]>> = std::collections::BTreeMap::new();
        for (i, t) in list {
            let w = &sel.tris[*i];
            let (px, cut) = &tex[w.tex as usize];
            groups.entry(((w.alpha || *cut) && px.alpha, w.tex)).or_default().push(t);
        }
        let mut verts: Vec<[u16; 6]> = Vec::new();
        let mut map: HashMap<[u16; 6], u16> = HashMap::new();
        let mut idx: Vec<u16> = Vec::new();
        let mut bats: Vec<(u16, u16, f32, u32, u32)> = Vec::new();
        for ((alpha, ti), g) in &groups {
            // every triangle's UVs moved by whole repeats next to 0 (textures wrap)
            let shift = |t: &[V; 3]| [0, 1].map(|k| t.iter().map(|v| v.uv[k]).fold(f32::MAX, f32::min).floor());
            let ext = g.iter().map(|t| { let s = shift(t); t.iter().map(|v| (v.uv[0] - s[0]).max(v.uv[1] - s[1])).fold(0.0, f32::max) }).fold(1.0f32, f32::max);
            let scale = ext.log2().ceil().exp2();
            let first = idx.len() as u32;
            for t in g {
                let s = shift(t);
                if verts.len() + 3 > 65535 {
                    break;
                }
                for v in t.iter() {
                    let q = [0, 1, 2].map(|k| ((v.p[k] - cen[k]) / half[k] * 32767.0).round().clamp(-32767.0, 32767.0) as i16 as u16);
                    let uv = [0, 1].map(|k| ((v.uv[k] - s[k]) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16);
                    let key = [uv[0], uv[1], crate::pak::colour(crate::light(v.n)), q[0], q[1], q[2]];
                    let i = *map.entry(key).or_insert_with(|| {
                        verts.push(key);
                        (verts.len() - 1) as u16
                    });
                    idx.push(i);
                }
            }
            bats.push((*ti, *alpha as u16, scale, first, idx.len() as u32 - first));
        }
        align(&mut b, 16);
        let off = b.len();
        for v in cen.iter().chain(&half) {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let io = 48 + verts.len() * 12;
        for v in [verts.len() as u32, bats.len() as u32, io as u32, idx.len() as u32 / 3, 0, 0] {
            u32le(&mut b, v);
        }
        for v in &verts {
            for x in v {
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        for i in &idx {
            b.extend_from_slice(&i.to_le_bytes());
        }
        align(&mut b, 4);
        for (t, f, s, a, n) in &bats {
            b.extend_from_slice(&t.to_le_bytes());
            b.extend_from_slice(&f.to_le_bytes());
            b.extend_from_slice(&s.to_le_bytes());
            u32le(&mut b, *a);
            u32le(&mut b, *n);
        }
        n_bat += bats.len();
        max_tile = max_tile.max(b.len() - off);
        table.push((((key.0 + 4096) as u32) << 16 | (key.1 + 4096) as u32, off as u32, (b.len() - off) as u32, idx.len() as u32 / 3));
    }
    align(&mut b, 16);
    let to = b.len() as u32;
    for ((t, cut), (off, len)) in tex.iter().zip(&tt) {
        b.extend_from_slice(&(t.w as u16).to_le_bytes());
        b.extend_from_slice(&(t.h as u16).to_le_bytes());
        b.push(t.levels.len() as u8);
        b.push((*cut || t.alpha) as u8 | (t.bpp4 as u8) << 1);
        b.extend_from_slice(&[0, 0]);
        u32le(&mut b, *off);
        u32le(&mut b, *len);
    }
    let co = b.len() as u32;
    for (k, o, l, n) in &table {
        for v in [k, o, l, n] {
            u32le(&mut b, *v);
        }
    }
    b[0..4].copy_from_slice(b"SWW1");
    for (at, v) in [(4, 1u32), (8, tex.len() as u32), (12, to), (16, table.len() as u32), (20, co), (24, TILE.to_bits())] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    std::fs::write(out, &b).expect("write walls.pak");
    println!("walls.pak: {} tiles of {TILE} m, {n_split} tris, {n_bat} batches, {} textures ({missing} missing, {} KiB), biggest tile {} KiB, resident tables {} KiB, file {:.1} MiB", table.len(), tex.len(), tex_bytes / 1024, max_tile / 1024, (tex.len() * 16 + table.len() * 16) / 1024, b.len() as f64 / 1048576.0);
}

/// `_al` triangles (corner positions, all of them, roofs too) moved inward behind the selected full walls: per wall
/// triangle the depth it needs (full surface behind the `_al` plane + 12 cm) from rays, per welded corner the shift that
/// gives every wall meeting there its depth, so the shell stays closed. Only for the fine records.
pub(crate) fn push_al(tris: &mut [crate::Tri], sel: &Sel) {
    const GAP: f32 = 0.12;
    const MAX: f32 = 1.5;
    let mut tiles: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    const T: f32 = 4.0;
    for (i, t) in sel.tris.iter().enumerate() {
        let f = |k: usize| (t.v.iter().map(|v| v.p[k]).fold(f32::MAX, f32::min), t.v.iter().map(|v| v.p[k]).fold(f32::MIN, f32::max));
        let ((x0, x1), (z0, z1)) = (f(0), f(2));
        for iz in (z0 / T).floor() as i32..=(z1 / T).floor() as i32 {
            for ix in (x0 / T).floor() as i32..=(x1 / T).floor() as i32 {
                tiles.entry((ix, iz)).or_default().push(i as u32);
            }
        }
    }
    let key = |p: [f32; 3]| p.map(|x| (x * 50.0).round() as i32);
    let mut need: HashMap<[i32; 3], Vec<([f32; 2], f32)>> = HashMap::new();
    let (mut walls, mut moved, mut sum) = (0usize, 0usize, 0f32);
    for t in tris.iter() {
        if !crate::church::is_wall(&t.v) {
            continue;
        }
        let p = t.v.map(|v| v.p);
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = dot(n, n).sqrt();
        let lh = (n[0] * n[0] + n[2] * n[2]).sqrt();
        if l < 1e-6 || lh < 1e-6 {
            continue;
        }
        let h = [n[0] / lh, 0.0, n[2] / lh];
        // the face normal as drawn: the side its stored vertex normals point to
        let vn = t.v[0].n[0] * h[0] + t.v[0].n[2] * h[2];
        let h = if vn < 0.0 { h.map(|x| -x) } else { h };
        let (mut push, mut got) = (0f32, 0);
        let len = [0, 1, 2].map(|k| { let d = sub(p[(k + 1) % 3], p[k]); dot(d, d).sqrt() }).into_iter().fold(0.0, f32::max);
        let m = (len / 1.0).ceil().clamp(2.0, 40.0) as usize;
        for a in 0..m {
            for b in 0..m - a {
                let (u, v) = ((a as f32 + 0.33) / m as f32, (b as f32 + 0.33) / m as f32);
                let q = [0, 1, 2].map(|k| p[0][k] + (p[1][k] - p[0][k]) * u + (p[2][k] - p[0][k]) * v);
                let o = [q[0] + h[0] * 1.2, q[1], q[2] + h[2] * 1.2];
                let d = h.map(|x| -x);
                let mut best = f32::MAX;
                for s in 0..3 {
                    let e = [q[0] + h[0] * (1.2 - 1.3 * s as f32), q[2] + h[2] * (1.2 - 1.3 * s as f32)];
                    for &i in tiles.get(&((e[0] / T).floor() as i32, (e[1] / T).floor() as i32)).map_or(&[][..], |v| v.as_slice()) {
                        let w = &sel.tris[i as usize];
                        if let Some((k, true)) = ray(o, d, &w.v.map(|x| x.p)) {
                            if k < 2.6 && !w.alpha {
                                best = best.min(k);
                            }
                        }
                    }
                }
                if best < f32::MAX {
                    push = push.max(best - 1.2 + GAP);
                    got += 1;
                }
            }
        }
        walls += 1;
        if got > 0 && push > 0.0 {
            moved += 1;
            sum += push.min(MAX);
            for q in p {
                need.entry(key(q)).or_default().push(([h[0], h[2]], push.min(MAX)));
            }
        }
    }
    // corner shift: satisfy every wall normal (a few relaxation rounds)
    let shift: HashMap<[i32; 3], [f32; 2]> = need.into_iter().map(|(k, l)| {
        let mut d = [0f32; 2];
        for _ in 0..24 {
            for (n, p) in &l {
                let e = p + d[0] * n[0] + d[1] * n[1];
                if e > 0.0 {
                    d[0] -= n[0] * e;
                    d[1] -= n[1] * e;
                }
            }
        }
        let m = (d[0] * d[0] + d[1] * d[1]).sqrt();
        (k, if m > 2.1 { d.map(|x| x * 2.1 / m) } else { d })
    }).collect();
    for t in tris.iter_mut() {
        for v in t.v.iter_mut() {
            if let Some(d) = shift.get(&key(v.p)) {
                v.p[0] += d[0];
                v.p[2] += d[1];
            }
        }
    }
    println!("walls: {moved} of {walls} _al wall triangles pushed behind the full walls (avg {:.2} m), {} corners", sum / moved.max(1) as f32, shift.len());
}
