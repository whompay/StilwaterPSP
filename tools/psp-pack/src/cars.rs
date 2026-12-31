// SPDX-License-Identifier: Apache-2.0
//! s7: cars for the PSP. `psp-pack <packfiles> cars <out dir> [max_tex]` writes
//! `car_<n>.pak` + `cars.txt` for a few retail street cars (desktop traffic.rs AMBIENT_CARS):
//! the `.car_xbox2` mesh (sr-vehicle `Car`: body + every visible part except the interior,
//! placed in car space; wheels included, static), its diffuse textures (own PEG, then
//! always_loaded.peg_xbox2 like the desktop entities.rs load_car) and a few handling
//! numbers from vehicles.xtbl for the PSP's arcade car model (src/cars.rs).
//!
//! Layout (little endian):
//!   header 96 B: "SWV1", u32 version 1, u32 verts, u32 indices, u32 draws, u32 textures,
//!     u32 verts_off, idx_off, draws_off, tex_off, f32 bbox_min[3], bbox_max[3],
//!     f32 mass (kg), max_speed (m/s), steer (deg), wheelbase (m), track (m), wheel radius (m)
//!   vertex 24 B (GE TEXTURE_32BITF | NORMAL_8BIT | VERTEX_32BITF): f32 u, v, i8 normal[3] +
//!     pad, f32 pos[3] (engine space, car forward = +Z)
//!   index u16
//!   draw 16 B: u32 first index, u32 count, u16 texture (0xffff = none), u16 flags (1 = body
//!     paint: the PSP multiplies by the car's colour, 2 = glass, 4 = alpha test),
//!     u32 colour (RGBA8, the material tint)
//!   texture 32 B: as player.pak.
//! GUESSED: Maximum_Speed in mph (the desktop sim's max_speed_scale guess), glass colour.

use crate::texture;
use sr_formats::peg;
use sr_vehicle::assemble::Car;
use sr_vehicle::car::PartKind;
use sr_vehicle::material::{DIFFUSE, MIRROR_SHADER, PAINT2_SHADER, PAINT_SHADER, WINDOW_SHADER};
use std::collections::HashMap;

pub const CARS: [&str; 3] = ["car_4dr_standard08", "car_2dr_compact01", "car_4dr_taxi01"];
const BASE_PAINT_COLOR: u32 = 0x3e34_4564;
const DIFFUSE_COLOR: u32 = 0x03e0_b860;

fn constant4(car: &Car, m: usize, hash: u32) -> Option<[f32; 4]> {
    car.materials.get(m)?.constants.iter().find(|(h, _)| *h == hash).map(|(_, v)| *v)
}

/// desktop drive.rs body_paint: the carpaint colour group with the most triangles.
fn body_paint(car: &Car, g: &sr_vehicle::Geometry) -> Option<[f32; 4]> {
    let mut groups: Vec<([f32; 4], usize)> = Vec::new();
    for &(_, count, mat) in &g.draws {
        let m = mat as usize;
        if car.materials.get(m).is_none_or(|x| x.shader != PAINT_SHADER && x.shader != PAINT2_SHADER) {
            continue;
        }
        let Some(c) = constant4(car, m, BASE_PAINT_COLOR) else { continue };
        match groups.iter_mut().find(|(b, _)| (0..3).all(|i| (b[i] - c[i]).abs() < 0.01)) {
            Some(gr) => gr.1 += count as usize,
            None => groups.push((c, count as usize)),
        }
    }
    groups.into_iter().max_by_key(|g| g.1).map(|g| g.0)
}

fn textures(packs: &sr_formats::vpp::PackSet, name: &str, wanted: &[String]) -> HashMap<String, (usize, usize, Vec<u8>)> {
    let mut out = HashMap::new();
    let mut take = |data: &[u8]| {
        let Ok(entries) = peg::entries(data) else { return };
        for e in entries {
            let key = e.name.to_ascii_lowercase();
            if !wanted.contains(&key) || out.contains_key(&key) {
                continue;
            }
            if key.starts_with("misc-white") {
                out.insert(key, (1, 1, vec![255; 4]));
                continue;
            }
            if let Ok(t) = peg::decode(data, &e) {
                out.insert(key, (t.width as usize, t.height as usize, t.rgba));
            }
        }
    };
    if let Ok(d) = packs.read(&format!("{name}.peg_xbox2")) {
        take(&d);
    }
    if let Ok(d) = packs.read("always_loaded.peg_xbox2") {
        take(&d);
    }
    out
}

/// Vertex clustering per draw (material): vertices snap to a `cell` grid, triangles that
/// collapse are dropped. Cheap stand-in for the LODs the car files do not have.
fn cluster(g: &sr_vehicle::Geometry, cell: f32) -> sr_vehicle::Geometry {
    let mut out = sr_vehicle::Geometry::default();
    for &(first, count, mat) in &g.draws {
        let mut map: HashMap<(i32, i32, i32), u32> = HashMap::new();
        let mut acc: Vec<([f32; 3], [f32; 3], [f32; 2], f32)> = Vec::new();
        let base = out.positions.len() as u32;
        let mut remap = |i: u32, acc: &mut Vec<([f32; 3], [f32; 3], [f32; 2], f32)>| -> u32 {
            let p = g.positions[i as usize];
            let k = ((p[0] / cell).floor() as i32, (p[1] / cell).floor() as i32, (p[2] / cell).floor() as i32);
            let idx = *map.entry(k).or_insert_with(|| {
                acc.push(([0.0; 3], [0.0; 3], g.uvs.get(i as usize).copied().unwrap_or([0.0; 2]), 0.0));
                (acc.len() - 1) as u32
            });
            let a = &mut acc[idx as usize];
            let n = g.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]);
            for c in 0..3 {
                a.0[c] += p[c];
                a.1[c] += n[c];
            }
            a.3 += 1.0;
            idx
        };
        let first_idx = out.indices.len() as u32;
        for t in g.indices[first as usize..(first + count) as usize].chunks_exact(3) {
            let r = [remap(t[0], &mut acc), remap(t[1], &mut acc), remap(t[2], &mut acc)];
            if r[0] != r[1] && r[1] != r[2] && r[0] != r[2] {
                out.indices.extend(r.iter().map(|x| x + base));
            }
        }
        for (p, n, uv, w) in acc {
            out.positions.push([p[0] / w, p[1] / w, p[2] / w]);
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            out.normals.push([n[0] / l, n[1] / l, n[2] / l]);
            out.uvs.push(uv);
        }
        let n = out.indices.len() as u32 - first_idx;
        if n > 0 {
            out.draws.push((first_idx, n, mat));
        }
    }
    out.uvs1 = out.uvs.clone();
    out
}

/// Target triangles per car (the PSP city frame is ~50k).
const CAR_TRIS: usize = 2500;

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

pub fn build(packs: std::sync::Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    build_named(packs, out_dir, &CARS, "car", max_tex, Some("cars.txt")); // s18 miss18: split (same output)
}

/// s18 miss18: `<prefix>_<n>.pak` for the retail cars `names` (+ the index file); returns the paks written.
pub fn build_named(packs: std::sync::Arc<sr_formats::vpp::PackSet>, out_dir: &str, names: &[&str], prefix: &str, max_tex: usize, index_file: Option<&str>) -> usize {
    let mut written = 0usize;
    std::fs::create_dir_all(out_dir).expect("out dir");
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let packs: &sr_formats::vpp::PackSet = &packs;
    let mut index = String::new();
    for (n, name) in names.iter().enumerate() {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else {
            println!("car {name}: not found");
            continue;
        };
        let car = match Car::from_file(name, &data) {
            Ok(c) => c,
            Err(e) => {
                println!("car {name}: {e}");
                continue;
            }
        };
        // body + visible parts, no interior
        let mut g = car.body.clone();
        for p in car.parts.iter().filter(|p| p.visible && p.kind != PartKind::Interior) {
            let mut pg = p.geometry.clone();
            pg.transform(&p.world);
            g.append(&pg);
        }
        let full = g.indices.len() / 3;
        // merge draws with the same look (texture, paint / glass, tint) before reducing:
        // fewer, bigger groups reduce better and draw with fewer GE calls
        let look_of = |m: usize| -> (Option<String>, u32, u32) {
            let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
            let c = constant4(&car, m, BASE_PAINT_COLOR).or_else(|| constant4(&car, m, DIFFUSE_COLOR)).unwrap_or([1.0; 4]);
            let q = |v: f32| (v.clamp(0.0, 1.0) * 31.0) as u32;
            (car.diffuse_texture(m).map(str::to_ascii_lowercase), shader, q(c[0]) | q(c[1]) << 5 | q(c[2]) << 10)
        };
        let mut groups: Vec<((Option<String>, u32, u32), u16, Vec<u32>)> = Vec::new();
        for &(first, count, mat) in &g.draws {
            let k = look_of(mat as usize);
            // drop triangles reaching > 30 cm outside the car's box (a stray ground plane drew a
            // long black spike across the road)
            let inside = |i: u32| {
                let p = g.positions[i as usize];
                (0..3).all(|k| p[k] >= car.bbox_min[k] - 0.3 && p[k] <= car.bbox_max[k] + 0.3)
            };
            let tri: Vec<u32> = g.indices[first as usize..(first + count) as usize].chunks_exact(3).filter(|t| t.iter().all(|i| inside(*i))).flatten().copied().collect();
            let tri = &tri[..];
            match groups.iter_mut().find(|x| x.0 == k) {
                Some(x) => x.2.extend_from_slice(tri),
                None => groups.push((k, mat, tri.to_vec())),
            }
        }
        let mut gm = g.clone();
        gm.indices.clear();
        gm.draws.clear();
        for (_, mat, idx) in &groups {
            let f = gm.indices.len() as u32;
            gm.indices.extend_from_slice(idx);
            gm.draws.push((f, idx.len() as u32, *mat));
        }
        let g = gm;
        let mut cell = 0.02f32;
        let mut red = cluster(&g, cell);
        while red.indices.len() / 3 > CAR_TRIS && cell < 0.4 {
            cell *= 1.25;
            red = cluster(&g, cell);
        }
        println!("  {name}: {full} -> {} tris (cell {:.0} mm)", red.indices.len() / 3, cell * 1000.0);
        let g = red;
        if g.positions.len() >= 65536 {
            println!("car {name}: {} verts, too many for u16 indices", g.positions.len());
            continue;
        }
        let paint = body_paint(&car, &g);
        let mut wanted: Vec<String> = (0..car.materials.len()).filter_map(|m| car.diffuse_texture(m)).map(|s| s.to_ascii_lowercase()).collect();
        wanted.sort();
        wanted.dedup();
        let decoded = textures(packs, name, &wanted);
        let mut tex: Vec<(String, texture::PspTexture)> = Vec::new();
        let mut draws: Vec<(u32, u32, u16, u16, u32)> = Vec::new();
        for &(first, count, mat) in &g.draws {
            let m = mat as usize;
            let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
            let diffuse = car.diffuse_texture(m).map(str::to_ascii_lowercase);
            let glass = diffuse.is_none() && (shader == WINDOW_SHADER || shader == MIRROR_SHADER || car.materials.get(m).is_some_and(|x| x.texture(DIFFUSE).is_none()));
            let is_paint = (shader == PAINT_SHADER || shader == PAINT2_SHADER)
                && match (paint, constant4(&car, m, BASE_PAINT_COLOR)) {
                    (Some(b), Some(c)) => (0..3).all(|i| (b[i] - c[i]).abs() < 0.01),
                    _ => shader == PAINT_SHADER,
                };
            // desktop car_tint (gamma-space constants, kept in gamma for the PSP's 8-bit colour)
            let tint = if glass {
                [0.12, 0.14, 0.17, 0.75]
            } else if is_paint {
                [1.0; 4]
            } else {
                let c = constant4(&car, m, BASE_PAINT_COLOR).or_else(|| constant4(&car, m, DIFFUSE_COLOR)).unwrap_or(if diffuse.is_none() { [0.75; 4] } else { [1.0; 4] });
                [c[0], c[1], c[2], 1.0]
            };
            let rgba = tint.iter().enumerate().fold(0u32, |a, (i, c)| a | (((c.clamp(0.0, 1.0) * 255.0).round() as u32) << (i * 8)));
            let t = diffuse.as_ref().and_then(|d| {
                if let Some(i) = tex.iter().position(|(n, _)| n == d) {
                    return Some(i as u16);
                }
                let (w, h, px) = decoded.get(d)?;
                tex.push((d.clone(), texture::convert(*w, *h, px, max_tex)));
                Some((tex.len() - 1) as u16)
            });
            let alpha = t.is_some_and(|i| tex[i as usize].1.alpha);
            let flags = u16::from(is_paint) | u16::from(glass) << 1 | u16::from(alpha) << 2;
            draws.push((first, count, t.unwrap_or(0xffff), flags, rgba));
        }
        // handling (vehicles.xtbl)
        let h = sr_vehicle::handling::HandlingParams::get(&tables, name).ok();
        let mass = h.as_ref().map_or(1400.0, |h| h.mass);
        let max_speed = h.as_ref().map_or(40.0, |h| h.max_speed * 0.447).clamp(15.0, 50.0);
        let steer = h.as_ref().map_or(35.0, |h| h.steering.max_angle).clamp(15.0, 45.0);
        let zs: Vec<f32> = car.wheels.iter().map(|w| w.position.z).collect();
        let xs: Vec<f32> = car.wheels.iter().map(|w| w.position.x).collect();
        let span = |v: &[f32]| v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min);
        let wheelbase = if zs.len() >= 2 { span(&zs) } else { 2.7 };
        let track = if xs.len() >= 2 { span(&xs) } else { 1.5 };
        let radius = car.wheels.first().map_or(0.35, |w| w.radius);
        // ---- write ----
        let mut b = vec![0u8; 96];
        b[0..4].copy_from_slice(b"SWV1");
        set_u32(&mut b, 4, 1);
        for (i, v) in [g.positions.len(), g.indices.len(), draws.len(), tex.len()].iter().enumerate() {
            set_u32(&mut b, 8 + i * 4, *v as u32);
        }
        let fl = |b: &mut Vec<u8>, at: usize, v: f32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        for k in 0..3 {
            fl(&mut b, 40 + k * 4, car.bbox_min[k]);
            fl(&mut b, 52 + k * 4, car.bbox_max[k]);
        }
        for (i, v) in [mass, max_speed, steer, wheelbase, track, radius].iter().enumerate() {
            fl(&mut b, 64 + i * 4, *v);
        }
        align(&mut b);
        let vo = b.len();
        for i in 0..g.positions.len() {
            let uv = g.uvs.get(i).copied().unwrap_or([0.0; 2]);
            push_f32(&mut b, uv[0]);
            push_f32(&mut b, uv[1]);
            let nm = g.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            for c in nm {
                b.push((c.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8);
            }
            b.push(0);
            for c in g.positions[i] {
                push_f32(&mut b, c);
            }
        }
        align(&mut b);
        let io = b.len();
        for i in &g.indices {
            push_u16(&mut b, *i as u16);
        }
        align(&mut b);
        let dro = b.len();
        for (first, count, t, flags, rgba) in &draws {
            push_u32(&mut b, *first);
            push_u32(&mut b, *count);
            push_u16(&mut b, *t);
            push_u16(&mut b, *flags);
            push_u32(&mut b, *rgba);
        }
        let mut rec = Vec::new();
        for (_, t) in &tex {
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
            rec.push((clut, lv));
        }
        align(&mut b);
        let to = b.len();
        for ((_, t), (clut, lv)) in tex.iter().zip(&rec) {
            push_u16(&mut b, t.w as u16);
            push_u16(&mut b, t.h as u16);
            b.push(lv.len() as u8);
            b.push(t.alpha as u8 | (t.bpp4 as u8) << 1);
            push_u16(&mut b, 0);
            push_u32(&mut b, *clut);
            for i in 0..5 {
                push_u32(&mut b, lv.get(i).copied().unwrap_or(0));
            }
        }
        for (i, v) in [vo, io, dro, to].iter().enumerate() {
            set_u32(&mut b, 24 + i * 4, *v as u32);
        }
        let file = format!("{prefix}_{n}.pak");
        std::fs::write(format!("{out_dir}/{file}"), &b).expect("write car pak");
        written += 1;
        let missing = wanted.iter().filter(|w| !decoded.contains_key(*w)).count();
        println!(
            "car {n} {name}: {} verts {} tris {} draws {} textures ({missing} missing), mass {mass:.0} max {max_speed:.1} m/s steer {steer:.0} wheelbase {wheelbase:.2} track {track:.2} r {radius:.2}, bbox {:?}..{:?}, {} KiB",
            g.positions.len(),
            g.indices.len() / 3,
            draws.len(),
            tex.len(),
            car.bbox_min,
            car.bbox_max,
            b.len() / 1024
        );
        index += &format!("{file} {name}\n");
    }
    if let Some(f) = index_file {
        std::fs::write(format!("{out_dir}/{f}"), &index).expect("cars.txt");
    }
    written
}
