// SPDX-License-Identifier: Apache-2.0
//! `psp-pack <packfiles> inspect`: what the full-detail chunks hold beyond the `_al` layer.
use sr_formats::vpp::PackSet;
use std::collections::{HashMap, HashSet};

pub fn run(packs: &PackSet) {
    if std::env::var("INSPECT_CHURCH").is_ok() {
        church(packs);
        return;
    }
    al_overlap(packs);
    let read = |n: &str| packs.read(&n.to_ascii_lowercase()).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").unwrap()).unwrap();
    let spawn = [734.8558_f32, 103.27705];
    let (mut all_tris, mut small_tris, mut mid_tris) = (0usize, 0usize, 0usize);
    let mut small_tex: HashSet<String> = HashSet::new();
    let mut small_count = 0usize;
    let mut sizes: HashMap<u32, usize> = HashMap::new();
    for c in city.exterior_chunks() {
        let name = format!("{}.bbchunk_xbox2", c.name.to_ascii_lowercase());
        let Some(d) = read(&name) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { println!("{name}: parse failed"); continue };
        let near = ch.bounds_min[0] - 50.0 < spawn[0] && ch.bounds_max[0] + 50.0 > spawn[0] && ch.bounds_min[2] - 50.0 < spawn[1] && ch.bounds_max[2] + 50.0 > spawn[1];
        let (mut t_all, mut t_small) = (0, 0);
        let mut objs: Vec<(f32, usize, String)> = Vec::new();
        for m in &ch.meshes {
            let vis: Vec<_> = m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER) == 0).collect();
            let tris: usize = vis.iter().map(|s| s.index_count as usize / 3).sum();
            if tris == 0 { continue; }
            let e = [m.bounds_max[0] - m.bounds_min[0], m.bounds_max[1] - m.bounds_min[1], m.bounds_max[2] - m.bounds_min[2]];
            let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            *sizes.entry((diag.log2().max(0.0)) as u32).or_default() += tris;
            t_all += tris;
            if diag < 20.0 {
                t_small += tris;
                small_count += 1;
                for s in &vis {
                    if let Some(t) = s.texture.and_then(|i| ch.texture_name(i)) { small_tex.insert(t.to_ascii_lowercase()); }
                }
            } else if diag < 60.0 { mid_tris += tris; }
            if near {
                let tex = vis.iter().filter_map(|s| s.texture.and_then(|i| ch.texture_name(i))).next().unwrap_or("-").to_owned();
                objs.push((diag, tris, tex));
            }
        }
        all_tris += t_all;
        small_tris += t_small;
        if near {
            println!("NEAR {name}: meshes {}, tris {t_all}, small(<20m) tris {t_small}, objects {}", ch.meshes.len(), ch.objects.len());
            let mut by_tex: HashMap<String, (usize, usize, f32)> = HashMap::new();
            for (d, t, x) in &objs { let e = by_tex.entry(x.clone()).or_default(); e.0 += 1; e.1 += t; e.2 = e.2.max(*d); }
            let mut v: Vec<_> = by_tex.into_iter().collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.1.1));
            for (tex, (n, t, d)) in v.iter().take(45) { println!("   {tex:<34} x{n:<4} tris {t:<6} max size {d:.0} m"); }
        }
    }
    let mut s: Vec<_> = sizes.into_iter().collect();
    s.sort();
    println!("ALL full-chunk tris {all_tris}; small(<20m) tris {small_tris} in {small_count} meshes, {} textures; 20-60m tris {mid_tris}", small_tex.len());
    for (k, t) in s { println!("  size {:>5}..{:<5} m: {t} tris", 1u32 << k, 2u32 << k); }
}

/// Coplanar overlaps in the `_al` layer around the spawn (z-fight candidates).
fn al_overlap(packs: &PackSet) {
    let read = |n: &str| packs.read(&n.to_ascii_lowercase()).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").unwrap()).unwrap();
    let spawn = [734.8558_f32, 103.27705];
    for c in city.exterior_chunks() {
        let Some(al) = &c.distant else { continue };
        let Some(d) = read(&format!("{}.bbchunk_xbox2", al.to_ascii_lowercase())) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let near_mesh = |m: &sr_chunk::ChunkMesh| m.bounds_min[0] - 120.0 < spawn[0] && m.bounds_max[0] + 120.0 > spawn[0] && m.bounds_min[2] - 120.0 < spawn[1] && m.bounds_max[2] + 120.0 > spawn[1];
        if !ch.meshes.iter().any(|m| near_mesh(m)) { continue; }
        // per texture: tris, shader, slots
        let mut per: HashMap<String, (usize, u32, String, u32)> = HashMap::new();
        // coplanar: key = (centroid / 0.25 m, normal rounded) -> set of textures
        let mut cells: HashMap<(i32, i32, i32, i8, i8, i8), HashSet<String>> = HashMap::new();
        for m in ch.meshes.iter().filter(|m| near_mesh(m)) {
            for sm in &m.submeshes {
                let tex = sm.texture.and_then(|i| ch.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
                let mat = &ch.materials[sm.material];
                let slots: Vec<String> = mat.textures.iter().map(|(h, i)| format!("{h:08x}:{}", ch.texture_name(*i).unwrap_or("?"))).collect();
                let e = per.entry(tex.clone()).or_insert((0, mat.shader, slots.join(","), sm.flags));
                e.0 += sm.index_count as usize / 3;
                let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                for t in idx.chunks_exact(3) {
                    let p = |i: u32| m.positions[i as usize];
                    let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                    let v = [cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]];
                    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    if l < 1e-6 { continue; }
                    let n = n.map(|x| (x / l * 4.0).round() as i8);
                    let ce = [(a[0] + b[0] + cc[0]) / 3.0, (a[1] + b[1] + cc[1]) / 3.0, (a[2] + b[2] + cc[2]) / 3.0];
                    let k = ((ce[0] / 0.5).floor() as i32, (ce[1] / 0.15).floor() as i32, (ce[2] / 0.5).floor() as i32, n[0], n[1], n[2]);
                    cells.entry(k).or_default().insert(tex.clone());
                }
            }
        }
        println!("AL {al}: {} textures", per.len());
        let mut v: Vec<_> = per.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1.0));
        for (t, (n, sh, sl, fl)) in v.iter().take(25) { println!("   {t:<28} tris {n:<6} shader {sh:08x} flags {fl} slots {sl}"); }
        let mut pairs: HashMap<(String, String), usize> = HashMap::new();
        for set in cells.values().filter(|s| s.len() > 1) {
            let mut l: Vec<_> = set.iter().cloned().collect();
            l.sort();
            for i in 0..l.len() { for j in i + 1..l.len() { *pairs.entry((l[i].clone(), l[j].clone())).or_default() += 1; } }
        }
        let mut pv: Vec<_> = pairs.into_iter().collect();
        pv.sort_by_key(|x| std::cmp::Reverse(x.1));
        for ((a, b), n) in pv.iter().take(15) { println!("   OVERLAP {a} + {b}: {n} spots"); }
    }
}

/// Everything of the full-detail chunks within 70 m of the church start, with the
/// props.rs rule that excludes it (for the graveyard: paving, fence).
fn church(packs: &PackSet) {
    let read = |n: &str| packs.read(&n.to_ascii_lowercase()).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").unwrap()).unwrap();
    let c0 = [734.8558_f32, 103.27705];
    for c in city.exterior_chunks() {
        let name = format!("{}.bbchunk_xbox2", c.name.to_ascii_lowercase());
        let Some(d) = read(&name) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let mut rows: HashMap<String, (usize, usize, f32, f32, String)> = HashMap::new();
        for m in &ch.meshes {
            let cx = (m.bounds_min[0] + m.bounds_max[0]) * 0.5;
            let cz = (m.bounds_min[2] + m.bounds_max[2]) * 0.5;
            let near = m.bounds_min[0] - 70.0 < c0[0] && m.bounds_max[0] + 70.0 > c0[0] && m.bounds_min[2] - 70.0 < c0[1] && m.bounds_max[2] + 70.0 > c0[1];
            if !near { continue; }
            let _ = (cx, cz);
            let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
            let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            for sm in &m.submeshes {
                if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_POSITION_ONLY) != 0 { continue; }
                let t = sm.texture.and_then(|i| ch.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
                let b = t.as_bytes();
                let building = b.len() > 4 && b[0].is_ascii_alphabetic() && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[3] == b'_';
                let why = if diag >= 20.0 { "BIG" } else if e[1] < 0.25 { "FLAT" } else if building { "BUILDINGMAT" } else if ["ter_", "shd_", "missing"].iter().any(|p| t.starts_with(p)) { "TERRAIN/DECAL" } else { "kept" };
                let r = rows.entry(format!("{t} [{why}]")).or_insert((0, 0, 0.0, f32::MAX, format!("{:08x}", ch.materials[sm.material].shader)));
                r.0 += 1;
                r.1 += sm.index_count as usize / 3;
                r.2 = r.2.max(diag);
                r.3 = r.3.min(e[1]);
            }
        }
        if rows.is_empty() { continue; }
        println!("CHURCH {name}:");
        let mut v: Vec<_> = rows.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1.1));
        for (k, (n, t, d, h, sh)) in v.iter().take(80) { println!("   {k:<44} x{n:<4} tris {t:<6} max {d:>5.0} m, min height {h:.2} m, shader {sh}"); }
    }
}
