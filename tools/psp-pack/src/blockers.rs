// SPDX-License-Identifier: Apache-2.0
//! s33 vis33: what blocks the player but had nothing drawn. The census (offline, _engine_scratch/psp/s33/vis33/tools:
//! census.c, pickt.c, mklist.py) samples every collision wall a walking player can touch, and lists the full-chunk
//! render triangles standing there wherever the PSP paks draw nothing within 0.8 m: retaining walls, building fronts,
//! crane legs, billboard posts, stairs ... `vis33_draw.bin` = those triangles as (chunk, mesh, triangle number); no
//! geometry, it is read from the packfiles here. props.rs puts them in the collider cells, never dropped.
//! Env PSP_VIS33=0 = old pak.
use crate::{V, lower};
use std::collections::{BTreeMap, HashMap};

static LIST: &[u8] = include_bytes!("../vis33_draw.bin");
/// Textures only these triangles use: the biggest ones stay, the others become a common one (~0.8 KiB RAM each).
const NEW_TEX: usize = 40;

pub type Part = ((String, String, bool), Vec<[V; 3]>);

/// (chunk number in fine::exterior_bases order, mesh) -> sorted triangle numbers.
pub fn list() -> HashMap<(u16, u16), Vec<u32>> {
    let mut out = HashMap::new();
    if !crate::tunnel::on() {
        return out;
    }
    let u32_at = |a: usize| u32::from_le_bytes([LIST[a], LIST[a + 1], LIST[a + 2], LIST[a + 3]]);
    assert_eq!(&LIST[..4], b"VD33");
    let mut at = 8;
    for _ in 0..u32_at(4) {
        let k = u32_at(at);
        let n = u32_at(at + 4) as usize;
        out.insert((k as u16, (k >> 16) as u16), (0..n).map(|i| u32_at(at + 8 + i * 4)).collect());
        at += 8 + n * 4;
    }
    out
}

/// The listed triangles of one mesh, merged (flat neighbours, small steps), cut for the GE guard band.
pub fn parts(ch: &sr_chunk::Chunk, m: &sr_chunk::ChunkMesh, want: &[u32], peg: &str) -> Vec<Part> {
    let mut by: BTreeMap<(String, bool), Vec<[V; 3]>> = BTreeMap::new();
    let mut n = 0u32;
    if m.uvs.len() != m.positions.len() {
        return Vec::new();
    }
    for sm in &m.submeshes {
        let Some(ti) = sm.texture else {
            n += finite(m, sm);
            continue;
        };
        let name = lower(&ch.textures[ti]);
        let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
        for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
            let p = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] });
            if p.iter().any(|v| v.p.iter().any(|x| !x.is_finite())) {
                continue; // not numbered by visdump either
            }
            if want.binary_search(&n).is_ok() && p.iter().all(|v| v.uv.iter().all(|x| x.is_finite())) {
                by.entry((name.clone(), alpha)).or_default().push(p);
            }
            n += 1;
        }
    }
    let mut out = Vec::new();
    for ((name, alpha), list) in by {
        let mut cut = Vec::new();
        // rougher until a panel costs what it shows (24 triangles + 1 per 2 m2)
        let area: f32 = list.iter().map(crate::wallmerge::area).sum();
        let max = 24 + (area * 0.5) as usize;
        let mut flat = crate::wallmerge::merge(&list, 0.02, 0.12);
        for (lim, duv) in [(0.1, 0.3), (0.4, 0.8), (1.5, 2.0)] {
            if flat.len() <= max {
                break;
            }
            flat = crate::wallmerge::merge(&flat, lim, duv);
        }
        if flat.len() > max && !alpha && ["conc", "bric", "beton", "wall", "stone"].iter().any(|k| name.contains(k)) {
            flat = plain(&list, area);
        }
        for t in flat.into_iter().filter(|t| crate::wallmerge::area(t) > 0.03) {
            crate::subdivide(t, &mut cut, 0, 8.0);
        }
        let cut = crate::split_tall_all(cut);
        if !cut.is_empty() {
            out.push(((name, peg.to_owned(), alpha), cut));
        }
    }
    out
}
/// Tiling materials: shape only (corners welded without UVs / normals), then flat normals and a box mapping at the
/// average texel density of the source.
fn plain(list: &[[V; 3]], area: f32) -> Vec<[V; 3]> {
    let uv: f32 = list.iter().map(|t| ((t[1].uv[0] - t[0].uv[0]) * (t[2].uv[1] - t[0].uv[1]) - (t[1].uv[1] - t[0].uv[1]) * (t[2].uv[0] - t[0].uv[0])).abs() * 0.5).sum();
    let k = (uv / area.max(1e-3)).sqrt().clamp(0.05, 1.0);
    let bare: Vec<[V; 3]> = list.iter().map(|t| t.map(|v| V { p: v.p, n: [0.0, 1.0, 0.0], uv: [0.0; 2] })).collect();
    crate::wallmerge::merge(&bare, 0.1, 9.0)
        .into_iter()
        .map(|t| {
            let (u, w) = ([0, 1, 2].map(|k| t[1].p[k] - t[0].p[k]), [0, 1, 2].map(|k| t[2].p[k] - t[0].p[k]));
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
            let n = n.map(|x| x / l);
            let h = n[0].hypot(n[2]).max(1e-6);
            t.map(|v| V { p: v.p, n, uv: if n[1].abs() > 0.7 { [v.p[0] * k, v.p[2] * k] } else { [(v.p[0] * n[2] - v.p[2] * n[0]) / h * k, -v.p[1] * k] } })
        })
        .collect()
}
fn finite(m: &sr_chunk::ChunkMesh, sm: &sr_chunk::SubMesh) -> u32 {
    m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3).filter(|t| t.iter().all(|&i| m.positions[i as usize].iter().all(|x| x.is_finite()))).count() as u32
}

/// Which texture (name, peg) a part finally uses. `used` = textures props.pak has anyway, `new` = (name, peg) -> area.
pub fn textures(used: &std::collections::HashSet<String>, new: &HashMap<String, (f32, String, bool)>) -> HashMap<String, (String, String)> {
    let mut v: Vec<(&String, &(f32, String, bool))> = new.iter().filter(|(n, _)| !used.contains(*n)).collect();
    v.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(b.0)));
    let rep = |keys: &[&str]| -> Option<(String, String)> {
        // the biggest solid texture of that kind
        let mut c: Vec<_> = new.iter().filter(|(n, i)| !i.2 && keys.iter().any(|k| n.contains(k))).collect();
        c.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(b.0)));
        c.first().map(|(n, i)| ((*n).clone(), i.1.clone()))
    };
    let (brick, wood, metal, any) = (rep(&["b11_brick", "bric"]), rep(&["_wo."]), rep(&["_me.", "_tm."]), rep(&["concrete", "conc"]));
    let mut out = HashMap::new();
    for (k, (n, i)) in v.iter().enumerate() {
        if k < NEW_TEX || i.2 {
            continue; // kept (see-through ones always: another texture would not fit)
        }
        let r = if n.contains("bric") { &brick } else if n.contains("_wo.") { &wood } else if n.contains("_me.") || n.contains("_tm.") { &metal } else { &any };
        if let Some(r) = r {
            out.insert((*n).clone(), r.clone());
        }
    }
    println!("vis33: blockers: {} new textures, {} of them replaced by a common one", v.len(), out.len());
    out
}
