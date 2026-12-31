// SPDX-License-Identifier: Apache-2.0
//! s31 bld31: walls.pak budget. The triangles seen from the street (walls.rs select) are retail's finely cut facades
//! (2.4M city-wide). Here: building materials only, flat neighbours with one continuous UV mapping are merged (edge
//! collapse with an error limit, UVs checked), and every TILE gets a triangle / texture budget (what is seen most first).
use crate::V;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

pub const TILE: f32 = 24.0;

pub struct WTri {
    pub v: [V; 3],
    pub tex: u16,
    pub alpha: bool,
    pub hits: u32,
}

/// Not a building surface (terrain, freeway / el-train decks, plants, wires, light cones ..).
pub fn skip_name(n: &str) -> bool {
    let base = n.split('.').next().unwrap_or(n);
    ["ter_cliff", "ter_dirt", "ter_grass", "ter_seawall", "ter_curb", "ter_street", "ter_road", "ter_newsid", "ter_sidew", "eltrack", "tw_", "cccliff", "ccdirt", "ccchain", "ccgrass", "ccwall1base", "cc_chain", "gegrass", "tele", "transparent", "cor_metal"].iter().any(|p| n.starts_with(p))
        || ["_lv", "_gv", "_gs", "_pl", "_fm"].iter().any(|s| base.ends_with(s))
        || ["leaves", "grass", "chainlink", "cliff", "dirt", "water", "glow", "lightbeam", "ivy", "razorw"].iter().any(|s| n.contains(s))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn pos(v: &V) -> [f64; 3] {
    v.p.map(|x| x as f64)
}
pub fn area(t: &[V; 3]) -> f32 {
    let n = cross(sub(pos(&t[1]), pos(&t[0])), sub(pos(&t[2]), pos(&t[0])));
    (dot(n, n).sqrt() * 0.5) as f32
}

type Q = [f64; 10];
fn plane_q(n: [f64; 3], d: f64, w: f64) -> Q {
    let [a, b, c] = n;
    [a * a * w, a * b * w, a * c * w, a * d * w, b * b * w, b * c * w, b * d * w, c * c * w, c * d * w, d * d * w]
}
fn eval(q: &Q, p: [f64; 3]) -> f64 {
    let [x, y, z] = p;
    q[0] * x * x + 2.0 * q[1] * x * y + 2.0 * q[2] * x * z + 2.0 * q[3] * x + q[4] * y * y + 2.0 * q[5] * y * z + 2.0 * q[6] * y + q[7] * z * z + 2.0 * q[8] * z + q[9]
}

#[derive(PartialEq)]
struct E(f64, usize, usize, u32, u32);
impl Eq for E {}
impl PartialOrd for E {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for E {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0)
    }
}

/// Edge collapse of one texture's triangles while the quadric error stays <= `lim` (area x m2) and the texture moves by
/// less than `duv` repeats anywhere. Endpoint placement: surviving corners keep their exact position / UV.
pub fn merge(list: &[[V; 3]], lim: f64, duv: f32) -> Vec<[V; 3]> {
    let mut verts: Vec<V> = Vec::new();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut weld: HashMap<([i32; 3], [i32; 2], [i32; 3]), usize> = HashMap::new();
    for t in list {
        // same corner, same UV, same way the face looks (a corner of two walls stays two vertices: normals + light)
        let ids = t.map(|v| {
            let l = (v.n[0] * v.n[0] + v.n[1] * v.n[1] + v.n[2] * v.n[2]).sqrt().max(1e-6);
            let k = (v.p.map(|x| (x * 200.0).round() as i32), v.uv.map(|x| (x * 256.0).round() as i32), v.n.map(|x| (x / l * 2.0).round() as i32));
            *weld.entry(k).or_insert_with(|| {
                verts.push(v);
                verts.len() - 1
            })
        });
        if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
            tris.push(ids);
        }
    }
    let mut q: Vec<Q> = vec![[0.0; 10]; verts.len()];
    let mut vt: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    let addq = |a: &mut Q, b: &Q| (0..10).for_each(|i| a[i] += b[i]);
    let normal = |t: &[usize; 3], verts: &Vec<V>| {
        let p = t.map(|i| pos(&verts[i]));
        cross(sub(p[1], p[0]), sub(p[2], p[0]))
    };
    for (ti, t) in tris.iter().enumerate() {
        let n = normal(t, &verts);
        let l = dot(n, n).sqrt();
        if l > 1e-12 {
            let nn = n.map(|x| x / l);
            let pq = plane_q(nn, -dot(nn, pos(&verts[t[0]])), l * 0.5);
            t.iter().for_each(|&i| addq(&mut q[i], &pq));
        }
        for k in 0..3 {
            vt[t[k]].push(ti);
            let (a, b) = (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]));
            *edges.entry((a, b)).or_default() += 1;
        }
    }
    for t in &tris {
        let n = normal(t, &verts);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if edges[&(a.min(b), a.max(b))] != 1 {
                continue;
            }
            let e = sub(pos(&verts[b]), pos(&verts[a]));
            let m = cross(e, n);
            let l = dot(m, m).sqrt();
            if l < 1e-12 {
                continue;
            }
            let mn = m.map(|x| x / l);
            let pq = plane_q(mn, -dot(mn, pos(&verts[a])), dot(e, e).sqrt().max(0.2));
            addq(&mut q[a], &pq);
            addq(&mut q[b], &pq);
        }
    }
    let mut alive = vec![true; tris.len()];
    let mut ver = vec![0u32; verts.len()];
    let cost = |q: &Vec<Q>, verts: &Vec<V>, a: usize, b: usize| -> (f64, bool) {
        let mut s = q[a];
        (0..10).for_each(|i| s[i] += q[b][i]);
        let (ca, cb) = (eval(&s, pos(&verts[a])), eval(&s, pos(&verts[b])));
        if ca <= cb { (ca.max(0.0), true) } else { (cb.max(0.0), false) }
    };
    let mut heap = BinaryHeap::new();
    let mut ek: Vec<_> = edges.keys().copied().collect();
    ek.sort_unstable();
    for (a, b) in ek {
        heap.push(E(cost(&q, &verts, a, b).0, a, b, 0, 0));
    }
    while let Some(E(c, a, b, va, vb)) = heap.pop() {
        if c > lim {
            break;
        }
        if ver[a] != va || ver[b] != vb {
            continue;
        }
        let (_, keep_a) = cost(&q, &verts, a, b);
        let try_one = |keep: usize, gone: usize| -> bool {
            let (to, gp, guv) = (pos(&verts[keep]), pos(&verts[gone]), verts[gone].uv);
            let mut covered = false;
            for &ti in &vt[gone] {
                if !alive[ti] || tris[ti].contains(&keep) {
                    continue;
                }
                let t = tris[ti];
                let n0 = normal(&t, &verts);
                let p1 = t.map(|i| if i == gone { to } else { pos(&verts[i]) });
                let n1 = cross(sub(p1[1], p1[0]), sub(p1[2], p1[0]));
                let l1 = dot(n1, n1);
                if dot(n0, n1) <= 0.5 * dot(n0, n0).sqrt() * l1.sqrt() || l1.sqrt() < 1e-5 {
                    return false;
                }
                // the removed corner inside this triangle? then its UV there must be the same
                let w = |i: usize, j: usize| dot(cross(sub(p1[j], p1[i]), sub(gp, p1[i])), n1) / l1;
                let b = [w(1, 2), w(2, 0), w(0, 1)];
                if b.iter().all(|&x| x > -0.02) {
                    covered = true;
                    let uv = t.map(|i| if i == gone { verts[keep].uv } else { verts[i].uv });
                    for k in 0..2 {
                        let u = (0..3).map(|i| b[i] as f32 * uv[i][k]).sum::<f32>();
                        if (u - guv[k]).abs() > duv {
                            return false;
                        }
                    }
                }
            }
            covered || vt[gone].iter().all(|&ti| !alive[ti] || tris[ti].contains(&keep))
        };
        let (keep, gone) = if keep_a { (a, b) } else { (b, a) };
        let (keep, gone) = if try_one(keep, gone) {
            (keep, gone)
        } else if { let mut s = q[a]; (0..10).for_each(|i| s[i] += q[b][i]); eval(&s, pos(&verts[gone])) <= lim } && try_one(gone, keep) {
            (gone, keep)
        } else {
            continue;
        };
        // a lone triangle / strip end must not vanish with its last edge
        ver[a] += 1;
        ver[b] += 1;
        for ti in std::mem::take(&mut vt[gone]) {
            if !alive[ti] {
                continue;
            }
            if tris[ti].contains(&keep) {
                alive[ti] = false;
                continue;
            }
            for k in 0..3 {
                if tris[ti][k] == gone {
                    tris[ti][k] = keep;
                }
            }
            vt[keep].push(ti);
        }
        let qg = q[gone];
        addq(&mut q[keep], &qg);
        vt[keep].retain(|&ti| alive[ti]);
        let mut nb: Vec<usize> = vt[keep].iter().flat_map(|&ti| tris[ti]).filter(|&i| i != keep).collect();
        nb.sort_unstable();
        nb.dedup();
        for n in nb {
            let (x, y) = (keep.min(n), keep.max(n));
            heap.push(E(cost(&q, &verts, x, y).0, x, y, ver[x], ver[y]));
        }
    }
    tris.iter().zip(&alive).filter(|x| *x.1).map(|(t, _)| t.map(|i| verts[i])).collect()
}

pub struct Budget {
    pub tris: usize,
    pub tex: usize,
    pub tex_total: usize,
}

/// `first`: spots (x, z, radius, k) that get k x the triangles / textures (the first places the player sees).
pub fn refine(tris: Vec<WTri>, names: &[String], b: &Budget, first: &[[f32; 4]]) -> Vec<WTri> {
    let ok: Vec<bool> = names.iter().map(|n| !skip_name(n)).collect();
    let n_in = tris.len();
    let mut tris: Vec<WTri> = tris
        .into_iter()
        .filter(|t| {
            let n = cross(sub(pos(&t.v[1]), pos(&t.v[0])), sub(pos(&t.v[2]), pos(&t.v[0])));
            let l = dot(n, n).sqrt();
            ok[t.tex as usize] && l > 1e-5 && (n[1] / l).abs() < 0.85
        })
        .collect();
    let near = |x: f32, z: f32| first.iter().filter(|f| (x - f[0]).hypot(z - f[1]) < f[2]).map(|f| f[3]).fold(1.0f32, f32::max);
    let mut th = vec![0u64; names.len()];
    for t in &tris {
        th[t.tex as usize] += t.hits as u64 * if near(t.v[0].p[0], t.v[0].p[2]) > 1.0 { 50 } else { 1 };
    }
    let mut o: Vec<usize> = (0..names.len()).filter(|&i| th[i] > 0).collect();
    o.sort_by_key(|&i| (std::cmp::Reverse(th[i]), i));
    let mut keep = vec![false; names.len()];
    o.iter().take(b.tex_total).for_each(|&i| keep[i] = true);
    tris.retain(|t| keep[t.tex as usize]);
    let n_mat = tris.len();
    let mut tiles: BTreeMap<(i32, i32), BTreeMap<(u16, bool), Vec<WTri>>> = BTreeMap::new();
    for t in tris {
        let c = [0, 2].map(|k| (t.v[0].p[k] + t.v[1].p[k] + t.v[2].p[k]) / 3.0);
        tiles.entry(((c[1] / TILE).floor() as i32, (c[0] / TILE).floor() as i32)).or_default().entry((t.tex, t.alpha)).or_default().push(t);
    }
    let mut out = Vec::new();
    let (mut n_merged, mut lost, mut all_w) = (0usize, 0f64, 0f64);
    for (key, groups) in tiles {
        let total: u64 = groups.values().flatten().map(|t| t.hits as u64).sum();
        if total < 200 {
            continue;
        }
        let k = near((key.1 as f32 + 0.5) * TILE, (key.0 as f32 + 0.5) * TILE);
        let tri_max = (b.tris as f32 * k) as usize;
        let mut g: Vec<((u16, bool), u64, Vec<[V; 3]>)> = groups.into_iter().map(|(k, l)| (k, l.iter().map(|t| t.hits as u64).sum(), l.into_iter().map(|t| t.v).collect())).collect();
        g.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0));
        g.truncate((b.tex as f32 * k) as usize);
        g.retain(|x| x.1 * if k > 2.0 { 2000 } else { 100 } > total);
        let mut done: Vec<Vec<[V; 3]>> = Vec::new();
        for (i, (lim, duv)) in [(2e-4, 0.01), (2e-3, 0.02), (0.01, 0.04), (0.05, 0.08)].into_iter().enumerate() {
            done = if i == 0 { g.iter().map(|x| merge(&x.2, lim, duv)).collect() } else { done.iter().map(|x| merge(x, lim, duv)).collect() };
            if i == 0 {
                n_merged += done.iter().map(|x| x.len()).sum::<usize>();
            }
            if done.iter().map(|x| x.len()).sum::<usize>() <= tri_max {
                break;
            }
        }
        // what is seen most first: hits of the group spread over its area
        let mut list: Vec<(f64, WTri)> = Vec::new();
        for (x, d) in g.iter().zip(done) {
            let a: f32 = d.iter().map(area).sum();
            for v in d {
                let w = x.1 as f64 * (area(&v) / a.max(1e-6)) as f64;
                list.push((w, WTri { v, tex: x.0.0, alpha: x.0.1, hits: w.max(1.0) as u32 }));
            }
        }
        list.sort_by(|p, q| q.0.total_cmp(&p.0));
        all_w += list.iter().map(|x| x.0).sum::<f64>();
        lost += list.iter().skip(tri_max).map(|x| x.0).sum::<f64>();
        out.extend(list.into_iter().take(tri_max).map(|x| x.1));
    }
    println!("walls: budget: {n_in} seen -> {n_mat} building material -> {n_merged} after the flat merge -> {} (tile budget drops {:.1} % of what is seen)", out.len(), lost / all_w.max(1.0) * 100.0);
    out
}
