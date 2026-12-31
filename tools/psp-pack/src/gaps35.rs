// SPDX-License-Identifier: Apache-2.0
//! s35 build35: buildings of the full chunks that the `_al` layer (= everything the PSP draws of the city) does not have.
//! `psp-pack <packfiles> gaps <out.txt>` = census only.
use crate::{Tri, V, lower};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

const G: f32 = 8.0;
pub struct AlGrid<'a> {
    al: &'a [Tri],
    g: HashMap<(i32, i32), Vec<u32>>,
}
impl<'a> AlGrid<'a> {
    pub fn new(al: &'a [Tri]) -> Self {
        let mut g: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (i, t) in al.iter().enumerate() {
            let f = |k: usize| (t.v.iter().map(|v| v.p[k]).fold(f32::MAX, f32::min), t.v.iter().map(|v| v.p[k]).fold(f32::MIN, f32::max));
            let ((x0, x1), (z0, z1)) = (f(0), f(2));
            for iz in (z0 / G).floor() as i32..=(z1 / G).floor() as i32 {
                for ix in (x0 / G).floor() as i32..=(x1 / G).floor() as i32 {
                    g.entry((ix, iz)).or_default().push(i as u32);
                }
            }
        }
        Self { al, g }
    }
    /// an `_al` surface of about the same direction within `r` m
    pub fn near(&self, p: [f32; 3], n: [f32; 3], r: f32) -> bool {
        let k = |v: f32| (v / G).floor() as i32;
        (k(p[2] - r)..=k(p[2] + r)).any(|iz| {
            (k(p[0] - r)..=k(p[0] + r)).any(|ix| {
                self.g.get(&(ix, iz)).is_some_and(|l| {
                    l.iter().any(|&i| {
                        let w = self.al[i as usize].v.map(|v| v.p);
                        let m = normal(&w);
                        (m[0] * n[0] + m[1] * n[1] + m[2] * n[2]) > 0.5 && crate::walls::dist_tri(p, &w) < r
                    })
                })
            })
        })
    }
}
pub fn normal(t: &[[f32; 3]; 3]) -> [f32; 3] {
    let u = [0, 1, 2].map(|k| t[1][k] - t[0][k]);
    let w = [0, 1, 2].map(|k| t[2][k] - t[0][k]);
    let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
    n.map(|x| x / l)
}

/// walls.rs `each` with the mesh index instead of the triangle number.
pub fn each_m(ch: &sr_chunk::Chunk, low: &crate::pak::HeightMap, mut f: impl FnMut(usize, [V; 3], usize, bool, bool)) {
    const SKIP: u32 = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
    for (mi, m) in ch.meshes.iter().enumerate() {
        if m.uvs.len() != m.positions.len() {
            continue;
        }
        let ground = crate::ground_under(low, m.bounds_min, m.bounds_max);
        for sm in &m.submeshes {
            let Some(ti) = sm.texture.filter(|_| sm.flags & SKIP == 0) else { continue };
            let name = lower(&ch.textures[ti]);
            if crate::walls::bad_name(&name) {
                continue;
            }
            let prop = crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name);
            let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
            for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                let tv = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] });
                if !tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) {
                    f(mi, tv, ti, alpha, prop);
                }
            }
        }
    }
}

pub fn census(packs: &PackSet, out: &str) {
    let read = |n: &str| packs.read(&lower(n)).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    let mut files: Vec<(String, String)> = city.exterior_chunks().filter_map(|c| c.distant.as_ref().map(|a| (lower(a), lower(&c.name)))).collect();
    files.sort();
    files.dedup();
    let mut al: Vec<Tri> = Vec::new();
    for (f, _) in &files {
        let Some(ch) = read(&format!("{f}.bbchunk_xbox2")).and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        for m in &ch.meshes {
            for sm in &m.submeshes {
                if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER) != 0 || sm.texture.is_none() || m.uvs.len() != m.positions.len() { continue; }
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                    al.push(Tri { v: [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: [0.0; 3], uv: [0.0; 2] }), tex: 0, alpha: false });
                }
            }
        }
    }
    let bases: Vec<String> = files.iter().map(|f| f.1.clone()).collect();
    let (hm, low, _) = crate::ground_maps(packs, &bases, [-2303.0, -2367.0], [1535.0, 1855.0]);
    let g = AlGrid::new(&al);
    println!("al {} tris", al.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let rows = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(b) = bases.get(k) else { break };
                let Some(ch) = read(&format!("{b}.bbchunk_xbox2")).and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
                let mut per: HashMap<usize, (f32, f32, usize, f32, HashMap<String, f32>)> = HashMap::new();
                each_m(&ch, &low, |mi, v, ti, alpha, prop| {
                    if prop || alpha || crate::is_ground_ex(&v, &low, false) { return; }
                    let a = crate::church::area(&v);
                    if !(a > 0.02) { return; }
                    let c = crate::church::centroid(&v);
                    if crate::church::in_hide(c[0], c[1], c[2]) || crate::interiors::hide_id(c[0], c[1], c[2]) != 0 { return; }
                    let n = normal(&v.map(|x| x.p));
                    let e = per.entry(mi).or_default();
                    e.0 += a;
                    e.2 += 1;
                    let pts = [c, v[0].p, v[1].p, v[2].p].map(|p| [0, 1, 2].map(|k| p[k] * 0.7 + c[k] * 0.3));
                    let miss = pts.iter().filter(|p| !g.near(**p, n, 1.3)).count() as f32 / 4.0;
                    if miss > 0.0 {
                        e.1 += a * miss;
                        *e.4.entry(lower(&ch.textures[ti])).or_default() += a * miss;
                        // outside = nothing above it / in front of it (height map: not under a roof)
                        let o = [c[0] + n[0] * 1.5, c[2] + n[2] * 1.5];
                        if hm.get(o[0], o[1]).is_some_and(|h| c[1] + 0.5 > h - 6.0 && low.get(o[0], o[1]).is_some_and(|l| (h - l).abs() < 1.0)) || n[1] > 0.6 && hm.get(c[0], c[2]).is_some_and(|h| c[1] > h - 1.0) {
                            e.3 += a * miss;
                        }
                    }
                });
                let mut r = rows.lock().unwrap();
                for (mi, e) in per {
                    if e.1 < 25.0 { continue; }
                    let m = &ch.meshes[mi];
                    let mut t: Vec<_> = e.4.into_iter().collect();
                    t.sort_by(|a, b| b.1.total_cmp(&a.1));
                    let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str());
                    r.push((e.3, format!("{:.0} out {:.0} miss {:.0} tris {} {b} m{mi} {obj} box {:.1} {:.1} {:.1} .. {:.1} {:.1} {:.1} {}", e.3, e.1, e.0, e.2, m.bounds_min[0], m.bounds_min[1], m.bounds_min[2], m.bounds_max[0], m.bounds_max[1], m.bounds_max[2], t.iter().take(4).map(|x| format!("{}:{:.0}", x.0, x.1)).collect::<Vec<_>>().join(" "))));
                }
            });
        }
    });
    let mut r = rows.into_inner().unwrap();
    r.sort_by(|a, b| b.0.total_cmp(&a.0));
    std::fs::write(out, r.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("\n")).unwrap();
    println!("{} meshes", r.len());
}

/// every mesh of every chunk file whose box contains (x, z): what else does retail have at this spot?
pub fn at_spot(packs: &PackSet, x: f32, z: f32) {
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| lower(&e.name)).collect();
    names.sort();
    names.dedup();
    println!("{} chunk files", names.len());
    for n in &names {
        let Some(ch) = packs.read(n).ok().and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        for (mi, m) in ch.meshes.iter().enumerate() {
            let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
            if x < m.bounds_min[0] || x > m.bounds_max[0] || z < m.bounds_min[2] || z > m.bounds_max[2] || e[1] < 3.0 || e[0] > 150.0 || e[2] > 150.0 { continue; }
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str());
            let sm: Vec<String> = m.submeshes.iter().map(|s| format!("{:x}:{}:{}", s.flags, s.index_count / 3, s.texture.map_or("NONE".into(), |t| lower(&ch.textures[t])))).collect();
            println!("{n} m{mi} {obj} uvs {} size {:.0} {:.0} {:.0} y {:.1} {}", m.uvs.len() == m.positions.len(), e[0], e[1], e[2], m.bounds_min[1], sm.iter().take(5).cloned().collect::<Vec<_>>().join(" "));
        }
    }
}

/// PSP_GAPS35=0 = the pack without them (as s34).
pub fn on() -> bool {
    std::env::var("PSP_GAPS35").map_or(true, |v| v != "0")
}
fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// One missing building / wall, simplified: (texture name, its peg, triangles).
pub struct Gap {
    pub name: String,
    pub parts: Vec<(String, String, Vec<[V; 3]>)>,
    /// retail's own distant house, taken from a twin of this one: triangles with the `_al` texture they have there
    pub twin: Vec<Tri>,
}

/// A house of the full chunks.
struct Hull {
    name: String,
    lo: [f32; 3],
    hi: [f32; 3],
    area: f32,
    /// (texture name, triangle)
    tris: Vec<(u32, [V; 3])>,
}

/// The rigid move (cos, sin, x, y, z) that puts `a` on `b`, and how much of `b`'s surface agrees (0..1).
fn fit(a: &Hull, b: &Hull) -> Option<([f32; 5], f32)> {
    type S = (u32, i32, i32);
    let sig = |h: &Hull| {
        let mut m: HashMap<S, (u32, [f32; 3], f32)> = HashMap::new();
        for (t, v) in &h.tris {
            let ar = crate::church::area(v);
            if ar < 0.4 {
                continue;
            }
            let c = crate::church::centroid(v);
            let e = m.entry((*t, (ar * 10.0).round() as i32, ((c[1] - h.hi[1]) * 5.0).round() as i32)).or_insert((0, c, ar));
            e.0 += 1;
        }
        m
    };
    let (sa, sb) = (sig(a), sig(b));
    let mut pairs: Vec<([f32; 3], [f32; 3], f32)> = sa.iter().filter(|x| x.1 .0 == 1).filter_map(|(k, x)| sb.get(k).filter(|y| y.0 == 1).map(|y| (x.1, y.1, x.2))).collect();
    if pairs.len() < 6 {
        return None;
    }
    pairs.sort_by(|x, y| y.2.total_cmp(&x.2).then(x.0[0].total_cmp(&y.0[0])));
    pairs.truncate(80);
    let mut best: Option<([f32; 5], usize)> = None;
    for i in 0..pairs.len().min(30) {
        for j in i + 1..pairs.len().min(30) {
            let (p, q) = (&pairs[i], &pairs[j]);
            let (u, w) = ([q.0[0] - p.0[0], q.0[2] - p.0[2]], [q.1[0] - p.1[0], q.1[2] - p.1[2]]);
            let (lu, lw) = (u[0].hypot(u[1]), w[0].hypot(w[1]));
            if lu < 4.0 || (lu - lw).abs() > 0.15 {
                continue;
            }
            let (c, s) = ((u[0] * w[0] + u[1] * w[1]) / (lu * lw), (u[0] * w[1] - u[1] * w[0]) / (lu * lw));
            let m = [c, s, p.1[0] - (c * p.0[0] - s * p.0[2]), p.1[1] - p.0[1], p.1[2] - (s * p.0[0] + c * p.0[2])];
            let n = pairs.iter().filter(|k| { let r = put(&m, k.0); (0..3).all(|d| (r[d] - k.1[d]).abs() < 0.25) }).count();
            if best.is_none_or(|b| n > b.1) {
                best = Some((m, n));
            }
        }
    }
    let (m, n) = best?;
    if n < 6 {
        return None;
    }
    // how much of b is really there
    let mut near: std::collections::HashSet<[i32; 3]> = std::collections::HashSet::new();
    let cell = |p: [f32; 3]| p.map(|v| (v * 1.0).floor() as i32);
    for (_, v) in &a.tris {
        let mut pieces = Vec::new();
        crate::subdivide(*v, &mut pieces, 0, 1.2);
        for p in pieces {
            near.insert(cell(put(&m, crate::church::centroid(&p))));
        }
    }
    let (mut hit, mut all) = (0.0, 0.0);
    for (_, v) in &b.tris {
        let ar = crate::church::area(v);
        let c = cell(crate::church::centroid(v));
        all += ar;
        if (-1..=1).any(|x| (-1..=1).any(|y| (-1..=1).any(|z| near.contains(&[c[0] + x, c[1] + y, c[2] + z])))) {
            hit += ar;
        }
    }
    Some((m, hit / all))
}
fn put(m: &[f32; 5], p: [f32; 3]) -> [f32; 3] {
    [m[0] * p[0] - m[1] * p[2] + m[2], p[1] + m[3], m[1] * p[0] + m[0] * p[2] + m[4]]
}

/// The `_al` triangles of hull `h`: all corners in its box and lying on its surface.
fn al_of(h: &Hull, al: &[Tri]) -> Vec<Tri> {
    let own: Vec<Tri> = h.tris.iter().map(|t| Tri { v: t.1, tex: 0, alpha: false }).collect();
    let g = AlGrid::new(&own);
    let mut seen = std::collections::HashSet::new(); // a house stands in the `_al` files of several chunks
    al.iter()
        .filter(|t| {
            t.v.iter().all(|v| (0..3).all(|k| v.p[k] > h.lo[k] - 0.8 && v.p[k] < h.hi[k] + 0.8)) && {
                let c = crate::church::centroid(&t.v);
                let n = normal(&t.v.map(|v| v.p));
                g.near(c, n, 2.0) && t.v.iter().filter(|v| g.near([0, 1, 2].map(|k| v.p[k] * 0.9 + c[k] * 0.1), n, 1.5)).count() >= 2 && seen.insert([t.v[0].p, t.v[1].p, t.v[2].p].map(|p| p.map(|x| (x * 20.0).round() as i32)))
            }
        })
        .map(|t| Tri { v: t.v, tex: t.tex, alpha: t.alpha })
        .collect()
}

/// Everything of the full chunks a player walks past that the `_al` layer lacks altogether: whole houses
/// ("..Hull..": the player saw their floors, doors and furniture standing in the open) and the walls, stairs, garages and
/// shelters with a clear visible surface. Same retail meshes, simplified (church.rs qem).
pub fn missing(packs: &PackSet, bases: &[String], al: &[Tri], hm: &crate::pak::HeightMap, low: &crate::pak::HeightMap) -> Vec<Gap> {
    let g = AlGrid::new(al);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found: std::sync::Mutex<Vec<(usize, usize, [i32; 6], Gap)>> = std::sync::Mutex::new(Vec::new());
    let hulls: std::sync::Mutex<Vec<(usize, usize, Hull)>> = std::sync::Mutex::new(Vec::new());
    let min_out = env_f("PSP_GAPS35_OUT", 250.0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(b) = bases.get(k) else { break };
                let Some(ch) = packs.read(&lower(&format!("{b}.bbchunk_xbox2"))).ok().and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
                #[derive(Default)]
                struct M {
                    area: f32,
                    miss: f32,
                    out: f32,
                    tex: HashMap<usize, (f32, Vec<[V; 3]>)>,
                }
                let mut per: HashMap<usize, M> = HashMap::new();
                each_m(&ch, low, |mi, v, ti, alpha, prop| {
                    // a stone / brick texture with an alpha hint is still a wall (the yard walls at (667, 976))
                    if prop || alpha && !lower(&ch.textures[ti]).trim_end_matches(".tga").ends_with("_co") || crate::is_ground_ex(&v, low, false) {
                        return;
                    }
                    let c = crate::church::centroid(&v);
                    if crate::church::in_hide(c[0], c[1], c[2]) || crate::interiors::hide_id(c[0], c[1], c[2]) != 0 {
                        return;
                    }
                    let a = crate::church::area(&v);
                    let e = per.entry(mi).or_default();
                    e.area += a;
                    let n = normal(&v.map(|x| x.p));
                    let pts = [c, v[0].p, v[1].p, v[2].p].map(|p| [0, 1, 2].map(|k| p[k] * 0.7 + c[k] * 0.3));
                    let miss = a * pts.iter().filter(|p| !g.near(**p, n, 1.3)).count() as f32 / 4.0;
                    e.miss += miss;
                    if miss > 0.0 {
                        let o = [c[0] + n[0] * 1.5, c[2] + n[2] * 1.5];
                        if hm.get(o[0], o[1]).is_some_and(|h| c[1] + 0.5 > h - 6.0 && low.get(o[0], o[1]).is_some_and(|l| (h - l).abs() < 1.0)) || n[1] > 0.6 && hm.get(c[0], c[2]).is_some_and(|h| c[1] > h - 1.0) {
                            e.out += miss;
                        }
                    }
                    let t = e.tex.entry(ti).or_default();
                    t.0 += a;
                    t.1.push(v);
                });
                for (mi, e) in per {
                    let m = &ch.meshes[mi];
                    let h = m.bounds_max[1] - m.bounds_min[1];
                    let obj = lower(ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str()));
                    let hull = obj.contains("hull") && !obj.contains("hullwin") && !obj.contains("hulllt");
                    if hull && h > 3.0 {
                        let tris = e.tex.iter().flat_map(|(t, x)| x.1.iter().map(|v| (crc(&lower(&ch.textures[*t])), *v))).collect();
                        hulls.lock().unwrap().push((k, mi, Hull { name: obj.clone(), lo: m.bounds_min, hi: m.bounds_max, area: e.area, tris }));
                    }
                    if e.miss < 0.85 * e.area || h < 1.2 {
                        continue;
                    }
                    let mut tx: Vec<(String, f32, Vec<[V; 3]>)> = e.tex.into_iter().map(|(t, x)| (lower(&ch.textures[t]), x.0, x.1)).collect();
                    tx.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                    let main = tx[0].0.clone();
                    // standing on the street (not a balcony / roof part 30 m up)
                    let cx = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
let ground = (0..32).filter_map(|i| {
                        let (r, w) = (if i % 2 == 0 { 30.0f32 } else { 60.0 }, i as f32 * std::f32::consts::TAU / 32.0);
                        low.get(cx[0] + r * w.cos(), cx[1] + r * w.sin())
                    }).fold(f32::MAX, f32::min);
                    let wanted = if hull {
                        e.area > 150.0
                    } else {
                        (e.out > min_out || obj.contains("wall") && e.area > 60.0 && e.out > 15.0) && m.bounds_min[1] < ground + 5.0 && !["telewires", "billboard", "geddgrass", "gegrass", "ccdirt", "ter_dirt", "eltrack", "dock_wood", "fcontainer", "bluelight"].iter().any(|b| main.starts_with(b)) && !["boat", "conveyor", "mountaintunnel", "tunnelmouth", "learjet", "globeman", "arena_", "towerf", "towerh"].iter().any(|b| obj.contains(b))
                    };
                    if !wanted {
                        continue;
                    }
                    // small trim is left out, the rest is simplified
                    let min_a = (e.area * 0.02).max(4.0);
                    tx.retain(|t| t.1 >= min_a);
                    tx.truncate(if hull { 6 } else { 3 });
                    let n: usize = tx.iter().map(|t| t.2.len()).sum();
                    let target = if hull { (n / 6).clamp(120, env_f("PSP_GAPS35_HULL", 220.0) as usize) } else { (n / 3).clamp(40, 90) };
                    let simple = crate::church::qem_ex(&tx.iter().map(|t| &t.2).collect::<Vec<_>>(), target, 0.6, |l2| 50.0 * l2.max(l2.sqrt()), |_| 1.0);
                    let parts: Vec<_> = tx.iter().zip(simple).filter(|(_, s)| !s.is_empty()).map(|(t, s)| (t.0.clone(), format!("{b}.peg_xbox2"), s)).collect();
                    let left: usize = parts.iter().map(|p| p.2.len()).sum();
                    let line = format!("{obj} ({b}) at {:.0} {:.0} area {:.0} seen {:.0}: {n} -> {left} tris, {:?}", cx[0], cx[1], e.area, e.out, parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>());
                    let key = [m.bounds_min[0], m.bounds_min[1], m.bounds_min[2], m.bounds_max[0], m.bounds_max[1], m.bounds_max[2]].map(|v| (v * 4.0).round() as i32);
                    found.lock().unwrap().push((k, mi, key, Gap { name: line, parts, twin: Vec::new() }));
                }
            });
        }
    });
    let mut f = found.into_inner().unwrap();
    f.sort_by_key(|x| (x.0, x.1));
    // the same mesh stands in several chunk files
    let mut seen = std::collections::HashSet::new();
    f.retain(|x| seen.insert(x.2));
    // a twin of the house somewhere else in the city with retail's own distant model
    let mut hs = hulls.into_inner().unwrap();
    hs.sort_by_key(|x| (x.0, x.1));
    let mut out: Vec<Gap> = f.iter_mut().map(|x| Gap { name: std::mem::take(&mut x.3.name), parts: std::mem::take(&mut x.3.parts), twin: Vec::new() }).collect();
    let gone: Vec<(usize, usize)> = f.iter().map(|x| (x.0, x.1)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let twins = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&id) = gone.get(i) else { break };
                let Some((_, _, b)) = hs.iter().find(|h| (h.0, h.1) == id) else { continue };
                let mut best: Option<(f32, usize, [f32; 5], Vec<Tri>, f32)> = None;
                for (ai, (ac, am, a)) in hs.iter().enumerate() {
                    if gone.contains(&(*ac, *am)) || ((a.hi[1] - a.lo[1]) - (b.hi[1] - b.lo[1])).abs() > 4.0 || a.area > 1.7 * b.area || a.area < 0.5 * b.area {
                        continue;
                    }
                    let Some((m, share)) = fit(a, b) else { continue };
                    if share < 0.6 || best.as_ref().is_some_and(|x| x.0 > share + 0.03) {
                        continue;
                    }
                    let own = al_of(a, al);
                    // the twin must have its distant model (enough surface) itself
                    let cover = own.iter().map(|t| crate::church::area(&t.v)).sum::<f32>();
                    if cover < 0.2 * a.area || best.as_ref().is_some_and(|x| x.0 > share - 0.03 && x.4 >= cover * 0.98) {
                        continue;
                    }
                    best = Some((share, ai, m, own, cover));
                }
                if let Some((share, ai, m, own, cover)) = best {
                    let moved: Vec<Tri> = own.into_iter().map(|t| Tri { v: t.v.map(|v| V { p: put(&m, v.p), n: [m[0] * v.n[0] - m[1] * v.n[2], v.n[1], m[1] * v.n[0] + m[0] * v.n[2]], uv: v.uv }), tex: t.tex, alpha: t.alpha }).collect();
                    twins.lock().unwrap().push((i, format!("twin of {} ({:.0} {:.0}), {:.0} % alike, {} tris {cover:.0} m2", hs[ai].2.name, hs[ai].2.lo[0], hs[ai].2.lo[2], share * 100.0, moved.len()), moved));
                }
            });
        }
    });
    for (i, line, t) in twins.into_inner().unwrap() {
        out[i].name = format!("{line} <- {}", out[i].name);
        out[i].parts.clear();
        out[i].twin = t;
    }
    out
}

fn crc(s: &str) -> u32 {
    s.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32)
}

