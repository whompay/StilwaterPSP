// SPDX-License-Identifier: Apache-2.0
//! `player.pak`: the retail player (default outfit) for the PSP.
//!
//! Header (64 B): "SWC1", u32 version, u32 bones, u32 verts, u32 indices, u32 draws,
//!   u32 textures, u32 clips, u32 bones_off, verts_off, idx_off, draws_off, tex_off,
//!   clips_off, f32 height, pad.
//! Bone (64 B): i32 parent, pad x3, f32 inverse bind 4x3 (columns x, y, z, w; rig space).
//! Vertex (32 B, GE WEIGHT_8BIT | WEIGHTS8 | TEXTURE_32BITF | NORMAL_8BIT | VERTEX_32BITF):
//!   u8 weight[8] (128 = 1.0, slot k = the batch's bone k), f32 uv[2], i8 normal[3] + pad,
//!   f32 pos[3]. Engine space, bind pose, faces +Z.
//! Batch (32 B): u32 vert_first, u32 vert_count, u32 idx_first, u32 idx_count, u16 texture,
//!   u16 flags (1 = alpha test), u8 bones[8] (rig indices), pad. Indices are relative to
//!   vert_first.
//! Texture (32 B): as stilwater.pak.
//! Clip (64 B): name[32] (e.g. gml1_bs_walk), f32 duration, u32 frames, u32 data_off,
//!   u32 motion_keys, u32 motion_off, f32 fps (0 = 30), pad. Frames at fps: per bone i16 quat xyzw
//!   (/32767), i16 pos xyz (/1024 m), pad (16 B; local, parent-relative, rig space).
//!   Motion keys: f32 t, x, y, z, yaw (the clip's root motion track, for the
//!   movement controller's ClipLib, same decoding as stilwater movement.rs).
//!
//! Palette on the PSP: S * global * inverse_bind * S, S = diag(-1, 1, 1)
//! (sr_anim::mesh_skinning_matrices); checked here against Character::pose.

use crate::texture::{self, PspTexture};
use glam::{Mat4, Quat, Vec3};
use sr_character::{Assets, Character, MaterialKind};
use sr_formats::peg::DecodedTexture;
use std::collections::HashMap;
use std::sync::Arc;

/// s7: 15 (was 30): halves the clip data (~2.5 MB less RAM with creator.pak); the PSP
/// interpolates between keys. Written per clip at +52 (0 in older paks = 30).
pub const FPS: f32 = 15.0;

fn push_u16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn push_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn push_f32(b: &mut Vec<u8>, v: f32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn set_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn align(b: &mut Vec<u8>) {
    while b.len() % 16 != 0 {
        b.push(0);
    }
}

fn motion_track(a: &sr_anim::Anim) -> Vec<[f32; 5]> {
    let Some(m) = &a.motion else { return Vec::new() };
    let mut times: Vec<u16> = m.pos_times.iter().chain(m.rot_times.iter()).copied().collect();
    times.sort_unstable();
    times.dedup();
    times
        .into_iter()
        .map(|tick| {
            let tk = tick as f32;
            let p = m.position_at(tk).unwrap_or(Vec3::ZERO);
            let yaw = m.rotation_at(tk).map_or(0.0, |q| {
                let q = if q.w < 0.0 { -q } else { q };
                2.0 * q.y.atan2(q.w)
            });
            let p = if p.is_finite() { p } else { Vec3::ZERO };
            [tk / sr_anim::TICKS_PER_SECOND, p.x, p.y, p.z, if yaw.is_finite() { yaw } else { 0.0 }]
        })
        .collect()
}

/// Bake a material into one RGBA texture the GE can alpha-test.
fn bake(kind: MaterialKind, tint: [f32; 4], diffuse: Option<&DecodedTexture>, opacity: Option<&DecodedTexture>, soft: bool, blur: usize) -> (usize, usize, Vec<u8>) {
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
    // s31 cs31: the hairline in the opacity map is single-pixel stubble noise: at PSP size it reads as dirt, so the
    // coverage is averaged over ~1/40 of the map first (two box passes)
    let soft_a: Vec<f32> = if soft {
        // hair cards: opacity map; head items (htop / hbear / heyeb ...): the diffuse map's blue channel
        let mut a: Vec<f32> = (0..w * h).map(|i| if kind == MaterialKind::AlphaTest { sample(diffuse, i % w, i / w)[2] } else { let o = sample(opacity, i % w, i / w); (o[0] + o[1] + o[2]) / 3.0 }).collect();
        let r = (w.max(h) / blur.max(1)).max(1) as isize;
        for _ in 0..2 {
            for horizontal in [true, false] {
                let src = a.clone();
                for y in 0..h as isize {
                    for x in 0..w as isize {
                        let (mut s, mut n) = (0.0, 0.0);
                        for k in -r..=r {
                            let (sx, sy) = if horizontal { (x + k, y) } else { (x, y + k) };
                            if sx >= 0 && sy >= 0 && sx < w as isize && sy < h as isize {
                                s += src[(sy * w as isize + sx) as usize];
                                n += 1.0;
                            }
                        }
                        a[(y * w as isize + x) as usize] = s / n;
                    }
                }
            }
        }
        a
    } else {
        Vec::new()
    };
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let d = sample(diffuse, x, y);
            let (rgb, a) = match kind {
                MaterialKind::Hair => {
                    let o = sample(opacity, x, y);
                    let lum = if soft_a.is_empty() { (o[0] + o[1] + o[2]) / 3.0 } else { soft_a[y * w + x] };
                    ([d[0] * tint[0], d[1] * tint[1], d[2] * tint[2]], lum)
                }
                MaterialKind::AlphaTest => {
                    let k = 0.4 + 0.8 * d[0];
                    ([tint[0] * k, tint[1] * k, tint[2] * k], if soft_a.is_empty() { d[2] } else { soft_a[y * w + x] })
                }
                _ => ([d[0] * tint[0], d[1] * tint[1], d[2] * tint[2]], 1.0),
            };
            let px = &mut out[(y * w + x) * 4..][..4];
            for c in 0..3 {
                px[c] = (rgb[c].clamp(0.0, 1.0) * 255.0) as u8;
            }
            // s31 cs31: hair keeps its alpha ramp (the stubbly hairline cut at 50 % = ragged black holes in the scalp)
            px[3] = if soft { (((a - 0.15) * 1.5).clamp(0.0, 1.0) * 255.0) as u8 } else if a >= 0.5 { 255 } else { 0 };
        }
    }
    (w, h, out)
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize) {
    build_inner(packs, out_path, max_tex, None);
}

/// Creator looks: every retail preset (creator.rs) as player_<n>.pak next to `out_path`
/// (looks.pak), plus the looks.pak index:
/// "SWL1", u32 looks, u32 hair colours, then 80 B per look: display[32], file[24],
/// f32 skin saturation, f32 skin luminosity (shader values, 1 = as authored),
/// f32 hair tint rgb, pad; then 48 B per hair colour: name[32], f32 rgb, pad.
pub fn build_looks(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize) {
    let assets = Assets::from_packset(packs.clone());
    let strings = assets.read("US_Strings.txt").ok();
    let Some(cat) = crate::creator::Catalog::load(&assets.tables, strings.as_deref()) else {
        println!("creator tables missing");
        return;
    };
    let dir = std::path::Path::new(out_path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let mut idx = Vec::new();
    idx.extend_from_slice(b"SWL1");
    let mut looks = Vec::new();
    for (i, p) in cat.presets.iter().enumerate() {
        let Some(ch) = cat.character(&assets, p) else {
            println!("  look {}: assemble failed", p.name);
            continue;
        };
        let file = format!("player_{}.pak", i + 1);
        println!("look {} ({}) -> {file}", p.name, p.display);
        build_inner(packs.clone(), dir.join(&file).to_str().unwrap(), max_tex, Some(ch));
        let (sat, lum) = cat.preset_skin(p);
        looks.push((p.display.clone(), file, sat, lum, cat.preset_hair_tint(p)));
    }
    idx.extend_from_slice(&(looks.len() as u32).to_le_bytes());
    idx.extend_from_slice(&(cat.hair_colours.len() as u32).to_le_bytes());
    let fixed = |s: &str, n: usize| {
        let mut b = vec![0u8; n];
        let l = s.len().min(n - 1);
        b[..l].copy_from_slice(&s.as_bytes()[..l]);
        b
    };
    for (display, file, sat, lum, hair) in &looks {
        idx.extend(fixed(display, 32));
        idx.extend(fixed(file, 24));
        for v in [*sat, *lum, hair[0], hair[1], hair[2], 0.0] {
            idx.extend_from_slice(&v.to_le_bytes());
        }
    }
    for c in &cat.hair_colours {
        idx.extend(fixed(&c.name, 32));
        for v in [c.tint[0], c.tint[1], c.tint[2], 0.0] {
            idx.extend_from_slice(&v.to_le_bytes());
        }
    }
    std::fs::write(out_path, &idx).expect("write looks.pak");
    println!("looks: {} presets, {} hair colours", looks.len(), cat.hair_colours.len());
}

/// s31 cs31: PSP_CS31=0 = the old output (hard hair edges, one texture size, LOD by name).
pub fn cs31() -> bool {
    std::env::var("PSP_CS31").map_or(true, |v| v.trim() != "0")
}
/// s31 cs31 (cutscene.rs): the textures of a look (first pass: listed in `seen`) and the sizes chosen for them
/// (material key -> max size; others keep max_tex).
#[derive(Default)]
pub struct CsTex {
    pub seen: Vec<TexReq>,
    pub max: HashMap<String, usize>,
    /// levels bigger than max_tex: (texture index, key, w, h, swizzled texels) -> cs/<name>_h.pak, not in the look
    pub hi: Vec<(u16, String, usize, usize, Vec<u8>)>,
}
#[derive(Clone)]
pub struct TexReq {
    pub key: String,
    pub name: String,
    pub w: usize,
    pub h: usize,
    /// mesh area (m2) and UV units per metre
    pub area: f32,
    pub dens: f32,
}
pub static CS_TEX: std::sync::Mutex<Option<CsTex>> = std::sync::Mutex::new(None);

/// Creator hook: gets the baked character, the source (part, vertex) of every GE vertex and
/// the draw range of every part (mesh, first, count); returns the "CRTR" section.
pub type Extra<'a> = &'a dyn Fn(&Character, &[(u16, u32)], &[(String, u32, u32)]) -> Vec<u8>;

fn build_inner(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize, given: Option<Character>) {
    build_full(packs, out_path, max_tex, given, None);
}

/// s7: set by peds.rs: build_full writes a ped (these clips only, no weapons / melee).
pub static PED_CLIPS: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

pub fn build_full(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize, given: Option<Character>, extra: Option<Extra>) {
    let assets = Assets::from_packset(packs.clone());
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let mut spec = sr_character::assemble::player_spec(&assets).expect("player spec");
    let is_look = given.is_some();
    let mut ch: Character = match given {
        Some(c) => c,
        None => sr_character::assemble::assemble(&assets, &spec).expect("assemble player"),
    };
    let verts0: usize = ch.parts.iter().map(|p| p.vertices.len()).sum();
    println!("player lod0: {} parts, {verts0} verts, {} bones, anim set {}", ch.parts.len(), ch.rig.bones.len(), ch.anim_set);
    if verts0 > 5000 && !is_look {
        spec.lod = 1;
        if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
            let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
            println!("player lod1: {v} verts");
            if v > 0 && v < verts0 {
                ch = c;
            }
        }
    }
    for p in &ch.parts {
        println!("  part {} verts {} tris {} draws {}", p.mesh, p.vertices.len(), p.indices.len() / 3, p.draws.len());
    }
    let decoded = ch.load_textures(&assets);

    // ---- mesh -> GE skinning batches (<= 8 bones each; one weight slot per bone) ----
    let mut verts: Vec<[u8; 32]> = Vec::new();
    let mut indices: Vec<u16> = Vec::new();
    // (vert_first, vert_count, idx_first, idx_count, tex, flags, bones)
    let mut draws: Vec<(u32, u32, u32, u32, u16, u16, [u8; 8])> = Vec::new();
    let mut textures: Vec<(PspTexture, bool)> = Vec::new();
    let mut tex_keys: HashMap<String, u16> = HashMap::new();
    let mut recolour: Vec<u8> = Vec::new();
    let mut soft_tex: Vec<bool> = Vec::new(); // s31 cs31
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut pruned = 0usize;
    let mut ge_src: Vec<(u16, u32)> = Vec::new();
    let mut part_draws: Vec<(String, u32, u32)> = Vec::new();
    for (pi, p) in ch.parts.iter().enumerate() {
        let draw0 = draws.len() as u32;
        // per-vertex (bone, weight) list, normalized, strongest first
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
        for d in &p.draws {
            let m = &p.materials[d.material];
            if m.kind == MaterialKind::Hidden {
                continue;
            }
            let key = format!("{:?}|{:?}|{:?}|{:?}", m.kind, m.diffuse, m.opacity, m.tint);
            let get = |n: &Option<String>| n.as_ref().and_then(|n| decoded.get(&n.to_ascii_lowercase())).map(|t| t.as_ref());
            let key2 = key.clone(); // s31 cs31
            let tex = *tex_keys.entry(key).or_insert_with(|| {
                // desktop look23: the skin materials' warm Diffuse_Color (1, .64, .5) made the player
                // orange; the skin texture carries the tone, so only 25 % of that colour is kept
                let mut tint = m.tint;
                if m.diffuse.as_deref().is_some_and(crate::creator::is_skin_texture) {
                    for c in &mut tint[..3] {
                        *c = 1.0 + (*c - 1.0) * 0.25;
                    }
                }
                let soft = cs31() && matches!(m.kind, MaterialKind::Hair | MaterialKind::AlphaTest); // s31 cs31
                let (mut w, mut h, mut rgba) = bake(m.kind, tint, get(&m.diffuse), get(&m.opacity), soft, if p.mesh.to_ascii_lowercase().starts_with("htop") { 44 } else if m.kind == MaterialKind::AlphaTest { 160 } else { 80 });
                // s31 cs31: glass (sunglasses, windscreens) has no texture: came out as a white sheet
                let glass = cs31() && (m.diffuse.is_none() || m.shader == 0xfcae_7df7) && m.kind == MaterialKind::Opaque && tint[..3].iter().all(|v| *v > 0.75) && CS_TEX.lock().unwrap().is_some();
                let soft = soft || glass;
                if glass {
                    (w, h) = (16, 16);
                    rgba = [52u8, 62, 80, 112].repeat(256);
                }
                // s31 cs31: texture size by screen density
                let base_tex = max_tex;
                let mut max_tex = max_tex;
                if let Some(cs) = CS_TEX.lock().unwrap().as_mut() {
                    let (mut ua, mut wa) = (0.0f64, 0.0f64);
                    for d2 in p.draws.iter().filter(|x| x.material == d.material) {
                        for t in p.indices[d2.first as usize..(d2.first + d2.count) as usize].chunks_exact(3) {
                            let v = |i: usize| &p.vertices[t[i] as usize];
                            let (a, b, c) = (v(0), v(1), v(2));
                            let e = |x: [f32; 3], y: [f32; 3]| Vec3::from(x) - Vec3::from(y);
                            wa += e(b.position, a.position).cross(e(c.position, a.position)).length() as f64 * 0.5;
                            ua += (((b.uv[0] - a.uv[0]) * (c.uv[1] - a.uv[1]) - (c.uv[0] - a.uv[0]) * (b.uv[1] - a.uv[1])).abs()) as f64 * 0.5;
                        }
                    }
                    if let Some(m) = cs.max.get(&key2) {
                        max_tex = *m;
                    }
                    cs.seen.push(TexReq { key: key2.clone(), name: m.diffuse.as_deref().unwrap_or("").to_ascii_lowercase(), w, h, area: wa as f32, dens: if wa > 1e-9 { (ua / wa).sqrt() as f32 } else { 0.0 } });
                }
                let mut t = texture::convert_ex(w, h, &rgba, max_tex, soft, if max_tex > base_tex { 5 } else { 4 });
                if max_tex > base_tex {
                    // s31 cs31: the big levels go to the scene's _h.pak (loaded one by one while RAM allows)
                    let mut lock = CS_TEX.lock().unwrap();
                    while t.w.max(t.h) > base_tex && t.levels.len() > 1 {
                        let l = t.levels.remove(0);
                        if let Some(cs) = lock.as_mut() {
                            cs.hi.push((textures.len() as u16, key2.clone(), t.w, t.h, l));
                        }
                        t.w /= 2;
                        t.h /= 2;
                    }
                }
                let alpha = (m.kind != MaterialKind::Opaque || glass) && t.alpha;
                soft_tex.push(soft && alpha);
                textures.push((t, alpha));
                // creator looks: skin (4) / hair (8) palettes are recoloured on the PSP
                recolour.push(if is_look { crate::creator::recolour_flag(&p.mesh, m.kind, m.diffuse.as_deref()) } else { 0 });
                (textures.len() - 1) as u16
            });
            let flags = textures[tex as usize].1 as u16 | (soft_tex[tex as usize] as u16) << 1; // s31 cs31: 2 = soft (blended) hair
            // group triangles into batches
            let mut batches: Vec<(Vec<u8>, Vec<([u32; 3], usize)>)> = Vec::new();
            let mut cur: (Vec<u8>, Vec<([u32; 3], usize)>) = (Vec::new(), Vec::new());
            for t in p.indices[d.first as usize..(d.first + d.count) as usize].chunks_exact(3) {
                let t = [t[0], t[1], t[2]];
                let mut keep = 4;
                let tri_bones = loop {
                    let mut b: Vec<u8> = Vec::new();
                    for &i in &t {
                        for (j, _) in influences(i, keep) {
                            if !b.contains(&j) {
                                b.push(j);
                            }
                        }
                    }
                    if b.len() <= 8 || keep == 1 {
                        break b;
                    }
                    keep -= 1;
                    pruned += 1;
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
                cur.1.push((t, keep));
            }
            if !cur.1.is_empty() {
                batches.push(cur);
            }
            for (bones, tris) in batches {
                let vert_first = verts.len() as u32;
                let idx_first = indices.len() as u32;
                let mut local: HashMap<u32, u16> = HashMap::new();
                for (t, keep) in &tris {
                    for &i in t {
                        let li = *local.entry(i).or_insert_with(|| {
                            let v = &p.vertices[i as usize];
                            let mut b = [0u8; 32];
                            let mut w = [0u8; 8];
                            for (j, wt) in influences(i, *keep) {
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
                            lo = lo.min(Vec3::from(v.position));
                            hi = hi.max(Vec3::from(v.position));
                            verts.push(b);
                            ge_src.push((pi as u16, i));
                            (verts.len() as u32 - 1 - vert_first) as u16
                        });
                        indices.push(li);
                    }
                }
                let mut bs = [0u8; 8];
                bs[..bones.len()].copy_from_slice(&bones);
                draws.push((vert_first, verts.len() as u32 - vert_first, idx_first, indices.len() as u32 - idx_first, tex, flags, bs));
            }
        }
        part_draws.push((p.mesh.to_ascii_lowercase(), draw0, draws.len() as u32 - draw0));
    }
    println!("player: {} GE verts, {} tris, {} skinning batches, {} textures, {} weight prunes, height {:.2}", verts.len(), indices.len() / 3, draws.len(), textures.len(), pruned, hi.y - lo.y);

    // ---- weapons (meshes, hand attachment, retail clips) ----
    // s7 peds: a ped pak (peds.rs) = mesh + its own few clips, no weapons / melee
    let ped_clips: Option<Vec<String>> = PED_CLIPS.lock().unwrap().clone();
    let mut wpn = crate::weapons::collect(&assets, &packs, &tables, &ch.rig);
    if ped_clips.is_some() && crate::weapons::CS_ITEMS.lock().unwrap().is_none() { // s15 cine15: cutscene looks keep their held items
        wpn.list.clear();
    }
    let mut wpn_tex: Vec<Option<u16>> = Vec::new();
    for w in &wpn.list {
        wpn_tex.push(w.texture.as_ref().map(|(tw, th, rgba)| {
            textures.push((texture::convert(*tw, *th, rgba, 64), w.alpha));
            (textures.len() - 1) as u16
        }));
    }

    // ---- clips the movement controller can ask for ----
    let set = "gml1";
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let inv_bind = ch.rig.inverse_bind();
    let mut clips: Vec<(String, sr_anim::Anim)> = Vec::new();
    let shorts: Vec<String> = if ped_clips.is_some() { Vec::new() } else { stilwater_move::sr1::clip::all().into_iter().map(String::from).collect() };
    for name in ped_clips.iter().flatten() {
        match assets.anim(name) {
            Ok(a) => clips.push((name.clone(), a)),
            Err(_) => println!("  no ped clip {name}"),
        }
    }
    for short in &shorts {
        let name = format!("{set}_{short}");
        if clips.iter().any(|c| c.0 == name) {
            continue;
        }
        match assets.anim(&name) {
            Ok(a) => clips.push((name, a)),
            Err(_) => println!("  no clip {name}"),
        }
    }
    for name in wpn.list.iter().flat_map(|w| w.clips.iter().flatten()) {
        if clips.iter().any(|c| c.0 == *name) {
            continue;
        }
        match assets.anim(name) {
            Ok(a) => clips.push((name.clone(), a)),
            Err(_) => println!("  no weapon clip {name}"),
        }
    }
    // unarmed melee moves (melee.rs) and their clips
    let melee_moves = if ped_clips.is_some() { Vec::new() } else { crate::melee::book(&tables) };
    for m in &melee_moves {
        if clips.iter().any(|c| c.0 == m.clip) {
            continue;
        }
        match assets.anim(&m.clip) {
            Ok(a) => clips.push((m.clip.clone(), a)),
            Err(_) => println!("  no melee clip {}", m.clip),
        }
    }
    // check the PSP palette formula against the desktop one
    if let Some((n, a)) = clips.iter().find(|c| c.0.ends_with("bs_run")) {
        let t = a.duration() * 0.37;
        let want = ch.pose(a, t);
        let local = a.sample_local_trs(&ch.rig, t);
        let mut global: Vec<Mat4> = Vec::new();
        for (i, (q, p)) in local.iter().enumerate() {
            let m = Mat4::from_rotation_translation(*q, *p);
            global.push(match ch.rig.bones[i].parent { Some(pi) => global[pi] * m, None => m });
        }
        let err = global.iter().zip(&inv_bind).zip(&want).map(|((g, ib), w)| (s * *g * *ib * s - *w).to_cols_array().iter().map(|x| x.abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
        println!("palette check {n}: max error {err:.6}");
    }

    // ---- write ----
    let mut b = vec![0u8; 64];
    b[0..4].copy_from_slice(b"SWC1");
    set_u32(&mut b, 4, 3);
    align(&mut b);
    let bones_off = b.len();
    for (i, bone) in ch.rig.bones.iter().enumerate() {
        push_u32(&mut b, bone.parent.map_or(u32::MAX, |p| p as u32));
        b.extend_from_slice(&[0u8; 12]);
        let c = inv_bind[i].to_cols_array();
        for col in 0..4 {
            for row in 0..3 {
                push_f32(&mut b, c[col * 4 + row]);
            }
        }
    }
    align(&mut b);
    let verts_off = b.len();
    for v in &verts {
        b.extend_from_slice(v);
    }
    align(&mut b);
    let idx_off = b.len();
    for i in &indices {
        push_u16(&mut b, *i);
    }
    align(&mut b);
    let draws_off = b.len();
    for (vf, vc, ifst, ic, tex, flags, bones) in &draws {
        for v in [vf, vc, ifst, ic] {
            push_u32(&mut b, *v);
        }
        push_u16(&mut b, *tex);
        push_u16(&mut b, *flags);
        b.extend_from_slice(bones);
        push_u32(&mut b, 0);
    }
    // textures
    let mut tex_rec = Vec::new();
    for (t, _) in &textures {
        align(&mut b);
        let clut = b.len() as u32;
        for c in &t.clut {
            push_u32(&mut b, *c);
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
    for (ti, ((t, alpha), (clut, lv))) in textures.iter().zip(&tex_rec).enumerate() {
        push_u16(&mut b, t.w as u16);
        push_u16(&mut b, t.h as u16);
        b.push(lv.len() as u8);
        b.push(*alpha as u8 | recolour.get(ti).copied().unwrap_or(0));
        push_u16(&mut b, 0);
        push_u32(&mut b, *clut);
        for i in 0..5 {
            push_u32(&mut b, lv.get(i).copied().unwrap_or(0));
        }
    }
    // clip data
    let nb = ch.rig.bones.len();
    let mut clip_rec = Vec::new();
    let mut total_frames = 0;
    for (name, a) in &clips {
        let dur = a.duration().max(1.0 / FPS);
        let frames = (dur * FPS).ceil() as u32 + 1;
        align(&mut b);
        let data_off = b.len() as u32;
        for f in 0..frames {
            let t = (f as f32 / FPS).min(dur);
            for (q, p) in a.sample_local_trs(&ch.rig, t) {
                let q = if q.w < 0.0 { -q } else { q }.normalize();
                for c in [q.x, q.y, q.z, q.w] {
                    push_u16(&mut b, (c.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16);
                }
                for c in [p.x, p.y, p.z] {
                    push_u16(&mut b, (c * 1024.0).round().clamp(-32767.0, 32767.0) as i16 as u16);
                }
                push_u16(&mut b, 0);
            }
        }
        total_frames += frames;
        align(&mut b);
        let motion = motion_track(a);
        let motion_off = b.len() as u32;
        for k in &motion {
            for v in k {
                push_f32(&mut b, *v);
            }
        }
        clip_rec.push((name.clone(), dur, frames, data_off, motion.len() as u32, motion_off));
    }
    align(&mut b);
    let clips_off = b.len();
    for (name, dur, frames, data_off, mk, mo) in &clip_rec {
        let mut n = [0u8; 32];
        n[..name.len().min(31)].copy_from_slice(&name.as_bytes()[..name.len().min(31)]);
        b.extend_from_slice(&n);
        push_f32(&mut b, *dur);
        push_u32(&mut b, *frames);
        push_u32(&mut b, *data_off);
        push_u32(&mut b, *mk);
        push_u32(&mut b, *mo);
        push_f32(&mut b, FPS);
        b.extend_from_slice(&[0u8; 8]);
    }
    for (i, v) in [nb, verts.len(), indices.len(), draws.len(), textures.len(), clip_rec.len(), bones_off, verts_off, idx_off, draws_off, tex_off, clips_off].iter().enumerate() {
        set_u32(&mut b, 8 + i * 4, *v as u32);
    }
    b[56..60].copy_from_slice(&(hi.y - lo.y).to_le_bytes());
    // weapons section (weapons.rs)
    let mut geo = Vec::new();
    for w in &wpn.list {
        align(&mut b);
        let vo = b.len() as u32;
        for v in &w.verts {
            b.extend_from_slice(v);
        }
        align(&mut b);
        let io = b.len() as u32;
        for i in &w.indices {
            push_u16(&mut b, *i);
        }
        geo.push((vo, io));
    }
    align(&mut b);
    let wo = b.len() as u32;
    push_u32(&mut b, wpn.list.len() as u32);
    push_u32(&mut b, wpn.hand_bone as u32);
    push_u32(&mut b, wpn.upper_bone as u32);
    push_u32(&mut b, 0);
    for c in [wpn.tag.x_axis, wpn.tag.y_axis, wpn.tag.z_axis, wpn.tag.w_axis] {
        for k in 0..3 {
            push_f32(&mut b, c[k]);
        }
    }
    let clip_idx = |n: &Option<String>| -> u16 { n.as_ref().and_then(|n| clip_rec.iter().position(|c| c.0 == *n)).map_or(0xffff, |i| i as u16) };
    for (k, w) in wpn.list.iter().enumerate() {
        let start = b.len();
        let mut nm = [0u8; 24];
        nm[..w.name.len().min(23)].copy_from_slice(&w.name.as_bytes()[..w.name.len().min(23)]);
        b.extend_from_slice(&nm);
        for v in [geo[k].0, w.verts.len() as u32, geo[k].1, w.indices.len() as u32] {
            push_u32(&mut b, v);
        }
        push_u16(&mut b, wpn_tex[k].unwrap_or(0xffff));
        push_u16(&mut b, w.alpha as u16);
        for c in w.muzzle.to_array() {
            push_f32(&mut b, c);
        }
        for c in &w.clips {
            push_u16(&mut b, clip_idx(c));
        }
        push_u16(&mut b, 0);
        push_u32(&mut b, w.mag);
        push_u32(&mut b, w.max_rounds);
        push_f32(&mut b, w.refire_s);
        push_u32(&mut b, w.pellets);
        push_f32(&mut b, w.cone_deg);
        push_u32(&mut b, w.auto as u32);
        b.resize(start + 128, 0);
    }
    set_u32(&mut b, 60, wo);
    println!("player clips: {} ({} frames, {} bones) -> {} KiB", clip_rec.len(), total_frames, nb, b.len() / 1024);
    // creator section + trailer ("CRTR", offset), before the melee section (creator_pak.rs)
    if let Some(f) = extra {
        while b.len() % 16 != 0 {
            b.push(0);
        }
        let co = b.len() as u32;
        let sec = f(&ch, &ge_src, &part_draws);
        b.extend_from_slice(&sec);
        while b.len() % 4 != 0 {
            b.push(0);
        }
        b.extend_from_slice(b"CRTR");
        b.extend_from_slice(&co.to_le_bytes());
        println!("creator section: {} KiB", sec.len() / 1024);
    }
    // melee section + trailer ("MELE", offset) at the very end (melee.rs)
    while b.len() % 16 != 0 {
        b.push(0);
    }
    let mo = b.len() as u32;
    let sec = crate::melee::section(&melee_moves, |n| clips.iter().position(|c| c.0 == n));
    b.extend_from_slice(&sec);
    b.extend_from_slice(b"MELE");
    b.extend_from_slice(&mo.to_le_bytes());
    std::fs::write(out_path, &b).expect("write player.pak");
    let _ = Quat::IDENTITY;
}
