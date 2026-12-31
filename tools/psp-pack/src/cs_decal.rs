// SPDX-License-Identifier: Apache-2.0
//! s29 cs29 (USER HW test: "the grafitti isn't visible at all" in the opening cutscene): cutscene-authored decals,
//! a port of the desktop cutscene/tag118.rs (VERIFIED retail byte decode there, docs/agent_notes/tag118.md):
//! cs_<scene>_01..09.effect_xbox2 (WB17) mesh objects whose diffuse is a `cut_*` texture and whose mesh is one thin
//! x-quad = tss_intro's ROLLERZ tag (Cut_RollerzTag.tga, 2.83 x 1.48 m, on the brick wall behind the Vice Kings).
//! Written to `<out dir>/<scene>_d.pak` (no file when the scene has none):
//!   0 "SWCD", 4 version 1, 8 count, 12 0; per decal at 16 + i * 96: 4 corners (x, y, z, u, v) f32 in ENGINE world
//!   space (80 B), front normal xyz f32 (12 B), texture offset u32 (4 B).
//!   texture block (16-aligned): u16 w, u16 h, u16 levels, u16 flags (1 = alpha cut-out), 8 B 0, CLUT 256 x u32
//!   (GE 8888), then the swizzled 8-bit levels (each 16-aligned).
//! Corner order / uv = tag118 (u 1 at z-min, v 0 at the top). GUESSED (PSP): push 2.5 cm off the wall (16-bit depth;
//! desktop 1.5 cm), alpha threshold 128 (desktop cutoff 0.35).

use glam::{Quat, Vec3};

const PUSH: f32 = 0.025;

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn bef(b: &[u8], o: usize) -> Option<f32> {
    be32(b, o).map(f32::from_bits)
}

struct Decal {
    effect: String,
    texture: String,
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
    lo: Vec3,
    hi: Vec3,
}

/// desktop tag118::decals (same parse).
fn decals(effect: &str, b: &[u8]) -> Vec<Decal> {
    let mut out = Vec::new();
    if b.get(0..4) != Some(b"WB17") {
        return out;
    }
    let (Some(n), Some(off)) = (be32(b, 0x20), be32(b, 0x24)) else { return out };
    if n > 64 {
        return out;
    }
    let recs: Vec<[u32; 12]> = (0..n as usize)
        .filter_map(|i| {
            let o = off as usize + i * 0x30;
            let mut w = [0u32; 12];
            for (k, x) in w.iter_mut().enumerate() {
                *x = be32(b, o + k * 4)?;
            }
            Some(w)
        })
        .collect();
    for (i, w) in recs.iter().enumerate() {
        let def = w[11] as usize;
        let end = recs.get(i + 1).map_or(b.len().min(def + 0x400), |x| x[4] as usize).min(b.len()).min(def + 0x400);
        if def >= end {
            continue;
        }
        let mut names = Vec::new();
        let mut cur = Vec::new();
        for &c in &b[def..end] {
            if (0x20..0x7f).contains(&c) {
                cur.push(c);
                continue;
            }
            if cur.len() >= 5 {
                let s = String::from_utf8_lossy(&cur).to_ascii_lowercase();
                if s.ends_with(".tga") {
                    names.push(s);
                }
            }
            cur.clear();
        }
        let Some(diffuse) = names.into_iter().find(|t| !t.starts_with("missing") && !t.contains("normal")) else { continue };
        if !diffuse.starts_with("cut_") {
            continue;
        }
        let key = |o: u32, k: usize| bef(b, o as usize + 4 + k * 4);
        let (Some(px), Some(py), Some(pz)) = (key(w[4], 0), key(w[4], 1), key(w[4], 2)) else { continue };
        let q = (|| Some(Quat::from_xyzw(key(w[6], 0)?, key(w[6], 1)?, key(w[6], 2)?, key(w[6], 3)?)))().unwrap_or(Quat::IDENTITY);
        let s = (|| Some(Vec3::new(key(w[8], 0)?, key(w[8], 1)?, key(w[8], 2)?)))().unwrap_or(Vec3::ONE);
        let f = |k: usize| bef(b, def + 0x264 + k * 4).unwrap_or(f32::NAN);
        let (lo, hi) = (Vec3::new(f(0), f(1), f(2)), Vec3::new(f(3), f(4), f(5)));
        let ext = hi - lo;
        let ok = lo.is_finite() && hi.is_finite() && ext.min_element() >= 0.0 && ext.x < 0.05 && ext.y > 0.1 && ext.z > 0.1 && ext.max_element() < 20.0;
        println!("  decal {effect} object {i}: {diffuse} pos ({px:.3},{py:.3},{pz:.3}) rot {q:.3?} scale {s:.2?} bbox {lo:.4?}..{hi:.4?} -> {}", if ok { "quad decal" } else { "skipped (not a thin x quad)" });
        if !ok {
            continue;
        }
        let rot = if q.is_finite() && (q.length() - 1.0).abs() < 0.01 { q } else { Quat::IDENTITY };
        out.push(Decal { effect: effect.to_owned(), texture: diffuse, pos: Vec3::new(px, py, pz), rot, scale: s, lo, hi });
    }
    out
}

fn align16(b: &mut Vec<u8>) {
    while b.len() % 16 != 0 {
        b.push(0);
    }
}

/// Write `<out_dir>/<stem>_d.pak`. `map` = slate-local game point -> engine world, `dir` = direction.
pub fn write(assets: &sr_character::Assets, out_dir: &str, stem: &str, map: &dyn Fn(Vec3) -> Vec3, dir: &dyn Fn(Vec3) -> Vec3, max_tex: usize) {
    let mut all = Vec::new();
    for k in 1..=9 {
        let name = format!("cs_{}_{k:02}.effect_xbox2", stem.to_ascii_lowercase());
        let Ok(b) = assets.read(&name) else { continue };
        all.extend(decals(&name, &b));
    }
    let path = format!("{out_dir}/{stem}_d.pak");
    let mut quads: Vec<([[f32; 5]; 4], Vec3, crate::texture::PspTexture)> = Vec::new();
    for d in &all {
        let peg = d.effect.replace(".effect_xbox2", ".peg_xbox2");
        let Some(t) = assets.texture(&[peg.clone()], &d.texture) else {
            println!("  decal {}: texture NOT found in {peg} (skipped)", d.texture);
            continue;
        };
        let tex = crate::texture::convert(t.width, t.height, &t.rgba, max_tex);
        let xm = (d.lo.x + d.hi.x) * 0.5 - PUSH;
        let lp = |y: f32, z: f32| map(d.pos + d.rot * (d.scale * Vec3::new(xm, y, z)));
        let n = dir(d.rot * Vec3::NEG_X).normalize_or_zero();
        let c = [(d.hi.y, d.lo.z, 1.0, 0.0), (d.lo.y, d.lo.z, 1.0, 1.0), (d.hi.y, d.hi.z, 0.0, 0.0), (d.lo.y, d.hi.z, 0.0, 1.0)];
        let corners = c.map(|(y, z, u, v)| {
            let p = lp(y, z);
            [p.x, p.y, p.z, u, v]
        });
        println!("  decal {} ({}x{} -> {}x{} alpha {}): world corners {:.2?} normal {n:.2?}", d.texture, t.width, t.height, tex.w, tex.h, tex.alpha, corners.map(|c| [c[0], c[1], c[2]]));
        quads.push((corners, n, tex));
    }
    if quads.is_empty() {
        println!("cutscene {stem}: no decals");
        return;
    }
    let mut b = Vec::new();
    b.extend_from_slice(b"SWCD");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&(quads.len() as u32).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    let table = b.len();
    b.resize(table + quads.len() * 96, 0);
    for (i, (corners, n, tex)) in quads.iter().enumerate() {
        align16(&mut b);
        let toff = b.len() as u32;
        let mut rec = Vec::with_capacity(96);
        for c in corners {
            for v in c {
                rec.extend_from_slice(&v.to_le_bytes());
            }
        }
        for v in [n.x, n.y, n.z] {
            rec.extend_from_slice(&v.to_le_bytes());
        }
        rec.extend_from_slice(&toff.to_le_bytes());
        b[table + i * 96..table + i * 96 + 96].copy_from_slice(&rec);
        for v in [tex.w as u16, tex.h as u16, tex.levels.len() as u16, tex.alpha as u16] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[0u8; 8]);
        for c in &tex.clut {
            b.extend_from_slice(&c.to_le_bytes());
        }
        for l in &tex.levels {
            align16(&mut b);
            b.extend_from_slice(l);
        }
    }
    std::fs::write(&path, &b).expect("write decal pak");
    println!("cutscene {stem}: wrote {path} ({} decals, {} KiB)", quads.len(), b.len() / 1024);
}
