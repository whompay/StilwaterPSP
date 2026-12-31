// SPDX-License-Identifier: Apache-2.0
//! s33 vis33 (USER, real PSP: "when driving into the tunnel, there's just a big ass cube blocking it completely, can't
//! even look into the tunnel"). stilwater.pak draws retail's far layer (`_al`), and there the T-shaped highway underpass
//! (road at y -13, mouths (80,-262) (195,-104) (113,-168)) is a closed block: three LOD walls across the mouths and
//! nothing inside. Here: those `_al` walls out, the full chunks' tube (walls, ceiling, arches, lamps) in, merged to
//! ~3.8k triangles, for the fine AND (without the arches) the coarse records; the light bake is dimmed inside.
//! Also: `_al` walls across roads that the full chunks do not have, and the seam between the drawbridge leaves.
//! Env PSP_VIS33=0 = old pak. Offline model + pictures: _engine_scratch/psp/s33/vis33/tools/tun.py.
use crate::{Tri, V, lower, stem};
use sr_formats::vpp::PackSet;
use std::collections::BTreeMap;

pub fn on() -> bool {
    std::env::var("PSP_VIS33").map_or(true, |v| v.trim() != "0")
}

/// Road centre lines (x, z) of the two branches, ramps included.
const MAIN: [[f32; 2]; 13] = [[230.0, -59.0], [221.0, -70.0], [215.5, -79.0], [210.0, -85.3], [205.6, -93.6], [199.5, -102.0], [151.0, -180.0], [139.5, -197.0], [82.0, -264.0], [74.6, -272.4], [69.4, -279.0], [58.9, -291.0], [52.0, -299.0]];
const SIDE: [[f32; 2]; 7] = [[84.0, -143.5], [87.8, -146.0], [95.0, -151.7], [102.6, -157.5], [111.5, -164.7], [120.8, -172.5], [143.0, -190.0]];
/// The covered parts (between the mouths).
const INNER: [&[[f32; 2]]; 2] = [&[[196.0, -107.5], [151.0, -180.0], [139.5, -197.0], [83.5, -262.0]], &[[114.5, -167.5], [120.8, -172.5], [143.0, -190.0]]];
const R: f32 = 24.0;
/// Below the street over it (-4.0).
const TOP: f32 = -4.1;

/// Distance to a polyline and the distance to its ends along it (min of both; negative = beyond an end).
fn line(l: &[[f32; 2]], x: f32, z: f32) -> (f32, f32) {
    let len = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let total: f32 = l.windows(2).map(|w| len(w[0], w[1])).sum();
    let (mut best, mut at, mut s0) = (f32::MAX, 0.0, 0.0);
    for (k, w) in l.windows(2).enumerate() {
        let n = len(w[0], w[1]);
        let t = ((x - w[0][0]) * (w[1][0] - w[0][0]) + (z - w[0][1]) * (w[1][1] - w[0][1])) / (n * n);
        let c = t.clamp(0.0, 1.0);
        let d = (x - w[0][0] - (w[1][0] - w[0][0]) * c).hypot(z - w[0][1] - (w[1][1] - w[0][1]) * c);
        if d < best {
            best = d;
            // past an end: keep the overshoot (negative)
            let free = if (t < 0.0 && k == 0) || (t > 1.0 && k + 2 == l.len()) { t } else { c };
            at = s0 + free * n;
        }
        s0 += n;
    }
    (best, at.min(total - at))
}
fn zone(x: f32, z: f32) -> bool {
    (40.0..245.0).contains(&x) && (-315.0..-45.0).contains(&z) && (line(&MAIN, x, z).0 < R || line(&SIDE, x, z).0 < R)
}
/// 0 = open air .. 1 = inside the tunnel (soft over 6 m behind a mouth).
pub(crate) fn covered(p: [f32; 3]) -> f32 {
    if p[1] > -5.2 || !zone(p[0], p[2]) {
        return 0.0;
    }
    let mut c = 0.0f32;
    for (i, l) in INNER.iter().enumerate() {
        let (d, s) = line(l, p[0], p[2]);
        // the side branch ends inside the main tube: only its mouth counts
        let s = if i == 1 { (p[0] - l[0][0]) * 0.78 + (p[2] - l[0][1]) * -0.62 } else { s };
        if d < R {
            c = c.max((s / 6.0).clamp(0.0, 1.0));
        }
    }
    c
}
/// Light bake of a vertex: dim lamps light inside the tunnel.
pub fn shade(p: [f32; 3], light: f32, tex: &str) -> f32 {
    if !on() {
        return light;
    }
    let c = covered(p);
    if c <= 0.0 {
        return light;
    }
    let inside = if tex.starts_with("cctunnellights") { 1.0 } else { 0.42 + 0.25 * light };
    light + (inside - light) * c
}

fn ny(t: &[V; 3]) -> f32 {
    let (u, w) = ([0, 1, 2].map(|k| t[1].p[k] - t[0].p[k]), [0, 1, 2].map(|k| t[2].p[k] - t[0].p[k]));
    let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    n[1] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9)
}
/// Up-facing by its vertex normals (the winding of `_al` faces is not reliable).
fn up(t: &[V; 3]) -> bool {
    ny(t).abs() > 0.6 && t.iter().map(|v| v.n[1]).sum::<f32>() > 0.0
}

/// Full-detail ground of the tunnel road and its ramps (is_ground_ex misses the steep ramps).
pub fn ground(t: &[V; 3], name: &str) -> bool {
    if !on() || !name.starts_with("ter_") || !up(t) {
        return false;
    }
    let c = crate::church::centroid(t);
    c[1] < -4.15 && c[1] > -14.5 && zone(c[0], c[2])
}

const DROP: [&str; 6] = ["tw_freeway_co", "concretea01_co", "concreteb01_co", "ccconcbased_co", "ter_cliffrock01_co", "ter_curbpaint01_co"];
/// `_al` walls across a road that the full chunks do not have: box (min, max), checked against the retail full geometry.
const WALLS: [[f32; 6]; 3] = [[391.0, 2.4, 1168.8, 410.0, 7.0, 1175.6], [404.8, 2.4, 1243.8, 424.5, 6.8, 1250.2], [398.2, -2.8, 1465.6, 413.8, 1.0, 1480.8]];
/// A sidewalk corner standing up as a 4 m ramp in `_al`: pressed flat.
const FLAT: [f32; 7] = [-593.0, -4.5, 118.4, -576.4, 0.3, 123.6, -3.98];

/// Clean the `_al` triangles (tris + src stay in step).
pub(crate) fn clean_al(tris: &mut Vec<Tri>, src: &mut Vec<u32>, names: &[String]) {
    if !on() {
        return;
    }
    let (old, old_src) = (std::mem::take(tris), std::mem::take(src));
    let (mut caps, mut roads, mut flat) = (0usize, 0usize, 0usize);
    let inside = |b: &[f32; 6], p: [f32; 3]| (0..3).all(|k| p[k] >= b[k] && p[k] <= b[k + 3]);
    for (mut t, s) in old.into_iter().zip(old_src) {
        let name = stem(&names[t.tex as usize]);
        let c = crate::church::centroid(&t.v);
        if c[1] < TOP && zone(c[0], c[2]) && !up(&t.v) && DROP.contains(&name) {
            caps += 1;
            continue;
        }
        // concrete only; the boxes also hold real walls beside the road: cut at the box edge by 2 m pieces
        let touch = |b: &[f32; 6]| (0..3).all(|k| t.v.iter().map(|v| v.p[k]).fold(f32::MAX, f32::min) <= b[k + 3] && t.v.iter().map(|v| v.p[k]).fold(f32::MIN, f32::max) >= b[k]);
        let lowest = t.v.iter().map(|v| v.p[1]).fold(f32::MAX, f32::min);
        if let Some(b) = WALLS.iter().find(|b| touch(b) && lowest >= b[1] && (name.starts_with("concrete") || b[1] < 0.0) && (!up(&t.v) || lowest > b[4] - 0.8)) {
            let mut out = Vec::new();
            crate::subdivide(t.v, &mut out, 0, 2.0);
            let n = out.len();
            out.retain(|p| !inside(b, crate::church::centroid(p)));
            if out.len() == n {
                tris.push(t);
                src.push(s);
            } else {
                roads += 1;
                for v in out {
                    tris.push(Tri { v, tex: t.tex, alpha: t.alpha });
                    src.push(s);
                }
            }
            continue;
        }
        let fb = [FLAT[0], FLAT[1], FLAT[2], FLAT[3], FLAT[4], FLAT[5]];
        if t.v.iter().all(|v| inside(&fb, v.p)) && t.v.iter().any(|v| v.p[1] > -3.5) {
            flat += 1;
            t.v.iter_mut().for_each(|v| {
                v.p[1] = FLAT[6];
                v.n = [0.0, 1.0, 0.0];
            });
        }
        tris.push(t);
        src.push(s);
    }
    println!("vis33: _al: {caps} tunnel LOD walls removed, {roads} walls across roads cut, {flat} ramp triangles pressed flat");
}

const KEEP: [&str; 7] = ["a01_concrete01_co", "ter_concrete06d_co", "ter_concrete02_co", "cc_bricked_co", "cctunnellights_me", "ccconcretef_co", "ter_concrete05b_co"];

/// The tube: (fine triangles, coarse triangles). `tex` gives the texture index of (name, pegs).
pub(crate) fn tube(packs: &PackSet, bases: &[String], mut tex: impl FnMut(&str, Vec<String>) -> u16) -> (Vec<Tri>, Vec<Tri>) {
    let (mut fine, mut coarse) = (Vec::new(), Vec::new());
    if !on() {
        return (fine, coarse);
    }
    let pegs = |b: &str| vec![format!("{b}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()];
    // (texture, chunk, mesh or MAX) -> triangles; arches one mesh at a time
    let mut groups: BTreeMap<(String, usize, usize), Vec<[V; 3]>> = BTreeMap::new();
    let mut n_src = 0usize;
    for (ci, b) in bases.iter().enumerate() {
        let Some(ch) = packs.read(&lower(&format!("{b}.bbchunk_xbox2"))).ok().and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        for (mi, m) in ch.meshes.iter().enumerate() {
            if m.uvs.len() != m.positions.len() || m.bounds_min[0] > 250.0 || m.bounds_max[0] < 35.0 || m.bounds_min[2] > -40.0 || m.bounds_max[2] < -320.0 {
                continue;
            }
            for sm in &m.submeshes {
                if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY) != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let name = lower(&ch.textures[ti]);
                if !KEEP.contains(&stem(&name)) {
                    continue;
                }
                let arch = name.starts_with("a01_concrete01");
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                    let tv = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] });
                    if tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) {
                        continue;
                    }
                    let c = crate::church::centroid(&tv);
                    if c[1] >= TOP || !zone(c[0], c[2]) || (up(&tv) && !arch) {
                        continue;
                    }
                    n_src += 1;
                    groups.entry((name.clone(), ci, if arch { mi } else { usize::MAX })).or_default().push(tv);
                }
            }
        }
    }
    let mut seen: std::collections::HashSet<[i32; 9]> = Default::default(); // the same mesh in two chunks
    for ((name, ci, _), list) in groups {
        let list: Vec<[V; 3]> = list.into_iter().filter(|t| {
            let mut k = t.map(|v| v.p.map(|x| (x * 20.0).round() as i32));
            k.sort();
            seen.insert([k[0][0], k[0][1], k[0][2], k[1][0], k[1][1], k[1][2], k[2][0], k[2][1], k[2][2]])
        }).collect();
        let arch = name.starts_with("a01_concrete01");
        let out = if arch {
            // welded on position only, then flat normals + a 0.5 / m box mapping (plain concrete)
            let bare: Vec<[V; 3]> = list.iter().map(|t| t.map(|v| V { p: v.p, n: [0.0, 1.0, 0.0], uv: [0.0; 2] })).collect();
            crate::wallmerge::merge(&bare, 0.1, 9.0).into_iter().map(|t| {
                let (u, w) = ([0, 1, 2].map(|k| t[1].p[k] - t[0].p[k]), [0, 1, 2].map(|k| t[2].p[k] - t[0].p[k]));
                let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
                let n = n.map(|x| x / l);
                let h = n[0].hypot(n[2]).max(1e-6);
                t.map(|v| V { p: v.p, n, uv: if n[1].abs() > 0.7 { [v.p[0] * 0.5, v.p[2] * 0.5] } else { [(v.p[0] * n[2] - v.p[2] * n[0]) / h * 0.5, -v.p[1] * 0.5] } })
            }).collect()
        } else {
            crate::wallmerge::merge(&list, 0.01, 0.1)
        };
        if out.is_empty() {
            continue;
        }
        let ti = tex(&name, pegs(&bases[ci]));
        for v in out {
            fine.push(Tri { v, tex: ti, alpha: false });
            if !arch {
                coarse.push(Tri { v, tex: ti, alpha: false });
            }
        }
        if arch && list.len() >= 40 {
            // far away an arch is a flat panel (without it the water showed through the arcade)
            let pts: Vec<[f32; 3]> = list.iter().flatten().map(|v| v.p).collect();
            let n = pts.len() as f32;
            let (mx, mz) = (pts.iter().map(|p| p[0]).sum::<f32>() / n, pts.iter().map(|p| p[2]).sum::<f32>() / n);
            let (mut xx, mut zz, mut xz) = (0.0f32, 0.0f32, 0.0f32);
            for p in &pts {
                xx += (p[0] - mx).powi(2);
                zz += (p[2] - mz).powi(2);
                xz += (p[0] - mx) * (p[2] - mz);
            }
            let th = 0.5 * (2.0 * xz).atan2(xx - zz);
            let d = [th.cos(), th.sin()];
            let half = pts.iter().map(|p| ((p[0] - mx) * d[0] + (p[2] - mz) * d[1]).abs()).fold(0.0, f32::max);
            let (y0, y1) = pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
            for s in [1.0f32, -1.0] {
                let nn = [d[1] * s, 0.0, -d[0] * s];
                let v = |a: f32, y: f32| V { p: [mx + d[0] * a, y, mz + d[1] * a], n: nn, uv: [a * 0.5, -y * 0.5] };
                let q = [v(-half, y0), v(half, y0), v(half, y1), v(-half, y1)];
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    let (u, w) = ([0, 1, 2].map(|k| t[1].p[k] - t[0].p[k]), [0, 1, 2].map(|k| t[2].p[k] - t[0].p[k]));
                    let f = (u[1] * w[2] - u[2] * w[1]) * nn[0] + (u[0] * w[1] - u[1] * w[0]) * nn[2];
                    coarse.push(Tri { v: if f >= 0.0 { t } else { [t[0], t[2], t[1]] }, tex: ti, alpha: false });
                }
            }
        }
    }
    println!("vis33: tunnel tube: {n_src} retail triangles -> {} fine, {} coarse", fine.len(), coarse.len());
    // the seam between the two drawbridge leaves (the water showed through a ~0.3 m slit)
    let ti = tex("ter_asphalt04_co.tga", pegs("sr_chunk07"));
    let (a, b, w) = ([68.6f32, -686.8], [102.0f32, -672.1], [0.176f32, -0.40]);
    let n = 5;
    for k in 0..n {
        let at = |i: usize, s: f32| {
            let f = i as f32 / n as f32;
            let (x, z) = (a[0] + (b[0] - a[0]) * f + w[0] * s, a[1] + (b[1] - a[1]) * f + w[1] * s);
            V { p: [x, 22.24, z], n: [0.0, 1.0, 0.0], uv: [f * 9.0, s * 0.12] }
        };
        let q = [at(k, -1.0), at(k, 1.0), at(k + 1, 1.0), at(k + 1, -1.0)];
        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            // wound so that cross(e1, e2) points up, like every up-facing city triangle (GE back-face culling)
            let v = if ny(&t) >= 0.0 { t } else { [t[0], t[2], t[1]] };
            fine.push(Tri { v, tex: ti, alpha: false });
            coarse.push(Tri { v, tex: ti, alpha: false });
        }
    }
    (fine, coarse)
}

/// s33 vis33: porches / arcades / recesses. The LOD wall of `_al` stands up to a few metres in front of the real one;
/// where a player can walk through it (offline: every metre of ground.pak against the drawn walls, tools/porch.py +
/// open.py) it is cut away between floor and ceiling in the fine records; blockers.rs draws the real walls / ceiling
/// behind. `vis33_open.bin` = "VO33", u32 n, n x i16[4]: x, floor, z, top in 1/8 m. Env OFF by default (PSP_PORCH33=1): LOOKED ab2.png, ragged edges, sky through the holes, +7k triangles at such a front.
static OPEN: &[u8] = include_bytes!("../vis33_open.bin");
type OpenGrid = std::collections::HashMap<(i32, i32), Vec<[f32; 4]>>;
fn open_grid() -> &'static OpenGrid {
    static G: std::sync::OnceLock<OpenGrid> = std::sync::OnceLock::new();
    G.get_or_init(|| {
        let mut g = OpenGrid::new();
        if !on() || !std::env::var("PSP_PORCH33").is_ok_and(|v| v.trim() == "1") {
            return g;
        }
        assert_eq!(&OPEN[..4], b"VO33");
        for r in OPEN[8..].chunks_exact(8) {
            let v = [0, 2, 4, 6].map(|k| i16::from_le_bytes([r[k], r[k + 1]]) as f32 / 8.0);
            g.entry(((v[0] / 4.0).floor() as i32, (v[2] / 4.0).floor() as i32)).or_default().push(v);
        }
        g
    })
}
/// A fine `_al` wall piece without the parts a player walks through (None = nothing to cut).
pub(crate) fn open_porch(t: &[V; 3]) -> Option<Vec<[V; 3]>> {
    let g = open_grid();
    let k = |v: f32| (v / 4.0).floor() as i32;
    let r = |a: usize| (t.iter().map(|v| v.p[a]).fold(f32::MAX, f32::min), t.iter().map(|v| v.p[a]).fold(f32::MIN, f32::max));
    let ((x0, x1), (z0, z1)) = (r(0), r(2));
    if !(k(z0 - 1.2)..=k(z1 + 1.2)).any(|z| (k(x0 - 1.2)..=k(x1 + 1.2)).any(|x| g.contains_key(&(x, z)))) {
        return None;
    }
    let hit = |c: [f32; 3]| (-1..=1).any(|a| (-1..=1).any(|b| g.get(&(k(c[0]) + a, k(c[2]) + b)).is_some_and(|l| l.iter().any(|q| (q[0] - c[0]).powi(2) + (q[2] - c[2]).powi(2) < 1.44 && c[1] > q[1] - 0.6 && c[1] < q[3]))));
    let mut out = Vec::new();
    crate::subdivide(*t, &mut out, 0, 1.5);
    let n = out.len();
    out.retain(|p| !hit(crate::church::centroid(p)));
    (out.len() < n).then(|| crate::wallmerge::merge(&out, 1e-4, 0.01))
}
