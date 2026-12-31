// SPDX-License-Identifier: Apache-2.0
//! s10 (coll10): fine collision near the player.
//! `psp-pack <packfiles> colldump <out.bin> <x> <z> <r>`: every collision triangle (MOPP + extras
//! solid / soft) of the exterior chunks within r of (x, z), for the python checks:
//! per triangle 9 x f32 (engine space), u8 flags, u8 source (0 MOPP, 1 solid extra, 2 soft extra),
//! u16 chunk, u32 instance; names in <out.bin>.txt ("chunk instance name").
use sr_formats::vpp::PackSet;
use std::io::Write;

pub fn exterior_bases(packs: &PackSet) -> Vec<String> {
    let read = |n: &str| packs.read(&n.to_ascii_lowercase()).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    let mut v: Vec<String> = city.exterior_chunks().filter(|c| c.distant.is_some()).map(|c| c.name.to_ascii_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

pub fn colldump(packs: &PackSet, out: &str, x: f32, z: f32, r: f32) {
    let bases = exterior_bases(packs);
    let mut bin: Vec<u8> = Vec::new();
    let mut txt = String::new();
    let (mut n, mut chunks) = (0usize, 0usize);
    for (ci, base) in bases.iter().enumerate() {
        let Ok(data) = packs.read(&format!("{base}.bbchunk_xbox2")) else { continue };
        let Ok((mopp, _)) = sr_collision::extract(&data) else { continue };
        let mut soups = vec![(0u8, mopp)];
        let mut names = std::collections::HashMap::new();
        if let Ok(l) = sr_chunk::layout::walk(&data) {
            if let Ok(x) = sr_collision::extract_extras(&data, &l) {
                soups.push((1, x.solid));
                soups.push((2, x.soft));
            }
            for s in &l.static_records {
                if let Some(b) = data.get(s.at + 60..s.at + 64) {
                    let i = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                    if i >= 0 {
                        names.insert(i as u32, s.name.clone());
                    }
                }
            }
        }
        let mut used = std::collections::BTreeSet::new();
        for (src, m) in &soups {
            for t in 0..m.triangle_count() {
                let tri = m.triangle(t);
                let inside = tri.iter().any(|v| (v[0] - x).abs() < r && (v[2] - z).abs() < r);
                if !inside {
                    continue;
                }
                for v in tri {
                    for k in v {
                        bin.extend_from_slice(&k.to_le_bytes());
                    }
                }
                bin.push(m.flags.get(t).copied().unwrap_or(0));
                bin.push(*src);
                bin.extend_from_slice(&(ci as u16).to_le_bytes());
                let inst = m.instances.get(t).copied().unwrap_or(u32::MAX);
                bin.extend_from_slice(&inst.to_le_bytes());
                used.insert(inst);
                n += 1;
            }
        }
        if !used.is_empty() {
            chunks += 1;
            for i in used {
                txt.push_str(&format!("{ci} {i} {base} {}\n", names.get(&i).map_or("-", |s| s.as_str())));
            }
        }
    }
    std::fs::write(out, &bin).expect("write dump");
    std::fs::File::create(format!("{out}.txt")).and_then(|mut f| f.write_all(txt.as_bytes())).expect("write names");
    println!("colldump: {n} triangles from {chunks} chunks within {r} m of ({x}, {z})");
}

// ---------------------------------------------------------------------------------------------
// ground.pak: the fine (0.25 m) layered collision map for the player (s10 coll10).
//
// Why: the 2 m map turned every gravestone / post / gate pillar into a 2-4 m block and closed
// the graveyard gates and the church door (USER s10). Here every 0.25 m cell keeps its real
// solid STACKS from the retail collision: floor points (up-facing triangles at the cell
// centre), undersides (down-facing: solid from there up to the next floor above) and walls
// (steep triangles clipped to the cell column: their exact height span in the cell). Spans
// closer than CLEAR merge; each merged stack top is a LAYER with a CEILING (the bottom of
// the next stack). The player stands on the highest layer <= feet + step whose ceiling is
// >= max(top, feet) + HEAD (src/world.rs fine_pick).
// Only layers the player can reach are kept (<= 3 per cell): a flood per 64 m block (+16 m
// margin) from the coarse walkable map (seeds) with step <= JUMP and the ceiling rule. That
// drops obstacle tops (gravestones, walls, rails) -> their cells have no layer = blocked, and
// cavities (terrain under a foundation) -> no falling into them.
//
// File: "SWF1", u32 version 1, f32 ox, f32 oz, f32 cell, u32 tile_n (64), u32 tiles_x,
// u32 tiles_z (header 32 B), then per tile (row-major z, x) u32 off, u32 packed_len,
// u32 raw_len (0 = no data: the PSP uses the 2 m map), then the PackBits-packed tiles.
// Raw tile: u16 kind, i16 base (1/16 m), u16 n_extra, u16 0, then
//   kind 1: top[n*n] u8, ceil[n*n] u8 (height = base + 2 * v in 1/16 m; top 255 = no layer,
//           ceil 255 = open above), extras n_extra * (u16 cell, u8 top, u8 ceil);
//   kind 0: top[n*n] i16, ceil[n*n] i16 (1/16 m; i16::MIN none, i16::MAX open), extras
//           n_extra * (u16 cell, i16 top, i16 ceil).
// Layer 0 (lowest kept) is in the planes, layers 1-2 in the extras (sorted by cell, then height).
// ---------------------------------------------------------------------------------------------

use crate::pak::HeightMap;

/// Set by the `pack` run: ground_maps then also writes ground.pak here.
pub static FINE_OUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub const CELL: f32 = 0.25;
pub const TILE_N: usize = 64; // cells per fine tile side (16 m)
const BLOCK: f32 = 64.0; // processing block = coarse tile (m)
const MARGIN: f32 = 16.0;
const WALL_INSET: f32 = 0.06;
const CLEAR: i32 = 28; // 1.75 m in 1/16 m
const HEAD: i32 = 24; // 1.5 m
const JUMP: i32 = 21; // 1.3 m (step + jump)
const STEP: i32 = 9; // 0.55 m
const WATER: i32 = -91; // -5.7 m
const MAXL: usize = 8;
const KEEP: usize = 3;
const NONE: i16 = i16::MIN;
const INF: i16 = i16::MAX;

/// s10: retail door leaves the player walks through (church front door; closed in retail
/// collision, USER: "can't enter the church"). (chunk, instance name, x0, z0, x1, z1).
const OPEN_DOORS: &[(&str, &str, f32, f32, f32, f32)] = &[
    ("sr_chunk02", "churchsr1a_frontdoor", 733.0, 69.0, 737.5, 73.5),
    ("sr_chunk02", "udpname", 733.0, 69.0, 737.5, 73.5),
    ("sr_chunk02", "object10", 733.0, 69.0, 737.5, 73.5),
    ("sr_chunk02", "church_frntdoorframe", 733.0, 69.0, 737.5, 73.5),
];

/// Instances of chunk `base` whose collision is dropped (OPEN_DOORS), from the static records.
pub fn open_door_instances(base: &str, data: &[u8]) -> std::collections::HashSet<u32> {
    let mut out = std::collections::HashSet::new();
    if !OPEN_DOORS.iter().any(|d| d.0 == base) {
        return out;
    }
    if let Ok(l) = sr_chunk::layout::walk(data) {
        for s in &l.static_records {
            let n = s.name.to_ascii_lowercase();
            if OPEN_DOORS.iter().any(|d| d.0 == base && d.1 == n) {
                if let Some(b) = data.get(s.at + 60..s.at + 64) {
                    let i = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                    if i >= 0 {
                        out.insert(i as u32);
                    }
                }
            }
        }
    }
    out
}

/// Is this triangle of an opened door (instance in `set`, inside the door box)?
pub fn is_open_door(set: &std::collections::HashSet<u32>, inst: u32, t: &[[f32; 3]; 3]) -> bool {
    if !set.contains(&inst) {
        return false;
    }
    let (cx, cz) = ((t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0);
    OPEN_DOORS.iter().any(|d| cx >= d.2 && cx <= d.4 && cz >= d.3 && cz <= d.5)
}

pub(crate) fn q(h: f32) -> i16 {
    (h * 16.0).round().clamp(-32000.0, 32000.0) as i16
}

/// Sutherland-Hodgman clip of a polygon to lo <= p[ax] <= hi.
pub(crate) fn clip(poly: &[[f32; 3]], ax: usize, lo: f32, hi: f32) -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = poly.to_vec();
    for (sgn, lim) in [(1.0f32, lo), (-1.0, hi)] {
        let src = std::mem::take(&mut out);
        if src.is_empty() {
            break;
        }
        for i in 0..src.len() {
            let p = src[(i + src.len() - 1) % src.len()];
            let c = src[i];
            let (dp, dc) = (sgn * (p[ax] - lim), sgn * (c[ax] - lim));
            let lerp = |t: f32| [p[0] + (c[0] - p[0]) * t, p[1] + (c[1] - p[1]) * t, p[2] + (c[2] - p[2]) * t];
            if dc >= 0.0 {
                if dp < 0.0 {
                    out.push(lerp(dp / (dp - dc)));
                }
                out.push(c);
            } else if dp >= 0.0 {
                out.push(lerp(dp / (dp - dc)));
            }
        }
    }
    out
}

struct Block {
    /// per tile of the block interior (4 x 4): encoded raw tile or None
    tiles: Vec<Option<Vec<u8>>>,
    layers: usize,
    multi: usize,
}

fn build_block(tris: &[[[f32; 3]; 3]], idx: &[u32], rx: f32, rz: f32, hm: &HeightMap, upper: Option<&HeightMap>, open: Option<[f32; 4]>) -> Block { // s12 int12: + open (store rect: interiors drawn)
    let rn = ((BLOCK + 2.0 * MARGIN) / CELL).round() as usize; // 384
    // entries: (cell, b, t, kind) kind 0 up, 1 down, 2 wall
    let mut ent: Vec<(u32, i16, i16, u8)> = Vec::new();
    let (x_hi, z_hi) = (rx + rn as f32 * CELL, rz + rn as f32 * CELL);
    for &ti in idx {
        let [a, b, c] = tris[ti as usize];
        let (mnx, mxx) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
        let (mnz, mxz) = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
        if mxx < rx || mnx >= x_hi || mxz < rz || mnz >= z_hi {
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
        let i0 = (((mnx - rx) / CELL).floor().max(0.0)) as usize;
        let i1 = ((((mxx - rx) / CELL).floor()) as i64).clamp(0, rn as i64 - 1) as usize;
        let j0 = (((mnz - rz) / CELL).floor().max(0.0)) as usize;
        let j1 = ((((mxz - rz) / CELL).floor()) as i64).clamp(0, rn as i64 - 1) as usize;
        if (i1 - i0 + 1) * (j1 - j0 + 1) > 400_000 {
            continue;
        }
        if ny.abs() < 0.35 {
            let poly = [a, b, c];
            for j in j0..=j1 {
                let z0 = rz + j as f32 * CELL;
                let pz = clip(&poly, 2, z0, z0 + CELL - 1e-3);
                if pz.is_empty() {
                    continue;
                }
                for i in i0..=i1 {
                    let x0 = rx + i as f32 * CELL;
                    let p = clip(&pz, 0, x0, x0 + CELL - 1e-3);
                    if p.is_empty() {
                        continue;
                    }
                    // s10: a wall only grazing a cell CORNER (within WALL_INSET of it in x and z) does
                    // not block the whole 0.25 m cell: diagonal fences were a cell too fat there; the
                    // cells it really crosses still block (walls along an edge are kept)
                    let (mnx, mxx) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q[0]), b.max(q[0])));
                    let (mnz, mxz) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q[2]), b.max(q[2])));
                    let in_x = mxx <= x0 + WALL_INSET || mnx >= x0 + CELL - WALL_INSET;
                    let in_z = mxz <= z0 + WALL_INSET || mnz >= z0 + CELL - WALL_INSET;
                    if in_x && in_z {
                        continue;
                    }
                    let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q[1]), hi.max(q[1])));
                    ent.push(((j * rn + i) as u32, q(lo), q(hi), 2));
                }
            }
            continue;
        }
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-7 {
            continue;
        }
        let kind = if ny < 0.0 { 1 } else { 0 };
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
    // layers per cell
    let cells = rn * rn;
    let mut cnt = vec![0u8; cells];
    let mut lay = vec![(NONE, INF); cells * MAXL];
    let mut k = 0;
    let mut spans: Vec<(i16, i16)> = Vec::new();
    let mut ups: Vec<i16> = Vec::new();
    while k < ent.len() {
        let cell = ent[k].0;
        let mut e = k;
        while e < ent.len() && ent[e].0 == cell {
            e += 1;
        }
        ups.clear();
        ups.extend(ent[k..e].iter().filter(|x| x.3 == 0).map(|x| x.1));
        spans.clear();
        for x in &ent[k..e] {
            match x.3 {
                0 => spans.push((x.1, x.1)),
                1 => {
                    let top = ups.iter().copied().filter(|&u| u >= x.1).min().unwrap_or(x.1);
                    spans.push((x.1, top));
                }
                _ => spans.push((x.1, x.2)),
            }
        }
        k = e;
        spans.sort_unstable();
        let mut st: Vec<(i16, i16)> = Vec::new();
        let (mut b0, mut g) = spans[0];
        for &(b1, t1) in &spans[1..] {
            if (b1 as i32 - g as i32) < CLEAR {
                g = g.max(t1);
            } else {
                st.push((b0, g));
                b0 = b1;
                g = t1;
            }
        }
        st.push((b0, g));
        let all: Vec<(i16, i16)> = (0..st.len()).map(|s| (st[s].1, if s + 1 < st.len() { st[s + 1].0 } else { INF })).collect();
        let above: Vec<(i16, i16)> = all.iter().copied().filter(|l| l.0 as i32 > WATER).collect();
        let keep = if above.is_empty() { vec![*all.last().unwrap()] } else { above };
        // more than MAXL layers: keep the lowest ones (the ground side)
        let c = cell as usize;
        for (s, l) in keep.iter().take(MAXL).enumerate() {
            lay[c * MAXL + s] = *l;
        }
        cnt[c] = keep.len().min(MAXL) as u8;
    }
    drop(ent);
    // pick: highest layer <= f + step with ceiling >= max(t, f) + HEAD
    let pick = |c: usize, f: i32, step: i32| -> Option<usize> {
        let mut best: Option<usize> = None;
        for s in 0..cnt[c] as usize {
            let (t, cl) = lay[c * MAXL + s];
            let (t, cl) = (t as i32, cl as i32);
            if t <= f + step && cl >= t.max(f) + HEAD && best.is_none_or(|b| lay[c * MAXL + b].0 as i32 <= t) {
                best = Some(s);
            }
        }
        best
    };
    // seeds from the coarse walkable map (lower + upper layer), within 0.75 m
    let mut seen = vec![0u8; cells]; // bit per layer
    let mut queue: std::collections::VecDeque<(u32, u8)> = std::collections::VecDeque::new();
    for j in 0..rn {
        for i in 0..rn {
            let c = j * rn + i;
            if cnt[c] == 0 {
                continue;
            }
            let (x, z) = (rx + (i as f32 + 0.5) * CELL, rz + (j as f32 + 0.5) * CELL);
            // the coarse walkable map seeds only the GROUND (lowest layer: roofs the 2 m map keeps
            // would keep whole building interiors as 2nd layers), the upper map any layer (decks)
            for (v, ground) in [(hm.get(x, z), true), (upper.and_then(|u| u.get(x, z)), false)] {
                let Some(v) = v else { continue };
                let v = q(v) as i32;
                let best = (0..cnt[c] as usize).filter(|&s| !ground || s == 0).min_by_key(|&s| (lay[c * MAXL + s].0 as i32 - v).abs());
                if let Some(s) = best.filter(|&s| (lay[c * MAXL + s].0 as i32 - v).abs() <= 12) {
                    if seen[c] & (1 << s) == 0 {
                        seen[c] |= 1 << s;
                        queue.push_back((c as u32, s as u8));
                    }
                }
            }
        }
    }
    while let Some((c, s)) = queue.pop_front() {
        let c = c as usize;
        let f = lay[c * MAXL + s as usize].0 as i32;
        let (i, j) = (c % rn, c / rn);
        for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let (a, b) = (i as i64 + di, j as i64 + dj);
            if a < 0 || b < 0 || a >= rn as i64 || b >= rn as i64 {
                continue;
            }
            let d = b as usize * rn + a as usize;
            for st in [STEP, JUMP] {
                if let Some(t) = pick(d, f, st) {
                    if seen[d] & (1 << t) == 0 {
                        seen[d] |= 1 << t;
                        queue.push_back((d as u32, t as u8));
                    }
                }
            }
        }
    }
    // encode the interior tiles
    let m = (MARGIN / CELL) as usize;
    let per = (BLOCK / CELL) as usize / TILE_N; // 4
    let mut out = Block { tiles: Vec::new(), layers: 0, multi: 0 };
    for tz in 0..per {
        for tx in 0..per {
            let mut cellv: Vec<Vec<(i16, i16)>> = vec![Vec::new(); TILE_N * TILE_N];
            let mut any = false;
            for cj in 0..TILE_N {
                for ci in 0..TILE_N {
                    let c = (m + tz * TILE_N + cj) * rn + (m + tx * TILE_N + ci);
                    let (x, z) = (rx + ((m + tx * TILE_N + ci) as f32 + 0.5) * CELL, rz + ((m + tz * TILE_N + cj) as f32 + 0.5) * CELL);
                    // building interiors stay solid (the PSP draws no interiors): a covered layer
                    // where the 2 m map has a roof 2+ m above it; except the church (USER: enter it)
                    let roof = hm.get(x, z).map(q);
                    let church = (726.0..=780.0).contains(&x) && (54.0..=104.0).contains(&z) || open.is_some_and(|o| x >= o[0] && x <= o[2] && z >= o[1] && z <= o[3]); // s12 int12
                    let inside = |l: (i16, i16)| !church && l.1 != INF && roof.is_some_and(|r| r as i32 > l.0 as i32 + 32);
                    let v: Vec<(i16, i16)> = (0..cnt[c] as usize).filter(|&s| seen[c] & (1 << s) != 0).map(|s| lay[c * MAXL + s]).filter(|l| !inside(*l)).take(KEEP).collect();
                    any |= !v.is_empty();
                    out.layers += v.len();
                    out.multi += (v.len() > 1) as usize;
                    cellv[cj * TILE_N + ci] = v;
                }
            }
            out.tiles.push(any.then(|| encode_tile(&cellv)));
        }
    }
    out
}

pub(crate) fn encode_tile(cells: &[Vec<(i16, i16)>]) -> Vec<u8> {
    let tops: Vec<i16> = cells.iter().flatten().map(|l| l.0).collect();
    let base = tops.iter().copied().min().unwrap_or(0);
    let top_max = tops.iter().copied().max().unwrap_or(0);
    let small = (top_max as i32 - base as i32) <= 508;
    let n = cells.len();
    let extras: Vec<(u16, (i16, i16))> = cells.iter().enumerate().flat_map(|(i, v)| v.iter().skip(1).map(move |l| (i as u16, *l))).collect();
    let mut b: Vec<u8> = Vec::new(); // s33 bake33: up to 4 layers per cell (bake33.rs)
    b.extend_from_slice(&(if small { 1u16 } else { 0 }).to_le_bytes());
    b.extend_from_slice(&base.to_le_bytes());
    b.extend_from_slice(&(extras.len() as u16).to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    let t8 = |t: i16| (((t as i32 - base as i32 + 1) / 2).clamp(0, 254)) as u8;
    // s33 bake33: ceiling rounded like the top (up): rounded down, a 1.5 m gap became 1.375 m = blocked. Above the range = open
    let c8 = |c: i16| if c == INF || (c as i32 - base as i32 + 1) / 2 > 254 { 255u8 } else { (((c as i32 - base as i32).max(0) + 1) / 2) as u8 };
    if small {
        for v in cells {
            b.push(v.first().map_or(255, |l| t8(l.0)));
        }
        for v in cells {
            b.push(v.first().map_or(255, |l| c8(l.1)));
        }
        for (i, l) in &extras {
            b.extend_from_slice(&i.to_le_bytes());
            b.push(t8(l.0));
            b.push(c8(l.1));
        }
    } else {
        for v in cells {
            b.extend_from_slice(&v.first().map_or(NONE, |l| l.0).to_le_bytes());
        }
        for v in cells {
            b.extend_from_slice(&v.first().map_or(INF, |l| l.1).to_le_bytes());
        }
        for (i, l) in &extras {
            b.extend_from_slice(&i.to_le_bytes());
            b.extend_from_slice(&l.0.to_le_bytes());
            b.extend_from_slice(&l.1.to_le_bytes());
        }
    }
    let _ = n;
    b
}

/// PackBits: control c < 128 = c + 1 literal bytes follow; c >= 128 = repeat the next byte c - 125 times (3..130).
pub fn pack(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut lit: Vec<u8> = Vec::new();
    let flush = |lit: &mut Vec<u8>, out: &mut Vec<u8>| {
        for ch in lit.chunks(128) {
            out.push((ch.len() - 1) as u8);
            out.extend_from_slice(ch);
        }
        lit.clear();
    };
    while i < src.len() {
        let mut r = 1;
        while i + r < src.len() && src[i + r] == src[i] && r < 130 {
            r += 1;
        }
        if r >= 3 {
            flush(&mut lit, &mut out);
            out.push((r + 125) as u8);
            out.push(src[i]);
            i += r;
        } else {
            lit.push(src[i]);
            i += 1;
        }
    }
    flush(&mut lit, &mut out);
    out
}

pub fn unpack(src: &[u8], raw: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw);
    let mut i = 0;
    while i < src.len() {
        let c = src[i] as usize;
        i += 1;
        if c < 128 {
            out.extend_from_slice(&src[i..i + c + 1]);
            i += c + 1;
        } else {
            out.extend(std::iter::repeat_n(src[i], c - 125));
            i += 1;
        }
    }
    out
}

/// Build ground.pak from every collision triangle (`tris`, open doors already dropped) and the
/// coarse walkable maps (flood seeds; same origin, 64 m tiles).
pub fn build(tris: &[[[f32; 3]; 3]], hm: &HeightMap, upper: Option<&HeightMap>, out_path: &str) {
    let t0 = std::time::Instant::now();
    let (bx_n, bz_n) = (hm.tx, hm.tz);
    let (ox, oz) = (hm.ox, hm.oz);
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); bx_n * bz_n];
    for (k, t) in tris.iter().enumerate() {
        let (mnx, mxx) = (t[0][0].min(t[1][0]).min(t[2][0]), t[0][0].max(t[1][0]).max(t[2][0]));
        let (mnz, mxz) = (t[0][2].min(t[1][2]).min(t[2][2]), t[0][2].max(t[1][2]).max(t[2][2]));
        let b = |v: f32, o: f32, n: usize| (((v - o) / BLOCK).floor() as i64).clamp(0, n as i64 - 1) as usize;
        for bz in b(mnz, oz, bz_n)..=b(mxz, oz, bz_n) {
            for bx in b(mnx, ox, bx_n)..=b(mxx, ox, bx_n) {
                buckets[bz * bx_n + bx].push(k as u32);
            }
        }
    }
    let per = (BLOCK / CELL) as usize / TILE_N;
    let (tx_n, tz_n) = (bx_n * per, bz_n * per);
    let mut tiles: Vec<Option<Vec<u8>>> = vec![None; tx_n * tz_n];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::<(usize, Block)>::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let bi = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if bi >= bx_n * bz_n {
                    break;
                }
                let (bx, bz) = (bi % bx_n, bi / bx_n);
                let mut idx: Vec<u32> = Vec::new();
                for dz in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let (x, z) = (bx as i64 + dx, bz as i64 + dz);
                        if x >= 0 && z >= 0 && (x as usize) < bx_n && (z as usize) < bz_n {
                            idx.extend_from_slice(&buckets[z as usize * bx_n + x as usize]);
                        }
                    }
                }
                if buckets[bi].is_empty() {
                    continue;
                }
                idx.sort_unstable();
                idx.dedup();
                let rx = ox + bx as f32 * BLOCK - MARGIN;
                let rz = oz + bz as f32 * BLOCK - MARGIN;
                let blk = build_block(tris, &idx, rx, rz, hm, upper, None);
                results.lock().unwrap().push((bi, blk));
            });
        }
    });
    let (mut layers, mut multi, mut used) = (0usize, 0usize, 0usize);
    for (bi, blk) in results.into_inner().unwrap() {
        let (bx, bz) = (bi % bx_n, bi / bx_n);
        layers += blk.layers;
        multi += blk.multi;
        for (k, t) in blk.tiles.into_iter().enumerate() {
            let (tx, tz) = (bx * per + k % per, bz * per + k / per);
            used += t.is_some() as usize;
            tiles[tz * tx_n + tx] = t;
        }
    }
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(b"SWF1");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&ox.to_le_bytes());
    b.extend_from_slice(&oz.to_le_bytes());
    b.extend_from_slice(&CELL.to_le_bytes());
    b.extend_from_slice(&(TILE_N as u32).to_le_bytes());
    b.extend_from_slice(&(tx_n as u32).to_le_bytes());
    b.extend_from_slice(&(tz_n as u32).to_le_bytes());
    let table = b.len();
    b.resize(table + tiles.len() * 12, 0);
    let (mut raw_total, mut max_raw) = (0usize, 0usize);
    for (i, t) in tiles.iter().enumerate() {
        let Some(raw) = t else { continue };
        let p = pack(raw);
        debug_assert_eq!(unpack(&p, raw.len()), *raw);
        while b.len() % 4 != 0 {
            b.push(0);
        }
        let off = b.len() as u32;
        b.extend_from_slice(&p);
        let e = table + i * 12;
        b[e..e + 4].copy_from_slice(&off.to_le_bytes());
        b[e + 4..e + 8].copy_from_slice(&(p.len() as u32).to_le_bytes());
        b[e + 8..e + 12].copy_from_slice(&(raw.len() as u32).to_le_bytes());
        raw_total += raw.len();
        max_raw = max_raw.max(raw.len());
    }
    std::fs::write(out_path, &b).expect("write ground.pak");
    println!(
        "fine: {used} tiles of {}x{} ({} m), {layers} layers, {multi} cells with 2+ layers, raw {:.1} MiB (max tile {max_raw} B), file {:.1} MiB, {:.1}s",
        tx_n,
        tz_n,
        TILE_N as f32 * CELL,
        raw_total as f64 / 1048576.0,
        b.len() as f64 / 1048576.0,
        t0.elapsed().as_secs_f32()
    );
}

/// s12 int12 (interiors.rs): the raw tiles (tile x, tile z, raw) of ground.pak's grid (origin
/// hm.ox / hm.oz) that overlap `rect`, built from `tris` with building interiors OPEN inside
/// `rect` (ground.pak keeps them solid). Everything else as in `build`.
pub fn build_tiles(tris: &[[[f32; 3]; 3]], hm: &HeightMap, upper: Option<&HeightMap>, rect: [f32; 4]) -> Vec<(u32, u32, Vec<u8>)> {
    let (ox, oz) = (hm.ox, hm.oz);
    let idx: Vec<u32> = (0..tris.len() as u32).collect();
    let per = (BLOCK / CELL) as usize / TILE_N;
    let span = TILE_N as f32 * CELL;
    let b0 = |v: f32, o: f32| ((v - o) / BLOCK).floor() as i64;
    let mut out = Vec::new();
    for bz in b0(rect[1], oz)..=b0(rect[3], oz) {
        for bx in b0(rect[0], ox)..=b0(rect[2], ox) {
            if bx < 0 || bz < 0 {
                continue;
            }
            let rx = ox + bx as f32 * BLOCK - MARGIN;
            let rz = oz + bz as f32 * BLOCK - MARGIN;
            let blk = build_block(tris, &idx, rx, rz, hm, upper, Some(rect));
            for (k, t) in blk.tiles.into_iter().enumerate() {
                let (tx, tz) = (bx as usize * per + k % per, bz as usize * per + k / per);
                let (x0, z0) = (ox + tx as f32 * span, oz + tz as f32 * span);
                if x0 > rect[2] || x0 + span < rect[0] || z0 > rect[3] || z0 + span < rect[1] {
                    continue;
                }
                if let Some(raw) = t {
                    out.push((tx as u32, tz as u32, raw));
                }
            }
        }
    }
    out
}

/// s12 int12: walkable summary of one raw tile cell (for the build log map): number of layers.
pub fn tile_layers(raw: &[u8], k: usize) -> (usize, f32) {
    let u16_at = |a: usize| u16::from_le_bytes([raw[a], raw[a + 1]]);
    let nn = TILE_N * TILE_N;
    let small = u16_at(0) == 1;
    let base = u16_at(2) as i16 as f32;
    let ne = u16_at(4) as usize;
    let (top, size, ex) = if small {
        let t = raw[8 + k];
        ((t != 255).then(|| (base + t as f32 * 2.0) / 16.0), 4, 8 + 2 * nn)
    } else {
        let t = u16_at(8 + k * 2) as i16;
        ((t != i16::MIN).then(|| t as f32 / 16.0), 6, 8 + 4 * nn)
    };
    let extra = (0..ne).filter(|e| u16_at(ex + e * size) as usize == k).count();
    (top.is_some() as usize + extra, top.unwrap_or(f32::NAN))
}
