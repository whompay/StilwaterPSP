// SPDX-License-Identifier: Apache-2.0
//! `church.pak` (s10 church10): the Saints' church at the player start in FULL
//! detail (retail full chunk meshes + interior chunk), for the PSP to draw instead
//! of the `_al` church while the player is near. Same SWP1 format as props.pak.
//!
//! `psp-pack <packfiles> church [out.pak]`; env CHURCH_INSPECT=1 = also list the meshes
//! round the church, CHURCH_INTERIOR=1 = add the interior variant chunk (too big).

use sr_formats::vpp::PackSet;
use crate::pak::{BatchOut, CellOut, HeightMap, PakBuilder, TexOut, VertOut};
use crate::{V, light, lower, stem, texture};

/// Church interior, engine space (research: game -766, 3.5, 73; X mirrored).
pub const CHURCH: [f32; 2] = [766.0, 73.0];

fn inspect(packs: &PackSet) {
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| lower(&e.name)).filter(|n| n.contains("chunk02") || n.contains("church")).collect();
    names.sort();
    names.dedup();
    println!("chunk files: {names:?}");
    let pegs: Vec<String> = packs.by_extension("peg_xbox2").map(|(_, e)| lower(&e.name)).filter(|n| n.contains("chunk02") || n.contains("church")).collect();
    println!("pegs: {pegs:?}");
    for n in &names {
        let Ok(d) = packs.read(n) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { println!("{n}: parse failed"); continue };
        println!("== {n}: bounds {:?}..{:?} meshes {} instances {} objects {} textures {}", ch.bounds_min, ch.bounds_max, ch.meshes.len(), ch.instances.len(), ch.objects.len(), ch.textures.len());
        let near = |mn: [f32; 3], mx: [f32; 3], r: f32| mn[0] - r < CHURCH[0] && mx[0] + r > CHURCH[0] && mn[2] - r < CHURCH[1] && mx[2] + r > CHURCH[1];
        let mut tot = 0usize;
        for (mi, m) in ch.meshes.iter().enumerate() {
            if !near(m.bounds_min, m.bounds_max, 45.0) { continue; }
            let mut tris = 0;
            let mut tex: Vec<String> = Vec::new();
            for sm in &m.submeshes {
                if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_POSITION_ONLY) != 0 { continue; }
                tris += sm.index_count as usize / 3;
                let t = sm.texture.and_then(|i| ch.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
                tex.push(format!("{t}:{}{}", sm.index_count / 3, if sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0 { "a" } else { "" }));
            }
            if tris == 0 { continue; }
            tot += tris;
            let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
            let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str());
            let fl = ch.instances.get(m.instance).map_or(0, |i| i.flags);
            println!("  m{mi} inst {} fl {fl:x} obj {obj} min [{:.1} {:.1} {:.1}] max [{:.1} {:.1} {:.1}] diag {diag:.1} tris {tris} {}", m.instance, m.bounds_min[0], m.bounds_min[1], m.bounds_min[2], m.bounds_max[0], m.bounds_max[1], m.bounds_max[2], tex.join(" "));
        }
        println!("  near tris {tot}");
    }
}

/// Hide rectangle (engine x0, z0, x1, z1) round the church building (CHURCHSR1A_* meshes
/// of sr_chunk02: x 725.5-778.8, z 54.3-103.6). Everything of the church that is in it
/// moves from stilwater.pak / props.pak into church.pak:
/// * stilwater.pak (main.rs): triangles with their centroid inside and above HIDE_Y
///   (the street-level ground stays) go into records of their own;
/// * props.pak (props.rs): objects whose box lies inside go into cells of their own.
/// Both mark those records with a draw distance ending in .5 m ([`mark`]); the PSP
/// skips marked records while church.pak is drawn (src/church.rs).
pub const HIDE: [f32; 4] = [724.0, 53.0, 780.0, 104.5];
pub const HIDE_Y: f32 = -3.3;

/// stilwater.pak: is this (sub-divided) triangle centroid part of the church?
pub fn in_hide(x: f32, y: f32, z: f32) -> bool {
    y > HIDE_Y && x >= HIDE[0] && x < HIDE[2] && z >= HIDE[1] && z < HIDE[3]
}

/// props.pak: is this object (mesh box) part of the church?
pub fn box_in_hide(min: [f32; 3], max: [f32; 3]) -> bool {
    min[0] >= HIDE[0] && max[0] <= HIDE[2] && min[2] >= HIDE[1] && max[2] <= HIDE[3]
}

/// Marked draw distance of a church record: `far` (whole metres) + 0.5.
pub fn mark(far: f32) -> f32 {
    far.floor() + 0.5
}

/// Front door leaves + frame (coll10: removed from the collision so the player can walk
/// in; drawn open = left out). Object name prefixes, and the doorway box they must be in.
const DOOR_OBJECTS: [&str; 4] = ["udpname", "object10", "churchsr1a_frontdoor", "church_frntdoorframe"];
const DOORWAY: [f32; 4] = [732.5, 69.0, 737.0, 73.6];

fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// Culling cell size (m) of church.pak records.
const CELL: f32 = 64.0;
const UV_BUCKET: f32 = 16.0;

struct T {
    v: [V; 3],
    tex: u16,
    alpha: bool,
    /// 0 building (non-prop), 1 prop object, 2 interior variant chunk
    kind: u8,
}

/// Watertight vertex clustering: every vertex snaps to the average position of its
/// `grid` cell (normals / UVs kept), collapsed and duplicate triangles dropped.
fn cluster(tris: &[[V; 3]], grid: f32) -> Vec<[V; 3]> {
    if grid <= 0.0 {
        return tris.to_vec();
    }
    type K = (i32, i32, i32);
    let key = |p: [f32; 3]| -> K { ((p[0] / grid).floor() as i32, (p[1] / grid).floor() as i32, (p[2] / grid).floor() as i32) };
    let mut acc: std::collections::HashMap<K, ([f64; 3], f64)> = std::collections::HashMap::new();
    for t in tris {
        for v in t {
            let e = acc.entry(key(v.p)).or_insert(([0.0; 3], 0.0));
            for k in 0..3 {
                e.0[k] += v.p[k] as f64;
            }
            e.1 += 1.0;
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for t in tris {
        let k = t.map(|v| key(v.p));
        if k[0] == k[1] || k[1] == k[2] || k[0] == k[2] {
            continue;
        }
        let mut sk = k;
        sk.sort();
        let uvk = t.map(|v| ((v.uv[0] * 64.0) as i32, (v.uv[1] * 64.0) as i32));
        if !seen.insert((sk, uvk[0].min(uvk[1]).min(uvk[2]))) {
            continue;
        }
        out.push([0, 1, 2].map(|i| {
            let (s, n) = acc[&k[i]];
            V { p: [(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32], n: t[i].n, uv: t[i].uv }
        }));
    }
    out
}

/// Quadric edge-collapse simplification (Garland-Heckbert, endpoint placement so UVs
/// stay exact) of several groups at once to `target` triangles in total, cheapest
/// collapses first. Vertices are welded by (group, position, UV); open edges (group
/// borders, UV seams, the hide-rect cut) get a strong boundary quadric, so pieces stay
/// joined. Collapses that flip a triangle are refused.
pub(crate) fn qem(groups: &[&Vec<[V; 3]>], target: usize) -> Vec<Vec<[V; 3]>> {
    qem_ex(groups, target, 0.2, |l2| l2 * 50.0, |_| 1.0)
}

/// s35 build35: `cos` = most a triangle may turn (0.2 = 78 degrees: arches fell across their doors and windows), `edge` = weight
/// of an open edge by its squared length, `weight` = how much a place counts (what the player stands in front of).
pub(crate) fn qem_ex(groups: &[&Vec<[V; 3]>], target: usize, cos: f64, edge: impl Fn(f64) -> f64, weight: impl Fn([f64; 3]) -> f64) -> Vec<Vec<[V; 3]>> {
    use std::cmp::Ordering;
    use std::collections::{BinaryHeap, HashMap};
    type Q = [f64; 10];
    fn plane_q(n: [f64; 3], d: f64, w: f64) -> Q {
        let [a, b, c] = n;
        [a * a * w, a * b * w, a * c * w, a * d * w, b * b * w, b * c * w, b * d * w, c * c * w, c * d * w, d * d * w]
    }
    fn add(q: &mut Q, r: &Q) {
        for i in 0..10 {
            q[i] += r[i];
        }
    }
    fn eval(q: &Q, p: [f64; 3]) -> f64 {
        let [x, y, z] = p;
        q[0] * x * x + 2.0 * q[1] * x * y + 2.0 * q[2] * x * z + 2.0 * q[3] * x + q[4] * y * y + 2.0 * q[5] * y * z + 2.0 * q[6] * y + q[7] * z * z + 2.0 * q[8] * z + q[9]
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
    #[derive(PartialEq)]
    struct E(f64, usize, usize, u32, u32);
    impl Eq for E {}
    impl PartialOrd for E {
        fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for E {
        fn cmp(&self, o: &Self) -> Ordering {
            o.0.total_cmp(&self.0).then((o.1, o.2).cmp(&(self.1, self.2)))
        }
    }
    let mut verts: Vec<V> = Vec::new();
    let mut vgroup: Vec<usize> = Vec::new();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut tgroup: Vec<usize> = Vec::new();
    let mut weld: HashMap<(usize, [u32; 5]), usize> = HashMap::new();
    for (g, list) in groups.iter().enumerate() {
        for t in list.iter() {
            let ids = t.map(|v| {
                let k = (g, [v.p[0].to_bits(), v.p[1].to_bits(), v.p[2].to_bits(), v.uv[0].to_bits(), v.uv[1].to_bits()]);
                *weld.entry(k).or_insert_with(|| {
                    verts.push(v);
                    vgroup.push(g);
                    verts.len() - 1
                })
            });
            if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
                tris.push(ids);
                tgroup.push(g);
            }
        }
    }
    let pos = |v: &V| [v.p[0] as f64, v.p[1] as f64, v.p[2] as f64];
    let mut q: Vec<Q> = vec![[0.0; 10]; verts.len()];
    let mut vt: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        let p = t.map(|i| pos(&verts[i]));
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = dot(n, n).sqrt();
        if l > 1e-12 {
            let nn = [n[0] / l, n[1] / l, n[2] / l];
            let pq = plane_q(nn, -dot(nn, p[0]), l * 0.5 * weight(p[0]));
            for &i in t {
                add(&mut q[i], &pq);
            }
        }
        for k in 0..3 {
            vt[t[k]].push(ti);
            let (a, b) = (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]));
            *edges.entry((a, b)).or_default() += 1;
        }
    }
    // open edges: a plane through the edge, perpendicular to its triangle, heavy weight
    for (ti, t) in tris.iter().enumerate() {
        let _ = ti;
        let p = t.map(|i| pos(&verts[i]));
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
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
            let mn = [m[0] / l, m[1] / l, m[2] / l];
            let el = dot(e, e);
            let pq = plane_q(mn, -dot(mn, pos(&verts[a])), edge(el) * weight(p[k]));
            add(&mut q[a], &pq);
            add(&mut q[b], &pq);
        }
    }
    let mut alive_t = vec![true; tris.len()];
    let mut ver = vec![0u32; verts.len()];
    let mut heap = BinaryHeap::new();
    let cost = |q: &Vec<Q>, verts: &Vec<V>, a: usize, b: usize| -> (f64, bool) {
        let mut s = q[a];
        add(&mut s, &q[b]);
        let ca = eval(&s, pos(&verts[a]));
        let cb = eval(&s, pos(&verts[b]));
        // true = keep a (b moves onto a)
        if ca <= cb { (ca.max(0.0), true) } else { (cb.max(0.0), false) }
    };
    let mut ek: Vec<(usize, usize)> = edges.keys().copied().collect(); // s35 build35: the same result every run
    ek.sort_unstable();
    for (a, b) in ek {
        let (c, _) = cost(&q, &verts, a, b);
        heap.push(E(c, a, b, 0, 0));
    }
    let mut live = tris.len();
    while live > target {
        let Some(E(_, a, b, va, vb)) = heap.pop() else { break };
        if ver[a] != va || ver[b] != vb {
            continue;
        }
        let (_, keep_a) = cost(&q, &verts, a, b);
        let (keep, gone) = if keep_a { (a, b) } else { (b, a) };
        let to = pos(&verts[keep]);
        // refuse collapses that flip or squash a surviving triangle
        let mut ok = true;
        for &ti in &vt[gone] {
            if !alive_t[ti] || tris[ti].contains(&keep) {
                continue;
            }
            let t = tris[ti];
            let p0 = t.map(|i| pos(&verts[i]));
            let p1 = t.map(|i| if i == gone { to } else { pos(&verts[i]) });
            let n0 = cross(sub(p0[1], p0[0]), sub(p0[2], p0[0]));
            let n1 = cross(sub(p1[1], p1[0]), sub(p1[2], p1[0]));
            if dot(n0, n1) <= cos * dot(n0, n0).sqrt() * dot(n1, n1).sqrt() {
                ok = false;
                break;
            }
        }
        ver[a] += 1;
        ver[b] += 1;
        if !ok {
            continue;
        }
        let moved: Vec<usize> = vt[gone].clone();
        for ti in moved {
            if !alive_t[ti] {
                continue;
            }
            if tris[ti].contains(&keep) {
                alive_t[ti] = false;
                live -= 1;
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
        add(&mut q[keep], &qg);
        vt[gone].clear();
        vt[keep].retain(|&ti| alive_t[ti]);
        let mut nb: Vec<usize> = vt[keep].iter().flat_map(|&ti| tris[ti]).filter(|&i| i != keep).collect();
        nb.sort_unstable();
        nb.dedup();
        for n in nb {
            let (x, y) = (keep.min(n), keep.max(n));
            let (c, _) = cost(&q, &verts, x, y);
            heap.push(E(c, x, y, ver[x], ver[y]));
        }
    }
    let mut out: Vec<Vec<[V; 3]>> = vec![Vec::new(); groups.len()];
    for (ti, t) in tris.iter().enumerate() {
        if alive_t[ti] {
            out[tgroup[ti]].push(t.map(|i| verts[i]));
        }
    }
    let _ = vgroup;
    out
}

pub(crate) fn centroid(t: &[V; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| (t[0].p[k] + t[1].p[k] + t[2].p[k]) / 3.0)
}

pub(crate) fn area(t: &[V; 3]) -> f32 {
    let (a, b, c) = (t[0].p, t[1].p, t[2].p);
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

pub(crate) fn is_wall(t: &[V; 3]) -> bool {
    let a = area(t).max(1e-9);
    let (p, q, r) = (t[0].p, t[1].p, t[2].p);
    let u = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let w = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
    let ny = u[2] * w[0] - u[0] * w[2];
    (ny / (2.0 * a)).abs() < 0.6
}

pub fn build(packs: &PackSet, out_path: &str) {
    if std::env::var("CHURCH_INSPECT").is_ok() {
        inspect(packs);
    }
    let read = |n: &str| packs.read(&lower(n)).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    // exterior full chunks touching the hide rect (+ margin)
    let mut bases: Vec<String> = Vec::new();
    for c in city.exterior_chunks() {
        // ChunkDesc bounds are raw game space (x not mirrored): engine x = -game x
        if c.min.x - 5.0 < -HIDE[0] && c.max.x + 5.0 > -HIDE[2] && c.min.z - 5.0 < HIDE[3] && c.max.z + 5.0 > HIDE[1] {
            bases.push(lower(&c.name));
        }
    }
    bases.sort();
    bases.dedup();
    println!("church: exterior chunks over the rect: {bases:?}");
    // the same ground map props.rs uses for is_prop (the whole city: ground_under must match)
    let all: Vec<String> = city.exterior_chunks().map(|c| lower(&c.name)).collect();
    let (_, low, _) = crate::ground_maps(packs, &all, [-3000.0, -3000.0], [3000.0, 3000.0]);
    let max_edge = env_f("CHURCH_EDGE", 8.0);
    // triangle budgets (PSP-1000 GE ~450k tris/s at ~15 fps: README s6)
    let budget_b = env_f("CHURCH_TRIS", 6000.0) as usize;
    let budget_p = env_f("CHURCH_PROP_TRIS", 1500.0) as usize;
    // (object, texture, alpha, kind, pieces) / (object, texture, alpha, size, triangles)
    let mut groups: Vec<(String, u16, bool, u8, Vec<[V; 3]>)> = Vec::new();
    let mut prop_groups: Vec<(String, u16, bool, f32, Vec<[V; 3]>)> = Vec::new();
    let mut tex_names: Vec<String> = Vec::new();
    let mut tex_pegs: Vec<Vec<String>> = Vec::new();
    let mut tex_index: std::collections::HashMap<String, u16> = std::collections::HashMap::new();
    let mut tris: Vec<T> = Vec::new();
    let mut per_obj: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
    let (mut n_door, mut n_props_src) = (0usize, 0usize);
    let mut files: Vec<(String, bool)> = bases.iter().map(|b| (b.clone(), false)).collect();
    // the interior variant chunk sr_chunk02_church (Saints HQ rooms, 88k triangles) is far
    // over the PSP budget: only with CHURCH_INTERIOR=1 (sr_chunk02 has the free-roam interior)
    if std::env::var("CHURCH_INTERIOR").is_ok() {
        files.push(("sr_chunk02_church".to_owned(), true));
    }
    for (base, interior) in &files {
        let Some(d) = read(&format!("{base}.bbchunk_xbox2")) else { println!("church: missing {base}"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { println!("church: {base} parse failed"); continue };
        let pegs = vec![format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()];
        let before = tris.len();
        for m in &ch.meshes {
            if m.uvs.len() != m.positions.len() {
                continue;
            }
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or(String::from("-"), |o| lower(&o.name));
            let mc = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            if DOOR_OBJECTS.iter().any(|d| obj.starts_with(d)) && mc[0] >= DOORWAY[0] && mc[0] <= DOORWAY[2] && mc[1] >= DOORWAY[1] && mc[1] <= DOORWAY[3] {
                println!("church: front door piece left out (drawn open): {obj} box {:?}..{:?}", m.bounds_min, m.bounds_max);
                n_door += 1;
                continue;
            }
            let ground = crate::ground_under(&low, m.bounds_min, m.bounds_max);
            // props.rs object test (it keeps every mesh passing this; per submesh is_prop)
            let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
            let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            let prop_obj = !interior && e[1] >= 0.25 && diag < 60.0 && box_in_hide(m.bounds_min, m.bounds_max);
            let size = diag.min(e[1] * 3.0).max(0.25);
            for sm in &m.submeshes {
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                if sm.flags & skip != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let name = lower(&ch.textures[ti]);
                let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                let src: Vec<[V; 3]> = idx
                    .chunks_exact(3)
                    .map(|t| [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] }))
                    .filter(|t: &[V; 3]| t.iter().all(|v| v.p.iter().chain(v.uv.iter()).all(|x| x.is_finite())))
                    .collect();
                let is_prop = !interior && crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name);
                let mut tex_of = |tex_names: &mut Vec<String>, tex_pegs: &mut Vec<Vec<String>>| {
                    *tex_index.entry(name.clone()).or_insert_with(|| {
                        tex_names.push(name.clone());
                        tex_pegs.push(pegs.clone());
                        (tex_names.len() - 1) as u16
                    })
                };
                if is_prop {
                    // props.pak draws it unless the object lies inside the rect
                    if !prop_obj {
                        continue;
                    }
                    n_props_src += src.len();
                    let tex = tex_of(&mut tex_names, &mut tex_pegs);
                    per_obj.entry(format!("P {obj}")).or_default().0 += src.len();
                    prop_groups.push((format!("P {obj}"), tex, alpha, size, src));
                    continue;
                }
                if ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| name.starts_with(p)) {
                    continue;
                }
                let mut tex = None;
                let mut kept: Vec<[V; 3]> = Vec::new();
                for tv in src {
                    // same pieces as main.rs's fine records (8 m ground, 16 m walls)
                    let mut a = Vec::new();
                    crate::subdivide(tv, &mut a, 0, if is_wall(&tv) { 16.0 } else { 8.0 });
                    for p in a {
                        let c = centroid(&p);
                        if !*interior && !in_hide(c[0], c[1], c[2]) {
                            continue;
                        }
                        let _ = *tex.get_or_insert_with(|| tex_of(&mut tex_names, &mut tex_pegs));
                        kept.push(p);
                    }
                }
                if let Some(tex) = tex {
                    per_obj.entry(obj.clone()).or_default().0 += kept.len();
                    groups.push((obj.clone(), tex, alpha, if *interior { 2 } else { 0 }, kept));
                }
            }
        }
        let _ = before;
        println!("church: {base}{}: {} groups", if *interior { " (interior)" } else { "" }, groups.len() + prop_groups.len());
    }
    // ---- simplify to the budgets (quadric edge collapse over all groups at once) ----
    let in_b: usize = groups.iter().map(|x| x.4.len()).sum();
    let in_p: usize = prop_groups.iter().map(|x| x.4.len()).sum();
    // s35 build35: arches, doors and windows at the height the player sees keep their shape; roof and spires give way first
    let (cos, ek) = (env_f("CHURCH_COS", 0.85) as f64, env_f("CHURCH_EDGE", 1.0) as f64);
    let w = |p: [f64; 3]| if p[1] < 4.0 { 4.0 } else if p[1] < 9.0 { 2.0 } else { 1.2 };
    let edge = |l2: f64| if ek > 0.0 { 50.0 * ek * l2.max(l2.sqrt()) } else { l2 * 50.0 };
    // ivy and gratings (alpha) fall apart under the strict rule: simplified on their own, as before
    let n_a: usize = groups.iter().filter(|x| x.2).map(|x| x.4.len()).sum();
    let budget_a = (n_a * budget_b / in_b.max(1)).max(n_a.min(400));
    let mut sb: Vec<Vec<[V; 3]>> = vec![Vec::new(); groups.len()];
    for (al, s) in [(false, qem_ex(&groups.iter().filter(|x| !x.2).map(|x| &x.4).collect::<Vec<_>>(), budget_b - budget_a, cos, edge, w)), (true, qem_ex(&groups.iter().filter(|x| x.2).map(|x| &x.4).collect::<Vec<_>>(), budget_a, 0.2, |l2| l2 * 50.0, |_| 1.0))] {
        for (i, v) in groups.iter().enumerate().filter(|(_, x)| x.2 == al).map(|(i, _)| i).collect::<Vec<_>>().into_iter().zip(s) {
            sb[i] = v;
        }
    }
    println!("church: ivy / gratings {n_a} -> {budget_a} tris");
    let sp = qem_ex(&prop_groups.iter().map(|x| &x.4).collect::<Vec<_>>(), budget_p, 0.2, |l2| l2 * 50.0, |_| 1.0); // furniture, ivy, boards: as before
    println!("church: building {in_b} -> {} tris, props {in_p} -> {} tris (quadric collapse)", sb.iter().map(|x| x.len()).sum::<usize>(), sp.iter().map(|x| x.len()).sum::<usize>());
    let _ = cluster;
    for ((obj, tex, alpha, kind, _), s) in groups.iter().zip(&sb) {
        for &t in s {
            let mut b = Vec::new();
            crate::subdivide(t, &mut b, 0, if is_wall(&t) { max_edge.max(16.0) } else { max_edge });
            if is_wall(&t) {
                b = crate::split_tall_all(b); // s20 wall20: GE guard band (main.rs WALL_DY)
            }
            per_obj.get_mut(obj).unwrap().1 += b.len();
            tris.extend(b.into_iter().map(|v| T { v, tex: *tex, alpha: *alpha, kind: *kind }));
        }
    }
    for ((obj, tex, alpha, _, _), s) in prop_groups.iter().zip(&sp) {
        for &t in s {
            let mut b = Vec::new();
            crate::subdivide(t, &mut b, 0, if is_wall(&t) { max_edge.max(16.0) } else { max_edge });
            if is_wall(&t) {
                b = crate::split_tall_all(b); // s20 wall20: GE guard band (main.rs WALL_DY)
            }
            per_obj.get_mut(obj).unwrap().1 += b.len();
            tris.extend(b.into_iter().map(|v| T { v, tex: *tex, alpha: *alpha, kind: 1 }));
        }
    }
    let mut po: Vec<_> = per_obj.iter().collect();
    po.sort_by_key(|x| std::cmp::Reverse(x.1.1));
    for (k, (a, b)) in po.iter().take(70) {
        println!("  obj {k:<40} src {a:>5} -> {b:>5}");
    }
    let n_b = tris.iter().filter(|t| t.kind == 0).count();
    let n_p = tris.iter().filter(|t| t.kind == 1).count();
    println!("church: {} tris ({n_b} building, {n_p} props from {n_props_src}, {} interior), {} textures, {n_door} door pieces out", tris.len(), tris.len() - n_b - n_p, tex_names.len());
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in &tris {
        for v in &t.v {
            for k in 0..3 {
                lo[k] = lo[k].min(v.p[k]);
                hi[k] = hi[k].max(v.p[k]);
            }
        }
    }
    println!("church: bounds {lo:?} .. {hi:?}");
    // ---- textures: size by the area they cover, within a byte budget ----
    let mut use_area = vec![0f32; tex_names.len()];
    let mut use_tris = vec![0usize; tex_names.len()];
    for t in &tris {
        use_area[t.tex as usize] += area(&t.v);
        use_tris[t.tex as usize] += 1;
    }
    // the most-used textures (by area) as 8-bit CLUT (128 px over 1000 m2, else 64 px),
    // the rest 16 colours (GE T4, 64 B CLUT): 64 px from 20 m2, else 32 px
    let n_t8 = env_f("CHURCH_T8", 4.0) as usize;
    let mut order: Vec<usize> = (0..tex_names.len()).collect();
    order.sort_by(|a, b| use_area[*b].total_cmp(&use_area[*a]));
    let mut t8 = vec![false; tex_names.len()];
    let mut size = vec![32usize; tex_names.len()];
    for (rank, &i) in order.iter().enumerate() {
        t8[i] = rank < n_t8;
        size[i] = if t8[i] { if use_area[i] >= 1000.0 { 128 } else { 64 } } else if use_area[i] >= 20.0 { 64 } else { 32 };
    }
    let mut peg_cache: std::collections::HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = std::collections::HashMap::new();
    let mut out = PakBuilder::default();
    let mut missing = 0;
    for (i, name) in tex_names.iter().enumerate() {
        let mut found = None;
        for p in &tex_pegs[i] {
            let entry = peg_cache.entry(p.clone()).or_insert_with(|| {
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
        let (t, cut) = match found {
            Some(d) => {
                let c = d.has_cutout;
                (if t8[i] { texture::convert(d.width, d.height, &d.rgba, size[i]) } else { texture::convert4(d.width, d.height, &d.rgba, size[i]) }, c)
            }
            None => {
                missing += 1;
                println!("  church texture missing: {name}");
                (texture::convert(4, 4, &[150u8, 150, 150, 255].repeat(16), 16), false)
            }
        };
        println!("  tex {i:>3} {name:<36} {}x{}{} area {:>7.0} m2 tris {:>5}{}", t.w, t.h, if t.bpp4 { " T4" } else { " T8" }, use_area[i], use_tris[i], if cut || t.alpha { " alpha" } else { "" });
        out.textures.push(TexOut { alpha: cut || t.alpha, tex: t });
    }
    let tex_bytes: usize = out.textures.iter().map(|t| t.tex.levels.iter().map(|l| l.len()).sum::<usize>() + t.tex.clut.len() * 4).sum();
    println!("church textures: {} (missing {missing}), {} KiB", out.textures.len(), tex_bytes / 1024);

    // ---- cells: CELL m grid (exterior and interior apart), batches by texture + uv bucket ----
    let mut cells: std::collections::BTreeMap<(u8, i32, i32), Vec<usize>> = std::collections::BTreeMap::new();
    for (i, t) in tris.iter().enumerate() {
        let c = centroid(&t.v);
        cells.entry((t.kind, (c[0] / CELL).floor() as i32, (c[2] / CELL).floor() as i32)).or_default().push(i);
    }
    let mut total = 0usize;
    for (key, list) in &cells {
        let mut groups: std::collections::BTreeMap<(u16, bool, i32, i32), Vec<usize>> = std::collections::BTreeMap::new();
        // s16 gfx16: one batch per (texture, alpha) when its UVs span <= 64 repeats (fewer GE draws)
        let mut uv_box: std::collections::HashMap<(u16, bool), [f32; 4]> = std::collections::HashMap::new();
        for &ti in list {
            let t = &tris[ti];
            let e = uv_box.entry((t.tex, t.alpha)).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
            for v in &t.v {
                *e = [e[0].min(v.uv[0]), e[1].min(v.uv[1]), e[2].max(v.uv[0]), e[3].max(v.uv[1])];
            }
        }
        let merge = std::env::var("PSP_GFX16").map_or(true, |v| v != "0");
        for &ti in list {
            let t = &tris[ti];
            if merge && uv_box.get(&(t.tex, t.alpha)).is_some_and(|e| (e[2] - e[0].floor()).max(e[3] - e[1].floor()) <= 64.0) {
                groups.entry((t.tex, t.alpha, i32::MIN, i32::MIN)).or_default().push(ti);
                continue;
            }
            let mu = t.v.iter().map(|v| v.uv[0]).fold(f32::MAX, f32::min);
            let mv = t.v.iter().map(|v| v.uv[1]).fold(f32::MAX, f32::min);
            groups.entry((t.tex, t.alpha, (mu / UV_BUCKET).floor() as i32, (mv / UV_BUCKET).floor() as i32)).or_default().push(ti);
        }
        // group (src/church.rs): 1 building, 2 props (only drawn when props.pak hides its
        // church cells), 3 interior variant
        let mut cell = CellOut { far: 0.0, near: 0.0, group: key.0 as u32 + 1, ..CellOut::default() };
        for ((tex, alpha, bu, bv), g) in groups {
            let (u0, v0) = if bu == i32::MIN { let e = uv_box[&(tex, alpha)]; (e[0].floor(), e[1].floor()) } else { (bu as f32 * UV_BUCKET, bv as f32 * UV_BUCKET) }; // s16 gfx16
            let mut ext: f32 = 1.0;
            for &ti in &g {
                for v in &tris[ti].v {
                    ext = ext.max(v.uv[0] - u0).max(v.uv[1] - v0);
                }
            }
            let scale = ext.max(1.0).log2().ceil().exp2();
            let mut batch = BatchOut { tex, alpha: alpha || out.textures[tex as usize].alpha, uv_scale: scale, tris: Vec::new() };
            for &ti in &g {
                let t = &tris[ti];
                batch.tris.push(t.v.map(|v| VertOut {
                    p: v.p,
                    uv: [((v.uv[0] - u0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16, ((v.uv[1] - v0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16],
                    light: if t.kind == 2 { 0.62 + 0.2 * light(v.n) } else { light(v.n) },
                }));
            }
            total += batch.tris.len();
            cell.batches.push(batch);
        }
        out.cells.push(cell);
    }
    let batches: usize = out.cells.iter().map(|c| c.batches.len()).sum();
    println!("church cells: {} ({} batches, {} tris)", out.cells.len(), batches, total);
    let hm = HeightMap::new([0.0, 0.0], [1.0, 1.0]);
    // spawn field = hide rect centre (info only)
    let mut bytes = out.write([(HIDE[0] + HIDE[2]) * 0.5, 0.0, (HIDE[1] + HIDE[3]) * 0.5], -6.02, &hm);
    // every texture level resident: res_end (+52) = geo_start (+60)
    let geo = u32::from_le_bytes(bytes[60..64].try_into().unwrap());
    bytes[52..56].copy_from_slice(&geo.to_le_bytes());
    std::fs::write(out_path, &bytes).expect("write church.pak");
    println!("wrote {out_path} ({} KiB: textures+geometry {} KiB)", bytes.len() / 1024, geo / 1024);
}
