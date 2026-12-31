// SPDX-License-Identifier: Apache-2.0
//! s20 fence20: COLLIDER props (USER, real PSP: "fences / small walls with colliders have to stay").
//! The player's collision on the PSP (ground.pak / the 2 m height map, main.rs ground_maps) is the
//! retail MOPP collision + the solid extras (sr_collision::extract_extras). Every collision
//! triangle carries its chunk instance; `sr_chunk::ChunkMesh::instance` is the same index, so a
//! render mesh knows whether it is a collider. props.rs puts low blocking colliders (fences, low
//! walls, railings, barriers, gates, posts) in their own class 2 cells of props.pak: never dropped
//! by the per-cell cap, own draw range (draw distance ending in .25 m, src world.rs coll_far),
//! streamed with a better arena priority than clutter. Colliders the props rules (is_prop) leave
//! out are added unless the `_al` city layer already draws them there (AlGrid coverage test).
//! Env PSP_FENCE20=0 = old selection (census only). PSP_FENCE_CENSUS=<file> writes the census.
use crate::pak::HeightMap;
use std::collections::HashMap;

pub fn on() -> bool {
    std::env::var("PSP_FENCE20").map_or(true, |v| v.trim() != "0")
}

/// Collision of one chunk instance (engine space).
#[derive(Clone, Debug)]
pub struct Coll {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub tris: u32,
    /// from the solid extras (props the MOPP rule leaves out) rather than MOPP
    pub extra: bool,
    /// tops of its steep (wall) triangles, for the coverage test
    pub samples: Vec<[f32; 3]>,
    pub name: String,
    /// its collision triangles (first 256): drawn grey when the retail render is only a tiny part
    pub soup: Vec<[[f32; 3]; 3]>,
}

/// Per instance collision of a chunk: exactly the triangles main.rs ground_maps gives the
/// player (MOPP + solid extras, no water, no opened church doors).
pub fn colliders(data: &[u8], base: &str) -> HashMap<u32, Coll> {
    let mut out: HashMap<u32, Coll> = HashMap::new();
    let Ok((mut mesh, _)) = sr_collision::extract(data) else { return out };
    let n_mopp = mesh.triangle_count();
    let mut names: HashMap<u32, String> = HashMap::new();
    if let Ok(l) = sr_chunk::layout::walk(data) {
        if let Ok(x) = sr_collision::extract_extras(data, &l) {
            sr_collision::append(&mut mesh, &x.solid);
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
    let doors = crate::fine::open_door_instances(base, data);
    for t in 0..mesh.triangle_count() {
        if mesh.flags.get(t).is_some_and(|f| f & sr_collision::TRI_WATER != 0) {
            continue;
        }
        let inst = mesh.instances.get(t).copied().unwrap_or(u32::MAX);
        if inst == u32::MAX {
            continue;
        }
        let tri = mesh.triangle(t);
        if !doors.is_empty() && crate::fine::is_open_door(&doors, inst, &tri) {
            continue;
        }
        let e = out.entry(inst).or_insert_with(|| Coll { min: [f32::MAX; 3], max: [f32::MIN; 3], tris: 0, extra: t >= n_mopp, samples: Vec::new(), name: names.get(&inst).cloned().unwrap_or_default(), soup: Vec::new() });
        for v in &tri {
            for k in 0..3 {
                e.min[k] = e.min[k].min(v[k]);
                e.max[k] = e.max[k].max(v[k]);
            }
        }
        e.tris += 1;
        if e.soup.len() < 256 {
            e.soup.push(tri);
        }
        let u = [tri[1][0] - tri[0][0], tri[1][1] - tri[0][1], tri[1][2] - tri[0][2]];
        let w = [tri[2][0] - tri[0][0], tri[2][1] - tri[0][1], tri[2][2] - tri[0][2]];
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 1e-6 && (n[1] / l).abs() < 0.5 && e.samples.len() < 48 {
            // highest vertex, 10 cm down, pulled 10 % toward the centroid (inside the face)
            let c = [(tri[0][0] + tri[1][0] + tri[2][0]) / 3.0, (tri[0][1] + tri[1][1] + tri[2][1]) / 3.0, (tri[0][2] + tri[1][2] + tri[2][2]) / 3.0];
            let top = *tri.iter().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
            e.samples.push([top[0] * 0.9 + c[0] * 0.1, top[1] * 0.9 + c[1] * 0.1 - 0.1, top[2] * 0.9 + c[2] * 0.1]);
        }
    }
    out
}

/// Ground (lowest surface) under the collider, else its own bottom.
pub fn ground(c: &Coll, low: &HeightMap) -> f32 {
    let mx = (c.min[0] + c.max[0]) * 0.5;
    let mz = (c.min[2] + c.max[2]) * 0.5;
    [[mx, mz], [c.min[0], c.min[2]], [c.max[0], c.max[2]], [c.min[0], c.max[2]], [c.max[0], c.min[2]]]
        .iter()
        .filter_map(|p| low.get(p[0], p[1]))
        .filter(|g| *g > c.min[1] - 2.0)
        .reduce(f32::min)
        .unwrap_or(c.min[1])
}

/// A low collider that stops a walking player: rises > 0.6 m (the 0.55 m step) above the ground,
/// starts at most 1.5 m above it, at most 6 m tall and 60 m long (fences, low walls, railings,
/// barriers, gates, posts, pillars; not buildings).
pub fn blocking(c: &Coll, low: &HeightMap) -> bool {
    let g = ground(c, low);
    let (dx, dz) = (c.max[0] - c.min[0], c.max[2] - c.min[2]);
    c.max[1] - g > 0.6 && c.min[1] - g < 1.5 && c.max[1] - c.min[1] <= 6.0 && (dx * dx + dz * dz).sqrt() < if liq22() { LONG22 } else { 60.0 }
}

/// s22 liq22 (USER 2026-12-10, PC shots of the planter / retaining walls round Saint's Row Liquor): long low walls
/// were never colliders here (60 m cap: SR_blk01_wallA is one 70 m instance) and their render mesh was skipped
/// (diag >= 60) -> invisible walls. Now any length; props.rs cuts long ones into 16 m pieces. Env PSP_LIQ22=0 = old.
pub fn liq22() -> bool {
    std::env::var("PSP_LIQ22").map_or(true, |v| v.trim() != "0")
}
pub const LONG22: f32 = 400.0;

/// Triangles of the `_al` city layer (what stilwater.pak draws) in 4 m xz buckets.
pub struct AlGrid {
    tris: Vec<[[f32; 3]; 3]>,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

const G: f32 = 4.0;

impl AlGrid {
    pub fn build(packs: &sr_formats::vpp::PackSet) -> Self {
        let read = |n: &str| packs.read(&crate::lower(n)).ok();
        let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
        let mut als: Vec<String> = city.exterior_chunks().filter_map(|c| c.distant.as_ref().map(|a| format!("{}.bbchunk_xbox2", crate::lower(a)))).collect();
        als.sort();
        als.dedup();
        let mut g = AlGrid { tris: Vec::new(), cells: HashMap::new() };
        for al in &als {
            let Some(data) = read(al) else { continue };
            let Ok(ch) = sr_chunk::parse(&data) else { continue };
            for m in &ch.meshes {
                for sm in &m.submeshes {
                    if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER) != 0 || sm.texture.is_none() {
                        continue;
                    }
                    let (a, e) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
                    for t in m.indices[a.min(m.indices.len())..e.min(m.indices.len())].chunks_exact(3) {
                        let tri = [m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]];
                        if tri.iter().flatten().any(|x| !x.is_finite()) {
                            continue;
                        }
                        let i = g.tris.len() as u32;
                        let (x0, x1) = (tri.iter().map(|v| v[0]).fold(f32::MAX, f32::min), tri.iter().map(|v| v[0]).fold(f32::MIN, f32::max));
                        let (z0, z1) = (tri.iter().map(|v| v[2]).fold(f32::MAX, f32::min), tri.iter().map(|v| v[2]).fold(f32::MIN, f32::max));
                        let (i0, i1) = ((x0 / G).floor() as i32, (x1 / G).floor() as i32);
                        let (j0, j1) = ((z0 / G).floor() as i32, (z1 / G).floor() as i32);
                        if (i1 - i0) > 64 || (j1 - j0) > 64 {
                            continue; // huge terrain sheets: never a fence
                        }
                        for j in j0..=j1 {
                            for ii in i0..=i1 {
                                g.cells.entry((ii, j)).or_default().push(i);
                            }
                        }
                        g.tris.push(tri);
                    }
                }
            }
        }
        println!("fence20: _al grid {} tris, {} cells", g.tris.len(), g.cells.len());
        g
    }

    /// Distance from `p` to the nearest `_al` triangle (within the bucket; else f32::MAX).
    pub fn dist(&self, p: [f32; 3]) -> f32 {
        let Some(v) = self.cells.get(&((p[0] / G).floor() as i32, (p[2] / G).floor() as i32)) else { return f32::MAX };
        v.iter().map(|&i| point_tri(p, &self.tris[i as usize])).fold(f32::MAX, f32::min)
    }

    /// Share of the collider's wall tops that have `_al` geometry within 0.5 m.
    pub fn covered(&self, c: &Coll) -> f32 {
        let mut s: Vec<[f32; 3]> = c.samples.clone();
        if s.is_empty() {
            s.push([(c.min[0] + c.max[0]) * 0.5, c.max[1] - 0.1, (c.min[2] + c.max[2]) * 0.5]);
        }
        let n = s.iter().filter(|p| self.dist(**p) < 0.5).count();
        n as f32 / s.len() as f32
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Point - triangle distance (Ericson, closest point on triangle).
fn point_tri(p: [f32; 3], t: &[[f32; 3]; 3]) -> f32 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let q = if d1 <= 0.0 && d2 <= 0.0 {
        a
    } else {
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        if d3 >= 0.0 && d4 <= d3 {
            b
        } else {
            let vc = d1 * d4 - d3 * d2;
            if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
                let v = d1 / (d1 - d3);
                [a[0] + ab[0] * v, a[1] + ab[1] * v, a[2] + ab[2] * v]
            } else {
                let cp = sub(p, c);
                let (d5, d6) = (dot(ab, cp), dot(ac, cp));
                if d6 >= 0.0 && d5 <= d6 {
                    c
                } else {
                    let vb = d5 * d2 - d1 * d6;
                    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
                        let w = d2 / (d2 - d6);
                        [a[0] + ac[0] * w, a[1] + ac[1] * w, a[2] + ac[2] * w]
                    } else {
                        let va = d3 * d6 - d5 * d4;
                        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
                            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
                            [b[0] + (c[0] - b[0]) * w, b[1] + (c[1] - b[1]) * w, b[2] + (c[2] - b[2]) * w]
                        } else {
                            let den = 1.0 / (va + vb + vc);
                            let (v, w) = (vb * den, vc * den);
                            [a[0] + ab[0] * v + ac[0] * w, a[1] + ab[1] * v + ac[1] * w, a[2] + ab[2] * v + ac[2] * w]
                        }
                    }
                }
            }
        }
    };
    let d = sub(p, q);
    dot(d, d).sqrt()
}

/// Census categories of a blocking low collider (instance).
pub const CAT_NAMES: [&str; 9] = [
    "props.pak normal",
    "props.pak coarse",
    "props.pak DROPPED (cell cap)",
    "not a prop, drawn by _al",
    "not a prop, NOT DRAWN (invisible wall)",
    "no render mesh, _al covers",
    "no render mesh, NOT DRAWN (proxy collider)",
    "church rect (church.pak / props)",
    "proxy collider, its visual partner drawn",
];

/// One census row.
pub struct Row {
    pub cat: u8,
    pub class: u8,
    pub chunk: String,
    pub inst: u32,
    pub name: String,
    pub tex: String,
    pub centre: [f32; 3],
    pub size: [f32; 3],
    pub tris: usize,
    pub extra: bool,
}

pub fn write_census(rows: &[Row], header: &str) {
    let mut s = String::new();
    s.push_str(header);
    s.push('\n');
    let near = |r: &Row| ((r.centre[0] - 735.0).powi(2) + (r.centre[2] - 95.0).powi(2)).sqrt() < 150.0;
    let all = |_: &Row| true;
    let sets: [(&str, &dyn Fn(&Row) -> bool); 2] = [("ALL CITY", &all), ("CHURCH/GRAVEYARD (150 m round 735,95)", &near)];
    for (title, filt) in sets {
        s.push_str(&format!("== {title}: blocking low colliders by category (instances / tris drawn) ==\n"));
        for (k, n) in CAT_NAMES.iter().enumerate() {
            let v: Vec<&Row> = rows.iter().filter(|r| r.cat as usize == k && filt(*r)).collect();
            let small = v.iter().filter(|r| r.class == 0).count();
            s.push_str(&format!("  {:<44} {:>6}  (small<4m {:>5}, extras {:>5}, tris {:>7})\n", n, v.len(), small, v.iter().filter(|r| r.extra).count(), v.iter().map(|r| r.tris).sum::<usize>()));
        }
    }
    // top names of the invisible ones
    for cat in [4u8, 6, 2, 8] {
        let mut by: HashMap<String, (usize, [f32; 3])> = HashMap::new();
        for r in rows.iter().filter(|r| r.cat == cat) {
            let key = if r.name.is_empty() { format!("(tex {})", r.tex) } else { r.name.to_ascii_lowercase() };
            let e = by.entry(key).or_insert((0, r.centre));
            e.0 += 1;
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        s.push_str(&format!("== top names: {} ==\n", CAT_NAMES[cat as usize]));
        for (n, (c, p)) in v.iter().take(40) {
            s.push_str(&format!("  {c:>5}  {n}  e.g. at ({:.1}, {:.1}, {:.1})\n", p[0], p[1], p[2]));
        }
    }
    s.push_str("== rows near the church (cat class chunk inst name tex centre size tris extra) ==\n");
    for r in rows.iter().filter(|r| near(*r)) {
        s.push_str(&format!("{} {} {} {} '{}' {} ({:.1},{:.1},{:.1}) [{:.1},{:.1},{:.1}] {} {}\n", r.cat, r.class, r.chunk, r.inst, r.name, r.tex, r.centre[0], r.centre[1], r.centre[2], r.size[0], r.size[1], r.size[2], r.tris, r.extra));
    }
    if let Ok(p) = std::env::var("PSP_FENCE_CENSUS") {
        let _ = std::fs::write(&p, &s);
        println!("fence20: census written to {p}");
    }
    print!("{}", s.lines().take(24).map(|l| format!("{l}\n")).collect::<String>());
}
