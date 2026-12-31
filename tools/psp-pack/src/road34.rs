// SPDX-License-Identifier: Apache-2.0
//! s34 road34: road decals (lane lines, crosswalks, grime, patches) the way retail maps them.
//!
//! `psp-pack <packfiles> roaddump <out.bin> x,z,r [..]`: source triangles for the offline before / after renders.
//! Per triangle: u16 texture, u8 kind (0 `_al`, 1 full chunk, 2 prop), u8 flags (1 alpha hint, 2 floating decal, 4 UV1 varies),
//! f32 opacity, u32 mesh << 8 | submesh, u32 shader, 3 x (pos, normal, uv0, uv1).
use crate::lower;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

/// bb-floatingdecal1: blended road decals; their mapping is UV set 1 (UV set 0 = the road's planar tiling).
pub const FLOATING: u32 = 0x599F_1C05;
/// Decal_Map_1_Opacity
const OPACITY: u32 = 0x671F_2F0B;

/// PSP_ROAD34=0 = the s33 road (UV set 0, alpha cut at 50 %).
pub fn on() -> bool {
    std::env::var("PSP_ROAD34").map_or(true, |v| v != "0")
}

fn varies(uv: &[[f32; 2]], idx: &[u32]) -> bool {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for &i in idx {
        let Some(t) = uv.get(i as usize) else { return false };
        for k in 0..2 {
            if !t[k].is_finite() {
                return false;
            }
            lo[k] = lo[k].min(t[k]);
            hi[k] = hi[k].max(t[k]);
        }
    }
    idx.len() >= 3 && (hi[0] - lo[0] > 1e-5 || hi[1] - lo[1] > 1e-5)
}

/// (opacity, decal uses UV set 1) for a floating decal submesh, None for everything else.
pub fn floating(ch: &sr_chunk::Chunk, m: &sr_chunk::ChunkMesh, sm: &sr_chunk::SubMesh) -> Option<(f32, bool)> {
    let mat = ch.materials.get(sm.material)?;
    if mat.shader != FLOATING {
        return None;
    }
    let op = mat.consts.iter().find(|c| c.0 == OPACITY).map_or(1.0, |c| c.1[0]);
    let op = if op.is_finite() && op > 0.0 { op.min(1.0) } else { 1.0 };
    let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
    Some((op, sm.flags & sr_chunk::SUBMESH_UV1 != 0 && varies(&m.uvs1, idx)))
}

pub fn roaddump(packs: &PackSet, out: &str, pts: &[[f32; 3]]) {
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
    let mut census: std::collections::BTreeMap<(u8, String, i32, bool), (usize, f64)> = Default::default();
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
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_POSITION_ONLY;
                if sm.flags & skip != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let name = lower(&ch.textures[ti]);
                let shader = ch.materials.get(sm.material).map_or(0, |m| m.shader);
                let fl = floating(&ch, m, sm);
                let kind = if *full == 0 { 0u8 } else if crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name) { 2 } else { 1 };
                let flags = (sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0) as u8 | (fl.is_some() as u8) << 1 | (fl.is_some_and(|f| f.1) as u8) << 2 | ((sm.flags & sr_chunk::SUBMESH_WATER != 0) as u8) << 3;
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                    let i = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let p = i.map(|i| m.positions[i]);
                    if let Some(f) = fl {
                        let u = [0, 1, 2].map(|k| p[1][k] - p[0][k]);
                        let w = [0, 1, 2].map(|k| p[2][k] - p[0][k]);
                        let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                        let a = 0.5 * ((c[0] * c[0] + c[1] * c[1] + c[2] * c[2]) as f64).sqrt();
                        let e = census.entry((kind, name.clone(), (f.0 * 100.0).round() as i32, f.1)).or_default();
                        e.0 += 1;
                        e.1 += a;
                    }
                    if !pts.iter().any(|q| p.iter().any(|v| (v[0] - q[0]).abs() < q[2] && (v[2] - q[1]).abs() < q[2])) {
                        continue;
                    }
                    let key = format!("{}{name}", if *full == 0 { "al:" } else { "" });
                    let id = *index.entry(key.clone()).or_insert_with(|| {
                        names.push((key, pegs.clone()));
                        (names.len() - 1) as u16
                    });
                    b.extend_from_slice(&id.to_le_bytes());
                    b.push(kind);
                    b.push(flags);
                    b.extend_from_slice(&fl.map_or(1.0, |f| f.0).to_le_bytes());
                    b.extend_from_slice(&((mi as u32) << 8 | si as u32 & 255).to_le_bytes());
                    b.extend_from_slice(&shader.to_le_bytes());
                    for i in i {
                        let z2 = [0.0f32; 2];
                        for x in m.positions[i].iter().chain(m.normals.get(i).unwrap_or(&[0.0, 1.0, 0.0])).chain(m.uvs[i].iter()).chain(m.uvs1.get(i).unwrap_or(&z2)) {
                            b.extend_from_slice(&x.to_le_bytes());
                        }
                    }
                }
            }
        }
    }
    std::fs::write(out, &b).expect("write");
    // textures: u32 w, u32 h, u32 name length, name, RGBA
    let mut t = Vec::new();
    let mut cache: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new();
    for (key, pegs) in &names {
        let name = key.trim_start_matches("al:");
        let mut img = (4usize, 4usize, vec![255u8, 0, 255, 255].repeat(16));
        for p in pegs {
            let e = cache.entry(p.clone()).or_insert_with(|| {
                let d = read(p)?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((d, es)) = e else { continue };
            if let Some(e) = es.iter().find(|e| lower(&e.name) == name) {
                if let Ok(x) = sr_formats::peg::decode(d, e) {
                    img = (x.width, x.height, x.rgba);
                    break;
                }
            }
        }
        for v in [img.0 as u32, img.1 as u32, key.len() as u32] {
            t.extend_from_slice(&v.to_le_bytes());
        }
        t.extend_from_slice(key.as_bytes());
        t.extend_from_slice(&img.2);
    }
    std::fs::write(format!("{out}.tex"), t).expect("tex");
    println!("roaddump: {} tris, {} textures", b.len() / 136, names.len());
    for ((k, n, o, u), (c, a)) in census {
        println!("decal kind {k} {n:<36} opacity {o:>3} uv1 {u} tris {c:>6} m2 {a:.0}");
    }
}

/// How a texture of the ground is meant (retail decides that by the shader, not by the texture's alpha).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Street / terrain shaders: the alpha channel holds gloss, not opacity -> draw solid (curb paint had torn edges).
    Solid,
    /// Floating decal: blended with this opacity over the road.
    Decal(f32),
}

pub fn kind(ch: &sr_chunk::Chunk, m: &sr_chunk::ChunkMesh, sm: &sr_chunk::SubMesh) -> (Option<Kind>, bool) {
    if !on() {
        return (None, false);
    }
    if let Some((op, uv1)) = floating(ch, m, sm) {
        return (Some(Kind::Decal(op)), uv1);
    }
    match ch.materials.get(sm.material).map(|m| m.shader) {
        Some(0xD081_4BD3 | 0xC6EF_4EFD | 0xE30F_5123 | 0x6973_7865) => (Some(Kind::Solid), false),
        _ => (None, false),
    }
}

/// Key of a texture in the pak's name table: the same image drawn solid and as a decal = two textures.
pub fn key(name: &str, k: Option<Kind>) -> String {
    match k {
        None => name.to_owned(),
        Some(Kind::Solid) => format!("{name}#s"),
        Some(Kind::Decal(o)) => format!("{name}#d{}", (o * 100.0).round() as i32),
    }
}

/// Painter's rank of a decal (stilwater chunk.rs floating_rank, tex18): patches, grime, cracks, then markings, then potholes.
pub fn rank(name: &str) -> u32 {
    const ORDER: [(&str, u32); 20] = [
        ("streetbase", 0), ("stgrime", 1), ("streetgrime", 2), ("cmntwgrime", 2), ("crack", 3), ("roadpatch", 4), ("tar02", 4),
        ("btoppatch", 5), ("skidmark", 6), ("floorbdir", 6),
        ("2yellowstrp", 10), ("whitestrp", 11), ("xwalk", 12), ("prkline", 12), ("whitedsh", 13), ("yllwdsh", 13), ("arrow", 13),
        ("turnarrow", 13), ("pothole", 14), ("graf", 7),
    ];
    ORDER.iter().find(|(k, _)| name.contains(k)).map_or(7, |o| o.1)
}

/// Texture size (across u, along v) and the alpha below which a texel is not drawn. The stripes run along v: few texels that
/// way, so the GE's level (chosen by the longer footprint, v at a grazing angle) stays sharp across the line.
fn spec(name: &str) -> (usize, usize, f32) {
    match rank(name) {
        10 | 11 | 1 => (64, 32, 0.07),
        13 => (32, 64, 0.07),
        12 => (128, 64, 0.07),
        14 => (64, 64, 0.07),
        2 => (64, 128, 0.04), // psp176: stains up to 20 m long
        _ => (64, 64, 0.04),
    }
}

/// Height of one ground layer over the next (was 6 cm: feet and tyres sank into crosswalks).
pub const LIFT: f32 = 0.03;

/// Side of the grid over a decal's 0..1 square in which the road colour under it is averaged.
const N: usize = 32;

#[derive(Clone)]
struct Under {
    sum: Vec<[f64; 4]>,
}

/// Pre-blend: every decal texture is composited over the average road under it (per texel of the decal, over all its places in
/// the city), so the GE draws it like any solid texture: soft edges without blending. One variant per distinct road colour.
/// `img` = the decoded RGBA of the ground textures; `tris[i].tex` is changed to the variant; new textures are pushed to `add`.
pub fn bake(tris: &mut [crate::Tri], first_new: usize, names: &[String], kinds: &HashMap<u16, Kind>, img: &HashMap<u16, (usize, usize, Vec<u8>)>, add: &mut Vec<(u16, crate::texture::PspTexture)>) {
    const G: f32 = 4.0;
    let small: HashMap<u16, (usize, usize, Vec<[f32; 3]>)> = img
        .iter()
        .map(|(&k, (w, h, px))| {
            // colours of the road 16 x 16 per repeat: keeps the dark wheel tracks, drops the grain
            let n = 16usize;
            let mut o = vec![[0f32; 3]; n * n];
            for (i, c) in o.iter_mut().enumerate() {
                let (x0, x1) = (i % n * w / n, ((i % n + 1) * w / n).max(i % n * w / n + 1).min(*w));
                let (y0, y1) = (i / n * h / n, ((i / n + 1) * h / n).max(i / n * h / n + 1).min(*h));
                let mut k = 0f32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        for j in 0..3 {
                            c[j] += px[(y * w + x) * 4 + j] as f32;
                        }
                        k += 1.0;
                    }
                }
                c.iter_mut().for_each(|v| *v /= k.max(1.0));
            }
            (k, (n, n, o))
        })
        .collect();
    let is_decal = |t: u16| matches!(kinds.get(&t), Some(Kind::Decal(_)));
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        if is_decal(t.tex) || crate::face_up(&t.v) < 0.7 {
            continue;
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in &t.v {
            lo = [lo[0].min(v.p[0]), lo[1].min(v.p[2])];
            hi = [hi[0].max(v.p[0]), hi[1].max(v.p[2])];
        }
        for x in (lo[0] / G).floor() as i32..=(hi[0] / G).floor() as i32 {
            for z in (lo[1] / G).floor() as i32..=(hi[1] / G).floor() as i32 {
                grid.entry((x, z)).or_default().push(i as u32);
            }
        }
    }
    // road colour under a point of the ground at height y
    let under = |p: [f32; 3]| -> Option<(u16, [f32; 3])> {
        let mut best: Option<(f32, u16, [f32; 3])> = None;
        for &j in grid.get(&((p[0] / G).floor() as i32, (p[2] / G).floor() as i32))? {
            let t = &tris[j as usize];
            let [a, b, c] = t.v.map(|v| v.p);
            let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
            if d.abs() < 1e-6 {
                continue;
            }
            let l1 = ((b[2] - c[2]) * (p[0] - c[0]) + (c[0] - b[0]) * (p[2] - c[2])) / d;
            let l2 = ((c[2] - a[2]) * (p[0] - c[0]) + (a[0] - c[0]) * (p[2] - c[2])) / d;
            let l3 = 1.0 - l1 - l2;
            if l1 < -1e-3 || l2 < -1e-3 || l3 < -1e-3 {
                continue;
            }
            let dy = (l1 * a[1] + l2 * b[1] + l3 * c[1] - p[1]).abs();
            if dy > 0.12 || best.is_some_and(|b| b.0 <= dy) {
                continue;
            }
            let Some((w, h, px)) = small.get(&t.tex) else { continue };
            let uv = [0, 1].map(|k| l1 * t.v[0].uv[k] + l2 * t.v[1].uv[k] + l3 * t.v[2].uv[k]);
            let (x, y) = ((uv[0].rem_euclid(1.0) * *w as f32) as usize % w, (uv[1].rem_euclid(1.0) * *h as f32) as usize % h);
            best = Some((dy, t.tex, px[y * w + x]));
        }
        best.map(|b| (b.1, b.2))
    };
    // 1. average road colour per (decal texture, road texture), per texel of a 32 x 32 grid over the decal
    let mut acc: std::collections::BTreeMap<(u16, u16), Under> = Default::default();
    let mut main: HashMap<usize, u16> = HashMap::new();
    let mut lost = 0usize;
    for (i, t) in tris.iter().enumerate() {
        if !is_decal(t.tex) {
            continue;
        }
        let [a, b, c] = t.v.map(|v| v.p);
        let e = crate::dist2(a, b).max(crate::dist2(b, c)).max(crate::dist2(c, a)).sqrt();
        let n = ((e / 0.2) as usize).clamp(4, 40);
        let mut cnt: std::collections::BTreeMap<u16, usize> = Default::default();
        for iy in 0..n {
            for ix in 0..n - iy {
                let (l1, l2) = ((ix as f32 + 0.33) / n as f32, (iy as f32 + 0.33) / n as f32);
                let l3 = 1.0 - l1 - l2;
                let p = [0, 1, 2].map(|k| l1 * a[k] + l2 * b[k] + l3 * c[k]);
                let Some((tex, col)) = under(p) else { continue };
                let uv = [0, 1].map(|k| l1 * t.v[0].uv[k] + l2 * t.v[1].uv[k] + l3 * t.v[2].uv[k]);
                let (x, y) = ((uv[0].rem_euclid(1.0) * N as f32) as usize % N, (uv[1].rem_euclid(1.0) * N as f32) as usize % N);
                let u = acc.entry((t.tex, tex)).or_insert_with(|| Under { sum: vec![[0.0; 4]; N * N] });
                let s = &mut u.sum[y * N + x];
                for k in 0..3 {
                    s[k] += col[k] as f64;
                }
                s[3] += 1.0;
                *cnt.entry(tex).or_default() += 1;
            }
        }
        match cnt.iter().max_by_key(|c| c.1) {
            Some((&k, _)) => {
                main.insert(i, k);
            }
            None => lost += 1,
        }
    }
    // 2. road textures of nearly the same colour share a variant
    let mut decals: Vec<u16> = acc.keys().map(|k| k.0).collect();
    decals.dedup();
    let mut variant: HashMap<(u16, u16), u16> = HashMap::new();
    for d in decals {
        let mean = |u: &Under| -> [f64; 4] {
            let mut s = [0f64; 4];
            u.sum.iter().for_each(|v| (0..4).for_each(|k| s[k] += v[k]));
            [s[0] / s[3], s[1] / s[3], s[2] / s[3], s[3]]
        };
        let mut l: Vec<(u16, Under)> = acc.iter().filter(|(k, _)| k.0 == d).map(|(k, u)| (k.1, u.clone())).collect();
        l.sort_by(|a, b| mean(&b.1)[3].total_cmp(&mean(&a.1)[3]));
        let total: f64 = l.iter().map(|u| mean(&u.1)[3]).sum();
        let mut groups: Vec<(Vec<u16>, Under)> = Vec::new();
        for (t, u) in l {
            let m = mean(&u);
            let near = groups
                .iter()
                .enumerate()
                .map(|(i, g)| { let q = mean(&g.1); (i, (0..3).map(|k| (q[k] - m[k]).abs()).fold(0.0, f64::max)) })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match near {
                Some((i, e)) if e < 7.0 || m[3] < total * 0.02 || groups.len() >= 4 => {
                    groups[i].0.push(t);
                    if e < 7.0 {
                        for (a, b) in groups[i].1.sum.iter_mut().zip(&u.sum) {
                            (0..4).for_each(|k| a[k] += b[k]);
                        }
                    }
                }
                _ => groups.push((vec![t], u)),
            }
        }
        let name = &names[d as usize];
        let Some(Kind::Decal(op)) = kinds.get(&d).copied() else { continue };
        let Some((w, h, px)) = img.get(&d) else { continue };
        for (list, u) in &groups {
            let m = mean(u);
            let mean3 = [m[0] as f32, m[1] as f32, m[2] as f32];
            // empty texels: the mean; then a light 3 x 3 blur (few samples per texel)
            let raw: Vec<[f32; 4]> = u.sum.iter().map(|s| { let k = s[3] as f32; [0, 1, 2].map(|j| (s[j] as f32 + mean3[j] * 2.0) / (k + 2.0)) }).map(|c| [c[0], c[1], c[2], 1.0]).collect();
            let base: Vec<[f32; 3]> = (0..N * N)
                .map(|i| {
                    let mut c = [0f32; 3];
                    for dy in 0..3 {
                        for dx in 0..3 {
                            let q = raw[(i / N + N + dy - 1) % N * N + (i % N + N + dx - 1) % N];
                            (0..3).for_each(|k| c[k] += q[k] / 9.0);
                        }
                    }
                    c
                })
                .collect();
            let (tw, th, cut) = spec(name);
            let id = (first_new + add.len()) as u16;
            add.push((d, crate::texture::road(*w, *h, px, op, &base, N, tw.min(*w).max(16), th.min(*h).max(8), cut, if rank(name) == 2 { 0.13 } else { 0.0 })));
            for t in list {
                variant.insert((d, *t), id);
            }
            println!("  road34 {name} op {op:.2} on {} road texture(s) rgb {:?} samples {}", list.len(), mean3.map(|c| c.round()), m[3]);
        }
        variant.entry((d, u16::MAX)).or_insert((first_new + add.len() - groups.len()) as u16);
    }
    for (i, t) in tris.iter_mut().enumerate() {
        if matches!(kinds.get(&t.tex), Some(Kind::Decal(_))) {
            let v = main.get(&i).and_then(|m| variant.get(&(t.tex, *m))).or_else(|| variant.get(&(t.tex, u16::MAX)));
            if let Some(v) = v {
                t.tex = *v;
            }
        }
    }
    println!("road34: {} decal textures pre-blended with the road, {lost} decal tris without a road under them", add.len());
}

/// Parked decal triangle (retail: texture coordinates off the unit square, blown up to > 30 m per repeat): not drawn.
pub fn parked(v: &[crate::V; 3]) -> bool {
    let u = [0, 1, 2].map(|k| v[1].p[k] - v[0].p[k]);
    let w = [0, 1, 2].map(|k| v[2].p[k] - v[0].p[k]);
    let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    let area = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    let (a, b) = ([v[1].uv[0] - v[0].uv[0], v[1].uv[1] - v[0].uv[1]], [v[2].uv[0] - v[0].uv[0], v[2].uv[1] - v[0].uv[1]]);
    let ua = (a[0] * b[1] - a[1] * b[0]).abs();
    area > 900.0 * ua && v.iter().any(|v| v.uv.iter().any(|x| *x < 0.0 || *x > 1.0))
}

/// `psp-pack <packfiles> seadump <out.bin>`: every water triangle (9 x f32) of the always-loaded chunk (retail's open sea).
pub fn seadump(packs: &PackSet, out: &str) {
    let d = packs.read("sr_alwaysload01.bbchunk_xbox2").expect("sr_alwaysload01");
    let ch = sr_chunk::parse(&d).expect("parse");
    let (mut b, mut n) = (Vec::new(), 0usize);
    for m in &ch.meshes {
        for sm in &m.submeshes {
            let name = sm.texture.map_or(String::from("-"), |t| lower(&ch.textures[t]));
            let mut k = 0;
            for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                let p = [t[0], t[1], t[2]].map(|i| m.positions[i as usize]);
                if sm.flags & sr_chunk::SUBMESH_WATER != 0 || p.iter().all(|v| (v[1] + 6.02).abs() < 0.3) {
                    p.iter().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
                    k += 1;
                }
            }
            if k > 0 && n < 40 {
                println!("sea mesh {} flags {:x} tex {name} shader {:08X} tris {k} box {:?} {:?}", m.instance, sm.flags, ch.materials.get(sm.material).map_or(0, |m| m.shader), m.bounds_min, m.bounds_max);
            }
            n += k;
        }
    }
    std::fs::write(out, &b).expect("write");
    println!("seadump: {n} tris of {} meshes", ch.meshes.len());
}

/// The drawbridge's steel grating (`_al` texture al_ccdbridgegrate_me, full cc_dbridgegrated_me): its openings were converted to
/// black and drawn solid = a black hole in the road. Now: bars in the full texture's colour (a little less brown), the openings
/// in the colour of the water 28 m below. Solid: no alpha test, and the small levels average to a mid grey-brown grid.
pub fn grating(name: &str, rgba: &mut [u8]) -> bool {
    if !on() || !name.contains("dbridgegrate") {
        return false;
    }
    let gain = if name.starts_with("al_") { 1.8 } else { 1.0 };
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as f32 / 255.0;
        let c = [0, 1, 2].map(|k| p[k] as f32 * gain);
        let g = (c[0] + c[1] + c[2]) / 3.0;
        for k in 0..3 {
            let bar = (c[k] * 0.55 + g * 0.45) * 1.2;
            p[k] = (bar * a + [52.0, 64.0, 68.0][k] * (1.0 - a)).clamp(0.0, 255.0) as u8;
        }
        p[3] = 255;
    }
    true
}
