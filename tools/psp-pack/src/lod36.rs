// SPDX-License-Identifier: Apache-2.0
//! s36 perf36: `psp-pack <packs> lod36 <dir with the body paks> <out lod.pak>`: fewer triangles for skinned bodies (the dearest
//! triangles on the real PSP), by leaving vertices out: no new ones, only lighter index lists for the vertices of the pak.
//! lod.pak: "SWL1", u32 n; n x 64 bytes: name[32], u32 offset, size, vertices, indices, draws, levels, 0, 0. An entry (16 byte
//! aligned): levels x u32 error (micrometres); levels x draws x [u32 first index (u16 units from the entry's index part), u16
//! strips, u16 strip indices, u16 single indices, u16 triangles]; padding to 16; indices per draw as in the PSP's skin35.rs:
//! strips, single triangles, strip lengths. The body paks stay as they are; no lod.pak = the full bodies.
//! A corner position U is moved onto a neighbour V when every plane that met in U (and in the corners merged into it before)
//! passes within `e` metres of V, the texture, the skinning weights and the shading normals hold, and nothing folds over.
//! Copies of a position (texture seams, bone batches, clothes) only move together, each along an edge of its own batch,
//! so nothing opens.
use glam::{Vec2, Vec3};
use std::collections::{BinaryHeap, HashMap};

pub struct Vert {
    pub pos: Vec3,
    pub uv: Vec2,
    pub n: Vec3,
    /// (bone, weight 0..1)
    pub w: Vec<(u8, f32)>,
}
#[derive(Clone, Copy)]
pub struct Tri {
    pub draw: u16,
    pub v: [u32; 3],
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// metres
    pub e: f32,
    /// texture may slide this far on the surface (m)
    pub uv: f32,
    /// cos of the biggest angle between the shading normals of U and V
    pub cos: f32,
    /// skinning weights that may differ (0..2)
    pub w: f32,
    /// cos a triangle may turn by; thinnest triangle (height / length)
    pub fold: f32,
    pub thin: f32,
}

fn normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    (b - a).cross(c - a)
}
fn wdiff(a: &[(u8, f32)], b: &[(u8, f32)]) -> f32 {
    let mut d = 0.0;
    for (k, w) in a {
        d += (w - b.iter().filter(|x| x.0 == *k).map(|x| x.1).sum::<f32>()).abs();
    }
    d + b.iter().filter(|x| !a.iter().any(|y| y.0 == x.0)).map(|x| x.1).sum::<f32>()
}

pub fn reduce(verts: &[Vert], tris: &[Tri], lim: Limits) -> Vec<Tri> {
    // position classes
    let mut ids: HashMap<[i32; 3], u32> = HashMap::new();
    let class: Vec<u32> = verts.iter().map(|v| { let k = (v.pos * 20000.0).round(); let n = ids.len() as u32; *ids.entry([k.x as i32, k.y as i32, k.z as i32]).or_insert(n) }).collect();
    let nc = ids.len();
    let mut cpos = vec![Vec3::ZERO; nc];
    for (v, c) in verts.iter().zip(&class) {
        cpos[*c as usize] = v.pos;
    }
    let mut t: Vec<Tri> = tris.iter().copied().filter(|t| { let c = t.v.map(|v| class[v as usize]); c[0] != c[1] && c[1] != c[2] && c[0] != c[2] }).collect();
    let mut alive = vec![true; t.len()];
    let mut inc: Vec<Vec<u32>> = vec![Vec::new(); nc];
    let mut planes: Vec<Vec<(Vec3, f32)>> = vec![Vec::new(); nc];
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    for (i, x) in t.iter().enumerate() {
        let c = x.v.map(|v| class[v as usize]);
        for k in 0..3 {
            inc[c[k] as usize].push(i as u32);
            *edges.entry((c[k], c[(k + 1) % 3])).or_default() += 1;
        }
        let n = normal(cpos[c[0] as usize], cpos[c[1] as usize], cpos[c[2] as usize]).normalize_or_zero();
        if n != Vec3::ZERO {
            for k in c {
                planes[k as usize].push((n, n.dot(cpos[k as usize])));
            }
        }
    }
    // open edges: a plane standing on them keeps their line
    let mut border = vec![false; nc];
    for x in &t {
        let c = x.v.map(|v| class[v as usize]);
        let n = normal(cpos[c[0] as usize], cpos[c[1] as usize], cpos[c[2] as usize]).normalize_or_zero();
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if !edges.contains_key(&(b, a)) {
                border[a as usize] = true;
                border[b as usize] = true;
                let p = (cpos[b as usize] - cpos[a as usize]).cross(n).normalize_or_zero();
                if p != Vec3::ZERO {
                    planes[a as usize].push((p, p.dot(cpos[a as usize])));
                    planes[b as usize].push((p, p.dot(cpos[b as usize])));
                }
            }
        }
    }
    let mut stamp = vec![0u32; nc];
    // cost (as a share of the limits) of U -> V with the vertex replacements, None = not allowed
    let cost = |u: u32, v: u32, t: &[Tri], alive: &[bool], inc: &[Vec<u32>], planes: &[Vec<(Vec3, f32)>]| -> Option<(f32, Vec<(u32, u32)>)> {
        let pv = cpos[v as usize];
        let mut e = 0.0f32;
        for (n, d) in &planes[u as usize] {
            e = e.max((n.dot(pv) - d).abs() / lim.e);
            if e > 1.0 {
                return None;
            }
        }
        // the copy of V every copy of U goes to: joined by an edge in the same batch
        let mut map: Vec<(u32, u32)> = Vec::new();
        let mut open = Vec::new();
        for &i in &inc[u as usize] {
            if !alive[i as usize] { continue; }
            let x = &t[i as usize];
            let a = *x.v.iter().find(|&&q| class[q as usize] == u)?;
            match x.v.iter().find(|&&q| class[q as usize] == v) {
                Some(&b) => {
                    if let Some(m) = map.iter().find(|m| m.0 == a) {
                        if m.1 != b { return None; }
                    } else {
                        map.push((a, b));
                    }
                }
                None => open.push((i, a)),
            }
        }
        if map.is_empty() { return None; }
        for (a, b) in &map {
            let (p, q) = (&verts[*a as usize], &verts[*b as usize]);
            if p.n.dot(q.n) < lim.cos { return None; }
        }
        // per copy: does some new triangle cover U's place, with nearly its texture place and weights?
        let mut fit: Vec<(u32, f32)> = Vec::new();
        for (i, a) in open {
            let b = map.iter().find(|m| m.0 == a)?.1;
            let x = &t[i as usize];
            let old = x.v.map(|q| verts[q as usize].pos);
            let new = x.v.map(|q| if q == a { b } else { q });
            let np = new.map(|q| verts[q as usize].pos);
            let (n0, n1) = (normal(old[0], old[1], old[2]), normal(np[0], np[1], np[2]));
            let (l0, l1) = (n0.length(), n1.length());
            if l1 < 1e-9 || n0.dot(n1) < lim.fold * l0 * l1 { return None; }
            // no needles
            let long = (0..3).map(|k| (np[k] - np[(k + 1) % 3]).length_squared()).fold(0.0, f32::max);
            if l1 / long < lim.thin { return None; }
            // place of U in the new triangle
            let pu = verts[a as usize].pos;
            let nn = n1 / (l1 * l1);
            let bc = [normal(pu, np[1], np[2]).dot(nn), normal(np[0], pu, np[2]).dot(nn), normal(np[0], np[1], pu).dot(nn)];
            let out = -bc.iter().copied().fold(0.0f32, f32::min);
            let uv = (0..3).map(|k| verts[new[k] as usize].uv * bc[k]).fold(Vec2::ZERO, |s, x| s + x);
            let o = x.v.map(|q| verts[q as usize].uv);
            let ua = ((o[1] - o[0]).perp_dot(o[2] - o[0])).abs();
            let per_m = (ua / l0.max(1e-12)).sqrt().max(1e-4);
            let duv = (uv - verts[a as usize].uv).length() / per_m;
            let mut ww: Vec<(u8, f32)> = Vec::new();
            for k in 0..3 {
                for (bn, w) in &verts[new[k] as usize].w {
                    let w = w * bc[k];
                    match ww.iter_mut().find(|x| x.0 == *bn) { Some(x) => x.1 += w, None => ww.push((*bn, w)) }
                }
            }
            let f = (duv / lim.uv).max(wdiff(&verts[a as usize].w, &ww) / lim.w) + out * 4.0;
            match fit.iter_mut().find(|x| x.0 == a) { Some(x) => x.1 = x.1.min(f), None => fit.push((a, f)) }
        }
        for (_, f) in fit {
            e = e.max(f);
            if e > 1.0 { return None; }
        }
        Some((e, map))
    };
    let mut heap: BinaryHeap<std::cmp::Reverse<(u32, u32, u32, u32, u32)>> = BinaryHeap::new();
    let ring = |u: u32, t: &[Tri], alive: &[bool], inc: &[Vec<u32>]| -> Vec<u32> {
        let mut r: Vec<u32> = inc[u as usize].iter().filter(|&&i| alive[i as usize]).flat_map(|&i| t[i as usize].v.map(|q| class[q as usize])).filter(|&c| c != u).collect();
        r.sort_unstable();
        r.dedup();
        r
    };
    let mut add = |u: u32, stamp: &[u32], heap: &mut BinaryHeap<_>, t: &[Tri], alive: &[bool], inc: &[Vec<u32>], planes: &[Vec<(Vec3, f32)>]| {
        let mut best: Option<(f32, u32)> = None;
        for v in ring(u, t, alive, inc) {
            if border[u as usize] && !border[v as usize] { continue; }
            if let Some((c, _)) = cost(u, v, t, alive, inc, planes) {
                // short edges first among equals
                let c = c + (cpos[u as usize] - cpos[v as usize]).length() * 0.05;
                if best.is_none_or(|b| c < b.0) { best = Some((c, v)); }
            }
        }
        if let Some((c, v)) = best {
            heap.push(std::cmp::Reverse(((c * 1.0e6) as u32, u, v, stamp[u as usize], stamp[v as usize])));
        }
    };
    for u in 0..nc as u32 {
        add(u, &stamp, &mut heap, &t, &alive, &inc, &planes);
    }
    while let Some(std::cmp::Reverse((_, u, v, su, sv))) = heap.pop() {
        if stamp[u as usize] == u32::MAX || su != stamp[u as usize] { continue; }
        if stamp[v as usize] != sv { add(u, &stamp, &mut heap, &t, &alive, &inc, &planes); continue; }
        let Some((_, map)) = cost(u, v, &t, &alive, &inc, &planes) else { add(u, &stamp, &mut heap, &t, &alive, &inc, &planes); continue };
        let around = ring(u, &t, &alive, &inc);
        for i in std::mem::take(&mut inc[u as usize]) {
            if !alive[i as usize] { continue; }
            let x = &mut t[i as usize];
            for q in &mut x.v {
                if let Some(m) = map.iter().find(|m| m.0 == *q) { *q = m.1; }
            }
            let c = x.v.map(|q| class[q as usize]);
            if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] { alive[i as usize] = false; } else { inc[v as usize].push(i); }
        }
        let p = std::mem::take(&mut planes[u as usize]);
        planes[v as usize].extend(p);
        stamp[u as usize] = u32::MAX;
        for c in around {
            if stamp[c as usize] != u32::MAX { stamp[c as usize] += 1; }
        }
        for c in ring(v, &t, &alive, &inc).into_iter().chain([v]) {
            add(c, &stamp, &mut heap, &t, &alive, &inc, &planes);
        }
    }
    t.into_iter().zip(alive).filter(|x| x.1).map(|x| x.0).collect()
}

struct Body {
    verts: Vec<Vert>,
    tris: Vec<Tri>,
    counts: [u32; 3],
}
fn body(d: &[u8]) -> Option<Body> {
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_bits(u(o));
    let s = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
    if d.len() < 64 || &d[..4] != b"SWC1" || !(2..=3).contains(&u(4)) {
        return None;
    }
    let h = |i: usize| u(8 + i * 4) as usize;
    let (nv, ni, nd, vo, io, dro) = (h(1), h(2), h(3), h(7), h(8), h(9));
    let mut bones = vec![[255u8; 8]; nv];
    let mut tris = Vec::new();
    for k in 0..nd {
        let x = dro + k * 32;
        let (vf, vc, fi, n) = (u(x) as usize, u(x + 4) as usize, u(x + 8) as usize, u(x + 12) as usize);
        for b in &mut bones[vf..vf + vc] {
            b.copy_from_slice(&d[x + 20..x + 28]);
        }
        for t in 0..n / 3 {
            tris.push(Tri { draw: k as u16, v: [0, 1, 2].map(|c| vf as u32 + s(io + (fi + t * 3 + c) * 2) as u32) });
        }
    }
    let verts = (0..nv)
        .map(|i| {
            let o = vo + i * 32;
            let sum = d[o..o + 8].iter().map(|w| *w as f32).sum::<f32>().max(1.0);
            Vert {
                pos: Vec3::new(f(o + 20), f(o + 24), f(o + 28)),
                uv: Vec2::new(f(o + 8), f(o + 12)),
                n: Vec3::new(d[o + 16] as i8 as f32, d[o + 17] as i8 as f32, d[o + 18] as i8 as f32).normalize_or_zero(),
                w: (0..8).filter(|&k| d[o + k] > 0).map(|k| (bones[i][k], d[o + k] as f32 / sum)).collect(),
            }
        })
        .collect();
    Some(Body { verts, tris, counts: [nv as u32, ni as u32, nd as u32] })
}

/// Errors in mm: the player's camera stands 4.6 m away (235 pixels a radian at 480 x 272): 8 mm = 0.4 pixel there.
const PLAYER: [f32; 2] = [5.0, 8.0];
/// Walkers have 740..2100 triangles already: only one list for far away. (Cars were tried: thin roofs and window frames went.)
const OTHERS: [f32; 1] = [40.0];

pub fn run(dir: &str, out: &str) {
    // "a;b": a file in a hides the same name in b
    let mut names: Vec<(String, &str)> = Vec::new();
    for d in dir.split(';') {
        for n in std::fs::read_dir(d).unwrap().filter_map(|e| e.unwrap().file_name().into_string().ok()) {
            if n.ends_with(".pak") && n.len() < 32 && !n.starts_with("player") && !names.iter().any(|x| x.0 == n) {
                names.push((n, d));
            }
        }
    }
    names.sort();
    let (mut table, mut data) = (Vec::new(), Vec::new());
    for (n, dir) in &names {
        let mut head = [0u8; 4];
        let path = format!("{dir}/{n}");
        if std::io::Read::read_exact(&mut std::fs::File::open(&path).unwrap(), &mut head).is_err() || &head != b"SWC1" {
            continue;
        }
        let d = std::fs::read(&path).unwrap();
        let Some(b) = body(&d) else { continue };
        let nd = b.counts[2] as usize;
        let levels: &[f32] = if n == "creator.pak" { &PLAYER } else { &OTHERS };
        let (mut rows, mut idx): (Vec<u8>, Vec<u16>) = (Vec::new(), Vec::new());
        let mut told = String::new();
        let mut first = vec![0u32; nd];
        for k in 0..nd {
            first[k] = u32::from_le_bytes(d[u32::from_le_bytes(d[8 + 36..8 + 40].try_into().unwrap()) as usize + k * 32..][..4].try_into().unwrap());
        }
        for &e in levels {
            let far = e >= 20.0;
            let lim = Limits { e: e / 1000.0, uv: e / 1000.0 * 2.0, cos: if far { 0.3 } else { 0.5 }, w: 0.4, fold: 0.4, thin: 0.02 };
            let r = reduce(&b.verts, &b.tris, lim);
            let mut sent = 0;
            for k in 0..nd {
                let t: Vec<[u16; 3]> = r.iter().filter(|t| t.draw as usize == k).map(|t| t.v.map(|v| (v - first[k]) as u16)).collect();
                let (s, tail) = crate::strip35::strips(&t);
                let at = idx.len() as u32;
                let n: usize = s.iter().map(Vec::len).sum();
                idx.extend(s.iter().flatten());
                idx.extend(&tail);
                idx.extend(s.iter().map(|x| x.len() as u16));
                sent += n + tail.len();
                rows.extend(at.to_le_bytes());
                for v in [s.len(), n, tail.len(), t.len()] {
                    rows.extend((v as u16).to_le_bytes());
                }
            }
            told += &format!(", {e} mm {} tris {sent} vertices", r.len());
        }
        let mut x: Vec<u8> = levels.iter().flat_map(|e| ((e * 1000.0) as u32).to_le_bytes()).collect();
        x.extend(rows);
        x.resize(x.len().next_multiple_of(16), 0);
        x.extend(idx.iter().flat_map(|i| i.to_le_bytes()));
        x.resize(x.len().next_multiple_of(16), 0);
        println!("lod36 {n}: {} tris{told}, {} KiB", b.tris.len(), x.len() / 1024);
        table.push((n.clone(), data.len(), x.len(), b.counts, levels.len()));
        data.extend(x);
    }
    let start = (8 + table.len() * 64).next_multiple_of(16);
    let mut o = b"SWL1".to_vec();
    o.extend((table.len() as u32).to_le_bytes());
    for (n, at, len, c, l) in &table {
        let mut r = n.clone().into_bytes();
        r.resize(32, 0);
        for v in [(start + at) as u32, *len as u32, c[0], c[1], c[2], *l as u32, 0, 0] {
            r.extend(v.to_le_bytes());
        }
        o.extend(r);
    }
    o.resize(start, 0);
    o.extend(data);
    std::fs::write(out, &o).unwrap();
    println!("lod36: {} bodies, {} KiB -> {out}", table.len(), o.len() / 1024);
}
