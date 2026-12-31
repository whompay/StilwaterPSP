// SPDX-License-Identifier: Apache-2.0
//! `stilwater.pak` writer. Little endian; every offset is from the file start
//! and every blob is 16-byte aligned (GE reads textures/vertices in place).
//!
//! Header (64 B): "SWP1", u32 version, u32 tex_count, u32 tex_off, u32 cell_count,
//!   u32 cell_off, u32 batch_count, u32 batch_off, f32 spawn[3], u32 hmap_off,
//!   f32 water_y, f32 hmap_origin[2], u32 geo_start (cell geometry lives in
//!   [geo_start, hmap_off) and is read per cell; the rest is loaded once).
//! Texture (32 B): u16 w, u16 h, u8 levels, u8 flags (1 = alpha test), u16 pad,
//!   u32 clut_off (256 x u32), u32 level_off[5].
//! Cell (48 B): f32 center[3], f32 half[3], u32 vert_off, u32 vert_count,
//!   u32 idx_off, u32 first_batch, u32 batch_count, u32 tri_count.
//! Batch (16 B): u16 tex, u16 flags (1 = alpha), f32 uv_scale, u32 first_index,
//!   u32 index_count.
//! Vertex (12 B, GE TEXTURE_16BIT | COLOR_5650 | VERTEX_16BIT): u16 u, u16 v,
//!   u16 colour, i16 x, i16 y, i16 z (position = center + half * xyz / 32767).
//! Height map: f32 origin_x, f32 origin_z, f32 spacing, u32 tiles_x, u32 tiles_z,
//!   u32 tile_n (32), then u32 tile_off[tiles_x * tiles_z] (0 = no data), each
//!   tile = u16 kind, then kind 0: tile_n^2 i16 heights in 1/16 m (i16::MIN = none),
//!   kind 1: i16 min, tile_n^2 u8 (height = min + 2 * v in 1/16 m, 255 = none); row-major (z, x).

use crate::texture::PspTexture;
use std::collections::HashMap;

pub struct TexOut {
    pub tex: PspTexture,
    pub alpha: bool,
}

#[derive(Clone, Copy)]
pub struct VertOut {
    pub p: [f32; 3],
    pub uv: [u16; 2],
    pub light: f32,
}

pub struct BatchOut {
    pub tex: u16,
    pub alpha: bool,
    pub uv_scale: f32,
    pub tris: Vec<[VertOut; 3]>,
}

#[derive(Default)]
pub struct CellOut {
    pub batches: Vec<BatchOut>,
    /// Draw distance (version 2 paks; 0 = unlimited).
    pub far: f32,
    /// Drawn only beyond this distance once the group's fine cells are in (0 = always).
    pub near: f32,
    /// Grid cell id shared by a cell's fine and coarse records (0 = none).
    pub group: u32,
    /// s21 gfx21: collider near/far LOD (props.pak): per batch, per triangle its segment 0..LOD_SEGS
    /// (N0..N8 near form per 16 m tile, 9 = always, 10..18 = far form of tile 18 - s). Empty = none.
    /// Written as a table of [u32; LOD_SEGS] index counts per batch after the indices (like quads).
    pub lod: Vec<Vec<u8>>,
}

/// s21 gfx21: segments of a collider LOD record (see CellOut::lod, src/world.rs lod_table).
pub const LOD_SEGS: usize = 19;

#[derive(Default)]
pub struct PakBuilder {
    pub textures: Vec<TexOut>,
    pub cells: Vec<CellOut>,
    /// s18 perf18: per record a quadrant table after the indices (record +60 = its length):
    /// 4 quadrant boxes ([i16; 6] min/max in the record's quantised space) + per batch [u32; 4]
    /// index counts per quadrant (each batch's triangles sorted by quadrant, order -x-z, +x-z,
    /// +x+z, -x+z) -> the PSP draws only the quadrants in view (64 m records, ~half the tris).
    pub quads: bool,
    /// s26 near26: texture indices whose levels ALL stay in region A (resident). The props world has no
    /// texture cache, so levels > 32 px of its textures were never drawn: the tree impostors showed their
    /// 32 px mip only (= the "near trees are soft blobs" of s25).
    pub resident_tex: Vec<usize>,
}

/// s34 wall34: PSP_WALL34_BOX=0 = no batch boxes.
fn box34_on() -> bool {
    std::env::var("PSP_WALL34_BOX").map_or(true, |v| v.trim() != "0")
}

pub const TILE_N: usize = 32;
pub const SPACING: f32 = 2.0;

pub struct HeightMap {
    pub ox: f32,
    pub oz: f32,
    pub tx: usize,
    pub tz: usize,
    pub tiles: Vec<Option<Vec<i16>>>,
    /// Keep the LOWEST surface per sample (ground under roofs) instead of the highest.
    pub lowest: bool,
}

impl HeightMap {
    pub fn new(min: [f32; 2], max: [f32; 2]) -> Self {
        let t = TILE_N as f32 * SPACING;
        let ox = (min[0] / t).floor() * t;
        let oz = (min[1] / t).floor() * t;
        let tx = ((max[0] - ox) / t).ceil() as usize + 1;
        let tz = ((max[1] - oz) / t).ceil() as usize + 1;
        Self { ox, oz, tx, tz, tiles: vec![None; tx * tz], lowest: false }
    }

    /// s8 (coord8): small isolated spikes (<= 2 samples more than 1.25 m above their lowest
    /// neighbour, with a flat ring around them: lamp posts, tree trunks, sign poles, bins on
    /// the sidewalk) are flattened to the ring's median. In the 2 m map each of them was a
    /// ~2.7 m wide invisible wall for the player (USER: "a lot of invisible colliders").
    /// Same filter as _engine_scratch/psp/s8/hm/spikes.py (1661 spikes city-wide).
    pub fn flatten_spikes(&self) -> HeightMap {
        const RAMP: i32 = 20; // 1.25 m in 1/16 m
        const MAXA: usize = 2;
        let (w, h) = ((self.tx * TILE_N) as i64, (self.tz * TILE_N) as i64);
        let get = |x: i64, z: i64| -> Option<i16> {
            if x < 0 || z < 0 || x >= w || z >= h {
                return None;
            }
            let (x, z) = (x as usize, z as usize);
            let t = self.tiles[(z / TILE_N) * self.tx + x / TILE_N].as_ref()?;
            let v = t[(z % TILE_N) * TILE_N + x % TILE_N];
            (v != i16::MIN && v != i16::MAX).then_some(v)
        };
        let idx = |x: i64, z: i64| (z * w + x) as usize;
        let mut cand = vec![false; (w * h) as usize];
        for z in 0..h {
            for x in 0..w {
                let Some(v) = get(x, z) else { continue };
                let mut mn = i32::MAX;
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        if (dx, dz) != (0, 0) {
                            if let Some(n) = get(x + dx, z + dz) {
                                mn = mn.min(n as i32);
                            }
                        }
                    }
                }
                if mn != i32::MAX && v as i32 > mn + RAMP {
                    cand[idx(x, z)] = true;
                }
            }
        }
        let mut tiles = self.tiles.clone();
        let mut seen = vec![false; (w * h) as usize];
        let (mut fixed, mut samples) = (0usize, 0usize);
        for z in 0..h {
            for x in 0..w {
                if !cand[idx(x, z)] || seen[idx(x, z)] {
                    continue;
                }
                seen[idx(x, z)] = true;
                let mut comp = vec![(x, z)];
                let mut i = 0;
                while i < comp.len() {
                    let (a, b) = comp[i];
                    i += 1;
                    for dz in -1..=1 {
                        for dx in -1..=1 {
                            let (c, d) = (a + dx, b + dz);
                            if c >= 0 && d >= 0 && c < w && d < h && cand[idx(c, d)] && !seen[idx(c, d)] {
                                seen[idx(c, d)] = true;
                                comp.push((c, d));
                            }
                        }
                    }
                }
                if comp.len() > MAXA {
                    continue;
                }
                let mut ring: Vec<i16> = Vec::new();
                for &(a, b) in &comp {
                    for dz in -1..=1 {
                        for dx in -1..=1 {
                            let (c, d) = (a + dx, b + dz);
                            if comp.contains(&(c, d)) {
                                continue;
                            }
                            if let Some(v) = get(c, d) {
                                ring.push(v);
                            }
                        }
                    }
                }
                if ring.len() < 5 {
                    continue;
                }
                ring.sort_unstable();
                if (ring[ring.len() - 1] as i32 - ring[0] as i32) > RAMP {
                    continue;
                }
                let m = ring[ring.len() / 2];
                for &(a, b) in &comp {
                    let (a, b) = (a as usize, b as usize);
                    if let Some(t) = tiles[(b / TILE_N) * self.tx + a / TILE_N].as_mut() {
                        t[(b % TILE_N) * TILE_N + a % TILE_N] = m;
                    }
                }
                fixed += 1;
                samples += comp.len();
            }
        }
        println!("heightmap: flattened {fixed} spikes ({samples} samples)");
        HeightMap { ox: self.ox, oz: self.oz, tx: self.tx, tz: self.tz, tiles, lowest: self.lowest }
    }

    /// A map of the lowest collision surface (the ground, not roofs).
    pub fn new_lowest(min: [f32; 2], max: [f32; 2]) -> Self {
        Self { lowest: true, ..Self::new(min, max) }
    }

    /// Height of the 2 m sample under (x, z).
    pub fn get(&self, x: f32, z: f32) -> Option<f32> {
        let sx = ((x - self.ox) / SPACING).floor() as i64;
        let sz = ((z - self.oz) / SPACING).floor() as i64;
        if sx < 0 || sz < 0 {
            return None;
        }
        let (sx, sz) = (sx as usize, sz as usize);
        let (tx, tz) = (sx / TILE_N, sz / TILE_N);
        if tx >= self.tx || tz >= self.tz {
            return None;
        }
        let v = self.tiles[tz * self.tx + tx].as_ref()?[(sz % TILE_N) * TILE_N + sx % TILE_N];
        (v != i16::MIN && v != i16::MAX).then(|| v as f32 / 16.0)
    }

    pub fn used(&self) -> usize {
        self.tiles.iter().filter(|t| t.is_some()).count()
    }

    fn put(&mut self, sx: i64, sz: i64, h: f32) {
        if sx < 0 || sz < 0 {
            return;
        }
        let (sx, sz) = (sx as usize, sz as usize);
        let (tx, tz) = (sx / TILE_N, sz / TILE_N);
        if tx >= self.tx || tz >= self.tz {
            return;
        }
        let empty = if self.lowest { i16::MAX } else { i16::MIN };
        let tile = self.tiles[tz * self.tx + tx].get_or_insert_with(|| vec![empty; TILE_N * TILE_N]);
        let v = (h * 16.0).round().clamp(-32000.0, 32000.0) as i16;
        let slot = &mut tile[(sz % TILE_N) * TILE_N + sx % TILE_N];
        if (self.lowest && v < *slot) || (!self.lowest && v > *slot) {
            *slot = v;
        }
    }

    pub fn raster(&mut self, t: [[f32; 3]; 3]) {
        let [a, b, c] = t;
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-4 {
            return; // vertical in x/z: a wall, not a floor
        }
        let s = |v: f32, o: f32| (v - o) / SPACING - 0.5;
        let x0 = s(a[0].min(b[0]).min(c[0]), self.ox).ceil() as i64;
        let x1 = s(a[0].max(b[0]).max(c[0]), self.ox).floor() as i64;
        let z0 = s(a[2].min(b[2]).min(c[2]), self.oz).ceil() as i64;
        let z1 = s(a[2].max(b[2]).max(c[2]), self.oz).floor() as i64;
        if (x1 - x0) * (z1 - z0) > 1_000_000 {
            return;
        }
        let mut hit = false;
        for sz in z0..=z1 {
            for sx in x0..=x1 {
                let px = self.ox + (sx as f32 + 0.5) * SPACING;
                let pz = self.oz + (sz as f32 + 0.5) * SPACING;
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                let w0 = 1.0 - w1 - w2;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    self.put(sx, sz, a[1] * w0 + b[1] * w1 + c[1] * w2);
                    hit = true;
                }
            }
        }
        if !hit {
            // small triangle between samples: put its centroid
            let cx = (a[0] + b[0] + c[0]) / 3.0;
            let cz = (a[2] + b[2] + c[2]) / 3.0;
            let sx = ((cx - self.ox) / SPACING).floor() as i64;
            let sz = ((cz - self.oz) / SPACING).floor() as i64;
            self.put(sx, sz, (a[1] + b[1] + c[1]) / 3.0);
        }
    }
}

/// s8b (coord8, USER: "still so many invisible colliders"): the walkable ground per 2 m
/// sample built from ALL collision layers instead of the highest surface.
/// Every floor triangle adds its height at the sample centre (vertical ones are skipped as
/// before; a first try that added walls grew every building by a sample into the
/// sidewalks). Heights closer than CLEAR stack up (an obstacle you can't walk
/// under); the top of each stack with CLEAR above it is a standable layer. The sample
/// keeps its TOP layer (as before: roofs and big decks stay), except where the top layer
/// is a small overhead patch (awning, shelter roof, sign / signal arm, canopy, balcony:
/// a THIN connected area of <= OVERHEAD_MAX samples, every sample within 2 of its edge,
/// that has another layer under it) - there
/// the layer under it is used, so the player walks under it instead of into a wall.
/// Big patches too when they are OPEN underneath (< 30% of their edge samples have a wall
/// from the lower layer up past 1 m): elevated freeways, bridges - the one north of the
/// church cut the city in two. Buildings (walls all round) keep their roofs. One layer
/// only: the decks themselves are not walkable any more (the ground under them is).
fn dbg_sample() -> Option<(i64, i64)> {
    static D: std::sync::OnceLock<Option<(i64, i64)>> = std::sync::OnceLock::new();
    *D.get_or_init(|| {
        let v = std::env::var("PSP_HM_DEBUG").ok()?;
        let mut it = v.split(',').map(|t| t.trim().parse::<i64>().ok());
        Some((it.next()??, it.next()??))
    })
}

pub struct LayerMap {
    ox: f32,
    oz: f32,
    tx: usize,
    tz: usize,
    w: usize,
    /// per sample: (bottom, top) spans in 1/16 m; floors are (h, h)
    pts: Vec<Vec<(i16, i16)>>,
    /// per sample: vertical spans of walls (steep collision triangles) crossing it
    walls: Vec<Vec<(i16, i16)>>,
}

impl LayerMap {
    const CLEAR: i32 = 28; // 1.75 m in 1/16 m
    const OVERHEAD_MAX: usize = 300; // samples (1200 m2)
    const WATER_FLOOR: i16 = -91; // -5.7 m in 1/16 m (water sheet -6.02 m)

    pub fn new(min: [f32; 2], max: [f32; 2]) -> Self {
        let h = HeightMap::new(min, max);
        let w = h.tx * TILE_N;
        let n = w * h.tz * TILE_N;
        Self { ox: h.ox, oz: h.oz, tx: h.tx, tz: h.tz, w, pts: vec![Vec::new(); n], walls: vec![Vec::new(); n] }
    }

    fn push(&mut self, sx: i64, sz: i64, h0: f32, h1: f32) {
        if sx < 0 || sz < 0 || sx as usize >= self.w || sz as usize >= self.tz * TILE_N {
            return;
        }
        let q = |h: f32| (h * 16.0).round().clamp(-32000.0, 32000.0) as i16;
        self.pts[sz as usize * self.w + sx as usize].push((q(h0), q(h1)));
    }

    pub fn raster(&mut self, t: [[f32; 3]; 3]) {
        let [a, b, c] = t;
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-9 {
            return;
        }
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if (n[1] / l).abs() < 0.35 {
            // s9 (coord9): a steep face is a wall only. Its points used to go into the floor
            // stacks too: a deck's side skirt / a pillar face covering a sample centre filled
            // the gap between street and deck, the stack merged into one layer topped by the
            // deck, and the freeway north of the church became 2 m stripes of 11 m walls
            // (USER: "can barely leave the graveyard, can't drive on the roads").
            self.wall(t);
            return;
        }
        if det.abs() < 1e-4 {
            return; // vertical in x/z: a wall, not a floor (same as HeightMap::raster)
        }
        let s = |v: f32, o: f32| (v - o) / SPACING - 0.5;
        let x0 = s(a[0].min(b[0]).min(c[0]), self.ox).ceil() as i64;
        let x1 = s(a[0].max(b[0]).max(c[0]), self.ox).floor() as i64;
        let z0 = s(a[2].min(b[2]).min(c[2]), self.oz).ceil() as i64;
        let z1 = s(a[2].max(b[2]).max(c[2]), self.oz).floor() as i64;
        if (x1 - x0) * (z1 - z0) > 1_000_000 {
            return;
        }
        // s9: undersides are not floors (a 1.9 m thick freeway / rail deck had its underside as
        // the 'layer under' the deck top, so the deck never joined the street and stayed a
        // stripe of 11 m walls); collision winding is consistent: tops n.y > 0, undersides -1
        let down = n[1] / l < 0.0;
        let mut hit = false;
        for sz in z0..=z1 {
            for sx in x0..=x1 {
                let px = self.ox + (sx as f32 + 0.5) * SPACING;
                let pz = self.oz + (sz as f32 + 0.5) * SPACING;
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                let w0 = 1.0 - w1 - w2;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let h = a[1] * w0 + b[1] * w1 + c[1] * w2;
                    self.push_f(sx, sz, h, down);
                    if dbg_sample() == Some((sx, sz)) {
                        println!("hmdbg tri at sample: h {h:.2} n.y {:.3} det {det:.3}", n[1] / l);
                    }
                    hit = true;
                }
            }
        }
        if !hit {
            let cx = (a[0] + b[0] + c[0]) / 3.0;
            let cz = (a[2] + b[2] + c[2]) / 3.0;
            let h = (a[1] + b[1] + c[1]) / 3.0;
            self.push_f(((cx - self.ox) / SPACING).floor() as i64, ((cz - self.oz) / SPACING).floor() as i64, h, down);
        }
    }

    /// s9: a floor point; `down` = from a downward-facing triangle (an underside: deck / slab /
    /// awning bottoms), stored as (h + 1/16, h) so `walkable` can tell it apart.
    fn push_f(&mut self, sx: i64, sz: i64, h: f32, down: bool) {
        if !down {
            return self.push(sx, sz, h, h);
        }
        if sx < 0 || sz < 0 || sx as usize >= self.w || sz as usize >= self.tz * TILE_N {
            return;
        }
        let q = (h * 16.0).round().clamp(-32000.0, 32000.0) as i16;
        self.pts[sz as usize * self.w + sx as usize].push((q.saturating_add(1), q));
    }

    /// Record a steep triangle's height span on every sample its x/z footprint crosses.
    fn wall(&mut self, t: [[f32; 3]; 3]) {
        let [a, b, c] = t;
        let q = |h: f32| (h * 16.0).round().clamp(-32000.0, 32000.0) as i16;
        let span = (q(a[1].min(b[1]).min(c[1])), q(a[1].max(b[1]).max(c[1])));
        let mut cells: Vec<usize> = Vec::new();
        for (p, r) in [(a, b), (b, c), (c, a)] {
            let len = ((r[0] - p[0]).powi(2) + (r[2] - p[2]).powi(2)).sqrt();
            let steps = (len / 0.25).ceil().max(1.0) as usize;
            if steps > 2000 {
                return;
            }
            for i in 0..=steps {
                let f = i as f32 / steps as f32;
                let sx = ((p[0] + (r[0] - p[0]) * f - self.ox) / SPACING).floor() as i64;
                let sz = ((p[2] + (r[2] - p[2]) * f - self.oz) / SPACING).floor() as i64;
                if sx < 0 || sz < 0 || sx as usize >= self.w || sz as usize >= self.tz * TILE_N {
                    continue;
                }
                let k = sz as usize * self.w + sx as usize;
                if !cells.contains(&k) {
                    cells.push(k);
                }
            }
        }
        for k in cells {
            self.walls[k].push(span);
        }
    }

    /// The walkable height map (see the type doc).
    /// The walkable height map (see the type doc) + the UPPER layer where a lower one was
    /// chosen (overpass / freeway decks, awning tops): the PSP picks per lookup the layer
    /// nearest the caller's height, so roads on decks stay drivable (s8c).
    pub fn walkable(mut self) -> (HeightMap, HeightMap) {
        const NONE: i16 = i16::MIN;
        let n = self.pts.len();
        let (mut top, mut under) = (vec![NONE; n], vec![NONE; n]);
        // s9 debug: PSP_HM_DEBUG=sx,sz dumps the stacks / walls round a sample and its patch
        let dbg: Option<usize> = std::env::var("PSP_HM_DEBUG").ok().and_then(|v| {
            let mut it = v.split(',').map(|t| t.trim().parse::<usize>().ok());
            Some(it.next()?? + it.next()?? * self.w)
        });
        if let Some(d) = dbg {
            for dz in -2i64..=2 {
                for dx in -2i64..=2 {
                    let j = (d as i64 + dz * self.w as i64 + dx) as usize;
                    let mut p = self.pts[j].clone();
                    p.sort_unstable();
                    let f: Vec<String> = p.iter().map(|q| format!("{:.1}", q.0 as f32 / 16.0)).collect();
                    let wl: Vec<String> = self.walls[j].iter().map(|q| format!("{:.1}..{:.1}", q.0 as f32 / 16.0, q.1 as f32 / 16.0)).collect();
                    println!("hmdbg ({dx},{dz}) floors [{}] walls [{}]", f.join(" "), wl.join(" "));
                }
            }
        }
        let mut upper = vec![NONE; n];
        for i in 0..n {
            let p = &mut self.pts[i];
            if p.is_empty() {
                continue;
            }
            // s9: drop underside points (marked bottom > top) where the sample has real floors;
            // keep them as floors where nothing faces up (flipped meshes: no holes)
            if p.iter().any(|q| q.0 <= q.1) {
                p.retain(|q| q.0 <= q.1);
            } else {
                for q in p.iter_mut() {
                    q.0 = q.1;
                }
            }
            p.sort_unstable();
            // merge spans closer than CLEAR; each merged stack's top is a layer
            let mut layers: Vec<i16> = Vec::new();
            let mut g = p[0].1;
            for &(b0, b1) in p.iter().skip(1) {
                if (b0 as i32 - g as i32) < Self::CLEAR {
                    g = g.max(b1);
                } else {
                    layers.push(g);
                    g = b1;
                }
            }
            layers.push(g);
            top[i] = layers[layers.len() - 1];
            // the layer under must be above the water (-6.02 m): no bridge -> sea floor
            if layers.len() >= 2 && layers[layers.len() - 2] > Self::WATER_FLOOR {
                under[i] = layers[layers.len() - 2];
            }
            self.pts[i] = Vec::new();
        }
        // small overhead patches -> the layer under them
        let w = self.w as i64;
        let hgt = (self.tz * TILE_N) as i64;
        let mut seen = vec![false; n];
        let (mut patches, mut samples) = (0usize, 0usize);
        let (mut opens, mut open_samples) = (0usize, 0usize);
        for start in 0..n {
            if under[start] == NONE || seen[start] {
                continue;
            }
            seen[start] = true;
            let mut comp = vec![start];
            let mut k = 0;
            while k < comp.len() {
                let i = comp[k];
                k += 1;
                let (x, z) = (i as i64 % w, i as i64 / w);
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (c, d) = (x + dx, z + dz);
                    if c < 0 || d < 0 || c >= w || d >= hgt {
                        continue;
                    }
                    let j = (d * w + c) as usize;
                    if !seen[j] && under[j] != NONE && (top[j] as i32 - top[i] as i32).abs() <= 20 {
                        seen[j] = true;
                        comp.push(j);
                    }
                }
            }
            // thin only (awnings, shelters, arms, balconies): every sample within 1 of the
            // patch edge; wide patches (building interiors, decks) keep their top layer
            let inside = |j: usize| comp.contains(&j);
            let thin = comp.len() <= Self::OVERHEAD_MAX
                && comp.iter().all(|&i| {
                    let (x, z) = (i as i64 % w, i as i64 / w);
                    [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| {
                        (1..=2).any(|r| {
                            let (c, d) = (x + dx * r, z + dz * r);
                            c < 0 || d < 0 || c >= w || d >= hgt || !inside((d * w + c) as usize)
                        })
                    })
                });
            // open underneath (overpass, bridge, canopy): few of the patch's edge samples
            // (or their outside neighbours) have a wall from the lower layer up past 1 m
            let walled = |j: usize, lo: i16| self.walls[j].iter().any(|&(b0, b1)| (b0 as i32) <= lo as i32 + 8 && (b1 as i32) >= lo as i32 + 24);
            let (mut edge, mut edge_walled, mut edge_joined) = (0usize, 0usize, 0usize);
            {
                for &i in &comp {
                    let (x, z) = (i as i64 % w, i as i64 / w);
                    let mut is_edge = false;
                    let mut joined = false;
                    let mut wl = walled(i, under[i]);
                    for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                        let (c, d) = (x + dx, z + dz);
                        if c < 0 || d < 0 || c >= w || d >= hgt {
                            continue;
                        }
                        let j = (d * w + c) as usize;
                        if seen[j] && under[j] != NONE && (top[j] as i32 - top[i] as i32).abs() <= 20 {
                            continue; // inside (same patch)
                        }
                        is_edge = true;
                        wl |= walled(j, under[i]);
                        // the lower layer continues into the ground outside the patch
                        if top[j] != NONE && (top[j] as i32 - under[i] as i32).abs() <= 20 {
                            joined = true;
                        }
                    }
                    if is_edge {
                        edge += 1;
                        edge_walled += wl as usize;
                        edge_joined += joined as usize;
                    }
                }
            }
            // and the lower layer must join the ground around the patch on >= half of its
            // edge (an overpass over a street does; a bridge over water / a gorge doesn't)
            let joins = edge > 0 && edge_joined * 2 >= edge;
            // s9: with steep faces no longer bridging the layers, small roofed things whose
            // ground runs under them (kiosks, booths, sheds) are 2-layer too: keep the ones
            // with walls round their edge solid (awnings / canopies are open on most sides)
            let thin = thin && joins && (edge_walled as f32) < 0.5 * edge as f32;
            // s9: 0.3 -> 0.5: the freeway / rail deck north of the church is 35 % 'walled' (pillars,
            // fences and buildings along the street under it); buildings are ~100 %
            let open = !thin && joins && (edge_walled as f32) < 0.5 * edge as f32;
            if open {
                opens += 1;
                open_samples += comp.len();
            }
            if dbg.is_some_and(|d| comp.contains(&d)) {
                println!("hmdbg patch: {} samples, edge {edge} walled {edge_walled} joined {edge_joined}, thin {thin} open {open}", comp.len());
            }
            if thin || open {
                for &i in &comp {
                    upper[i] = top[i];
                    top[i] = under[i];
                }
                patches += 1;
                samples += comp.len();
            }
        }
        println!("heightmap: layered, {patches} overhead patches ({samples} samples) walk under, of them {opens} big open structures ({open_samples} samples: overpasses, bridges)");
        let map = |vals: &[i16]| {
            let mut out = HeightMap::new([self.ox, self.oz], [self.ox, self.oz]);
            out.ox = self.ox;
            out.oz = self.oz;
            out.tx = self.tx;
            out.tz = self.tz;
            out.tiles = vec![None; self.tx * self.tz];
            for (i, &v) in vals.iter().enumerate() {
                if v == NONE {
                    continue;
                }
                let (x, z) = (i % self.w, i / self.w);
                let t = out.tiles[(z / TILE_N) * self.tx + x / TILE_N].get_or_insert_with(|| vec![i16::MIN; TILE_N * TILE_N]);
                t[(z % TILE_N) * TILE_N + x % TILE_N] = v;
            }
            out
        };
        (map(&top), map(&upper))
    }
}

fn align(buf: &mut Vec<u8>) {
    while buf.len() % 16 != 0 {
        buf.push(0);
    }
}

fn u16le(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn u32le(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn f32le(b: &mut Vec<u8>, v: f32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn set_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn colour(l: f32) -> u16 {
    let l = l.clamp(0.0, 1.0);
    let r = (l * 31.0).round() as u16;
    let g = (l * 63.0).round() as u16;
    r | (g << 5) | (r << 11)
}

struct CellRec {
    center: [f32; 3],
    half: [f32; 3],
    vert_off: u32,
    vert_count: u32,
    idx_off: u32,
    first_batch: u32,
    batch_count: u32,
    tri_count: u32,
    far: f32,
    near: f32,
    group: u32,
    quad_len: u32, // s18 perf18
}

impl PakBuilder {
    pub fn write(&self, spawn: [f32; 3], water_y: f32, hm: &HeightMap) -> Vec<u8> {
        self.write_layers(spawn, water_y, hm, None)
    }

    /// `upper` (s8c): optional second height layer; written as "HM2T" + a second tile
    /// table right after the first one (older EBOOTs ignore it).
    pub fn write_layers(&self, spawn: [f32; 3], water_y: f32, hm: &HeightMap, upper: Option<&HeightMap>) -> Vec<u8> {
        // s33 bake33: the new map is made from the fine cells (no post spikes; the old values in it are flattened there)
        let flat = (!crate::bake33::on()).then(|| hm.flatten_spikes());
        let hm = flat.as_ref().unwrap_or(hm);
        let mut b = vec![0u8; 64];
        b[0..4].copy_from_slice(b"SWP1");
        // version 2: 64 B cell records with a draw distance at +48
        let v2 = self.cells.iter().any(|c| c.far > 0.0 || c.near > 0.0);
        set_u32(&mut b, 4, if v2 { 2 } else { 1 });

        // textures: region A (resident on the PSP) = every CLUT + the levels <= 32 px wide;
        // region B (streamed per texture near the player) = the bigger levels, contiguous
        // per texture. The PSP binds whatever levels it has (header +52 = end of region A).
        let keep = |i: usize| self.resident_tex.contains(&i); // s26 near26
        let small = |i: usize, t: &TexOut, l: usize| keep(i) || (t.tex.w >> l) <= 32;
        let mut tex_offs: Vec<(u32, Vec<u32>)> = Vec::new();
        for (ti, t) in self.textures.iter().enumerate() {
            align(&mut b);
            let clut = b.len();
            for c in &t.tex.clut {
                u32le(&mut b, *c);
            }
            let mut lv = vec![0u32; t.tex.levels.len()];
            for (l, data) in t.tex.levels.iter().enumerate() {
                if small(ti, t, l) {
                    align(&mut b);
                    lv[l] = b.len() as u32;
                    b.extend_from_slice(data);
                }
            }
            tex_offs.push((clut as u32, lv));
        }
        align(&mut b);
        let res_end = b.len() as u32;
        for (ti, (t, (_, lv))) in self.textures.iter().zip(tex_offs.iter_mut()).enumerate() {
            for (l, data) in t.tex.levels.iter().enumerate() {
                if !small(ti, t, l) {
                    align(&mut b);
                    lv[l] = b.len() as u32;
                    b.extend_from_slice(data);
                }
            }
        }

        // geometry (streamed from the Memory Stick by the PSP; everything else stays resident)
        align(&mut b);
        let geo_start = b.len() as u32;
        let mut cells = Vec::new();
        let mut batches: Vec<(u16, u16, f32, u32, u32)> = Vec::new();
        for c in &self.cells {
            let mut lo = [f32::MAX; 3];
            let mut hi = [f32::MIN; 3];
            for bt in &c.batches {
                for t in &bt.tris {
                    for v in t {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v.p[k]);
                            hi[k] = hi[k].max(v.p[k]);
                        }
                    }
                }
            }
            let far = c.far;
            let (near, group) = (c.near, c.group);
            let center = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
            let half = [0, 1, 2].map(|k| ((hi[k] - lo[k]) * 0.5).max(0.01));
            let q = |v: &VertOut| -> [i16; 3] { [0, 1, 2].map(|k| ((v.p[k] - center[k]) / half[k] * 32767.0).round().clamp(-32767.0, 32767.0) as i16) };

            // s18 perf18: quadrant of a triangle (centroid vs the record centre), cyclic order
            let quad_of = |t: &[VertOut; 3]| -> usize {
                let (x, z) = ((t[0].p[0] + t[1].p[0] + t[2].p[0]) / 3.0, (t[0].p[2] + t[1].p[2] + t[2].p[2]) / 3.0);
                match (x >= center[0], z >= center[2]) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                    (false, true) => 3,
                }
            };
            let quads = self.quads;
            let lod = !c.lod.is_empty(); // s21 gfx21
            assert!(!(lod && quads), "s21 gfx21: LOD and quadrant tables are exclusive");
            let sorted: Vec<Vec<(&[VertOut; 3], u8)>> = c
                .batches
                .iter()
                .enumerate()
                .map(|(bi, bt)| {
                    let mut v: Vec<(&[VertOut; 3], u8)> = bt.tris.iter().enumerate().map(|(ti, t)| (t, if lod { c.lod[bi][ti] } else { 0 })).collect();
                    if quads {
                        v.sort_by_key(|t| quad_of(t.0)); // stable
                    }
                    if lod {
                        v.sort_by_key(|t| t.1); // s21 gfx21: stable, by LOD segment
                    }
                    v
                })
                .collect();
            let mut part_l: Vec<[u32; LOD_SEGS]> = Vec::new(); // s21 gfx21
            let mut cur_l = [0u32; LOD_SEGS];
            let mut part_q: Vec<[u32; 4]> = Vec::new();
            let mut qbox = [[i16::MAX, i16::MAX, i16::MAX, i16::MIN, i16::MIN, i16::MIN]; 4];
            let mut cur_q = [0u32; 4];
            // s34 wall34: box per batch (x quadrant), src/box34.rs
            const NOBOX: [[i16; 6]; 4] = [[i16::MAX, i16::MAX, i16::MAX, i16::MIN, i16::MIN, i16::MIN]; 4];
            let mut part_b: Vec<[[i16; 6]; 4]> = Vec::new();
            let mut cur_b = NOBOX;
            // parts of < 65536 vertices
            let mut verts: Vec<[u16; 6]> = Vec::new();
            let mut map: HashMap<[u16; 6], u16> = HashMap::new();
            let mut idx: Vec<u16> = Vec::new();
            let mut part_batches: Vec<(u16, u16, f32, u32, u32)> = Vec::new();
            let mut tri_count = 0u32;
            let flush = |b: &mut Vec<u8>,
                         verts: &mut Vec<[u16; 6]>,
                         map: &mut HashMap<[u16; 6], u16>,
                         idx: &mut Vec<u16>,
                         part_batches: &mut Vec<(u16, u16, f32, u32, u32)>,
                         tri_count: &mut u32,
                         cells: &mut Vec<CellRec>,
                         batches: &mut Vec<(u16, u16, f32, u32, u32)>,
                         part_q: &mut Vec<[u32; 4]>,
                         qbox: &mut [[i16; 6]; 4],
                         part_l: &mut Vec<[u32; LOD_SEGS]>,
                         part_b: &mut Vec<[[i16; 6]; 4]>| {
                if part_batches.is_empty() {
                    return;
                }
                align(b);
                let vo = b.len() as u32;
                for v in verts.iter() {
                    for x in v {
                        u16le(b, *x);
                    }
                }
                align(b);
                let io = b.len() as u32;
                for i in idx.iter() {
                    u16le(b, *i);
                }
                // s18 perf18: quadrant table (4-byte aligned after the indices)
                let mut quad_len = 0;
                if quads {
                    while b.len() % 4 != 0 {
                        b.push(0);
                    }
                    let q0 = b.len();
                    for bx in qbox.iter() {
                        for v in bx {
                            b.extend_from_slice(&v.to_le_bytes());
                        }
                    }
                    for qc in part_q.iter() {
                        for v in qc {
                            u32le(b, *v);
                        }
                    }
                    quad_len = (b.len() - q0) as u32;
                }
                // s21 gfx21: collider LOD table (4-byte aligned after the indices)
                if lod {
                    while b.len() % 4 != 0 {
                        b.push(0);
                    }
                    let q0 = b.len();
                    for lc in part_l.iter() {
                        for v in lc {
                            u32le(b, *v);
                        }
                    }
                    quad_len = (b.len() - q0) as u32;
                }
                if box34_on() {
                    // s34 wall34: [i8; 6] (low corner, high corner in 1/127 of the half size, rounded outwards)
                    while b.len() % 4 != 0 {
                        b.push(0);
                    }
                    let q0 = b.len();
                    for pb in part_b.iter() {
                        for bx in pb.iter().take(if quads { 4 } else { 1 }) {
                            for (k, v) in bx.iter().enumerate() {
                                let v = *v as f32 * 127.0 / 32767.0;
                                b.push(if bx[0] > bx[3] { if k < 3 { 127 } else { -128 } } else if k < 3 { (v - 0.01).floor().max(-128.0) as i8 } else { (v + 0.01).ceil().min(127.0) as i8 } as u8);
                            }
                        }
                    }
                    while b.len() % 4 != 0 {
                        b.push(0);
                    }
                    quad_len += (b.len() - q0) as u32;
                }
                part_b.clear();
                part_l.clear();
                part_q.clear();
                *qbox = [[i16::MAX, i16::MAX, i16::MAX, i16::MIN, i16::MIN, i16::MIN]; 4];
                cells.push(CellRec {
                    center,
                    half,
                    vert_off: vo,
                    vert_count: verts.len() as u32,
                    idx_off: io,
                    first_batch: batches.len() as u32,
                    batch_count: part_batches.len() as u32,
                    tri_count: *tri_count,
                    far,
                    near,
                    group,
                    quad_len,
                });
                batches.append(part_batches);
                verts.clear();
                map.clear();
                idx.clear();
                *tri_count = 0;
            };
            for (bt, tris_sorted) in c.batches.iter().zip(&sorted) {
                let mut first = idx.len() as u32;
                cur_q = [0; 4];
                cur_l = [0; LOD_SEGS];
                cur_b = NOBOX;
                for &(t, seg) in tris_sorted {
                    if verts.len() + 3 > 65535 {
                        let n = idx.len() as u32 - first;
                        if n > 0 {
                            part_batches.push((bt.tex, bt.alpha as u16, bt.uv_scale, first, n));
                            part_q.push(cur_q);
                            part_l.push(cur_l);
                            part_b.push(cur_b);
                        }
                        cur_b = NOBOX;
                        cur_q = [0; 4];
                        cur_l = [0; LOD_SEGS];
                        flush(&mut b, &mut verts, &mut map, &mut idx, &mut part_batches, &mut tri_count, &mut cells, &mut batches, &mut part_q, &mut qbox, &mut part_l, &mut part_b);
                        first = 0;
                    }
                    let qd = quad_of(t);
                    cur_q[qd] += 3;
                    cur_l[seg as usize] += 3; // s21 gfx21
                    for v in t {
                        let p = q(v);
                        for k in 0..3 {
                            qbox[qd][k] = qbox[qd][k].min(p[k]);
                            qbox[qd][k + 3] = qbox[qd][k + 3].max(p[k]);
                            let bx = &mut cur_b[if quads { qd } else { 0 }];
                            bx[k] = bx[k].min(p[k]);
                            bx[k + 3] = bx[k + 3].max(p[k]);
                        }
                        let key = [v.uv[0], v.uv[1], colour(v.light), p[0] as u16, p[1] as u16, p[2] as u16];
                        let i = *map.entry(key).or_insert_with(|| {
                            verts.push(key);
                            (verts.len() - 1) as u16
                        });
                        idx.push(i);
                    }
                    tri_count += 1;
                }
                let n = idx.len() as u32 - first;
                if n > 0 {
                    part_batches.push((bt.tex, bt.alpha as u16, bt.uv_scale, first, n));
                    part_q.push(cur_q);
                    part_l.push(cur_l);
                    part_b.push(cur_b);
                }
            }
            flush(&mut b, &mut verts, &mut map, &mut idx, &mut part_batches, &mut tri_count, &mut cells, &mut batches, &mut part_q, &mut qbox, &mut part_l, &mut part_b);
        }

        // height map: tile blobs first (streamed by the PSP), then header + tile table (resident)
        let encode = |b: &mut Vec<u8>, t: &[i16]| {
            // kind 1 (8-bit): i16 min, u8 steps of 1/8 m (255 = none) when the tile spans
            // under ~32 m of height; kind 0: raw i16 (1/16 m, i16::MIN = none)
            let vals: Vec<i32> = t.iter().filter(|&&v| v != i16::MIN).map(|&v| v as i32).collect();
            let (lo, hi) = (vals.iter().copied().min().unwrap_or(0), vals.iter().copied().max().unwrap_or(0));
            if hi - lo <= 254 * 2 {
                u16le(b, 1);
                b.extend_from_slice(&(lo as i16).to_le_bytes());
                for &v in t {
                    b.push(if v == i16::MIN { 255 } else { ((v as i32 - lo + 1) / 2).min(254) as u8 });
                }
            } else {
                u16le(b, 0);
                for v in t {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
        };
        let mut tile_at = vec![0u32; hm.tiles.len()];
        for (i, t) in hm.tiles.iter().enumerate() {
            if let Some(t) = t {
                align(&mut b);
                tile_at[i] = b.len() as u32;
                encode(&mut b, t);
            }
        }
        let mut tile2_at = vec![0u32; hm.tiles.len()];
        let mut upper_tiles = 0usize;
        if let Some(up) = upper {
            for (i, t) in up.tiles.iter().enumerate() {
                if let Some(t) = t {
                    align(&mut b);
                    tile2_at[i] = b.len() as u32;
                    encode(&mut b, t);
                    upper_tiles += 1;
                }
            }
            println!("heightmap: upper layer {upper_tiles} tiles");
        }
        align(&mut b);
        let hmap_off = b.len() as u32;
        f32le(&mut b, hm.ox);
        f32le(&mut b, hm.oz);
        f32le(&mut b, SPACING);
        u32le(&mut b, hm.tx as u32);
        u32le(&mut b, hm.tz as u32);
        u32le(&mut b, TILE_N as u32);
        for at in &tile_at {
            u32le(&mut b, *at);
        }
        if upper.is_some() {
            b.extend_from_slice(b"HM2T");
            for at in &tile2_at {
                u32le(&mut b, *at);
            }
        }

        // tables
        align(&mut b);
        let tex_off = b.len() as u32;
        for (t, (clut, lv)) in self.textures.iter().zip(&tex_offs) {
            u16le(&mut b, t.tex.w as u16);
            u16le(&mut b, t.tex.h as u16);
            b.push(lv.len() as u8);
            b.push(t.alpha as u8 | (t.tex.bpp4 as u8) << 1);
            u16le(&mut b, 0);
            u32le(&mut b, *clut);
            for i in 0..5 {
                u32le(&mut b, lv.get(i).copied().unwrap_or(0));
            }
        }
        align(&mut b);
        let cell_off = b.len() as u32;
        for c in &cells {
            for v in c.center.iter().chain(c.half.iter()) {
                f32le(&mut b, *v);
            }
            for v in [c.vert_off, c.vert_count, c.idx_off, c.first_batch, c.batch_count, c.tri_count] {
                u32le(&mut b, v);
            }
            if v2 {
                f32le(&mut b, c.far);
                f32le(&mut b, c.near);
                u32le(&mut b, c.group);
                u32le(&mut b, c.quad_len); // s18 perf18 (was 4 zero bytes)
            }
        }
        align(&mut b);
        let batch_off = b.len() as u32;
        for (tex, flags, scale, first, n) in &batches {
            u16le(&mut b, *tex);
            u16le(&mut b, *flags);
            f32le(&mut b, *scale);
            u32le(&mut b, *first);
            u32le(&mut b, *n);
        }

        set_u32(&mut b, 8, self.textures.len() as u32);
        set_u32(&mut b, 12, tex_off);
        set_u32(&mut b, 16, cells.len() as u32);
        set_u32(&mut b, 20, cell_off);
        set_u32(&mut b, 24, batches.len() as u32);
        set_u32(&mut b, 28, batch_off);
        for (k, v) in spawn.iter().enumerate() {
            b[32 + k * 4..36 + k * 4].copy_from_slice(&v.to_le_bytes());
        }
        set_u32(&mut b, 44, hmap_off);
        b[48..52].copy_from_slice(&water_y.to_le_bytes());
        set_u32(&mut b, 52, res_end);
        set_u32(&mut b, 60, geo_start);
        b
    }
}
