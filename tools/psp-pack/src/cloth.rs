// SPDX-License-Identifier: Apache-2.0
//! s17 cloth17: `cloth.pak` = retail player clothing for the PSP clothing stores.
//!
//! File: "SWK0", u32 text_len, text (UTF-8 lines), zero pad to 16, then blobs (absolute offsets).
//! Text lines:
//!   `T key=value`                     store strings (US_Strings)
//!   `L slot label`                    slot tab label (slots: see SLOTS)
//!   `B off len res|pc_body`           pc_body regions creator.pak does not draw (region per draw)
//!   `K vid,vid,..`                    body regions creator.pak's body already draws
//!   `P stem`                          creator.pak default-outfit parts (hidden once the outfit differs)
//!   `V stem vid,vid,..`               region ids of a creator.pak head part (hair: hidden when a worn item obscures one)
//!   `E slot price off len res default obscure,..|item|variant`  one catalog entry (item + colour)
//! Blob ("SWK1", offsets relative to the blob):
//!   +4 nverts, +8 nidx, +12 ndraws, +16 ntex, +20 verts_off, +24 idx_off, +28 draws_off, +32 tex_off,
//!   +36 res (= morph_off: bytes kept in RAM), +40 morph targets, +44 morph bytes, pad to 64.
//!   Vertex 32 B and texture 32 B as player.pak (player.rs). Draw 32 B: u32 vert_first, vert_count,
//!   idx_first, idx_count, u16 tex, u16 flags (1 alpha), u8 bones[8] (rig), u16 region (VID), pad.
//!   Morph section (streamed at load, applied with the creator look's weights, not kept): per target
//!   u32 hash, u32 count, count x (u16 GE vertex, i16 dx, dy, dz) (m x 8192) - creator_pak.rs format.

use crate::creator_core::{CreatorCatalog, mesh_stem};
use crate::texture::{self, PspTexture};
use sr_character::assemble::{CharacterSpec, ItemSpec, assemble};
use sr_character::{Assets, Character, MaterialKind, xbox_name};
use sr_formats::peg::DecodedTexture;
use sr_tables::TableSet;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Runtime slots (cloth.rs SLOTS must match).
pub const SLOTS: [&str; 12] = ["hat", "glasses", "undershirt", "overshirt", "coat", "pants", "underwear", "socks", "shoes", "necklace", "wristl", "wristr"];
const LABELS: [&str; 12] = ["HATS", "GLASSES", "SHIRTS", "JERSEYS", "JACKETS", "PANTS", "UNDERWEAR", "SOCKS", "SHOES", "CHAINS", "WRISTBANDS", "WRISTBANDS"];
/// Sloppy Seconds-style stock (customization_items names) per slot, with the preferred wear-option suffixes.
const PICKS: &[(&str, usize, &[&str])] = &[
    ("baseball caps", 0, &["_f"]),
    ("doo rag", 0, &[""]),
    ("bandanas", 0, &["_f", "_b"]),
    ("generic sunglasses", 1, &[""]),
    ("large round glasses/sunglasses", 1, &[""]),
    ("t-shirts", 2, &["_th", "_cl"]),
    ("tank tops", 2, &["_th", "_cl"]),
    ("muscle shirts", 2, &["_th", "_cl"]),
    ("basketball jerseys", 3, &["_cl"]),
    ("baseball jerseys", 3, &["_cl", "_op"]),
    ("football jerseys", 3, &["_cl"]),
    ("denim jackets", 4, &["_no", "_nc"]),
    ("track jackets", 4, &["_no", "_nc", "_op"]),
    ("hoodies", 4, &["_nod", "_nou", "_no"]),
    ("baggy jeans", 5, &["_nh", "_nl"]),
    ("sweat pants", 5, &["_nh", "_nl"]),
    ("basketball shorts", 5, &["_nh", "_nl"]),
    ("boxers", 6, &[""]),
    ("short socks", 7, &[""]),
    ("sneakers", 8, &[""]),
    ("basketball shoes", 8, &[""]),
    ("hiking boots", 8, &[""]),
    ("short chain", 9, &["_b", "_c"]),
    ("cotton wrist bands", 10, &[""]),
];
const MAX_VARIANTS: usize = 6;
const DIRECT: &str = "cloth17";

fn strings(bytes: &[u8]) -> HashMap<String, String> {
    let text = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        bytes.iter().map(|&b| b as char).collect()
    };
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                map.insert(k.to_ascii_lowercase(), v.trim_end_matches('\r').trim().to_string());
            }
        }
    }
    map
}

fn pretty(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in s.chars() {
        let c = if c == '_' { ' ' } else { c };
        out.push(if up { c.to_ascii_uppercase() } else { c });
        up = c == ' ';
    }
    out
}

/// player.rs bake (copy: kept private there).
fn bake(kind: MaterialKind, tint: [f32; 4], diffuse: Option<&DecodedTexture>, opacity: Option<&DecodedTexture>) -> (usize, usize, Vec<u8>) {
    let (w, h) = [diffuse, opacity].iter().flatten().map(|t| (t.width, t.height)).max().unwrap_or((16, 16));
    let sample = |t: Option<&DecodedTexture>, x: usize, y: usize| -> [f32; 4] {
        match t {
            Some(t) => {
                let (sx, sy) = (x * t.width / w, y * t.height / h);
                let p = &t.rgba[(sy * t.width + sx) * 4..][..4];
                [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
            }
            None => [1.0; 4],
        }
    };
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let d = sample(diffuse, x, y);
            let (rgb, a) = match kind {
                MaterialKind::Hair => {
                    let o = sample(opacity, x, y);
                    ([d[0] * tint[0], d[1] * tint[1], d[2] * tint[2]], (o[0] + o[1] + o[2]) / 3.0)
                }
                MaterialKind::AlphaTest => {
                    let k = 0.4 + 0.8 * d[0];
                    ([tint[0] * k, tint[1] * k, tint[2] * k], d[2])
                }
                _ => ([d[0] * tint[0], d[1] * tint[1], d[2] * tint[2]], 1.0),
            };
            let px = &mut out[(y * w + x) * 4..][..4];
            for c in 0..3 {
                px[c] = (rgb[c].clamp(0.0, 1.0) * 255.0) as u8;
            }
            px[3] = if a >= 0.5 { 255 } else { 0 };
        }
    }
    (w, h, out)
}

fn u32le(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn align(b: &mut Vec<u8>) {
    while b.len() % 16 != 0 {
        b.push(0);
    }
}

/// Region id (VID) + material of every triangle of `mesh` at `lod` (sorted vertex triple -> (id, material)).
/// The material: among the range's alternatives the one whose id is the crc of a word of `variant`
/// (multi-material variants like "cap_blue bill_white" / hoodies name one material per word), else
/// the range's first (sr-character build_part takes the whole name only).
fn tri_info(assets: &Assets, mesh: &str, lod: usize, variant: Option<&str>) -> HashMap<[u32; 3], (u32, usize)> {
    let mut out = HashMap::new();
    let Ok(bytes) = assets.read(&xbox_name(mesh, "cmesh_xbox2")) else { return out };
    let Ok(m) = sr_character::cmesh::parse(&bytes) else { return out };
    let si = lod.min(m.submeshes.len().saturating_sub(1));
    let Some(sub) = m.submeshes.get(si) else { return out };
    let Ok(strip) = m.strip(&bytes, si) else { return out };
    let mut words: HashSet<u32> = variant.map(|v| v.split_whitespace().map(sr_character::assemble::morph_hash).collect()).unwrap_or_default();
    if let Some(v) = variant {
        words.insert(sr_character::assemble::morph_hash(v));
    }
    let mut alts: HashMap<(u32, u32), Vec<(u32, u16)>> = HashMap::new();
    for r in &sub.regions {
        for it in &r.items {
            alts.entry((it.first_index, it.index_count)).or_default().push((r.id, it.material));
        }
    }
    for ((first, count), l) in alts {
        let pick = l.iter().find(|(_, mi)| m.materials.get(*mi as usize).is_some_and(|mm| words.contains(&mm.id))).or(l.first()).copied().unwrap();
        let mut tri = Vec::new();
        sr_character::cmesh::strip_to_list(&strip, first as usize, count as usize, &mut tri);
        for t in tri.chunks_exact(3) {
            let mut k = [t[0], t[1], t[2]];
            k.sort_unstable();
            out.insert(k, (pick.0, pick.1 as usize));
        }
    }
    out
}

/// Region ids only (body, hair).
fn tri_regions(assets: &Assets, mesh: &str, lod: usize) -> HashMap<[u32; 3], u32> {
    tri_info(assets, mesh, lod, None).into_iter().map(|(k, v)| (k, v.0)).collect()
}

fn spec_for(rig: &str, mesh: &str, variant: Option<&str>, morph: Option<String>, weights: Vec<(u32, f32)>) -> CharacterSpec {
    CharacterSpec {
        name: DIRECT.into(),
        rig: rig.into(),
        anim_set: "GML1".into(),
        items: vec![ItemSpec { mesh: mesh.into(), variant: variant.map(str::to_string), morph }],
        npc: None,
        lod: 0,
        morph_weights: weights,
    }
}

/// One GE blob of a single-part character. `keep(region)` filters triangles.
fn blob(assets: &Assets, ch: &Character, info: &HashMap<[u32; 3], (u32, usize)>, keep: &dyn Fn(u32) -> bool, max_tex: usize, deltas: &[(u32, Vec<(u32, [f32; 3])>)]) -> (Vec<u8>, usize, usize) {
    let p = &ch.parts[0];
    let decoded = ch.load_textures(assets);
    let mut verts: Vec<[u8; 32]> = Vec::new();
    let mut src: Vec<u32> = Vec::new();
    let mut indices: Vec<u16> = Vec::new();
    let mut draws: Vec<(u32, u32, u32, u32, u16, u16, [u8; 8], u16)> = Vec::new();
    let mut textures: Vec<(PspTexture, bool, u8)> = Vec::new();
    let mut tex_keys: HashMap<String, u16> = HashMap::new();
    let influences = |i: u32, keep: usize| -> Vec<(u8, f32)> {
        let v = &p.vertices[i as usize];
        let mut w: Vec<(u8, f32)> = (0..4).filter(|&k| v.weights[k] > 1e-3).map(|k| (v.joints[k], v.weights[k])).collect();
        w.sort_by(|a, b| b.1.total_cmp(&a.1));
        w.truncate(keep.max(1));
        let t: f32 = w.iter().map(|x| x.1).sum::<f32>().max(1e-6);
        w.iter_mut().for_each(|x| x.1 /= t);
        if w.is_empty() {
            w.push((0, 1.0));
        }
        w
    };
    // triangles grouped by (material, region): material from tri_info (variant words), else the draw's
    let mut groups: Vec<((usize, u32), Vec<[u32; 3]>)> = Vec::new();
    for d in &p.draws {
        for t in p.indices[d.first as usize..(d.first + d.count) as usize].chunks_exact(3) {
            let mut k = [t[0], t[1], t[2]];
            k.sort_unstable();
            let (r, mi) = info.get(&k).copied().unwrap_or((0, d.material));
            let mi = if mi < p.materials.len() { mi } else { d.material };
            if !keep(r) || p.materials[mi].kind == MaterialKind::Hidden {
                continue;
            }
            match groups.iter_mut().find(|(g, _)| *g == (mi, r)) {
                Some((_, l)) => l.push([t[0], t[1], t[2]]),
                None => groups.push(((mi, r), vec![[t[0], t[1], t[2]]])),
            }
        }
    }
    // variant tint: the last material carrying a word's id colours them all (build_part rule)
    let mut mats = p.materials.clone();
    for g in &groups {
        let id = mats[g.0.0].id;
        if let Some(last) = mats.iter().rposition(|m| m.id == id) {
            let tint = mats[last].tint;
            mats[g.0.0].tint = tint;
        }
    }
    for ((mi, region), tris) in groups {
        let m = &mats[mi];
        let skin = m.diffuse.as_deref().is_some_and(crate::creator::is_skin_texture);
        let key = format!("{:?}|{:?}|{:?}|{:?}", m.kind, m.diffuse, m.opacity, m.tint);
        let get = |n: &Option<String>| n.as_ref().and_then(|n| decoded.get(&n.to_ascii_lowercase())).map(|t| t.as_ref());
        let tex = *tex_keys.entry(key).or_insert_with(|| {
            let mut tint = m.tint;
            if skin {
                for c in &mut tint[..3] {
                    *c = 1.0 + (*c - 1.0) * 0.25;
                }
            }
            let (w, h, rgba) = bake(m.kind, tint, get(&m.diffuse), get(&m.opacity));
            let t = texture::convert(w, h, &rgba, max_tex);
            let alpha = m.kind != MaterialKind::Opaque && t.alpha;
            textures.push((t, alpha, if skin { 4 } else { 0 }));
            (textures.len() - 1) as u16
        });
        let flags = textures[tex as usize].1 as u16;
        {
            let mut batches: Vec<(Vec<u8>, Vec<([u32; 3], usize)>)> = Vec::new();
            let mut cur: (Vec<u8>, Vec<([u32; 3], usize)>) = (Vec::new(), Vec::new());
            for t in tris {
                let mut keepn = 4;
                let tri_bones = loop {
                    let mut b: Vec<u8> = Vec::new();
                    for &i in &t {
                        for (j, _) in influences(i, keepn) {
                            if !b.contains(&j) {
                                b.push(j);
                            }
                        }
                    }
                    if b.len() <= 8 || keepn == 1 {
                        break b;
                    }
                    keepn -= 1;
                };
                let mut union = cur.0.clone();
                for j in &tri_bones {
                    if !union.contains(j) {
                        union.push(*j);
                    }
                }
                if union.len() > 8 {
                    batches.push(core::mem::take(&mut cur));
                    union = tri_bones;
                }
                cur.0 = union;
                cur.1.push((t, keepn));
            }
            if !cur.1.is_empty() {
                batches.push(cur);
            }
            for (bones, tris) in batches {
                let vert_first = verts.len() as u32;
                let idx_first = indices.len() as u32;
                let mut local: HashMap<u32, u16> = HashMap::new();
                for (t, keepn) in &tris {
                    for &i in t {
                        let li = *local.entry(i).or_insert_with(|| {
                            let v = &p.vertices[i as usize];
                            let mut b = [0u8; 32];
                            let mut w = [0u8; 8];
                            for (j, wt) in influences(i, *keepn) {
                                let slot = bones.iter().position(|x| *x == j).unwrap();
                                w[slot] = (wt * 128.0).round() as u8;
                            }
                            let sum: i32 = w.iter().map(|&x| x as i32).sum();
                            let big = (0..8).max_by_key(|&k| w[k]).unwrap();
                            w[big] = (w[big] as i32 + 128 - sum).clamp(0, 255) as u8;
                            b[0..8].copy_from_slice(&w);
                            for k in 0..2 {
                                b[8 + k * 4..12 + k * 4].copy_from_slice(&v.uv[k].to_le_bytes());
                            }
                            for k in 0..3 {
                                b[16 + k] = (v.normal[k].clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
                            }
                            for k in 0..3 {
                                b[20 + k * 4..24 + k * 4].copy_from_slice(&v.position[k].to_le_bytes());
                            }
                            verts.push(b);
                            src.push(i);
                            (verts.len() as u32 - 1 - vert_first) as u16
                        });
                        indices.push(li);
                    }
                }
                let mut bs = [0u8; 8];
                bs[..bones.len()].copy_from_slice(&bones);
                draws.push((vert_first, verts.len() as u32 - vert_first, idx_first, indices.len() as u32 - idx_first, tex, flags, bs, region as u16));
            }
        }
    }
    // ---- write ----
    let mut b = vec![0u8; 64];
    b[0..4].copy_from_slice(b"SWK1");
    let set = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let verts_off = b.len();
    for v in &verts {
        b.extend_from_slice(v);
    }
    align(&mut b);
    let idx_off = b.len();
    for i in &indices {
        b.extend_from_slice(&i.to_le_bytes());
    }
    align(&mut b);
    let draws_off = b.len();
    for (vf, vc, ifi, ic, tex, flags, bones, region) in &draws {
        for v in [vf, vc, ifi, ic] {
            u32le(&mut b, *v);
        }
        b.extend_from_slice(&tex.to_le_bytes());
        b.extend_from_slice(&flags.to_le_bytes());
        b.extend_from_slice(bones);
        b.extend_from_slice(&region.to_le_bytes());
        b.extend_from_slice(&[0, 0]);
    }
    let mut tex_rec = Vec::new();
    for (t, _, _) in &textures {
        align(&mut b);
        let clut = b.len() as u32;
        for c in &t.clut {
            u32le(&mut b, *c);
        }
        let mut lv = Vec::new();
        for l in &t.levels {
            align(&mut b);
            lv.push(b.len() as u32);
            b.extend_from_slice(l);
        }
        tex_rec.push((clut, lv));
    }
    align(&mut b);
    let tex_off = b.len();
    for ((t, alpha, rc), (clut, lv)) in textures.iter().zip(&tex_rec) {
        b.extend_from_slice(&(t.w as u16).to_le_bytes());
        b.extend_from_slice(&(t.h as u16).to_le_bytes());
        b.push(lv.len() as u8);
        b.push(*alpha as u8 | *rc);
        b.extend_from_slice(&[0, 0]);
        u32le(&mut b, *clut);
        for i in 0..5 {
            u32le(&mut b, lv.get(i).copied().unwrap_or(0));
        }
    }
    align(&mut b);
    let res = b.len();
    // morph section: source vertex -> GE vertices
    let mut map: HashMap<u32, Vec<u16>> = HashMap::new();
    for (g, s) in src.iter().enumerate() {
        map.entry(*s).or_default().push(g as u16);
    }
    let mut nt = 0u32;
    for (h, l) in deltas {
        let mut e: Vec<u8> = Vec::new();
        let mut count = 0u32;
        for (vi, d) in l {
            for g in map.get(vi).into_iter().flatten() {
                e.extend_from_slice(&g.to_le_bytes());
                for c in d {
                    e.extend_from_slice(&((c * 8192.0).round().clamp(-32767.0, 32767.0) as i16).to_le_bytes());
                }
                count += 1;
            }
        }
        if count > 0 {
            u32le(&mut b, *h);
            u32le(&mut b, count);
            b.extend_from_slice(&e);
            nt += 1;
        }
    }
    align(&mut b);
    let morph_bytes = b.len() - res;
    for (at, v) in [(4, verts.len()), (8, indices.len()), (12, draws.len()), (16, textures.len()), (20, verts_off), (24, idx_off), (28, draws_off), (32, tex_off), (36, res), (40, nt as usize), (44, morph_bytes)] {
        set(&mut b, at, v as u32);
    }
    assert!(verts.len() < 65536);
    (b, res, verts.len())
}

/// Per source vertex morph deltas of `mesh` for every target hash (assembled alone at weight 1).
fn deltas_for(assets: &Assets, rig: &str, mesh: &str, variant: Option<&str>, morph: &Option<String>, hashes: &[u32]) -> Vec<(u32, Vec<(u32, [f32; 3])>)> {
    let Some(_) = morph else { return Vec::new() };
    let Ok(base) = assemble(assets, &spec_for(rig, mesh, variant, morph.clone(), Vec::new())) else { return Vec::new() };
    let b: Vec<[f32; 3]> = base.parts[0].vertices.iter().map(|v| v.position).collect();
    let mut out = Vec::new();
    for &h in hashes {
        let Ok(c) = assemble(assets, &spec_for(rig, mesh, variant, morph.clone(), vec![(h, 1.0)])) else { continue };
        let p = &c.parts[0];
        if p.vertices.len() != b.len() {
            continue;
        }
        let l: Vec<(u32, [f32; 3])> = p
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let d = [v.position[0] - b[i][0], v.position[1] - b[i][1], v.position[2] - b[i][2]];
                d.iter().any(|x| x.abs() > 1.0 / 8192.0).then_some((i as u32, d))
            })
            .collect();
        if !l.is_empty() {
            out.push((h, l));
        }
    }
    out
}

/// player_cust Obscured_VIDs of (mesh, variant): exact variant, else the mesh's first component.
fn obscured(t: &sr_tables::Table, mesh: &str, variant: &str) -> Vec<u32> {
    let want = mesh_stem(mesh);
    let mut best: Option<Vec<u32>> = None;
    for slot in t.records() {
        let Some(comps) = slot.child("Components") else { continue };
        for c in comps.children_named("Component") {
            if c.text_at("Mesh_name/Filename").map(mesh_stem).as_deref() != Some(want.as_str()) {
                continue;
            }
            let vids: Vec<u32> = c.child("Obscured_VIDs").map(|o| o.children_named("Obscured_VID").filter_map(|v| v.text_at("VID")).filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
            if c.text_at("Variant_name").is_some_and(|v| v.trim().eq_ignore_ascii_case(variant)) {
                return vids;
            }
            if best.is_none() {
                best = Some(vids);
            }
        }
    }
    best.unwrap_or_default()
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize) {
    let t0 = std::time::Instant::now();
    let assets = Assets::from_packset(packs.clone());
    let tables = TableSet::from_packset(packs.clone());
    let strs = packs.read("US_Strings.txt").map(|b| strings(&b)).unwrap_or_default();
    let s = |k: &str| strs.get(&k.to_ascii_lowercase()).cloned();
    let rig = sr_character::assemble::player_spec(&assets).map(|p| p.rig).unwrap_or_else(|_| "PC.rigx".into());
    let cat = CreatorCatalog::build(&tables, packs.read("US_Strings.txt").ok().as_deref()).expect("creator tables");
    let mut hashes: Vec<u32> = cat.morphs.iter().filter(|m| m.keys.iter().all(|k| k.variable.is_none())).flat_map(|m| m.keys.iter().map(|k| k.hash)).collect();
    hashes.sort_unstable();
    hashes.dedup();
    let items_t = tables.get("customization_items").expect("customization_items");
    let cust = tables.get("player_cust").expect("player_cust");
    let defaults: Vec<(String, String, String)> = tables
        .get("customization_default_items")
        .map(|t| t.records().iter().filter_map(|r| r.child("Defaults_List")).flat_map(|l| l.children_named("Default")).filter_map(|d| Some((d.text_at("Item")?.to_string(), mesh_stem(d.text_at("Wear_Option")?), d.text_at("Variant")?.to_string()))).collect())
        .unwrap_or_default();
    println!("cloth: {} morph hashes, defaults {:?}", hashes.len(), defaults);
    let mut text = String::new();
    for k in ["HUD_PRESS_BLANK_TO_BLANK", "STORE_TEXT_CONFIRM_PURCHASE_FULL", "STORE_TITLE_PURCHASING", "CLOTHES_STORE_TITLE", "STORE_WORN", "STORE_OWNED"] {
        if let Some(v) = s(k) {
            text.push_str(&format!("T {k}={v}\n"));
        }
    }
    for (i, l) in LABELS.iter().enumerate() {
        text.push_str(&format!("L {i} {l}\n"));
    }
    let mut blobs: Vec<u8> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut max_res = 0usize;
    let mut mesh_deltas: HashMap<String, Vec<(u32, Vec<(u32, [f32; 3])>)>> = HashMap::new();
    // ---- default-outfit obscure -> body regions creator.pak draws ----
    let mut hide_default: HashSet<u32> = HashSet::new();
    for (_, m, v) in &defaults {
        hide_default.extend(obscured(&cust, m, v));
        text.push_str(&format!("P {m}\n"));
    }
    let body_info = tri_info(&assets, "pc_body", 0, None);
    let all_body: HashSet<u32> = body_info.values().map(|v| v.0).collect();
    let kept: Vec<u32> = {
        let mut k: Vec<u32> = all_body.iter().copied().filter(|r| !hide_default.contains(r)).collect();
        k.sort_unstable();
        k
    };
    println!("cloth: pc_body regions {:?}, kept by creator.pak {:?}", { let mut a: Vec<_> = all_body.iter().collect(); a.sort(); a }, kept);
    text.push_str(&format!("K {}\n", kept.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")));
    {
        let morph = Some("pc_body_pc.morph_xbox2".to_string());
        let ch = assemble(&assets, &spec_for(&rig, "pc_body", None, morph.clone(), Vec::new())).expect("pc_body");
        let d = deltas_for(&assets, &rig, "pc_body", None, &morph, &hashes);
        let kept2 = kept.clone();
        let (bb, res, nv) = blob(&assets, &ch, &body_info, &move |r| !kept2.contains(&r), max_tex.max(128), &d);
        let off = 0usize;
        println!("cloth: body blob {} B (res {res}, {nv} verts)", bb.len());
        let mut br: Vec<u32> = all_body.iter().copied().filter(|r| !kept.contains(r)).collect();
        br.sort_unstable();
        lines.push(format!("B {} {} {res} {}|pc_body", off, bb.len(), br.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")));
        max_res = max_res.max(res);
        blobs.extend_from_slice(&bb);
    }
    // head parts' regions (hair under hats)
    let mut head_v: Vec<String> = Vec::new();
    for h in cat.hair.iter().filter_map(|h| h.choice.mesh.clone()) {
        let st = mesh_stem(&h);
        let mut ids: Vec<u32> = tri_regions(&assets, &st, 0).values().copied().collect::<HashSet<_>>().into_iter().filter(|&x| x != 0).collect();
        ids.sort_unstable();
        if !ids.is_empty() && !head_v.contains(&st) {
            text.push_str(&format!("V {st} {}\n", ids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")));
            head_v.push(st);
        }
    }
    // ---- catalog ----
    let mut entries = 0;
    for (name, slot, prefs) in PICKS {
        let Some(rec) = items_t.records().iter().find(|r| r.text_at("Name").is_some_and(|n| n.eq_ignore_ascii_case(name))) else {
            println!("  cloth: no item '{name}'");
            continue;
        };
        let display = rec.text_at("DisplayName").and_then(&s).unwrap_or_else(|| pretty(name));
        let wears: Vec<String> = rec.child("Wear_Options").map(|w| w.children_named("Wear_Option").filter_map(|o| o.text_at("Mesh_Name")).map(mesh_stem).collect()).unwrap_or_default();
        let def = defaults.iter().find(|(i, _, _)| i.eq_ignore_ascii_case(name));
        let mesh = def.map(|d| d.1.clone()).or_else(|| prefs.iter().find_map(|p| wears.iter().find(|w| p.is_empty() || w.ends_with(p)).cloned())).or_else(|| wears.first().cloned());
        let Some(mesh) = mesh.filter(|m| assets.exists(&format!("{m}.cmesh_xbox2"))) else {
            println!("  cloth: '{name}' no mesh in {wears:?}");
            continue;
        };
        let mut vars: Vec<(String, String, i32)> = rec
            .child("Variants")
            .map(|v| v.children_named("Variant").filter_map(|x| Some((x.text_at("Variant_Name")?.to_string(), x.text_at("Name").and_then(&s).unwrap_or_default(), x.f32_at("Price").unwrap_or(0.0) as i32))).collect())
            .unwrap_or_default();
        if vars.is_empty() {
            vars.push(("Default".into(), String::new(), rec.f32_at("Price").unwrap_or(50.0) as i32));
        }
        // the default variant first, then the rest up to MAX_VARIANTS
        if let Some(d) = def {
            if let Some(i) = vars.iter().position(|v| v.0.eq_ignore_ascii_case(&d.2)) {
                let v = vars.remove(i);
                vars.insert(0, v);
            }
        }
        vars.truncate(MAX_VARIANTS);
        let morph = {
            let m = format!("{mesh}_pc.morph_xbox2");
            assets.exists(&m).then_some(m)
        };
        for (vi, (var, vdisp, price)) in vars.iter().enumerate() {
            let Ok(ch) = assemble(&assets, &spec_for(&rig, &mesh, Some(var), morph.clone(), Vec::new())) else {
                println!("  cloth: assemble {mesh} {var} failed");
                continue;
            };
            let d = mesh_deltas.entry(mesh.clone()).or_insert_with(|| deltas_for(&assets, &rig, &mesh, Some(var), &morph, &hashes)).clone();
            let info = tri_info(&assets, &mesh, 0, Some(var));
            let (bb, res, nv) = blob(&assets, &ch, &info, &|_| true, max_tex, &d);
            let ob = obscured(&cust, &mesh, var);
            let off = blobs.len();
            let is_def = def.is_some() && vi == 0;
            let vdisp = vdisp.replace("???", "").trim().to_string();
            let ascii = vdisp.chars().all(|c| (' '..='~').contains(&c));
            let vname = if !vdisp.is_empty() && ascii {
                vdisp.clone()
            } else if !vdisp.is_empty() {
                vdisp.chars().filter(|c| (' '..='~').contains(c)).collect::<String>().trim().to_string()
            } else {
                pretty(&var.replace('_', " "))
            };
            let mut regs: Vec<u32> = info.values().map(|v| v.0).collect::<HashSet<_>>().into_iter().collect();
            regs.sort_unstable();
            let ob_s = if ob.is_empty() { "-".to_string() } else { ob.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") };
            lines.push(format!(
                "E {slot} {price} {off} {} {res} {} {ob_s} {}|{display}|{vname}",
                bb.len(),
                is_def as u8,
                regs.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
            ));
            println!("  cloth: {name} / {var} ({mesh}): {} B, res {res} B, {nv} verts, {} morph targets, obscures {:?}", bb.len(), d.len(), ob);
            max_res = max_res.max(res);
            blobs.extend_from_slice(&bb);
            entries += 1;
        }
    }
    // absolute offsets: header + text + pad
    let mut out = Vec::new();
    let mut full = text.clone();
    for l in &lines {
        full.push_str(l);
        full.push('\n');
    }
    // fix offsets: blobs start after the header + text; text length depends on the numbers -> two passes
    let mut base = 0usize;
    for _ in 0..3 {
        let mut t2 = text.clone();
        for l in &lines {
            let mut parts: Vec<String> = l.splitn(2, '|').next().unwrap().split(' ').map(str::to_string).collect();
            let tail = l.splitn(2, '|').nth(1).unwrap_or("");
            let oi = if parts[0] == "B" { 1 } else { 3 };
            let o: usize = parts[oi].parse().unwrap();
            parts[oi] = (o + base).to_string();
            t2.push_str(&parts.join(" "));
            t2.push('|');
            t2.push_str(tail);
            t2.push('\n');
        }
        let nb = (8 + t2.len()).div_ceil(16) * 16;
        full = t2;
        if nb == base {
            break;
        }
        base = nb;
    }
    out.extend_from_slice(b"SWK0");
    out.extend_from_slice(&(full.len() as u32).to_le_bytes());
    out.extend_from_slice(full.as_bytes());
    while out.len() < base {
        out.push(0);
    }
    assert_eq!(out.len(), base, "cloth header size");
    out.extend_from_slice(&blobs);
    std::fs::write(out_path, &out).expect("write cloth.pak");
    println!("cloth: wrote {out_path}: {entries} entries, {} bytes, text {} B, largest resident blob {max_res} B, in {:.1}s", out.len(), full.len(), t0.elapsed().as_secs_f32());
}
