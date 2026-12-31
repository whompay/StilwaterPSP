// SPDX-License-Identifier: Apache-2.0
//! `props.pak`: the small objects of the FULL-detail chunks (headstones, fences,
//! benches, lamps, bins, poles, ...) that the `_al` layer of `stilwater.pak` does
//! not have. Same SWP1 format (version 2: every cell carries a draw distance).
//!
//! Selection (RULES, tuned by eye, [`is_prop`]): render meshes at least 0.25 m
//! tall (flat pieces belong to the full-detail ground of stilwater.pak), not
//! terrain / shadow-decal textures, either under 20 m across or low (<= 3.5 m)
//! and standing on the ground (fences, walls; up to 60 m long). Building
//! materials (`<letter><2 digits>_*`) only in that low-on-the-ground case:
//! higher up they are trim the `_al` buildings already have. Each object is
//! simplified by vertex clustering (grid = size / 5, keeping UV seams and hard
//! edges); every 32 m cell keeps at most 1500 triangles per size class, biggest
//! objects first; past that, objects get a coarse version (grid = size / 2) up to
//! 4000 triangles per cell, and only the smallest clutter beyond that is dropped.
//! Textures shrink to 32 px with 16 colours (GE T4). Objects under 4 m are drawn
//! to 50 m, bigger ones to 90 m.

use crate::pak::{BatchOut, CellOut, HeightMap, PakBuilder, TexOut, VertOut};
use crate::{V, light, lower, stem, texture};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

const CELL: f32 = 32.0;
/// s20 fence20: cell size per class (small 32 m, big 64 m, colliders 48 m): every record costs ~150 B of
/// resident PSP RAM (header + World cell); 32 m collider cells (+3.7k records) cost ~570 KiB of arena.
fn cell_m(class: u8) -> f32 {
    if !crate::fence::on() { CELL } else { [CELL, 64.0, 48.0][class as usize] }
}
const UV_BUCKET: f32 = 16.0;
pub const NEAR_SMALL: f32 = 30.0; // s20 fence20: was 50 (small clutter drawn to 24 m, colliders have their own class)
pub const NEAR_BIG: f32 = 90.0;

/// Per 32 m cell and size class: triangles kept (biggest objects first).
const BUDGET: usize = 500; // s20 fence20: was 700 (clutter pays for the colliders)
/// Hard cap per cell and size class (normal + coarse): only the smallest clutter
/// of the densest cells (shop interiors full of cans and shelves) is dropped.
const CAP: usize = 1200; // s20 fence20: was 1800
/// s20 fence20: collider cells (class 2): normal form up to this many triangles per cell, then
/// coarse, never dropped.
const BUDGET_COLL: usize = 1200; // per 48 m cell
/// s20 fence20: draw distance of collider cells (drawn to this, NOT scaled by PROP_FAR_SCALE;
/// marked .25 m, see src/world.rs coll_far).
pub const COLL_FAR: f32 = 32.0;
/// s20 fence20: hard cap per collider cell (normal + coarse); past it the smallest colliders go
/// (a record must fit the PSP stream arena: ~20 B per triangle).
const CAP_COLL: usize = 12000; // per 48 m cell (~240 KiB record)
/// s21 gfx21: collider near/far LOD. Every collider object also gets a far form (small things: a textured
/// oriented box, 10 tris; walls: a much coarser clustering) and each collider record a table of 16 m
/// tiles (3 x 3): the PSP draws the near form of a tile only while the camera is within LOD_NEAR m of it,
/// else its far form (never nothing: no collider becomes invisible). Record `near` = LOD_NEAR marks it.
/// Env PSP_GFX21=0 = no far forms (fence20 records).
pub const LOD_NEAR: f32 = 10.0;
/// s21 gfx21: clutter records (classes 0/1) get far forms + LOD tables too.
const LOD_CLUTTER: bool = true;
const LOD_T: usize = 3;
pub fn gfx21_on() -> bool {
    std::env::var("PSP_GFX21").map_or(true, |v| v != "0")
}
type Part = ((String, String, bool), Vec<[V; 3]>);
/// s21 gfx21: UVs of a box face's 4 corners from a least-squares planar fit of the source triangles facing
/// `n` (dot > 0.5); None when fewer than 3 such vertices or the fit is singular.
fn face_uv(tris: &[[V; 3]], n: [f32; 3], q: &[[f32; 3]; 4], sgn: f32) -> Option<[[f32; 2]; 4]> {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let nrm = |a: [f32; 3]| { let l = dot(a, a).sqrt().max(1e-9); [a[0] / l, a[1] / l, a[2] / l] };
    let su = nrm(sub(q[1], q[0]));
    let tv0 = sub(q[3], q[0]);
    let tv = nrm(sub(tv0, [su[0] * dot(tv0, su), su[1] * dot(tv0, su), su[2] * dot(tv0, su)]));
    let (mut m, mut r) = ([[0.0f64; 3]; 3], [[0.0f64; 3]; 2]);
    let (mut lo, mut hi, mut cnt) = ([f32::MAX; 2], [f32::MIN; 2], 0usize);
    for t in tris {
        let (u, w) = (sub(t[1].p, t[0].p), sub(t[2].p, t[0].p));
        let c = nrm([u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]]);
        if dot(c, n) * sgn < 0.5 {
            continue;
        }
        for v in t {
            let x = [dot(sub(v.p, q[0]), su) as f64, dot(sub(v.p, q[0]), tv) as f64, 1.0];
            for i in 0..3 {
                for j in 0..3 {
                    m[i][j] += x[i] * x[j];
                }
                r[0][i] += x[i] * v.uv[0] as f64;
                r[1][i] += x[i] * v.uv[1] as f64;
            }
            for k in 0..2 {
                lo[k] = lo[k].min(v.uv[k]);
                hi[k] = hi[k].max(v.uv[k]);
            }
            cnt += 1;
        }
    }
    if cnt < 3 {
        return None;
    }
    // solve m x = r (3x3, Cramer) for both UV channels; singular (all points on a line) -> mean UV
    let det = |a: &[[f64; 3]; 3]| a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let d = det(&m);
    let coef = |rr: &[f64; 3]| -> [f64; 3] {
        if d.abs() < 1e-9 {
            return [0.0, 0.0, rr[2] / m[2][2].max(1e-9)];
        }
        [0, 1, 2].map(|c| {
            let mut a = m;
            for i in 0..3 {
                a[i][c] = rr[i];
            }
            det(&a) / d
        })
    };
    let (cu, cv) = (coef(&r[0]), coef(&r[1]));
    Some(q.map(|p| {
        let x = [dot(sub(p, q[0]), su) as f64, dot(sub(p, q[0]), tv) as f64, 1.0];
        let f = |c: [f64; 3], k: usize| ((c[0] * x[0] + c[1] * x[1] + c[2]) as f32).clamp(lo[k], hi[k]);
        [f(cu, 0), f(cv, 1)]
    }))
}

/// s21 gfx21: far form of an object's near form: Ok(parts) or Err(reason: 0 few tris, 1 no form spans it,
/// 2 not cheaper). Box = oriented box (PCA in xz, 5 faces, winding of the source, UVs of the nearest source
/// vertex of the dominant texture): small objects (diag < 8 m), or bigger ones whose footprint fills >= 60 %
/// of the box (straight walls; box faces cut to <= 8 m edges for the GE guard band); alpha only when thin
/// (< 0.3 m: the box faces lie on the fence). Else a much coarser clustering that still spans the object.
fn far_form(parts: &[Part], allow_cluster: bool) -> Result<Vec<Part>, u8> {
    let n_near: usize = parts.iter().map(|p| p.1.len()).sum();
    if n_near < 16 {
        return Err(0);
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in parts {
        for t in &p.1 {
            for v in t {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.p[k]);
                    hi[k] = hi[k].max(v.p[k]);
                }
            }
        }
    }
    let e = [0, 1, 2].map(|k| hi[k] - lo[k]);
    let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
    let alpha = parts.iter().any(|p| p.0 .2);
    // oriented box in xz (principal axis of the vertices)
    let pts: Vec<&V> = parts.iter().flat_map(|p| p.1.iter().flat_map(|t| t.iter())).collect();
    let nf = pts.len() as f32;
    let (mx, mz) = (pts.iter().map(|v| v.p[0]).sum::<f32>() / nf, pts.iter().map(|v| v.p[2]).sum::<f32>() / nf);
    let (mut cxx, mut czz, mut cxz) = (0.0f32, 0.0f32, 0.0f32);
    for v in &pts {
        let (x, z) = (v.p[0] - mx, v.p[2] - mz);
        cxx += x * x;
        czz += z * z;
        cxz += x * z;
    }
    let th = 0.5 * (2.0 * cxz).atan2(cxx - czz);
    let (a, b) = ([th.cos(), th.sin()], [-th.sin(), th.cos()]);
    let proj = |p: [f32; 3]| -> (f32, f32) {
        let (x, z) = (p[0] - mx, p[2] - mz);
        (x * a[0] + z * a[1], x * b[0] + z * b[1])
    };
    let (mut a0, mut a1, mut b0, mut b1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for v in &pts {
        let (ua, ub) = proj(v.p);
        a0 = a0.min(ua);
        a1 = a1.max(ua);
        b0 = b0.min(ub);
        b1 = b1.max(ub);
    }
    let thin = (a1 - a0).min(b1 - b0);
    // s21 gfx21 (21002): the box must fill its three projections (top a/b, sides a/y and b/y) >= 60 %
    // (21001 shots: lamp posts with arms / barrier arms / signs on poles became tall fat pillars)
    let mut box_ok = diag < 60.0 && (diag < 8.0 || allow_cluster);
    if box_ok {
        let ext = [a1 - a0, b1 - b0, hi[1] - lo[1]];
        let g = (ext[0].max(ext[1]).max(ext[2]) / 24.0).max(0.02);
        let n = ext.map(|x| ((x / g).ceil() as usize).max(1));
        let mut occ = [vec![false; n[0] * n[1]], vec![false; n[0] * n[2]], vec![false; n[1] * n[2]]];
        for p in parts {
            for t in &p.1 {
                let l = [0usize, 1, 2].iter().map(|&k| { let (u, w) = (t[k].p, t[(k + 1) % 3].p); ((u[0] - w[0]).powi(2) + (u[1] - w[1]).powi(2) + (u[2] - w[2]).powi(2)).sqrt() }).fold(0.0f32, f32::max);
                let m = ((l / g).ceil() as usize).clamp(1, 48);
                for i in 0..=m {
                    for j in 0..=(m - i) {
                        let (wi, wj) = (i as f32 / m as f32, j as f32 / m as f32);
                        let q = [0, 1, 2].map(|k| t[0].p[k] * (1.0 - wi - wj) + t[1].p[k] * wi + t[2].p[k] * wj);
                        let (ua, ub) = proj(q);
                        let c = [((ua - a0) / g) as usize, ((ub - b0) / g) as usize, ((q[1] - lo[1]) / g) as usize];
                        let c = [c[0].min(n[0] - 1), c[1].min(n[1] - 1), c[2].min(n[2] - 1)];
                        occ[0][c[0] + n[0] * c[1]] = true;
                        occ[1][c[0] + n[0] * c[2]] = true;
                        occ[2][c[1] + n[1] * c[2]] = true;
                    }
                }
            }
        }
        box_ok = occ.iter().all(|o| o.iter().filter(|&&x| x).count() * 10 >= o.len() * 6);
    }
    if alpha {
        box_ok = false; // s21 gfx21 (21002): no alpha boxes (was: allowed when thin)
    }
    // s21 gfx21 (21005): the box shows one texture: only when that texture has >= 60 % of the triangles
    // (21004 shots: a car wreck = orange body + dark parts -> a dark box)
    if parts.iter().map(|p| p.1.len()).max().unwrap_or(0) * 10 < n_near * 6 {
        box_ok = false;
    }
    let _ = thin;
    if box_ok {
        // winding of the source: does cross(e1, e2) agree with the vertex normals?
        let mut wsum = 0.0f32;
        for p in parts {
            for t in &p.1 {
                let (u, w) = ([0, 1, 2].map(|k| t[1].p[k] - t[0].p[k]), [0, 1, 2].map(|k| t[2].p[k] - t[0].p[k]));
                let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                let n = [0, 1, 2].map(|k| t[0].n[k] + t[1].n[k] + t[2].n[k]);
                wsum += (c[0] * n[0] + c[1] * n[1] + c[2] * n[2]).signum();
            }
        }
        let sgn = if wsum >= 0.0 { 1.0 } else { -1.0 };
        let corner = |ua: f32, ub: f32, y: f32| [mx + a[0] * ua + b[0] * ub, y, mz + a[1] * ua + b[1] * ub];
        // dominant part (texture) gives the box its look; UVs of the nearest source vertex
        let dom = parts.iter().max_by_key(|p| p.1.len()).ok_or(0u8)?;
        let uv_at = |q: [f32; 3]| -> [f32; 2] {
            let mut best = (f32::MAX, [0.0f32; 2]);
            for t in &dom.1 {
                for v in t {
                    let d = (v.p[0] - q[0]).powi(2) + (v.p[1] - q[1]).powi(2) + (v.p[2] - q[2]).powi(2);
                    if d < best.0 {
                        best = (d, v.uv);
                    }
                }
            }
            best.1
        };
        let (y0, y1) = (lo[1], hi[1]);
        let faces: [([f32; 3], [[f32; 3]; 4]); 5] = [
            ([a[0], 0.0, a[1]], [corner(a1, b0, y0), corner(a1, b1, y0), corner(a1, b1, y1), corner(a1, b0, y1)]),
            ([-a[0], 0.0, -a[1]], [corner(a0, b0, y0), corner(a0, b1, y0), corner(a0, b1, y1), corner(a0, b0, y1)]),
            ([b[0], 0.0, b[1]], [corner(a0, b1, y0), corner(a1, b1, y0), corner(a1, b1, y1), corner(a0, b1, y1)]),
            ([-b[0], 0.0, -b[1]], [corner(a0, b0, y0), corner(a1, b0, y0), corner(a1, b0, y1), corner(a0, b0, y1)]),
            ([0.0, 1.0, 0.0], [corner(a0, b0, y1), corner(a1, b0, y1), corner(a1, b1, y1), corner(a0, b1, y1)]),
        ];
        let mut tris = Vec::with_capacity(10);
        for (n, mut q) in faces {
            let (u, w) = ([0, 1, 2].map(|k| q[1][k] - q[0][k]), [0, 1, 2].map(|k| q[2][k] - q[0][k]));
            let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            if (c[0] * n[0] + c[1] * n[1] + c[2] * n[2]) * sgn < 0.0 {
                q.reverse();
            }
            // s21 gfx21 (21003): UVs = a planar fit (uv = A s + B t + C) of the source vertices facing this face,
            // clamped to their UV range; nearest-vertex UVs smeared stripes / picked dark texels (21002 shots)
            let uvs = face_uv(&dom.1, n, &q, sgn).unwrap_or_else(|| q.map(uv_at));
            let vq = [0, 1, 2, 3].map(|i| V { p: q[i], n, uv: uvs[i] });
            tris.push([vq[0], vq[1], vq[2]]);
            tris.push([vq[0], vq[2], vq[3]]);
        }
        let tris = if diag >= 8.0 { split3(tris) } else { tris };
        if tris.len() * 10 <= n_near * 6 {
            return Ok(vec![(dom.0.clone(), tris)]);
        }
    }
    // a much coarser clustering that still spans the object (colliders only: thin clutter distorts)
    if !allow_cluster {
        return Err(1);
    }
    let grid = (e[1].min(diag) / 1.5).clamp(0.3, 2.0);
    let far: Vec<Part> = parts.iter().map(|p| (p.0.clone(), simplify(&p.1, grid))).filter(|p| !p.1.is_empty()).collect();
    let n_far: usize = far.iter().map(|p| p.1.len()).sum();
    let (mut flo, mut fhi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &far {
        for t in &p.1 {
            for v in t {
                for k in 0..3 {
                    flo[k] = flo[k].min(v.p[k]);
                    fhi[k] = fhi[k].max(v.p[k]);
                }
            }
        }
    }
    let spans = n_far > 0 && [0, 1, 2].iter().all(|&k| fhi[k] - flo[k] >= e[k] * if k == 1 { 0.6 } else { 0.75 });
    if !spans {
        return Err(1);
    }
    let far: Vec<Part> = far.into_iter().map(|(k, t)| (k, split3(t))).collect();
    if far.iter().map(|p| p.1.len()).sum::<usize>() * 10 > n_near * 6 {
        return Err(2);
    }
    Ok(far)
}

/// Is this (mesh box, texture) a prop? Shared with the full-detail ground of
/// stilwater.pak (main.rs), which takes the flat ground pieces that are NOT props.
/// `ground` = the lowest collision surface under the box (main.rs ground_under).
pub fn is_prop(min: [f32; 3], max: [f32; 3], ground: Option<f32>, t: &str) -> bool {
    let e = [0, 1, 2].map(|k| max[k] - min[k]);
    let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
    if e[1] < 0.25 || ["ter_", "shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| t.starts_with(p)) {
        return false;
    }
    // low and standing on the ground: fences, low walls, steps, railings (graveyard fence + wall)
    let low_on_ground = e[1] <= 3.5 && ground.is_some_and(|g| (min[1] - g).abs() <= 1.0);
    let b = t.as_bytes();
    // building materials are named <letter><2 digits>_ (A23_BBrick, B11_conc1, F15_WaBricks, ...):
    // higher up they are building trim the `_al` buildings already have
    let building = b.len() > 4 && b[0].is_ascii_alphabetic() && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[3] == b'_';
    if building {
        return low_on_ground && diag < 60.0;
    }
    diag < 20.0 || (low_on_ground && diag < 60.0)
}

struct Obj {
    key: (u8, i32, i32, bool),
    diag: f32,
    tris: usize,
    /// (texture name, chunk peg, alpha hint) -> triangles
    parts: Vec<((String, String, bool), Vec<[V; 3]>)>,
    /// The same object clustered on a much coarser grid (a few triangles): used
    /// once its cell's budget is spent, so every object still shows.
    coarse: Vec<((String, String, bool), Vec<[V; 3]>)>,
    coarse_tris: usize,
    /// s20 fence20: census row of a blocking collider
    row: Option<usize>,
    /// s21 gfx21: far form (collider objects; empty = near form drawn at every distance)
    far: Vec<Part>,
    /// s24 ramp24: a cheap tree (trees.rs): no far form (it is its own, 'always' segment)
    tree: bool,
}

/// s22 liq22: cut a long collider object into PIECE22 x PIECE22 m xz pieces (by triangle centroid).
const PIECE22: f32 = 24.0;
/// s22 liq22: colliders up to this many triangles without a cheaper far form are their own far form.
const CLONE22: usize = 48;
fn split22(o: Obj) -> Vec<Obj> {
    split_xz(o, PIECE22)
}
fn split_xz(o: Obj, piece: f32) -> Vec<Obj> { // s33 vis33: + piece size
    type K = (i32, i32);
    let kc = |t: &[V; 3]| -> K {
        let c = [(t[0].p[0] + t[1].p[0] + t[2].p[0]) / 3.0, (t[0].p[2] + t[1].p[2] + t[2].p[2]) / 3.0];
        ((c[0] / piece).floor() as i32, (c[1] / piece).floor() as i32)
    };
    let mut fine: std::collections::BTreeMap<K, Vec<Part>> = Default::default();
    let mut coarse: std::collections::BTreeMap<K, Vec<Part>> = Default::default();
    for (dst, src) in [(&mut fine, &o.parts), (&mut coarse, &o.coarse)] {
        for (key, tris) in src {
            let mut per: std::collections::BTreeMap<K, Vec<[V; 3]>> = Default::default();
            for t in tris {
                per.entry(kc(t)).or_default().push(*t);
            }
            for (k, v) in per {
                dst.entry(k).or_default().push((key.clone(), v));
            }
        }
    }
    let mut out = Vec::new();
    for (k, parts) in fine {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for t in parts.iter().flat_map(|p| p.1.iter()).flat_map(|t| t.iter()) {
            for a in 0..3 {
                lo[a] = lo[a].min(t.p[a]);
                hi[a] = hi[a].max(t.p[a]);
            }
        }
        let e = [0, 1, 2].map(|a| hi[a] - lo[a]);
        let c = coarse.remove(&k).unwrap_or_default();
        let key = (2u8, (((lo[0] + hi[0]) * 0.5) / cell_m(2)).floor() as i32, (((lo[2] + hi[2]) * 0.5) / cell_m(2)).floor() as i32, o.key.3);
        out.push(Obj {
            key,
            diag: (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt(),
            tris: parts.iter().map(|p| p.1.len()).sum(),
            coarse_tris: c.iter().map(|p| p.1.len()).sum(),
            parts,
            coarse: c,
            row: o.row,
            far: Vec::new(),
            tree: false,
        });
    }
    out
}

/// Vertex clustering: merge vertices in the same `grid` cell with the same
/// (rounded) normal and UV; drop collapsed / duplicate triangles.
pub(crate) fn simplify(tris: &[[V; 3]], grid: f32) -> Vec<[V; 3]> {
    type K = (i32, i32, i32, i8, i8, i8, i32, i32);
    let key = |v: &V| -> K {
        let l = (v.n[0] * v.n[0] + v.n[1] * v.n[1] + v.n[2] * v.n[2]).sqrt().max(1e-6);
        (
            (v.p[0] / grid).floor() as i32,
            (v.p[1] / grid).floor() as i32,
            (v.p[2] / grid).floor() as i32,
            (v.n[0] / l * 1.5).round() as i8,
            (v.n[1] / l * 1.5).round() as i8,
            (v.n[2] / l * 1.5).round() as i8,
            (v.uv[0] * 8.0).round() as i32,
            (v.uv[1] * 8.0).round() as i32,
        )
    };
    let mut acc: HashMap<K, (V, f32)> = HashMap::new();
    for t in tris {
        for v in t {
            let e = acc.entry(key(v)).or_insert((V { p: [0.0; 3], n: [0.0; 3], uv: [0.0; 2] }, 0.0));
            for k in 0..3 {
                e.0.p[k] += v.p[k];
                e.0.n[k] += v.n[k];
            }
            e.0.uv[0] += v.uv[0];
            e.0.uv[1] += v.uv[1];
            e.1 += 1.0;
        }
    }
    let avg = |k: &K| {
        let (s, n) = acc[k];
        V { p: s.p.map(|x| x / n), n: s.n, uv: s.uv.map(|x| x / n) }
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for t in tris {
        let k = [key(&t[0]), key(&t[1]), key(&t[2])];
        if k[0] == k[1] || k[1] == k[2] || k[0] == k[2] {
            continue;
        }
        let mut s = k;
        s.sort();
        if !seen.insert(s) {
            continue;
        }
        out.push([avg(&k[0]), avg(&k[1]), avg(&k[2])]);
    }
    out
}

/// s20 fence20: max triangle edge of colliders (GE guard band ~8.7x depth, wall20): 3 m cost +73 % collider tris.
const COLL_EDGE: f32 = 8.0;
/// s20 fence20: split triangles until every edge is <= COLL_EDGE.
fn split3(v: Vec<[V; 3]>) -> Vec<[V; 3]> {
    let mut out = Vec::with_capacity(v.len());
    for t in v {
        crate::subdivide(t, &mut out, 0, COLL_EDGE);
    }
    out
}

pub fn build(packs: &PackSet, out_path: &str) {
    let read = |n: &str| packs.read(&lower(n)).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    let bases: Vec<String> = city.exterior_chunks().map(|c| lower(&c.name)).collect();
    let (_, low, _) = crate::ground_maps(packs, &bases, [-3000.0, -3000.0], [3000.0, 3000.0]);
    let mut objs: Vec<Obj> = Vec::new();
    // s20 fence20: collider props (fence.rs); census rows of every blocking low collider
    let fence_on = crate::fence::on();
    let al = crate::fence::AlGrid::build(packs);
    let mut rows: Vec<crate::fence::Row> = Vec::new();
    let mut src = 0usize;
    // s24 ramp24 (P0): cheap trees; census [trees placed, placements without a model, tris]
    let mut tree_models = crate::trees::Models::new(packs);
    let mut tree_census = [0usize; 3];
    let mut tree_cells: HashMap<(i32, i32), usize> = HashMap::new();
    let mut tree_pegs: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut bark_pegs: std::collections::HashSet<String> = std::collections::HashSet::new(); // s27 gfx27
    // s33 vis33: triangles that block a player but were drawn by nothing (blockers.rs)
    let blockers = crate::blockers::list();
    let chunk_no: HashMap<String, u16> = crate::fine::exterior_bases(packs).into_iter().enumerate().map(|(i, b)| (b, i as u16)).collect();
    let mut blk: Vec<Obj> = Vec::new();
    for c in city.exterior_chunks() {
        let name = lower(&c.name);
        let Some(d) = read(&format!("{name}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else {
            println!("  {name}: parse failed");
            continue;
        };
        // s20 fence20: blocking low colliders of this chunk by instance
        let colls: HashMap<u32, crate::fence::Coll> = crate::fence::colliders(&d, &name).into_iter().filter(|(_, c)| crate::fence::blocking(c, &low)).collect();
        let mut rendered = std::collections::HashSet::new();
        // s20 fence20: proxy colliders (retail draws nothing for them: proxy01_* / helper textures, or no
        // render mesh) -> render meshes overlapping them are their visual partner (promoted to class 2)
        let drawable = |m: &sr_chunk::ChunkMesh| m.submeshes.iter().any(|sm| sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY) == 0 && sm.texture.is_some_and(|t| { let n = lower(&ch.textures[t]); !["proxy", "norender", "shadow", "shd_", "flat-", "missing"].iter().any(|p| n.starts_with(p)) }));
        // (a render mesh much lower than its collision, e.g. SR_blk01_railpostA: 24 cm FX reflector, 1.5 m collider, counts as proxy too)
        let with_mesh: std::collections::HashMap<u32, bool> = ch.meshes.iter().filter_map(|m| colls.get(&(m.instance as u32)).map(|c| (m.instance as u32, drawable(m) && m.bounds_max[1] - m.bounds_min[1] >= 0.5 * (c.max[1] - c.min[1])))).collect();
        let proxies: Vec<(u32, [f32; 3], [f32; 3])> = colls.iter().filter(|(i, _)| !with_mesh.get(i).copied().unwrap_or(false)).map(|(i, c)| (*i, c.min, c.max)).collect();
        let mut partnered: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let row0 = rows.len();
        for m in &ch.meshes {
            let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
            let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            let coll = colls.get(&(m.instance as u32));
            let in_church = crate::church::box_in_hide(m.bounds_min, m.bounds_max);
            let mut row = None;
            if let Some(c) = coll {
                rendered.insert(m.instance as u32);
                let tex = m.submeshes.iter().find_map(|sm| sm.texture).map_or(String::new(), |t| lower(&ch.textures[t]));
                let g = crate::fence::ground(c, &low);
                let any_prop = m.submeshes.iter().filter_map(|sm| sm.texture).any(|t| is_prop(m.bounds_min, m.bounds_max, crate::ground_under(&low, m.bounds_min, m.bounds_max), &lower(&ch.textures[t])))
                    && !(e[1] < 0.25 || diag >= 60.0 || m.uvs.len() != m.positions.len());
                // 3 / 4 until the budget below says normal / coarse / dropped
                let cat = if in_church { 7 } else if any_prop { 0 } else if al.covered(c) >= 0.5 { 3 } else { 4 };
                rows.push(crate::fence::Row { cat, class: u8::from(diag >= 4.0), chunk: name.clone(), inst: m.instance as u32, name: c.name.clone(), tex, centre: [(c.min[0] + c.max[0]) * 0.5, g, (c.min[2] + c.max[2]) * 0.5], size: [c.max[0] - c.min[0], c.max[1] - g, c.max[2] - c.min[2]], tris: 0, extra: c.extra });
                row = Some(rows.len() - 1);
                if cat == 4 && std::env::var("PSP_FENCE_DEBUG").is_ok() && ((c.min[0] - 735.0).powi(2) + (c.min[2] - 95.0).powi(2)).sqrt() < 150.0 {
                    println!("fence20 dbg {name} inst {} '{}' e {e:?} pos {} uvs {} idx {} subs {:?}", m.instance, c.name, m.positions.len(), m.uvs.len(), m.indices.len(), m.submeshes.iter().map(|sm| (sm.flags, sm.index_count, sm.texture.map(|t| ch.textures[t].clone()))).collect::<Vec<_>>());
                }
            }
            // s20 fence20: render only a tiny part of a tall collider (SR_blk01_railpostA: 24 cm FX reflector on a
            // 1.5 m post collider) and nothing else draws it -> its collision box drawn grey (texture name not in
            // any peg -> the grey 'missing' texture)
            if let Some(c) = coll.filter(|c| c.name.to_ascii_lowercase().contains("railpost") && std::env::var("PSP_FENCE_DEBUG").is_ok()) {
                println!("fence20 dbg post {} cat {:?} e {e:?} coll y {}..{} drawable {} soup {}", c.name, row.map(|r| rows[r].cat), c.min[1], c.max[1], drawable(m), c.soup.len());
            }
            if let Some(c) = coll.filter(|c| fence_on && row.is_some_and(|r| rows[r].cat == 4) && e[1] < 0.5 * (c.max[1] - c.min[1]) && drawable(m) && !c.soup.is_empty()) {
                let tris: Vec<[V; 3]> = c.soup.iter().map(|t| {
                    let (u, w) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
                    let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                    t.map(|p| V { p, n, uv: [(p[0] + p[2]) * 0.5, p[1] * 0.5] })
                }).collect();
                let cc = [(c.min[0] + c.max[0]) * 0.5, (c.min[2] + c.max[2]) * 0.5];
                let key = (2u8, (cc[0] / cell_m(2)).floor() as i32, (cc[1] / cell_m(2)).floor() as i32, in_church);
                let part = (("fence20_grey".to_owned(), format!("{name}.peg_xbox2"), false), tris.clone());
                src += tris.len();
                if let Some(r) = row {
                    rows[r].cat = 0;
                }
                objs.push(Obj { key, diag, tris: tris.len(), parts: vec![part.clone()], coarse: vec![part], coarse_tris: tris.len(), row, far: Vec::new(), tree: false });
                continue;
            }
            // s20 fence20: a collider is drawn even when flatter than 0.25 m (SR_blk01_railpostA: the collider IS the
            // 24 cm reflector box at chest height)
            let flat_coll = fence_on && row.is_some_and(|r| rows[r].cat == 4);
            let max_diag = if coll.is_some() && fence_on && crate::fence::liq22() { crate::fence::LONG22 + 10.0 } else { 60.0 }; // s22 liq22
            if (e[1] < 0.25 && !flat_coll) || diag >= max_diag || m.uvs.len() != m.positions.len() {
                continue;
            }
            let ground = crate::ground_under(&low, m.bounds_min, m.bounds_max);
            // s20 fence20: a collider not drawn by the `_al` layer is a prop of its own class (2)
            let mut fence = fence_on && row.is_some_and(|r| rows[r].cat == 0 || rows[r].cat == 4 || rows[r].cat == 7);
            if coll.is_none() && diag < 30.0 {
                let hit = |p: &(u32, [f32; 3], [f32; 3])| (0..3).all(|k| m.bounds_min[k] < p.2[k] + 0.3 && m.bounds_max[k] > p.1[k] - 0.3);
                let mut any = false;
                for p in proxies.iter().filter(|p| hit(p)) {
                    partnered.insert(p.0);
                    any = true;
                }
                fence |= fence_on && any; // s20 fence20: visual partner of a proxy collider
            }
            let class = if fence { 2 } else { u8::from(diag >= 4.0) };
            let centre = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            // s10 church10: objects inside the church rectangle get cells of their own (marked far)
            let key = (class, (centre[0] / cell_m(class)).floor() as i32, (centre[1] / cell_m(class)).floor() as i32, crate::church::box_in_hide(m.bounds_min, m.bounds_max));
            // coarse on purpose: a PSP shows a 1 m bin in ~40 px
            // long low walls: cluster by their height, not their length
            let size = diag.min(e[1] * 3.0).max(0.25);
            let grid = (size / 5.0).clamp(0.05, 1.5);
            // s20 fence20: colliders keep their thin side (posts / rails 5-10 cm collapsed to nothing)
            let thin = e[0].min(e[2]).max(0.01);
            let grid = if fence { (size / 3.5).clamp(0.05, 1.5).min(thin * 0.5).max(0.02) } else { grid };
            let mut obj = Obj { key, diag, tris: 0, parts: Vec::new(), coarse: Vec::new(), coarse_tris: 0, row, far: Vec::new(), tree: false };
            let force = fence && row.is_some_and(|r| rows[r].cat == 4 || (rows[r].cat == 7 && al.covered(&colls[&(m.instance as u32)]) < 0.5)); // s20 fence20
            let coarse_grid = (size / 2.0).clamp(0.15, 4.0);
            let coarse_grid = if fence { (size / 1.2).clamp(0.15, 4.0).min(thin * 1.5).max(0.05) } else { coarse_grid }; // s20 fence20
            for sm in &m.submeshes {
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                if sm.flags & skip != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let tname = lower(&ch.textures[ti]);
                let excluded = ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| tname.starts_with(p)); // s20 fence20: ter_ rocks that block are drawn
                if !is_prop(m.bounds_min, m.bounds_max, ground, &tname) && !(force && !excluded) {
                    continue; // s20 fence20: + uncovered colliders
                }
                let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                let tris: Vec<[V; 3]> = idx
                    .chunks_exact(3)
                    .map(|t| [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] }))
                    .filter(|t: &[V; 3]| t.iter().all(|v| v.p.iter().chain(v.uv.iter()).all(|x| x.is_finite())))
                    .collect();
                src += tris.len();
                let s = simplify(&tris, grid);
                if s.is_empty() {
                    continue;
                }
                let c = simplify(&tris, coarse_grid);
                // s20 fence20: colliders are next to the camera: edges <= COLL_EDGE (the GE drops big near triangles, wall20)
                let (s, c) = if fence { (split3(s), split3(c)) } else { (s, c) };
                // s21 gfx21: big clutter (billboards, long low walls, awnings) too: <= 8 m edges, no edge rises > 7 m
                let (s, c) = if gfx21_on() { (crate::split_tall_all(split3(s)), crate::split_tall_all(split3(c))) } else { (s, c) };
                let key = (tname, format!("{name}.peg_xbox2"), alpha);
                obj.tris += s.len();
                obj.coarse_tris += c.len();
                if !c.is_empty() {
                    obj.coarse.push((key.clone(), c));
                }
                obj.parts.push((key, s));
            }
            if obj.tris > 0 && obj.key.0 == 2 && diag >= 60.0 && crate::fence::liq22() {
                // s22 liq22: a long collider (>= 60 m, retaining wall along a block; were never drawn) -> 24 m pieces, each in the 48 m collider
                // cell of its own centre (bounded records, gfx21 16 m LOD tiles + far forms per piece)
                for o in split22(obj) {
                    objs.push(o);
                }
            } else if obj.tris > 0 {
                objs.push(obj);
            } else if let Some(r) = row.filter(|&r| rows[r].cat == 0) {
                rows[r].cat = 2; // s20 fence20: simplified away
            }
        }
        for r in rows[row0..].iter_mut().filter(|r| r.cat == 4 && partnered.contains(&r.inst)) {
            r.cat = 8; // s20 fence20: proxy collider with a drawn partner
        }
        // s20 fence20: blocking colliders without a render mesh (proxy / skipped instances)
        for (inst, c) in &colls {
            if rendered.contains(inst) {
                continue;
            }
            let g = crate::fence::ground(c, &low);
            let cat = if al.covered(c) >= 0.5 { 5 } else { 6 };
            let size = [c.max[0] - c.min[0], c.max[1] - g, c.max[2] - c.min[2]];
            let cat = if partnered.contains(inst) { 8 } else { cat };
            rows.push(crate::fence::Row { cat, class: u8::from((size[0] * size[0] + size[1] * size[1] + size[2] * size[2]).sqrt() >= 4.0), chunk: name.clone(), inst: *inst, name: c.name.clone(), tex: String::new(), centre: [(c.min[0] + c.max[0]) * 0.5, g, (c.min[2] + c.max[2]) * 0.5], size, tris: 0, extra: c.extra });
        }
        if let Some(&no) = chunk_no.get(&name) {
            for (mi, m) in ch.meshes.iter().enumerate() {
                let Some(want) = blockers.get(&(no, mi as u16)) else { continue };
                let parts = crate::blockers::parts(&ch, m, want, &format!("{name}.peg_xbox2"));
                if parts.is_empty() {
                    continue;
                }
                let n: usize = parts.iter().map(|p| p.1.len()).sum();
                let key = (2u8, 0, 0, crate::church::box_in_hide(m.bounds_min, m.bounds_max));
                let o = Obj { key, diag: 0.0, tris: n, coarse: Vec::new(), coarse_tris: 0, parts, row: None, far: Vec::new(), tree: true };
                blk.extend(split_xz(o, 12.0));
            }
        }
        // s24 ramp24 (P0): cheap SpeedTrees of this chunk (trees.rs) in the collider cells (class 2)
        if fence_on && crate::trees::on() {
            for (hash, xf) in crate::trees::placements(&d) {
                let Some(cm) = tree_models.get(packs, hash) else { tree_census[1] += 1; continue };
                let (bark, leaf) = crate::trees::tris(&cm, xf);
                let to_v = |t: &[([f32; 3], [f32; 3], [f32; 2]); 3]| t.map(|(p, n, uv)| V { p, n, uv });
                let bark: Vec<[V; 3]> = bark.iter().map(to_v).collect();
                let leaf: Vec<[V; 3]> = leaf.iter().map(to_v).collect();
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for t in bark.iter().chain(leaf.iter()) {
                    for v in t {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v.p[k]);
                            hi[k] = hi[k].max(v.p[k]);
                        }
                    }
                }
                if !(lo[0].is_finite() && hi[1] - lo[1] < 80.0) {
                    tree_census[1] += 1;
                    continue;
                }
                let o = xf.w_axis;
                let in_church = crate::church::box_in_hide(lo, hi);
                let key = (2u8, (o.x / cell_m(2)).floor() as i32, (o.z / cell_m(2)).floor() as i32, in_church);
                let e = [0, 1, 2].map(|k| hi[k] - lo[k]);
                let leaf_tex = cm.imp.clone().unwrap_or_else(|| cm.leaf.clone()); // s24 trees24b: baked impostor
                let parts = vec![((cm.bark.clone(), cm.peg.clone(), true), bark), ((leaf_tex.clone(), cm.peg.clone(), true), leaf)];
                let n: usize = parts.iter().map(|p| p.1.len()).sum();
                tree_census[0] += 1;
                *tree_cells.entry(((o.x / 64.0).floor() as i32, (o.z / 64.0).floor() as i32)).or_default() += 1;
                tree_census[2] += n;
                tree_pegs.insert(leaf_tex);
                if gfx27_bark() {
                    bark_pegs.insert(cm.bark.clone()); // s27 gfx27: bark 64 px, resident
                }
                objs.push(Obj { key, diag: (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt(), tris: n, coarse: parts.clone(), coarse_tris: n, parts, row: None, far: Vec::new(), tree: true });
            }
        }
    }
    println!("trees24: {} trees placed ({} tris), {} placements without a model", tree_census[0], tree_census[2], tree_census[1]);
    {
        let mut v: Vec<_> = tree_cells.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        println!("trees24: densest 64 m cells (x0,z0 count): {}", v.iter().take(12).map(|((x, z), n)| format!("({},{}) {n}", x * 64, z * 64)).collect::<Vec<_>>().join(", "));
    }
    if !blk.is_empty() {
        let used: std::collections::HashSet<String> = objs.iter().flat_map(|o| o.parts.iter().chain(&o.coarse).map(|p| p.0.0.clone())).collect();
        let mut new: HashMap<String, (f32, String, bool)> = HashMap::new();
        for p in blk.iter().flat_map(|o| &o.parts) {
            let e = new.entry(p.0.0.clone()).or_insert((0.0, p.0.1.clone(), p.0.2));
            e.0 += p.1.iter().map(crate::wallmerge::area).sum::<f32>();
        }
        let map = crate::blockers::textures(&used, &new);
        for p in blk.iter_mut().flat_map(|o| o.parts.iter_mut()) {
            if let Some((n, peg)) = map.get(&p.0.0) {
                p.0 = (n.clone(), peg.clone(), false);
            }
        }
        // a piece goes into the neighbouring collider record it makes least bigger: a record is drawn whole when its
        // sphere is in range, so a wall sticking out of a 12k record cost up to 18k triangles more per frame
        type Bx = ([f32; 3], [f32; 3], usize);
        let grow = |b: &mut Bx, o: &Obj| {
            for v in o.parts.iter().flat_map(|p| p.1.iter()).flat_map(|t| t.iter()) {
                for k in 0..3 {
                    b.0[k] = b.0[k].min(v.p[k]);
                    b.1[k] = b.1[k].max(v.p[k]);
                }
            }
            b.2 += o.tris;
        };
        let radius = |b: &Bx| (0..3).map(|k| (b.1[k] - b.0[k]).max(0.0).powi(2)).sum::<f32>().sqrt() * 0.5;
        let empty: Bx = ([f32::MAX; 3], [f32::MIN; 3], 0);
        let mut cells: HashMap<(u8, i32, i32, bool), Bx> = HashMap::new();
        objs.iter().filter(|o| o.key.0 == 2).for_each(|o| grow(cells.entry(o.key).or_insert(empty), o));
        let mut moved = 0usize;
        for o in blk.iter_mut() {
            let mut best: Option<(f32, (u8, i32, i32, bool))> = None;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let k = (o.key.0, o.key.1 + dx, o.key.2 + dz, o.key.3);
                    let Some(b) = cells.get(&k) else { continue };
                    let mut n = *b;
                    grow(&mut n, o);
                    let (r0, r1) = (radius(b), radius(&n));
                    // extra area in which the record's triangles are drawn + where these ones are
                    let c = ((r1 + 32.0).powi(2) - (r0 + 32.0).powi(2)) * b.2 as f32 + (r1 + 32.0).powi(2) * o.tris as f32;
                    if best.is_none_or(|x| c < x.0) {
                        best = Some((c, k));
                    }
                }
            }
            if let Some((_, k)) = best {
                moved += (k != o.key) as usize;
                o.key = k;
            }
            grow(cells.entry(o.key).or_insert(empty), o);
        }
        println!("vis33: blockers: {moved} pieces moved to a neighbouring record");
        for o in blk.iter_mut() {
            o.tree = true; // outside the cell budget, never dropped
            if let Ok(f) = far_form(&o.parts, true) {
                o.far = f; // beyond LOD_NEAR
            }
        }
        println!("vis33: blockers with a far form: {} / {} triangles", blk.iter().filter(|o| !o.far.is_empty()).count(), blk.iter().flat_map(|o| &o.far).map(|p| p.1.len()).sum::<usize>());
        println!("vis33: blockers: {} pieces, {} triangles", blk.len(), blk.iter().map(|o| o.tris).sum::<usize>());
        objs.append(&mut blk);
    }
    let found = objs.len();
    let all_fine: usize = objs.iter().map(|o| o.tris).sum();
    // per cell: biggest objects first in their normal form until the budget is used,
    // every other object in its coarse form (none is dropped)
    objs.sort_by(|a, b| a.key.cmp(&b.key).then(b.diag.total_cmp(&a.diag)));
    let mut used: HashMap<(u8, i32, i32, bool), usize> = HashMap::new();
    let (mut n_fine, mut n_coarse, mut n_gone) = (0usize, 0usize, 0usize);
    let mut n_capbox = 0usize; // s24 ramp24
    for o in objs.iter_mut() {
        if o.tree {
            // s24 ramp24: cheap trees (14 tris) are outside the collider budget (else every tree-lined cell's
            // fences went coarse)
            o.coarse.clear();
            n_fine += 1;
            continue;
        }
        let u = used.entry(o.key).or_default();
        let (budget, cap) = if o.key.0 == 2 { (BUDGET_COLL, CAP_COLL) } else if o.key.0 == 1 && fence_on { (BUDGET * 4, CAP * 4) /* 64 m */ } else { (BUDGET, CAP) }; // s20 fence20: own budget
        if *u == 0 || *u + o.tris <= budget {
            *u += o.tris;
            n_fine += 1;
            if let Some(r) = o.row.filter(|&r| rows[r].cat == 0 || rows[r].cat == 4) {
                rows[r].cat = 0;
            }
        } else if *u + o.coarse_tris <= cap {
            o.parts = core::mem::take(&mut o.coarse);
            o.tris = o.coarse_tris;
            *u += o.tris;
            if o.tris == 0 {
                n_gone += 1;
                if let Some(r) = o.row.filter(|&r| rows[r].cat == 0) {
                    rows[r].cat = 2;
                }
            } else {
                n_coarse += 1;
                if let Some(r) = o.row.filter(|&r| rows[r].cat == 0 || rows[r].cat == 4) {
                    rows[r].cat = 1;
                }
            }
        } else if let Some(f) = (o.key.0 == 2 && crate::trees::on()).then(|| far_form(&o.parts, true).ok()).flatten().filter(|f| !f.is_empty()) {
            // s24 ramp24 (P0): a blocking collider over the cell cap keeps its cheap far form (box / coarse
            // cluster) instead of vanishing (874 invisible fences / walls in the liq22 census)
            o.tris = f.iter().map(|p| p.1.len()).sum();
            o.parts = f;
            *u += o.tris;
            n_capbox += 1;
            if let Some(r) = o.row.filter(|&r| rows[r].cat == 0 || rows[r].cat == 4) {
                rows[r].cat = 1;
            }
        } else if o.key.0 == 2 && crate::trees::on() && o.coarse_tris > 0 && o.coarse_tris <= 64 {
            // s24 ramp24: small blocking colliders over the cap (chain-link fence panels, posts) keep their coarse form
            o.parts = core::mem::take(&mut o.coarse);
            o.tris = o.coarse_tris;
            *u += o.tris;
            n_capbox += 1;
            if let Some(r) = o.row.filter(|&r| rows[r].cat == 0 || rows[r].cat == 4) {
                rows[r].cat = 1;
            }
        } else {
            o.parts.clear();
            o.tris = 0;
            n_gone += 1;
            if let Some(r) = o.row.filter(|&r| rows[r].cat == 0) {
                rows[r].cat = 2;
            }
        }
        if let Some(r) = o.row {
            rows[r].tris += o.tris;
        }
        o.coarse.clear();
    }
    let kept: usize = objs.iter().map(|o| o.tris).sum();
    if std::env::var("PSP_LIQ22_DUMP").is_ok() {
        // s22 liq22: blocking colliders round Saint's Row Liquor (705, 31) with their category
        for r in rows.iter().filter(|r| ((r.centre[0] - 705.0).powi(2) + (r.centre[2] - 35.0).powi(2)).sqrt() < 70.0) {
            println!("liq22 row cat {} inst {} '{}' tex {} centre {:.1?} size {:.1?} tris {}", r.cat, r.inst, r.name, r.tex, r.centre, r.size, r.tris);
        }
    }
    // s21 gfx21: far forms of the collider objects
    let (mut lod_objs, mut lod_near, mut lod_far) = ([0usize; 3], [0usize; 3], [0usize; 3]);
    let mut lod_fail = [[0usize; 2]; 3]; // per reason: objects, tris
    let dbg = std::env::var("PSP_GFX21_DEBUG").is_ok();
    let mut clone22 = [0usize; 4]; // s22 liq22: colliders cloned as their own far form (objects, tris), left without (objects, tris)
    if fence_on && gfx21_on() {
        // s21 gfx21: colliders + (LOD_CLUTTER) the clutter classes
        for o in objs.iter_mut().filter(|o| (o.key.0 == 2 || (LOD_CLUTTER && o.key.0 <= 1)) && o.tris > 0 && !o.tree) { // s24 ramp24: trees are their own far form // 21005: not big clutter (awnings -> slabs) // s22 liq22: big clutter again (= the shipped v4 pak; without it QA_GFX props +2-7k tris, j22009)
            let cl = o.key.0 as usize;
            match far_form(&o.parts, cl == 2) {
                Ok(f) => {
                    lod_objs[cl] += 1;
                    lod_near[cl] += o.tris;
                    lod_far[cl] += f.iter().map(|p| p.1.len()).sum::<usize>();
                    o.far = f;
                }
                Err(_) if cl == 2 && o.tris <= CLONE22 && crate::fence::liq22() => {
                    // s22 liq22: a small collider without a cheaper far form is its own far form (same look), so it
                    // still shows beyond the old collider distance (the PSP draws only far forms there)
                    clone22[0] += 1;
                    clone22[1] += o.tris;
                    o.far = o.parts.clone();
                }
                Err(r) => {
                    if cl == 2 {
                        clone22[2] += 1;
                        clone22[3] += o.tris;
                    }
                    lod_fail[r as usize][0] += 1;
                    lod_fail[r as usize][1] += o.tris;
                    if dbg && o.tris >= 60 && cl == 2 {
                        let c = o.parts.iter().flat_map(|p| p.1.iter()).next().map_or([0.0; 3], |t| t[0].p);
                        if ((c[0] - 735.0).powi(2) + (c[2] - 95.0).powi(2)).sqrt() < 150.0 {
                            println!("gfx21 dbg always: reason {r} tris {} diag {:.1} at ({:.0},{:.0}) name {:?} tex {:?}", o.tris, o.diag, c[0], c[2], o.row.map(|r| rows[r].name.clone()), o.parts.iter().map(|p| p.0 .0.clone()).collect::<Vec<_>>());
                        }
                    }
                }
            }
        }
    }
    println!("liq22: colliders far form = near form {} objects / {} tris; colliders still without a far form (not drawn beyond the old range) {} objects / {} tris", clone22[0], clone22[1], clone22[2], clone22[3]);
    println!("gfx21 lod (class small/big/collider): objects with a far form {lod_objs:?}, near tris {lod_near:?} -> far {lod_far:?}; no far form (few tris / no spanning form / not cheaper) objects+tris {lod_fail:?}");
    // s20 fence20: census
    let mut by_class = [0usize; 3];
    let mut cells_class = [std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new()];
    for o in &objs {
        by_class[o.key.0 as usize] += o.tris;
        if o.tris > 0 {
            cells_class[o.key.0 as usize].insert(o.key);
        }
    }
    {
        let mut per: HashMap<(u8, i32, i32, bool), usize> = HashMap::new();
        for o in &objs {
            *per.entry(o.key).or_default() += o.tris;
        }
        let mut v: Vec<_> = per.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        for cl in 0..3u8 {
            let top: Vec<String> = v.iter().filter(|x| x.0.0 == cl).take(5).map(|x| format!("({},{})*32 {}", x.0.1, x.0.2, x.1)).collect();
            println!("fence20: class {cl} biggest cells: {}", top.join(", "));
        }
    }
    crate::fence::write_census(&rows, &format!("fence20 census (PSP_FENCE20 {}): props tris small {} / big {} / colliders {}, cells {} / {} / {}", if fence_on { "on" } else { "OFF = old" }, by_class[0], by_class[1], by_class[2], cells_class[0].len(), cells_class[1].len(), cells_class[2].len()));
    let kept_objs = n_fine + n_coarse;
    println!("ramp24: {n_capbox} colliders over the cell cap kept as their far form (box)");
    println!("props: {n_fine} normal, {n_coarse} coarse, {n_gone} dropped (over the cap or collapsed); all-normal would be {all_fine} tris");
    let mut tex_names: Vec<String> = Vec::new();
    let mut tex_pegs: Vec<String> = Vec::new();
    let mut tex_index: HashMap<String, u16> = HashMap::new();
    // s21 gfx21: per triangle (kind 0 near / 1 always / 2 far, object centre x z) -> LOD segment once the
    // record bounds are known
    let mut cells: HashMap<(u8, i32, i32, bool), HashMap<(u16, bool), Vec<([V; 3], u8, [f32; 2])>>> = HashMap::new();
    for o in objs {
        let has_far = !o.far.is_empty();
        let (mut cx, mut cz, mut cn) = (0.0f32, 0.0f32, 0.0f32);
        for (_, tris) in &o.parts {
            for t in tris {
                for v in t {
                    cx += v.p[0];
                    cz += v.p[2];
                    cn += 1.0;
                }
            }
        }
        let oc = [cx / cn.max(1.0), cz / cn.max(1.0)];
        for (kind, list) in [(if has_far { 0u8 } else { 1u8 }, o.parts), (2u8, o.far)] {
            for ((tname, peg, alpha), tris) in list {
                let tex = *tex_index.entry(tname.clone()).or_insert_with(|| {
                    tex_names.push(tname.clone());
                    tex_pegs.push(peg.clone());
                    (tex_names.len() - 1) as u16
                });
                cells.entry(o.key).or_default().entry((tex, alpha)).or_default().extend(tris.into_iter().map(|t| (t, kind, oc)));
            }
        }
    }
    println!("props: {found} objects ({src} source tris) -> {kept_objs} kept, {kept} tris, {} textures, {} cells", tex_names.len(), cells.len());

    // textures: 32 px, 16 colours
    let mut peg_cache: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new();
    let mut out = PakBuilder::default();
    let mut tex_alpha = vec![false; tex_names.len()];
    let mut missing = 0;
    let mut cov_log: Vec<String> = Vec::new(); // s24 ramp24
    for (i, name) in tex_names.iter().enumerate() {
        // s24 trees24b: baked tree impostors (trees.rs bake), kept at their size (64..128 px, 16 colours)
        if let Some((w, h, rgba)) = crate::trees::impostor(name) {
            let (t, _, _, c2) = texture::convert4_cov(w, h, &rgba, w.max(h));
            // s26 near26: every level resident (props has no texture cache; before, only the 32 px mip was drawn)
            let big: usize = t.levels.iter().enumerate().filter(|(l, _)| (t.w >> l) > 32).map(|(_, d)| d.len()).sum();
            println!("trees24b: texture {name} {}x{} coverage {:.0}% near26 resident +{} B", t.w, t.h, c2 * 100.0, big);
            tex_alpha[i] = true;
            if std::env::var("PSP_NEAR26").map_or(true, |v| v.trim() != "0") {
                out.resident_tex.push(out.textures.len());
            }
            out.textures.push(TexOut { alpha: true, tex: t });
            continue;
        }
        let mut found = None;
        for p in [tex_pegs[i].as_str(), "sr_alwaysload.peg_xbox2", "sr_alwaysload_user.peg_xbox2"] {
            let entry = peg_cache.entry(p.to_owned()).or_insert_with(|| {
                let d = read(p)?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((data, entries)) = entry else { continue };
            let want_stem = stem(name);
            let e = entries
                .iter()
                .find(|e| lower(&e.name) == *name)
                .or_else(|| entries.iter().find(|e| stem(&lower(&e.name)) == want_stem && !lower(&e.name).ends_with(".tgn")));
            if let Some(e) = e
                && let Ok(d) = sr_formats::peg::decode(data, e)
            {
                found = Some(d);
                break;
            }
        }
        let t = match found {
            Some(mut d) => {
                if bark_pegs.contains(name) {
                    crate::trees::soften_bark(&mut d.rgba); // s34 light34
                }
                tex_alpha[i] = d.has_cutout;
                // s24 ramp24 (P0): alpha cut-outs keep their coverage when shrunk (chain-link fences, wire,
                // railings vanished: averaged alpha < 128 everywhere); tree leaf atlases 64 px
                if crate::trees::on() {
                    let bark = bark_pegs.contains(name); // s27 gfx27
                    let (t, c0, c1, c2) = texture::convert4_cov(d.width, d.height, &d.rgba, if tree_pegs.contains(name) || bark { 64 } else { 32 });
                    if bark || (gfx27_bark() && tree_pegs.contains(name)) {
                        // s27 gfx27 (s26 OPEN): props has no texture cache -> levels > 32 px only drawn if resident
                        let big: usize = t.levels.iter().enumerate().filter(|(l, _)| (t.w >> l) > 32).map(|(_, d)| d.len()).sum();
                        println!("gfx27: resident {name} {}x{} +{big} B", t.w, t.h);
                        out.resident_tex.push(out.textures.len());
                    }
                    if c0 > 0.0 && c0 < 0.999 && (c1 < c0 * 0.6 || std::env::var("PSP_COV24_ALL").is_ok()) {
                        cov_log.push(format!("cov24: {name} {}x{} opaque {:.0}% -> old 32px {:.0}% -> now {:.0}%", d.width, d.height, c0 * 100.0, c1 * 100.0, c2 * 100.0));
                    }
                    t
                } else {
                    texture::convert4(d.width, d.height, &d.rgba, 32)
                }
            }
            None => {
                missing += 1;
                texture::convert4(4, 4, &[150u8, 150, 150, 255].repeat(16), 32)
            }
        };
        out.textures.push(TexOut { alpha: tex_alpha[i] || t.alpha, tex: t });
    }
    println!("prop textures: {} (missing {missing})", out.textures.len());
    println!("cov24: {} alpha textures lost >= 40 % of their opaque texels at 32 px (old); kept now:", cov_log.len());
    for l in &cov_log {
        println!("{l}");
    }

    let mut keys: Vec<_> = cells.keys().copied().collect();
    keys.sort();
    let (mut max_tris, mut total) = (0usize, 0usize);
    for k in keys {
        let groups = &cells[&k];
        let far = if k.0 == 0 { NEAR_SMALL } else if k.0 == 1 { if fence_on { 35.0 } else { NEAR_BIG } /* s20 fence20: 64 m cells reach ~22 m farther */ } else { COLL_FAR };
        // s20 fence20: collider cells end in .25 (.75 inside the church rect: church .5 + .25)
        let far = if k.3 { crate::church::mark(far) } else { far } + if k.0 == 2 { 0.25 } else { 0.0 };
        let mut cell = CellOut { far, ..CellOut::default() }; // s10 church10
        let mut gk: Vec<_> = groups.keys().copied().collect();
        gk.sort();
        let mut n = 0;
        // s21 gfx21: record bounds (as pak.rs computes them) -> 16 m tile of each object -> segment
        let lod = groups.values().any(|g| g.iter().any(|t| t.1 == 2)); // s21 gfx21: any far form in this record
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for g in groups.values() {
            for t in g {
                for v in &t.0 {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v.p[k]);
                        hi[k] = hi[k].max(v.p[k]);
                    }
                }
            }
        }
        let seg_of = |kind: u8, oc: [f32; 2]| -> u8 {
            let tile = |c: f32, k: usize| (((c - lo[k]) / (hi[k] - lo[k]).max(0.02) * LOD_T as f32).floor() as i32).clamp(0, LOD_T as i32 - 1) as usize;
            let t = (tile(oc[0], 0) + LOD_T * tile(oc[1], 2)) as u8;
            match kind {
                0 => t,
                1 => 9,
                _ => 18 - t,
            }
        };
        if lod {
            cell.near = LOD_NEAR;
        }
        for (tex, alpha) in gk {
            // split by UV bucket so 16-bit UVs keep their precision (as stilwater.pak)
            let mut by_bucket: HashMap<(i32, i32), Vec<&([V; 3], u8, [f32; 2])>> = HashMap::new();
            for tk in &groups[&(tex, alpha)] {
                let t = &tk.0;
                let mu = t.iter().map(|v| v.uv[0]).fold(f32::MAX, f32::min);
                let mv = t.iter().map(|v| v.uv[1]).fold(f32::MAX, f32::min);
                by_bucket.entry(((mu / UV_BUCKET).floor() as i32, (mv / UV_BUCKET).floor() as i32)).or_default().push(tk);
            }
            let mut bk: Vec<_> = by_bucket.keys().copied().collect();
            bk.sort();
            for b in bk {
                let tris = &by_bucket[&b];
                let (u0, v0) = (b.0 as f32 * UV_BUCKET, b.1 as f32 * UV_BUCKET);
                let mut ext: f32 = 1.0;
                for t in tris {
                    for v in t.0.iter() {
                        ext = ext.max(v.uv[0] - u0).max(v.uv[1] - v0);
                    }
                }
                let scale = ext.max(1.0).log2().ceil().exp2();
                let mut batch = BatchOut { tex, alpha: alpha || out.textures[tex as usize].alpha, uv_scale: scale, tris: Vec::new() };
                let mut segs = Vec::with_capacity(tris.len());
                for tk in tris {
                    segs.push(seg_of(tk.1, tk.2)); // s21 gfx21
                    let t = tk.0;
                    batch.tris.push(t.map(|v| VertOut {
                        p: v.p,
                        uv: [((v.uv[0] - u0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16, ((v.uv[1] - v0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16],
                        light: light(v.n),
                    }));
                }
                n += batch.tris.len();
                cell.batches.push(batch);
                if lod {
                    cell.lod.push(segs);
                }
            }
        }
        max_tris = max_tris.max(n);
        total += n;
        out.cells.push(cell);
    }
    println!("prop cells: {} ({} tris, max {} per cell)", out.cells.len(), total, max_tris);
    let hm = HeightMap::new([0.0, 0.0], [1.0, 1.0]);
    let bytes = out.write([0.0; 3], -6.02, &hm);
    let tex_bytes: usize = out.textures.iter().map(|t| t.tex.levels[0].len() + 64 + 32).sum();
    std::fs::write(out_path, &bytes).expect("write props.pak");
    println!("wrote {out_path} ({:.2} MiB, textures ~{} KiB)", bytes.len() as f64 / 1048576.0, tex_bytes / 1024);
}

/// s27 gfx27: tree bark (and the non-impostor leaf atlases) at 64 px with every level resident (PSP_GFX27=0 = s26 pak).
fn gfx27_bark() -> bool {
    std::env::var("PSP_GFX27").map_or(true, |v| v.trim() != "0")
}
