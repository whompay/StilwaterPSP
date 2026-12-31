// SPDX-License-Identifier: Apache-2.0
//! s12 int12: walk-in store interiors (`interiors.pak`), the church.rs pattern generalised.
//!
//! SR1 keeps every store interior in a *variant* chunk (`sr_chunk02_liquor` ...; desktop
//! stilwater interiors.rs table, centres VERIFIED there by teleports). The PSP draws the
//! city from the `_al` layer (closed boxes, no interiors). Per store this writes one
//! section: the variant chunk + the full-detail exterior pieces inside the store's hide
//! rectangle (simplified, small CLUT textures, swing doors left out = open), and fine
//! collision tiles (ground.pak format) for the rectangle without ground.pak's
//! "building interiors stay solid" rule.
//!
//! `psp-pack <packfiles> interiors [out.pak] [inspect]`

use sr_formats::vpp::PackSet;
use crate::church::{area, centroid, is_wall, qem};
use crate::pak::{BatchOut, CellOut, HeightMap, PakBuilder, TexOut, VertOut};
use crate::{V, light, stem, texture};

/// Store hide rectangles for stilwater.pak (main.rs splits the `_al` triangles whose centroid
/// is inside and above `y` into records of their own, marked [`mark`]; src/interior.rs skips
/// them while the store's interior is drawn). (SHOPS index, x0, z0, x1, z1, y). Written by
/// `psp-pack interiors` (its log prints the lines); a store missing here is built with its
/// computed rectangle but the city then still draws its closed `_al` shell.
pub const HIDES: &[(u8, [f32; 4], f32)] = &[
];

/// stilwater.pak: store rectangle the (sub-divided) `_al` triangle centroid is in (index into
/// HIDES + 1; 0 = none).
pub fn hide_id(x: f32, y: f32, z: f32) -> u8 {
    for (k, (_, r, hy)) in HIDES.iter().enumerate() {
        if y > *hy && x >= r[0] && x < r[2] && z >= r[1] && z < r[3] {
            return k as u8 + 1;
        }
    }
    0
}

/// Marked draw distance of a store record: whole metres + 0.25 (church: + 0.5).
pub fn mark(far: f32) -> f32 {
    far.floor() + 0.25
}

/// (variant chunk, centre GAME space, navpoint inside) from desktop interiors.rs (Kind::Shop).
pub const SHOPS: &[(&str, [f32; 3], &str)] = &[
    ("sr_chunk02_gunshop", [-666.57, -2.51, 120.17], "amb_saintsrow_clud_gunshop3"),
    ("sr_chunk02_liquor", [-703.10, -3.24, 42.99], "shops_sr_city_$nav003"),
    ("sr_chunk04_cs", [-407.94, -3.49, 95.02], "shops_sr_city_$clothing"),
    ("sr_chunk04_ps", [-411.26, 3.12, -25.14], "amb_saintsrow_neg_plasticsurg_a"),
    ("sr_chunk05_ls", [-259.92, -1.23, 407.26], "amb_truckyard_neg_liquor"),
    ("sr_chunk05_mec01", [-451.00, -3.48, 269.12], "amb_saintsrow_rimexcluder1"),
    ("sr_chunk05_mec02", [-70.36, -3.68, 373.54], "shops_sr_city_$truck_mech_ala1"),
    ("sr_chunk06_cs", [-72.09, -3.22, 73.20], "shops_sr_city_$red_cloth_clerk"),
    ("sr_chunk06_tt", [-26.76, -3.43, -81.20], "shops_sr_city_$tattoo"),
    ("sr_chunk07_ls", [82.92, -3.52, -342.34], "shops_sr_city_$liquor"),
    ("sr_chunk08_ls", [306.76, -3.55, -12.92], "shops_sr_city_$liquor"),
    ("sr_chunk09_cs", [527.21, -3.49, -454.94], "shops_sr_city_$clothing"),
    ("sr_chunk09_mec", [834.95, -3.55, -237.22], "shops_sr_city_$nav038"),
    ("sr_chunk10_cs", [800.01, -3.36, 50.94], "shops_sr_city_$clothing"),
    ("sr_chunk10_mt", [640.23, -3.44, -35.86], "shops_sr_city_$theatre001"),
    ("sr_chunk11_gs", [638.05, 0.83, 452.02], "amb_apts_reverb_gunstore"),
    ("sr_chunk11_ms", [1025.53, 0.09, 277.72], "amb_apts_reverb_musicstore"),
    ("sr_chunk12_hs", [710.61, -3.59, 583.59], "shops_sr_city_$apart_hair_fol1"),
    ("sr_chunk12_js", [386.02, -3.34, 537.00], "shops_sr_city_$nav030"),
    ("sr_chunk12_ls", [595.76, -3.50, 596.24], "shops_sr_city_$liquor"),
    ("sr_chunk12_mec", [296.69, -3.55, 502.99], "shops_sr_city_$nav017"),
    ("sr_chunk12_tt", [417.63, -1.53, 452.31], "amb_chinatown_amb_tattoo"),
    ("sr_chunk13_cs", [208.58, -3.54, 592.42], "shops_sr_city_$truck_cloth_fol1"),
    ("sr_chunk13_hs", [-1.06, -3.49, 510.72], "shops_sr_city_$hair"),
    ("sr_chunk13_ps", [-51.38, -2.88, 690.40], "theft_sr_city_$bario_surg_npc001"),
    ("sr_chunk14_cs", [234.38, -3.55, 1017.28], "shops_sr_city_$bario_cloth_fol3"),
    ("sr_chunk14_hotel", [228.77, -2.66, 1283.65], "pb_sr_city_$air1_1_1nr"),
    ("sr_chunk15_ms", [-76.30, -3.18, 1028.57], "shops_sr_city_$bario_mus_fol3"),
    ("sr_chunk18_mec", [-1094.63, 5.37, 795.82], "amb_factory_amb_mechanic_a"),
    ("sr_chunk19_tt", [-1024.01, -1.62, 1106.88], "shops_sr_city_$docks_tat_ala1"),
    ("sr_chunk23_gs", [-191.16, -3.30, 1367.96], "shops_sr_city_$docks_gun_fol1"),
    ("sr_chunk23_ls", [-382.96, 3.94, 1274.25], "shops_sr_city_$docks_liq_ala2"),
    ("sr_chunk23_mec", [-157.29, -3.50, 1294.66], "shops_sr_city_$barrio_mech_clerk"),
    ("sr_chunk30b_cs", [382.65, 17.69, -1584.48], "shops_sr_city_$burbs_cloth_ala1"),
    ("sr_chunk30b_gs", [154.46, 22.07, -1556.15], "shops_sr_city_$burbs_gun_fol1"),
    ("sr_chunk30b_mec", [165.94, 22.27, -1640.99], "shops_sr_city_$burbs_car_ala2"),
    ("sr_chunk31_cs", [-195.91, 17.27, -967.88], "shops_sr_city_$clothing"),
    ("sr_chunk31_tat", [-230.06, 20.06, -1145.18], "shops_sr_city_$down_tat_clerk"),
    ("sr_chunk33_gs", [-865.03, 19.03, -937.06], "amb_downtown_neg_gunstore"),
    ("sr_chunk33_ms", [-1091.96, 20.00, -999.92], "amb_downtown_neg_musicstore"),
    ("sr_chunk35_ls", [-559.49, 31.95, -1405.78], "amb_museum_amb_liquor"),
    ("sr_chunk35_ps", [-479.40, 24.93, -1310.60], "shops_sr_city_$plastic"),
    ("sr_chunk36_mt", [-924.51, 26.03, -1666.07], "amb_museum_neg_maxtheatre"),
    ("sr_chunk37_hs", [-407.74, 29.17, -1415.08], "shops_sr_city_$high_hair_front1"),
    ("sr_chunk37_js", [-361.74, 29.14, -1471.18], "theft_sr_city_$high_jewel_npc002"),
    ("sr_chunk37b_cs", [-466.96, 30.26, -1481.78], "vk06a_store2"),
    ("sr_chunk38_liq", [9.32, 26.39, -1735.70], "shops_sr_city_$condo_liq_out"),
    ("sr_chunk38_ps", [-234.60, 21.80, -1871.20], "shops_sr_city_$condo_surg_front"),
    ("sr_chunk39_js", [545.30, 7.03, -1415.07], "shops_sr_city_$burbs_jewel_ala1"),
    ("sr_chunk39_mec", [609.24, 18.85, -1530.51], "shops_sr_city_$nav042"),
    ("sr_chunk40_musicstore", [369.08, 23.22, -1797.23], "shops_sr_city_$burbs_mus_000"),
];

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Store type from the variant chunk suffix (shop12 menus).
pub fn kind_of(chunk: &str) -> (u8, &'static str) {
    let s = chunk.rsplit_once("_").map_or("", |x| x.1);
    match s {
        "gunshop" | "gs" => (1, "weapons"),
        "liquor" | "ls" | "liq" => (2, "liquor"),
        "cs" => (3, "clothing"),
        "ps" => (4, "surgeon"),
        "mec" | "mec01" | "mec02" => (5, "mechanic"),
        "tt" | "tat" => (6, "tattoo"),
        "hs" => (7, "hair"),
        "js" => (8, "jewelry"),
        "ms" | "musicstore" => (9, "music"),
        "mt" => (10, "theatre"),
        "hotel" => (11, "hotel"),
        _ => (0, "other"),
    }
}

fn nums(v: &sr_cutscene::Value) -> Vec<f32> {
    match v {
        sr_cutscene::Value::Vector(v) => v.clone(),
        sr_cutscene::Value::Number(n) => vec![*n],
        other => other
            .to_string()
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '[' || c == ']' || c == '<' || c == '>')
            .filter_map(|t| t.parse::<f32>().ok())
            .collect(),
    }
}

pub fn inspect(packs: &PackSet, which: &[usize]) {
    let read = |n: &str| packs.read(&lower(n)).ok();
    // all stores: variant size
    for (i, (ch, g, _)) in SHOPS.iter().enumerate() {
        let Some(d) = read(&format!("{ch}.bbchunk_xbox2")) else { println!("I12 {i} {ch}: missing"); continue };
        let Ok(c) = sr_chunk::parse(&d) else { println!("I12 {i} {ch}: parse failed"); continue };
        let tris: usize = c.meshes.iter().flat_map(|m| m.submeshes.iter()).filter(|s| s.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_POSITION_ONLY) == 0).map(|s| s.index_count as usize / 3).sum();
        let coll = sr_collision::extract(&d).map(|(m, _)| m.triangle_count()).unwrap_or(0);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &c.meshes {
            for k in 0..3 {
                lo[k] = lo[k].min(m.bounds_min[k]);
                hi[k] = hi[k].max(m.bounds_max[k]);
            }
        }
        println!("I12 {i:>2} {ch:<24} {:<9} engine ({:.1},{:.1},{:.1}) mesh box [{:.1} {:.1} {:.1}]..[{:.1} {:.1} {:.1}] meshes {} tris {tris} tex {} coll {coll}", kind_of(ch).1, -g[0], g[1], g[2], lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], c.meshes.len(), c.textures.len());
    }
    // cts: triggers / humans / navpoints near the chosen stores
    let mut cts: Vec<String> = packs.by_extension("cts").map(|(_, e)| lower(&e.name)).filter(|n| !n.contains("camera") && !n.starts_with("e3_")).collect();
    cts.sort();
    cts.dedup();
    let mut navs: Vec<(String, String, [f32; 3], f32)> = Vec::new();
    let mut objs: Vec<(String, String, String, String)> = Vec::new();
    for name in &cts {
        let Ok(bytes) = packs.read(name) else { continue };
        let Ok(file) = sr_cutscene::parse(&bytes) else { continue };
        for o in file.objects_named("Navpoint") {
            let Some(n) = o.name.clone() else { continue };
            let Some(p) = o.field("Pos").map(|f| nums(&f.value)).filter(|v| v.len() == 3) else { continue };
            let yaw = o.field("Orient").map(|f| nums(&f.value)).and_then(|v| v.first().copied()).unwrap_or(f32::NAN);
            navs.push((name.clone(), lower(n.trim()), [-p[0], p[1], p[2]], yaw));
        }
        for kind in ["Trigger", "Human"] {
            for o in file.objects_named(kind) {
                let Some(n) = o.name.clone() else { continue };
                let f: Vec<String> = o.fields.iter().map(|f| format!("{}={}", f.key, f.value)).collect();
                let sn = o.field("Start nav").and_then(|f| f.value.as_text()).map(|t| lower(t.trim())).unwrap_or_default();
                objs.push((name.clone(), format!("{kind} {n}"), sn, f.join(" | ")));
            }
        }
    }
    for &i in which {
        let (ch, g, _) = SHOPS[i];
        let c = [-g[0], g[2]];
        println!("== I12 store {i} {ch} engine centre {:.1} {:.1}", c[0], c[1]);
        for (f, n, p, yaw) in &navs {
            if (p[0] - c[0]).hypot(p[2] - c[1]) < 25.0 {
                println!("  nav {f} {n} ({:.2},{:.2},{:.2}) yaw {yaw:.2}", p[0], p[1], p[2]);
                for (of, on, sn, fl) in &objs {
                    if sn == n {
                        println!("    {of} {on}: {fl}");
                    }
                }
            }
        }
        // variant detail
        let Some(d) = read(&format!("{ch}.bbchunk_xbox2")) else { continue };
        let Ok(vc) = sr_chunk::parse(&d) else { continue };
        dump_meshes(&vc, ch, None);
        if let Ok((m, _)) = sr_collision::extract(&d) {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for t in 0..m.triangle_count() {
                for v in m.triangle(t) {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
            }
            println!("  variant collision {} tris {lo:?}..{hi:?}", m.triangle_count());
        }
        // exterior chunk(s) over the store
        let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &vc.meshes {
            for k in 0..3 {
                lo[k] = lo[k].min(m.bounds_min[k]);
                hi[k] = hi[k].max(m.bounds_max[k]);
            }
        }
        for cd in city.exterior_chunks() {
            if cd.min.x - 5.0 < -lo[0] && cd.max.x + 5.0 > -hi[0] && cd.min.z - 5.0 < hi[2] && cd.max.z + 5.0 > lo[2] {
                let base = lower(&cd.name);
                println!("  exterior {base} al {:?}", cd.distant);
                let Some(d) = read(&format!("{base}.bbchunk_xbox2")) else { continue };
                let Ok(ec) = sr_chunk::parse(&d) else { continue };
                dump_meshes(&ec, &base, Some((lo, hi)));
            }
        }
    }
}

fn dump_meshes(c: &sr_chunk::Chunk, name: &str, near: Option<([f32; 3], [f32; 3])>) {
    for (mi, m) in c.meshes.iter().enumerate() {
        if let Some((lo, hi)) = near {
            if m.bounds_max[0] < lo[0] - 3.0 || m.bounds_min[0] > hi[0] + 3.0 || m.bounds_max[2] < lo[2] - 3.0 || m.bounds_min[2] > hi[2] + 3.0 {
                continue;
            }
        }
        let mut tris = 0;
        let mut tex: Vec<String> = Vec::new();
        for sm in &m.submeshes {
            if sm.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_POSITION_ONLY) != 0 {
                continue;
            }
            tris += sm.index_count as usize / 3;
            let t = sm.texture.and_then(|i| c.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
            tex.push(format!("{t}:{}{}", sm.index_count / 3, if sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0 { "a" } else { "" }));
        }
        let o = c.objects.iter().find(|o| o.instance == Some(m.instance));
        let fl = c.instances.get(m.instance).map_or(0, |i| i.flags);
        println!("  {name} m{mi} inst {} ifl {fl:x} obj {} ofl {:x} [{:.1} {:.1} {:.1}]..[{:.1} {:.1} {:.1}] tris {tris} {}", m.instance, o.map_or("-", |o| o.name.as_str()), o.map_or(0, |o| o.flags), m.bounds_min[0], m.bounds_min[1], m.bounds_min[2], m.bounds_max[0], m.bounds_max[1], m.bounds_max[2], tex.join(" "));
    }
}


fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

fn is_door(o: &sr_chunk::StaticObject) -> bool {
    let n = o.name.to_ascii_lowercase();
    o.flags & 0x2000 != 0 && n.contains("door") && !n.contains("safe") && !n.contains("garage") && !n.contains("frame")
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    w * h
}

fn ar(a: [f32; 4]) -> f32 {
    (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0)
}

struct Info {
    rect: [f32; 4],
    hide_y: f32,
    door: [f32; 3],
    counter: [f32; 3],
    clerk: [f32; 4],
}

struct T {
    v: [V; 3],
    tex: u16,
    alpha: bool,
    /// 0 exterior building, 2 interior variant
    kind: u8,
}

const CELL: f32 = 32.0;
const UV_BUCKET: f32 = 16.0;

/// cts store data: (counter navs with their action, clerk navs with yaw) in engine space.
fn cts_points(packs: &PackSet) -> (Vec<([f32; 3], String)>, Vec<[f32; 4]>, Vec<([f32; 3], String)>) {
    let mut navs: std::collections::HashMap<String, ([f32; 3], f32)> = std::collections::HashMap::new();
    let mut trig: Vec<(String, String, String)> = Vec::new();
    let mut hum: Vec<(String, String)> = Vec::new();
    let mut cts: Vec<String> = packs.by_extension("cts").map(|(_, e)| lower(&e.name)).filter(|n| n.starts_with("shops_") || n.starts_with("amb_") || n.starts_with("theft_")).collect();
    cts.sort();
    cts.dedup();
    for name in &cts {
        let Ok(bytes) = packs.read(name) else { continue };
        let Ok(file) = sr_cutscene::parse(&bytes) else { continue };
        for o in file.objects_named("Navpoint") {
            let Some(n) = o.name.clone() else { continue };
            let Some(p) = o.field("Pos").map(|f| nums(&f.value)).filter(|v| v.len() == 3) else { continue };
            let yaw = o.field("Orient").map(|f| nums(&f.value)).and_then(|v| v.first().copied()).unwrap_or(0.0);
            navs.entry(lower(n.trim())).or_insert(([-p[0], p[1], p[2]], -yaw));
        }
        for o in file.objects_named("Trigger") {
            let Some(n) = o.name.clone() else { continue };
            let a = o.field("Trigger action").and_then(|f| f.value.as_text()).map(|t| lower(t.trim())).unwrap_or_default();
            let sn = o.field("Start nav").and_then(|f| f.value.as_text()).map(|t| lower(t.trim())).unwrap_or_default();
            trig.push((lower(&n), a, sn));
        }
        for o in file.objects_named("Human") {
            let Some(n) = o.name.clone() else { continue };
            if !lower(&n).contains("clerk") {
                continue;
            }
            let sn = o.field("Start nav").and_then(|f| f.value.as_text()).map(|t| lower(t.trim())).unwrap_or_default();
            hum.push((lower(&n), sn));
        }
    }
    let store = ["weapon store", "freckle bitches", "clothing store", "liquor store", "jewelry store", "tattoo parlor", "hair salon", "plastic surgeon", "music store", "car mechanic"];
    let counters = trig.iter().filter(|t| store.contains(&t.1.as_str())).filter_map(|t| Some((navs.get(&t.2)?.0, t.1.clone()))).collect();
    let clerks = hum.iter().filter_map(|h| navs.get(&h.1).map(|(p, y)| [p[0], p[1], p[2], *y])).collect();
    let fronts = trig.iter().filter(|t| t.0.contains("front")).filter_map(|t| Some((navs.get(&t.2)?.0, t.0.clone()))).collect();
    (counters, clerks, fronts)
}

/// s21 gfx21: GE guard band (wall20: the PSP GE drops a whole triangle when a vertex in front of the near
/// plane projects outside its band, ~8.7x the vertex depth sideways/up): inside a store the camera is often
/// < 1 m from a wall or the ceiling, so interior pieces are cut to INT_EDGE m edges (was 16 m walls / 8 m
/// floors) and no edge rises > 7 m (main.rs split_tall). Env PSP_GFX21_INT=0 = old pieces.
const INT_EDGE: f32 = 6.0;
fn gfx21_int() -> bool {
    std::env::var("PSP_GFX21_INT").map_or(true, |v| v != "0")
}
fn int_edge(t: &[V; 3]) -> f32 {
    if gfx21_int() { INT_EDGE } else if is_wall(t) { 16.0 } else { 8.0 }
}

pub fn build(packs: &PackSet, out_path: &str) {
    let t0 = std::time::Instant::now();
    let read = |n: &str| packs.read(&lower(n)).ok();
    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    // ground.pak's grid (fine tiles must line up with it): header ox / oz
    let gp = std::path::Path::new(out_path).with_file_name("ground.pak");
    let (fox, foz) = std::fs::read(&gp)
        .ok()
        .filter(|b| b.len() >= 32 && &b[0..4] == b"SWF1")
        .map(|b| (f32::from_le_bytes(b[8..12].try_into().unwrap()), f32::from_le_bytes(b[12..16].try_into().unwrap())))
        .unwrap_or((-2304.0, -2368.0));
    let bases = crate::fine::exterior_bases(packs);
    let (hm, low, upper) = crate::ground_maps(packs, &bases, [fox + 1.0, foz + 1.0], [3000.0, 3000.0]);
    println!("interiors: fine grid origin {fox} {foz} (hm {} {}), {:.0}s", hm.ox, hm.oz, t0.elapsed().as_secs_f32());
    let (counters, clerks, fronts) = cts_points(packs);
    let which: Vec<usize> = std::env::var("INT_STORES").ok().map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect()).unwrap_or_else(|| (0..SHOPS.len()).collect());
    let max_kb = env_f("INT_MAX_KB", if gfx21_int() { 352.0 } else { 320.0 }) as usize; // s21 gfx21: +32 KiB for the 6 m split (+20 % tris) so the size retry does not halve textures (j21005: section 19 tex 108 -> 57 KiB)
    let mut entries: Vec<(usize, Info, Vec<u8>)> = Vec::new();
    for &si in &which {
        let Some(&(vname, g, _)) = SHOPS.get(si) else { continue };
        let centre = [-g[0], g[2]];
        let Some(vd) = read(&format!("{vname}.bbchunk_xbox2")) else { println!("I12 {si} {vname}: missing"); continue };
        let Ok(vc) = sr_chunk::parse(&vd) else { println!("I12 {si} {vname}: parse failed"); continue };
        // core box of the variant (meshes near the table centre; some variants carry far junk)
        let mut vb = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let near = |m: &sr_chunk::ChunkMesh| {
            let c = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            (c[0] - centre[0]).hypot(c[1] - centre[1]) < 30.0 && m.bounds_max[0] - m.bounds_min[0] < 60.0 && m.bounds_max[2] - m.bounds_min[2] < 60.0
        };
        for m in vc.meshes.iter().filter(|m| near(m)) {
            vb = [vb[0].min(m.bounds_min[0]), vb[1].min(m.bounds_min[2]), vb[2].max(m.bounds_max[0]), vb[3].max(m.bounds_max[2])];
        }
        if vb[0] > vb[2] {
            println!("I12 {si} {vname}: no geometry near the centre");
            continue;
        }
        // exterior chunks over it, the store's hull objects, door objects
        let mut ext: Vec<(String, Vec<u8>, sr_chunk::Chunk)> = Vec::new();
        for cd in city.exterior_chunks() {
            if cd.min.x - 5.0 < -vb[0] && cd.max.x + 5.0 > -vb[2] && cd.min.z - 5.0 < vb[3] && cd.max.z + 5.0 > vb[1] {
                let base = lower(&cd.name);
                let Some(d) = read(&format!("{base}.bbchunk_xbox2")) else { continue };
                let Ok(c) = sr_chunk::parse(&d) else { continue };
                ext.push((base, d, c));
            }
        }
        let mut rect = vb;
        for (_, _, c) in &ext {
            for m in &c.meshes {
                let Some(o) = c.objects.iter().find(|o| o.instance == Some(m.instance)) else { continue };
                if !lower(&o.name).contains("hull") {
                    continue;
                }
                let hb = [m.bounds_min[0], m.bounds_min[2], m.bounds_max[0], m.bounds_max[2]];
                if overlap(hb, vb) >= 0.3 * ar(hb).min(ar(vb)) {
                    // grow towards the hull, at most 4 m past the interior
                    rect = [rect[0].min(hb[0].max(vb[0] - 4.0)), rect[1].min(hb[1].max(vb[1] - 4.0)), rect[2].max(hb[2].min(vb[2] + 4.0)), rect[3].max(hb[3].min(vb[3] + 4.0))];
                    println!("I12 {si} hull {} {hb:?}", o.name);
                }
            }
        }
        rect = [rect[0] - 0.3, rect[1] - 0.3, rect[2] + 0.3, rect[3] + 0.3];
        let inr = |p: [f32; 3], r: [f32; 4], e: f32| p[0] >= r[0] - e && p[0] <= r[2] + e && p[2] >= r[1] - e && p[2] <= r[3] + e;
        let (kind, kname) = kind_of(vname);
        let counter = counters.iter().filter(|c| inr(c.0, rect, 0.5)).min_by(|a, b| (a.0[0] - centre[0]).hypot(a.0[2] - centre[1]).total_cmp(&(b.0[0] - centre[0]).hypot(b.0[2] - centre[1]))).map(|c| c.0);
        let clerk = clerks.iter().filter(|c| inr([c[0], c[1], c[2]], rect, 0.5)).min_by(|a, b| counter.map_or(0.0, |k| (a[0] - k[0]).hypot(a[2] - k[2])).total_cmp(&counter.map_or(0.0, |k| (b[0] - k[0]).hypot(b[2] - k[2])))).copied();
        // swing doors of the exterior + variant chunks over the store: left out (drawn open)
        let mut doors: Vec<(String, [f32; 3], [f32; 3])> = Vec::new();
        for c in ext.iter().map(|e| &e.2).chain(std::iter::once(&vc)) {
            for o in c.objects.iter().filter(|o| is_door(o)) {
                let mid = [0, 1, 2].map(|k| (o.bounds_min[k] + o.bounds_max[k]) * 0.5);
                if inr(mid, rect, 1.0) {
                    doors.push((lower(&o.name), o.bounds_min, o.bounds_max));
                }
            }
        }
        let front = fronts.iter().filter(|f| inr(f.0, rect, 3.0)).map(|f| f.0).next();
        let door = doors
            .iter()
            .map(|d| [0, 1, 2].map(|k| (d.1[k] + d.2[k]) * 0.5))
            .min_by(|a, b| {
                let r = front.or(counter).unwrap_or([centre[0], 0.0, centre[1]]);
                let da = (a[0] - r[0]).hypot(a[2] - r[2]);
                let db = (b[0] - r[0]).hypot(b[2] - r[2]);
                da.total_cmp(&db)
            })
            .unwrap_or([0.0; 3]);
        let floor_y = counter.map(|c| c[1]).unwrap_or_else(|| vc.meshes.iter().filter(|m| near(m)).map(|m| m.bounds_min[1]).fold(f32::MAX, f32::min));
        let hide_y = HIDES.iter().find(|h| h.0 as usize == si).map_or(floor_y + 0.3, |h| h.2);
        if let Some(h) = HIDES.iter().find(|h| h.0 as usize == si) {
            rect = h.1;
        }
        let door = [door[0], if door == [0.0; 3] { 0.0 } else { floor_y }, door[2]];
        let info = Info { rect, hide_y, door, counter: counter.unwrap_or([0.0; 3]), clerk: clerk.unwrap_or([0.0; 4]) };
        println!("I12 {si} {vname} {kname}: rect {rect:?} hide_y {hide_y:.2} door {door:?} counter {counter:?} clerk {clerk:?} doors {:?}", doors.iter().map(|d| d.0.as_str()).collect::<Vec<_>>());
        println!("HIDE    ({si}, [{:.1}, {:.1}, {:.1}, {:.1}], {:.2}), // {vname} {kname}", rect[0], rect[1], rect[2], rect[3], hide_y);
        let in_hide = |c: [f32; 3]| c[1] > hide_y && c[0] >= rect[0] && c[0] < rect[2] && c[2] >= rect[1] && c[2] < rect[3];

        // ---- geometry ----
        let mut tex_names: Vec<String> = Vec::new();
        let mut tex_pegs: Vec<Vec<String>> = Vec::new();
        let mut tex_index: std::collections::HashMap<String, u16> = std::collections::HashMap::new();
        let mut groups_i: Vec<(u16, bool, Vec<[V; 3]>)> = Vec::new();
        let mut groups_e: Vec<(u16, bool, Vec<[V; 3]>)> = Vec::new();
        let min_diag = env_f("INT_MIN_DIAG", 0.45);
        let (mut n_small, mut n_door, mut n_shell) = (0usize, 0usize, 0usize);
        let mut files: Vec<(&str, &sr_chunk::Chunk, bool)> = vec![(vname, &vc, true)];
        for (b, _, c) in &ext {
            files.push((b.as_str(), c, false));
        }
        let ext_base = ext.first().map(|e| e.0.clone()).unwrap_or_default();
        for (base, ch, interior) in files {
            let pegs = if interior {
                vec![format!("{base}.peg_xbox2"), format!("{ext_base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()]
            } else {
                vec![format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()]
            };
            for m in &ch.meshes {
                if m.uvs.len() != m.positions.len() {
                    continue;
                }
                let o = ch.objects.iter().find(|o| o.instance == Some(m.instance));
                if o.is_some_and(is_door) {
                    n_door += 1;
                    continue;
                }
                if interior {
                    if !near(m) {
                        continue;
                    }
                    // int54: the room-wrapping placeholder shell (no object, flag 0x80000, plain UVs)
                    let span = |k: usize| (m.bounds_max[k] - m.bounds_min[k]) / (vb[if k == 0 { 2 } else { 3 }] - vb[if k == 0 { 0 } else { 1 }]).abs().max(1e-3);
                    if o.is_none() && ch.instances.get(m.instance).is_some_and(|i| i.flags & 0x80000 != 0) && span(0) >= 0.5 && span(2) >= 0.5 {
                        n_shell += 1;
                        continue;
                    }
                } else if m.bounds_max[0] < rect[0] || m.bounds_min[0] > rect[2] || m.bounds_max[2] < rect[1] || m.bounds_min[2] > rect[3] {
                    continue;
                }
                let e = [0, 1, 2].map(|k| m.bounds_max[k] - m.bounds_min[k]);
                let diag = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
                if interior && diag < min_diag {
                    n_small += 1;
                    continue;
                }
                let ground = crate::ground_under(&low, m.bounds_min, m.bounds_max);
                for sm in &m.submeshes {
                    let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                    if sm.flags & skip != 0 {
                        continue;
                    }
                    let Some(ti) = sm.texture else { continue };
                    let name = lower(&ch.textures[ti]);
                    if ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| name.starts_with(p)) {
                        continue;
                    }
                    // props.pak draws the exterior chunk's props
                    if !interior && crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name) {
                        continue;
                    }
                    let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                    let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                    let src: Vec<[V; 3]> = idx
                        .chunks_exact(3)
                        .map(|t| [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: m.uvs[i as usize] }))
                        .filter(|t: &[V; 3]| t.iter().all(|v| v.p.iter().chain(v.uv.iter()).all(|x| x.is_finite())))
                        .collect();
                    let mut kept: Vec<[V; 3]> = Vec::new();
                    if interior {
                        kept = src;
                    } else {
                        for tv in src {
                            let mut a = Vec::new();
                            crate::subdivide(tv, &mut a, 0, if is_wall(&tv) { 16.0 } else { 8.0 });
                            kept.extend(a.into_iter().filter(|p| in_hide(centroid(p))));
                        }
                    }
                    if kept.is_empty() {
                        continue;
                    }
                    let tex = *tex_index.entry(name.clone()).or_insert_with(|| {
                        tex_names.push(name.clone());
                        tex_pegs.push(pegs.clone());
                        (tex_names.len() - 1) as u16
                    });
                    if interior { groups_i.push((tex, alpha, kept)) } else { groups_e.push((tex, alpha, kept)) }
                }
            }
        }
        let in_i: usize = groups_i.iter().map(|g| g.2.len()).sum();
        let in_e: usize = groups_e.iter().map(|g| g.2.len()).sum();
        let mut budget_i = env_f("INT_TRIS", 3600.0) as usize;
        let mut budget_e = env_f("INT_EXT_TRIS", 1400.0) as usize;
        let mut tex_kb = env_f("INT_TEX_KB", 110.0);
        // fine collision tiles for the rect (independent of the budgets)
        let tiles = fine_tiles(packs, &ext, &vd, &vc, &hm, upper.as_ref(), rect, &bases, &city, floor_y);
        let tile_bytes: usize = tiles.iter().map(|t| t.3.len() + 16).sum();
        let mut tries = 0;
        let (bytes, stats) = loop {
            let si_ = qem(&groups_i.iter().map(|x| &x.2).collect::<Vec<_>>(), budget_i);
            let se_ = qem(&groups_e.iter().map(|x| &x.2).collect::<Vec<_>>(), budget_e);
            let mut tris: Vec<T> = Vec::new();
            for ((tex, alpha, _), s) in groups_i.iter().zip(&si_) {
                for &t in s {
                    let mut b = Vec::new();
                    crate::subdivide(t, &mut b, 0, int_edge(&t)); // s21 gfx21
                    let b = if gfx21_int() { crate::split_tall_all(b) } else { b }; // s21 gfx21: GE guard band
                    tris.extend(b.into_iter().map(|v| T { v, tex: *tex, alpha: *alpha, kind: 2 }));
                }
            }
            for ((tex, alpha, _), s) in groups_e.iter().zip(&se_) {
                for &t in s {
                    let mut b = Vec::new();
                    crate::subdivide(t, &mut b, 0, int_edge(&t)); // s21 gfx21
                    let b = if gfx21_int() { crate::split_tall_all(b) } else { b }; // s21 gfx21: GE guard band
                    tris.extend(b.into_iter().map(|v| T { v, tex: *tex, alpha: *alpha, kind: 0 }));
                }
            }
            let (pak, st) = write_section(packs, &tris, &tex_names, &tex_pegs, tex_kb);
            let total = pak.len() + tile_bytes + 16;
            println!("I12 {si} try {tries}: interior {in_i} -> {budget_i}, exterior {in_e} -> {budget_e}, {} tris, {st}, section {} KiB (tiles {} KiB)", tris.len(), total / 1024, tile_bytes / 1024);
            if total <= max_kb * 1024 || tries >= 6 {
                break (pak, st);
            }
            tries += 1;
            budget_i = budget_i * 4 / 5;
            budget_e = budget_e * 4 / 5;
            tex_kb *= 0.85;
        };
        let _ = stats;
        // section = SWP1 + "SWT1" tile table + packed tiles
        let mut sec = bytes;
        while sec.len() % 4 != 0 {
            sec.push(0);
        }
        let tt = sec.len();
        sec.extend_from_slice(b"SWT1");
        sec.extend_from_slice(&(tiles.len() as u32).to_le_bytes());
        sec.extend_from_slice(&fox.to_le_bytes());
        sec.extend_from_slice(&foz.to_le_bytes());
        let tab = sec.len();
        sec.resize(tab + tiles.len() * 16, 0);
        for (k, (tx, tz, _, packed, raw)) in tiles.iter().enumerate() {
            while sec.len() % 4 != 0 {
                sec.push(0);
            }
            let off = sec.len() as u32;
            sec.extend_from_slice(packed);
            let e = tab + k * 16;
            sec[e..e + 2].copy_from_slice(&(*tx as u16).to_le_bytes());
            sec[e + 2..e + 4].copy_from_slice(&(*tz as u16).to_le_bytes());
            sec[e + 4..e + 8].copy_from_slice(&off.to_le_bytes());
            sec[e + 8..e + 12].copy_from_slice(&(packed.len() as u32).to_le_bytes());
            sec[e + 12..e + 16].copy_from_slice(&(*raw as u32).to_le_bytes());
        }
        while sec.len() % 16 != 0 {
            sec.push(0);
        }
        println!("I12 {si} {vname}: section {} KiB (SWP1 {} KiB, {} fine tiles at {tt})", sec.len() / 1024, tt / 1024, tiles.len());
        let _ = kind;
        entries.push((si, info, sec));
    }
    // ---- file: "SWI1", u32 version, u32 count, u32 entry size (128), then entries, sections ----
    const ES: usize = 128;
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"SWI1");
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&(ES as u32).to_le_bytes());
    let head = out.len();
    out.resize(head + entries.len() * ES, 0);
    for (k, (si, info, sec)) in entries.iter().enumerate() {
        while out.len() % 64 != 0 {
            out.push(0);
        }
        let off = out.len() as u32;
        out.extend_from_slice(sec);
        let mut e: Vec<u8> = Vec::new();
        e.push(*si as u8);
        e.push(kind_of(SHOPS[*si].0).0);
        e.extend_from_slice(&[0, 0]);
        let mut name = [0u8; 28];
        for (i, b) in SHOPS[*si].0.bytes().take(27).enumerate() {
            name[i] = b;
        }
        e.extend_from_slice(&name);
        let f = |e: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|x| e.extend_from_slice(&x.to_le_bytes()));
        f(&mut e, &info.rect); // 32
        f(&mut e, &[info.hide_y]); // 48
        f(&mut e, &info.door); // 52
        f(&mut e, &info.counter); // 64
        f(&mut e, &info.clerk); // 76
        e.extend_from_slice(&off.to_le_bytes()); // 92
        e.extend_from_slice(&(sec.len() as u32).to_le_bytes()); // 96
        e.resize(ES, 0);
        out[head + k * ES..head + (k + 1) * ES].copy_from_slice(&e);
    }
    std::fs::write(out_path, &out).expect("write interiors.pak");
    println!("wrote {out_path}: {} stores, {} KiB, largest section {} KiB", entries.len(), out.len() / 1024, entries.iter().map(|e| e.2.len()).max().unwrap_or(0) / 1024);
}

/// Fine collision tiles over `rect`: every exterior chunk's collision near it (as ground.pak,
/// door leaves of the store dropped) + the variant chunk's. (tx, tz, raw, packed, raw len).
#[allow(clippy::too_many_arguments)]
fn fine_tiles(packs: &PackSet, _ext: &[(String, Vec<u8>, sr_chunk::Chunk)], vd: &[u8], vc: &sr_chunk::Chunk, hm: &HeightMap, upper: Option<&HeightMap>, rect: [f32; 4], bases: &[String], city: &sr_world::City, floor_y: f32) -> Vec<(u32, u32, Vec<u8>, Vec<u8>, usize)> {
    let m = 90.0;
    let area = [rect[0] - m, rect[1] - m, rect[2] + m, rect[3] + m];
    let mut tris: Vec<[[f32; 3]; 3]> = Vec::new();
    let add = |tris: &mut Vec<[[f32; 3]; 3]>, data: &[u8], chunk: Option<&sr_chunk::Chunk>, base: &str| {
        let Ok((mut mesh, _)) = sr_collision::extract(data) else { return };
        if let Ok(l) = sr_chunk::layout::walk(data) {
            if let Ok(x) = sr_collision::extract_extras(data, &l) {
                sr_collision::append(&mut mesh, &x.solid);
            }
        }
        let doors = crate::fine::open_door_instances(base, data);
        // store swing doors: instances of door objects inside the rect
        let mut sdoor: Vec<(u32, [f32; 3], [f32; 3])> = Vec::new();
        if let Some(c) = chunk {
            for o in c.objects.iter().filter(|o| is_door(o)) {
                if let Some(i) = o.instance {
                    sdoor.push((i as u32, o.bounds_min, o.bounds_max));
                }
            }
        }
        for t in 0..mesh.triangle_count() {
            if mesh.flags.get(t).is_some_and(|f| f & sr_collision::TRI_WATER != 0) {
                continue;
            }
            let tri = mesh.triangle(t);
            let inst = mesh.instances.get(t).copied().unwrap_or(u32::MAX);
            if !doors.is_empty() && crate::fine::is_open_door(&doors, inst, &tri) {
                continue;
            }
            let c = [0, 1, 2].map(|k| (tri[0][k] + tri[1][k] + tri[2][k]) / 3.0);
            if sdoor.iter().any(|d| d.0 == inst && (0..3).all(|k| c[k] >= d.1[k] - 0.3 && c[k] <= d.2[k] + 0.3)) {
                continue;
            }
            let lo = [0, 2].map(|k| tri[0][k].min(tri[1][k]).min(tri[2][k]));
            let hi = [0, 2].map(|k| tri[0][k].max(tri[1][k]).max(tri[2][k]));
            if hi[0] < area[0] || lo[0] > area[2] || hi[1] < area[1] || lo[1] > area[3] {
                continue;
            }
            tris.push(tri);
        }
    };
    for cd in city.exterior_chunks() {
        let base = lower(&cd.name);
        if !bases.contains(&base) {
            continue;
        }
        if !(cd.min.x - m < -area[0] && cd.max.x + m > -area[2] && cd.min.z - m < area[3] && cd.max.z + m > area[1]) {
            continue;
        }
        let Ok(data) = packs.read(&format!("{base}.bbchunk_xbox2")) else { continue };
        let c = sr_chunk::parse(&data).ok();
        add(&mut tris, &data, c.as_ref(), &base);
    }
    let n_ext = tris.len();
    add(&mut tris, vd, Some(vc), "variant");
    let out = crate::fine::build_tiles(&tris, hm, upper, rect);
    // log: walkable map of the rect (one char per 0.5 m)
    println!("  fine: {n_ext} exterior + {} variant collision tris -> {} tiles", tris.len() - n_ext, out.len());
    let span = crate::fine::TILE_N as f32 * crate::fine::CELL;
    let mut z = rect[1];
    while z < rect[3] {
        let mut line = String::new();
        let mut x = rect[0];
        while x < rect[2] {
            let (tx, tz) = (((x - hm.ox) / span).floor() as u32, ((z - hm.oz) / span).floor() as u32);
            let ch = out.iter().find(|t| t.0 == tx && t.1 == tz).map_or('?', |t| {
                let cx = ((x - hm.ox) / crate::fine::CELL).floor() as usize % crate::fine::TILE_N;
                let cz = ((z - hm.oz) / crate::fine::CELL).floor() as usize % crate::fine::TILE_N;
                let (n, at) = crate::fine::tile_layers(&t.2, cz * crate::fine::TILE_N + cx);
                // '.' standable within 0.6 m of the store floor (lowest layer), '#' not, ':' a layer above only
                if n > 0 && (at - floor_y).abs() < 0.6 { '.' } else if n > 0 { ':' } else { '#' }
            });
            line.push(ch);
            x += 0.5;
        }
        println!("  map z {z:>7.1} {line}");
        z += 0.5;
    }
    out.into_iter()
        .map(|(tx, tz, raw)| {
            let p = crate::fine::pack(&raw);
            let n = raw.len();
            (tx, tz, raw, p, n)
        })
        .collect()
}

/// SWP1 section (church.rs layout): textures sized by area within `tex_kb`, records per
/// CELL m and kind (group 1 exterior, 3 interior).
fn write_section(packs: &PackSet, tris: &[T], tex_names: &[String], tex_pegs: &[Vec<String>], tex_kb: f32) -> (Vec<u8>, String) {
    let read = |n: &str| packs.read(&lower(n)).ok();
    let mut use_area = vec![0f32; tex_names.len()];
    for t in tris {
        use_area[t.tex as usize] += area(&t.v);
    }
    // T8 for the 3 most used (64 / 128 px), T4 for the rest: 64 px above `big` m2, else 32
    let mut order: Vec<usize> = (0..tex_names.len()).collect();
    order.sort_by(|a, b| use_area[*b].total_cmp(&use_area[*a]));
    let mut t8 = vec![false; tex_names.len()];
    for &i in order.iter().take(3) {
        t8[i] = use_area[i] > 0.0;
    }
    let est = |big: f32| -> f32 {
        (0..tex_names.len())
            .filter(|&i| use_area[i] > 0.0)
            .map(|i| if t8[i] { if use_area[i] >= big * 8.0 { 22.0 } else { 6.5 } } else if use_area[i] >= big { 2.2 } else { 0.65 })
            .sum()
    };
    let mut big = 4.0;
    while est(big) > tex_kb && big < 1e6 {
        big *= 1.5;
    }
    let mut peg_cache: std::collections::HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = std::collections::HashMap::new();
    let mut out = PakBuilder::default();
    let mut missing = 0;
    for (i, name) in tex_names.iter().enumerate() {
        if use_area[i] <= 0.0 {
            out.textures.push(TexOut { alpha: false, tex: texture::convert4(4, 4, &[128u8, 128, 128, 255].repeat(16), 32) });
            continue;
        }
        let mut found = None;
        for p in &tex_pegs[i] {
            let entry = peg_cache.entry(p.clone()).or_insert_with(|| {
                let d = read(p)?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((data, entries)) = entry else { continue };
            let want_stem = stem(name);
            let e = entries.iter().find(|e| lower(&e.name) == *name).or_else(|| entries.iter().find(|e| stem(&lower(&e.name)) == want_stem && !lower(&e.name).ends_with(".tgn")));
            if let Some(e) = e
                && let Ok(d) = sr_formats::peg::decode(data, e)
            {
                found = Some(d);
                break;
            }
        }
        let size = if t8[i] { if use_area[i] >= big * 8.0 { 128 } else { 64 } } else if use_area[i] >= big { 64 } else { 32 };
        let (t, cut) = match found {
            Some(d) => (if t8[i] { texture::convert(d.width, d.height, &d.rgba, size) } else { texture::convert4(d.width, d.height, &d.rgba, size) }, d.has_cutout),
            None => {
                missing += 1;
                println!("  texture missing: {name}");
                (texture::convert4(4, 4, &[150u8, 150, 150, 255].repeat(16), 32), false)
            }
        };
        out.textures.push(TexOut { alpha: cut || t.alpha, tex: t });
    }
    let tex_bytes: usize = out.textures.iter().map(|t| t.tex.levels.iter().map(|l| l.len()).sum::<usize>() + t.tex.clut.len() * 4).sum();
    let mut cells: std::collections::BTreeMap<(u8, i32, i32), Vec<usize>> = std::collections::BTreeMap::new();
    for (i, t) in tris.iter().enumerate() {
        let c = centroid(&t.v);
        cells.entry((t.kind, (c[0] / CELL).floor() as i32, (c[2] / CELL).floor() as i32)).or_default().push(i);
    }
    for (key, list) in &cells {
        let mut groups: std::collections::BTreeMap<(u16, bool, i32, i32), Vec<usize>> = std::collections::BTreeMap::new();
        for &ti in list {
            let t = &tris[ti];
            let mu = t.v.iter().map(|v| v.uv[0]).fold(f32::MAX, f32::min);
            let mv = t.v.iter().map(|v| v.uv[1]).fold(f32::MAX, f32::min);
            groups.entry((t.tex, t.alpha, (mu / UV_BUCKET).floor() as i32, (mv / UV_BUCKET).floor() as i32)).or_default().push(ti);
        }
        let mut cell = CellOut { far: 0.0, near: 0.0, group: key.0 as u32 + 1, ..CellOut::default() };
        for ((tex, alpha, bu, bv), g) in groups {
            let (u0, v0) = (bu as f32 * UV_BUCKET, bv as f32 * UV_BUCKET);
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
                    // interior: soft even light (no sun inside), exterior: the city's sun bake
                    light: if t.kind == 2 { 0.66 + 0.22 * light(v.n) } else { light(v.n) },
                }));
            }
            cell.batches.push(batch);
        }
        out.cells.push(cell);
    }
    let batches: usize = out.cells.iter().map(|c| c.batches.len()).sum();
    let hm = HeightMap::new([0.0, 0.0], [1.0, 1.0]);
    let mut bytes = out.write([0.0, 0.0, 0.0], -6.02, &hm);
    let geo = u32::from_le_bytes(bytes[60..64].try_into().unwrap());
    bytes[52..56].copy_from_slice(&geo.to_le_bytes());
    let used = (0..tex_names.len()).filter(|&i| use_area[i] > 0.0).count();
    (bytes, format!("{used} textures {} KiB (missing {missing}, big {big:.0} m2), {} records, {batches} batches", tex_bytes / 1024, out.cells.len()))
}
