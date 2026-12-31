// SPDX-License-Identifier: Apache-2.0
//! `hud.pak`: the retail HUD / menu art for the PSP build.
//!
//! * the retail HUD sprite sheets (`hud_sheet_*.tga`, the same cells the desktop
//!   HUD `sr-ui` and the pause menu use),
//! * the painted city map (`interface-map.peg_xbox2` / `mapsaintsrow.tga`) for the
//!   radar and the pause map,
//! * the retail VF3 fonts (raw `.vf3_xbox2` files) and their atlases.
//!
//! Every texture is shrunk (sheets x0.5, map to 512) and stored as an 8-bit CLUT
//! with a soft-alpha palette. Its *logical* size (the retail atlas size the cell
//! rectangles are measured in) is stored next to the content size so the PSP
//! keeps using the retail pixel rectangles.
//!
//! Layout (little endian): "SWH1", u32 version 1, u32 textures, u32 fonts,
//! u32 tex_off, u32 font_off, then
//! texture record (64 B): name[32], u16 w, u16 h (stored, power of two),
//!   u16 cw, u16 ch (content), u16 lw, u16 lh (logical), u32 clut_off, u32 data_off, 12 B pad;
//! font record (48 B): name[32], u32 vf3_off, u32 vf3_len, u32 texture, 4 B pad.
//! s8 (cine8): u32 at 24 = POI table offset, u32 at 28 = POI count (0 = none; older
//! paks have zeros there). POI record (32 B): f32 x, f32 z (ENGINE space = game x
//! mirrored, like the PSP player), u16 cell x, u16 cell y (hud_sheet_03 `map_*` cell,
//! retail 512 px atlas), u8 category (0 store, 1 save point, 2 crib, 3 mission start,
//! 4 train station), 3 B pad, name[16] (mission starts: `tss01`, ...; else empty).

use crate::texture;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

const SHEETS: [&str; 8] = [
    "hud_sheet_01.tga",
    "hud_sheet_02.tga",
    "hud_sheet_03.tga",
    "hud_sheet_09.tga",
    "hud_sheet_10.tga",
    "hud_sheet_11.tga",
    "hud_sheet_13.tga",
    "hud_sheet_15.tga",
];
pub const FONTS: [&str; 6] = [
    "px_hdg.vf3_xbox2",
    "px_hdgoutline.vf3_xbox2",
    "px_thin.vf3_xbox2",
    "px_giantvar2.vf3_xbox2",
    "px_giantvar.vf3_xbox2",
    "px_giantout.vf3_xbox2",
];

fn name64(d: &[u8], at: usize) -> String {
    let raw = &d[at..at + 64];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(64);
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

struct Tex {
    name: String,
    lw: usize,
    lh: usize,
    t: texture::UiTexture,
}

pub fn build(packs: &PackSet, out_path: &str) {
    let mut peg_cache: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new();
    let all_pegs: Vec<String> = packs.by_extension("peg_xbox2").map(|(_, e)| e.name.to_ascii_lowercase()).collect();
    let mut find = |name: &str, preferred: &[&str]| -> Option<sr_formats::peg::DecodedTexture> {
        let want = name.to_ascii_lowercase();
        let order: Vec<String> = preferred.iter().map(|p| p.to_ascii_lowercase()).chain(all_pegs.iter().cloned()).collect();
        for p in order {
            let entry = peg_cache.entry(p.clone()).or_insert_with(|| {
                let d = packs.read(&p).ok()?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((data, entries)) = entry else { continue };
            if let Some(e) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(&want)) {
                match sr_formats::peg::decode(data, e) {
                    Ok(d) => {
                        println!("  {name}: {}x{} from {p}", d.width, d.height);
                        return Some(d);
                    }
                    Err(err) => println!("  {name} in {p}: {err}"),
                }
            }
        }
        println!("  {name}: NOT FOUND");
        None
    };

    let mut texs: Vec<Tex> = Vec::new();
    let add = |name: &str, d: &sr_formats::peg::DecodedTexture, scale: f32, texs: &mut Vec<Tex>| -> u32 {
        let t = texture::ui(d.width, d.height, &d.rgba, scale);
        texs.push(Tex { name: name.to_ascii_lowercase(), lw: d.width, lh: d.height, t });
        (texs.len() - 1) as u32
    };
    for s in SHEETS {
        if let Some(d) = find(s, &["interface-backend.peg_xbox2"]) {
            let scale = (0.5f32).min(512.0 / d.width.max(d.height) as f32);
            add(s, &d, scale, &mut texs);
        }
    }
    // gunfire effect textures (desktop combat.rs FX_TEXTURES, used by the ported fx.rs)
    for (name, peg) in [
        ("ds_exp_flare_hot.tga", "bullethit_me.peg_xbox2"),
        ("ds_smoke_light05.tga", "muzz_handgun.peg_xbox2"),
        ("ds_smoke_light03.tga", "bullethit_co.peg_xbox2"),
        ("ds_rock_gray_lt01.tga", "bullethit_co.peg_xbox2"),
        ("ds_bloodmist01.tga", "blood-hit01.peg_xbox2"),
        ("ds_bloodhit01.tga", "blood-hit01.peg_xbox2"),
        ("ds_blooddrops01.tga", "blood-hit01.peg_xbox2"),
    ] {
        if let Some(d) = find(name, &[peg]) {
            add(name, &d, (64.0 / d.width.max(d.height) as f32).min(1.0), &mut texs);
        }
    }
    if let Some(d) = find("mapsaintsrow.tga", &["interface-map.peg_xbox2"]) {
        add("mapsaintsrow.tga", &d, 512.0 / d.width.max(d.height) as f32, &mut texs);
    }
    let mut fonts: Vec<(String, Vec<u8>, u32)> = Vec::new();
    for f in FONTS {
        let Ok(vf3) = packs.read(f) else {
            println!("  font {f}: NOT FOUND");
            continue;
        };
        if vf3.len() < 0xBC || &vf3[0..4] != b"TNFV" {
            println!("  font {f}: not a VF3");
            continue;
        }
        let peg = name64(&vf3, 0x28);
        let bitmap = name64(&vf3, 0x68);
        let peg = format!("{}.peg_xbox2", peg.strip_suffix(".peg").unwrap_or(&peg));
        let tex = match texs.iter().position(|t| t.name.eq_ignore_ascii_case(&bitmap)) {
            Some(i) => i as u32,
            None => {
                let Some(d) = find(&bitmap, &[peg.as_str()]) else { continue };
                let scale = (0.5f32).min(512.0 / d.width.max(d.height) as f32);
                add(&bitmap, &d, scale, &mut texs)
            }
        };
        fonts.push((f.to_owned(), vf3, tex));
    }

    // ---- write ----
    let mut b: Vec<u8> = Vec::new();
    let p32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let p16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    let align = |b: &mut Vec<u8>| {
        while b.len() % 16 != 0 {
            b.push(0);
        }
    };
    b.extend_from_slice(b"SWH1");
    for _ in 0..5 {
        p32(&mut b, 0);
    }
    align(&mut b);
    let mut offs = Vec::new();
    for t in &texs {
        align(&mut b);
        let clut = b.len() as u32;
        for c in &t.t.clut {
            p32(&mut b, *c);
        }
        align(&mut b);
        let data = b.len() as u32;
        b.extend_from_slice(&t.t.data);
        offs.push((clut, data));
    }
    let mut font_offs = Vec::new();
    for (_, vf3, _) in &fonts {
        align(&mut b);
        font_offs.push(b.len() as u32);
        b.extend_from_slice(vf3);
    }
    align(&mut b);
    let tex_off = b.len() as u32;
    let name32 = |b: &mut Vec<u8>, n: &str| {
        let mut a = [0u8; 32];
        let k = n.len().min(31);
        a[..k].copy_from_slice(&n.as_bytes()[..k]);
        b.extend_from_slice(&a);
    };
    let mut kib = 0usize;
    for (t, (clut, data)) in texs.iter().zip(&offs) {
        name32(&mut b, &t.name);
        for v in [t.t.w, t.t.h, t.t.cw, t.t.ch, t.lw, t.lh] {
            p16(&mut b, v as u16);
        }
        p32(&mut b, *clut);
        p32(&mut b, *data);
        b.extend_from_slice(&[0u8; 12]);
        kib += t.t.data.len() / 1024 + 1;
        println!("  tex {:<22} logical {}x{} -> {}x{} (content {}x{})", t.name, t.lw, t.lh, t.t.w, t.t.h, t.t.cw, t.t.ch);
    }
    let font_off = b.len() as u32;
    for ((name, vf3, tex), off) in fonts.iter().zip(&font_offs) {
        name32(&mut b, name);
        p32(&mut b, *off);
        p32(&mut b, vf3.len() as u32);
        p32(&mut b, *tex);
        p32(&mut b, 0);
    }
    // s8 (cine8): static radar / pause-map icons
    let pois = pois(packs);
    align(&mut b);
    let poi_off = b.len() as u32;
    for p in &pois {
        b.extend_from_slice(&p.x.to_le_bytes());
        b.extend_from_slice(&p.z.to_le_bytes());
        p16(&mut b, p.cell[0]);
        p16(&mut b, p.cell[1]);
        // s27 save27: byte 13 = 1 when bytes 14..16 hold the retail navpoint y (i16 decimetres); old paks = 0
        let (has_y, y) = if p.y.is_finite() && p.y.abs() < 3000.0 { (1u8, (p.y * 10.0).round() as i16) } else { (0, 0) };
        let yb = y.to_le_bytes();
        b.extend_from_slice(&[p.cat, has_y, yb[0], yb[1]]);
        let mut a = [0u8; 16];
        let k = p.name.len().min(15);
        a[..k].copy_from_slice(&p.name.as_bytes()[..k]);
        b.extend_from_slice(&a);
    }
    b[24..28].copy_from_slice(&poi_off.to_le_bytes());
    b[28..32].copy_from_slice(&(pois.len() as u32).to_le_bytes());
    for (i, v) in [1, texs.len() as u32, fonts.len() as u32, tex_off, font_off].iter().enumerate() {
        b[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    std::fs::write(out_path, &b).expect("write hud.pak");
    println!("hud: {} textures (~{kib} KiB of texels), {} fonts -> {} KiB", texs.len(), fonts.len(), b.len() / 1024);
}

// ---------------------------------------------------------------- s8 (cine8): static radar / map icons
// Desktop radar_pois.rs + shops.rs load_catalog + hud.rs site_icon / site_blips, in short:
// stores = `.cts` Triggers whose `Trigger action` is a store kind (icon by kind, centre = its
// start nav), save spots = crib if a cribs.xtbl SaveNavpoint is within 60 m else save point
// (map55), mission starts = mission_start.cts navpoints `mission_start_<gang><nn>`.

const POI_STORE: u8 = 0;
const POI_SAVE: u8 = 1;
const POI_CRIB: u8 = 2;
const POI_MISSION: u8 = 3;

/// hud_sheet_03 cells (sr-ui MAP_ICONS, bitmap_sheets.xtbl).
fn icon_cell(name: &str) -> Option<[u16; 2]> {
    Some(match name {
        "map_store_clothing_mid" => [5, 197],
        "map_store_gun" => [5, 245],
        "map_store_hairsalon" => [5, 293],
        "map_store_jewelry" => [5, 341],
        "map_store_liqour" => [5, 389],
        "map_store_mechanic" => [5, 437],
        "map_store_music" => [53, 53],
        "map_store_surgeon" => [53, 101],
        "map_store_tattoo" => [53, 149],
        "map_store_food" => [53, 245],
        "map_store_cardealer_low" => [5, 53],
        "map_store_movie" => [53, 5],
        "map_store_forgive" => [53, 197],
        "map_start_mission_3ss" => [149, 101],
        "map_start_mission_lc" => [149, 149],
        "map_start_mission_vk" => [149, 197],
        "map_start_mission_wr" => [149, 245],
        "map_other_crib" => [341, 197],
        "map_other_save" => [293, 437],
        _ => return None,
    })
}

/// shops.rs kind_of + hud.rs site_icon: `Trigger action` -> icon (None = not a map site).
fn action_icon(action: &str) -> Option<&'static str> {
    Some(match action.trim().to_ascii_lowercase().as_str() {
        "weapon store" => "map_store_gun",
        "freckle bitches" => "map_store_food",
        "save spot" => "map_other_save",
        "clothing store" => "map_store_clothing_mid",
        "liquor store" => "map_store_liqour",
        "jewelry store" => "map_store_jewelry",
        "tattoo parlor" => "map_store_tattoo",
        "hair salon" => "map_store_hairsalon",
        "plastic surgeon" => "map_store_surgeon",
        "music store" => "map_store_music",
        "car mechanic" => "map_store_mechanic",
        _ => return None,
    })
}

fn mission_icon(nav: &str) -> Option<&'static str> {
    let rest = nav.strip_prefix("mission_start_")?;
    Some(if rest.starts_with("lc") {
        "map_start_mission_lc"
    } else if rest.starts_with("vk") {
        "map_start_mission_vk"
    } else if rest.starts_with("wr") {
        "map_start_mission_wr"
    } else if rest.starts_with("tss") {
        "map_start_mission_3ss"
    } else {
        return None;
    })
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

pub struct Poi {
    pub x: f32,
    pub z: f32,
    pub cell: [u16; 2],
    pub cat: u8,
    pub name: String,
    /// s27 save27: retail navpoint y (engine = game y), NaN = unknown
    pub y: f32,
}

pub fn pois(packs: &PackSet) -> Vec<Poi> {
    let mut navs: HashMap<String, [f32; 2]> = HashMap::new();
    let mut nav_y: HashMap<String, f32> = HashMap::new(); // s27 save27
    let mut sites: Vec<(String, String, String)> = Vec::new(); // (trigger, start nav, action)
    let mut starts: Vec<(String, [f32; 2])> = Vec::new();
    let mut cts: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.to_ascii_lowercase()).filter(|n| !n.contains("camera") && !n.starts_with("e3_")).collect();
    cts.sort();
    cts.dedup();
    for name in &cts {
        let Ok(bytes) = packs.read(name) else { continue };
        let Ok(file) = sr_cutscene::parse(&bytes) else { continue };
        for o in file.objects_named("Navpoint") {
            let Some(n) = o.name.clone() else { continue };
            let Some(p) = o.field("Pos").map(|f| nums(&f.value)).filter(|v| v.len() == 3) else { continue };
            let pos = [-p[0], p[2]]; // game -> engine (x mirrored)
            let key = n.trim().to_ascii_lowercase();
            if name == "mission_start.cts" && mission_icon(&key).is_some() {
                starts.push((key.clone(), pos));
            }
            nav_y.entry(key.clone()).or_insert(p[1]); // s27 save27
            navs.entry(key).or_insert(pos);
        }
        for o in file.objects_named("Trigger") {
            let Some(n) = o.name.clone() else { continue };
            let Some(a) = o.field("Trigger action").and_then(|f| f.value.as_text()) else { continue };
            if action_icon(a).is_none() {
                continue;
            }
            let start = o.field("Start nav").and_then(|f| f.value.as_text()).map(|t| t.trim().to_owned()).unwrap_or_else(|| n.clone());
            sites.push((n.to_ascii_lowercase(), start.to_ascii_lowercase(), a.trim().to_ascii_lowercase()));
        }
    }
    // cribs.xtbl CribSave/SaveNavpoint
    let mut crib_navs: Vec<[f32; 2]> = Vec::new();
    if let Ok(b) = packs.read("cribs.xtbl") {
        if let Ok(t) = sr_tables::Table::parse("cribs.xtbl", &b) {
            for r in t.records() {
                if let Some(nav) = r.text_at("CribSave/SaveNavpoint") {
                    if let Some(p) = navs.get(&nav.trim().to_ascii_lowercase()) {
                        crib_navs.push(*p);
                    }
                }
            }
        }
    }
    sites.sort();
    sites.dedup();
    let mut out: Vec<Poi> = Vec::new();
    let push = |out: &mut Vec<Poi>, x: f32, z: f32, y: f32, icon: &str, cat: u8, name: &str, merge: f32| {
        let Some(cell) = icon_cell(icon) else { return };
        if !x.is_finite() || !z.is_finite() || out.iter().any(|p| p.cell == cell && (p.x - x).hypot(p.z - z) < merge) {
            return;
        }
        out.push(Poi { x, z, cell, cat, name: name.to_owned(), y });
    };
    for (trig, start, action) in &sites {
        let Some(&[x, z]) = navs.get(start).or_else(|| navs.get(trig)) else { continue };
        let y = nav_y.get(start).or_else(|| nav_y.get(trig)).copied().unwrap_or(f32::NAN); // s27 save27
        let icon = action_icon(action).unwrap();
        if icon == "map_other_save" {
            let crib = crib_navs.iter().any(|c| (c[0] - x).hypot(c[1] - z) < 60.0);
            if crib {
                push(&mut out, x, z, y, "map_other_crib", POI_CRIB, "", 15.0);
            } else {
                push(&mut out, x, z, y, icon, POI_SAVE, "", 15.0);
            }
        } else {
            push(&mut out, x, z, y, icon, POI_STORE, "", 15.0);
        }
    }
    starts.sort_by(|a, b| a.0.cmp(&b.0));
    for (n, [x, z]) in &starts {
        push(&mut out, *x, *z, nav_y.get(n).copied().unwrap_or(f32::NAN), mission_icon(n).unwrap(), POI_MISSION, n.trim_start_matches("mission_start_"), 1.0);
    }
    let count = |c: u8| out.iter().filter(|p| p.cat == c).count();
    println!("  pois: {} stores, {} save points, {} cribs, {} mission starts ({} cts, {} trigger sites)", count(POI_STORE), count(POI_SAVE), count(POI_CRIB), count(POI_MISSION), cts.len(), sites.len());
    for p in out.iter().filter(|p| p.cat == POI_SAVE || p.cat == POI_CRIB) {
        println!("  s27 save27: save poi cat {} at engine x {:.2} y {:.2} z {:.2}", p.cat, p.x, p.y, p.z);
    }
    if let Some(p) = out.iter().find(|p| p.name == "tss01") {
        println!("  mission_start_tss01 at engine x {:.1} z {:.1}", p.x, p.z);
    }
    out
}
