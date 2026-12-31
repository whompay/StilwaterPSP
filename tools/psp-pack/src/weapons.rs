// SPDX-License-Identifier: Apache-2.0
//! Weapons for player.pak: the retail weapon meshes of the PSP wheel slots, the
//! right-hand attachment, and each weapon's ready / fire / reload clips (resolved
//! through GML1.xtbl exactly like the desktop arsenal.rs), stats from weapons.xtbl.
//!
//! Section (offset at header +60, player.pak version 3):
//!   u32 count, i32 hand_bone, i32 upper_bone, u32 pad, f32 hand_tag[12] (4x3 columns);
//!   per weapon (128 B): name[24], u32 vert_off, u32 vert_count, u32 idx_off,
//!   u32 idx_count, u16 texture, u16 flags (1 alpha), f32 muzzle[3], i16 clip ready,
//!   i16 clip fire, i16 clip reload, i16 pad, u32 magazine, u32 max_rounds,
//!   f32 refire_s, u32 pellets, f32 cone_deg, u32 automatic, pad.
//! Weapon vertex (24 B, GE TEXTURE_32BITF | NORMAL_8BIT | VERTEX_32BITF): f32 uv[2],
//!   i8 normal[3] + pad, f32 pos[3] (engine space, grip at the origin, barrel +Z).

use glam::{Mat4, Vec3};
use sr_character::Assets;
use sr_formats::mesh;
use std::collections::HashMap;

/// PSP wheel slots (src/hud.rs SLOTS): (weapons.xtbl name, mesh files, desktop arsenal.rs mesh_names).
pub const WEAPONS: [(&str, &[&str]); 7] = [
    ("baseball_bat", &["p_batwood.smesh_xbox2"]),
    ("glock", &["p_glock21c.smesh_xbox2"]),
    ("tec9", &["p_tec9.smesh_xbox2"]),
    ("pump_action_shotgun", &["cut_shotgun.smesh_xbox2", "p_dblb_shotgun.smesh_xbox2"]),
    ("ak47", &["cut_ak47.smesh_xbox2"]),
    ("molotov", &["p_molotov.smesh_xbox2"]),
    ("rpg_launcher", &["p_rpg.smesh_xbox2"]),
];
const RIGHT_HAND: [&str; 6] = ["right hand", "r-hand", "rhand", "r_hand", "bip01 r hand", "bip01_r_hand"];

/// s15 cine15: when set (cutscene looks), `collect` lists these (item name, mesh file candidates)
/// instead of WEAPONS, without clips (the actor's held cutscene items).
pub static CS_ITEMS: std::sync::Mutex<Option<Vec<(String, Vec<String>)>>> = std::sync::Mutex::new(None);

pub struct WeaponOut {
    pub name: String,
    pub verts: Vec<[u8; 24]>,
    pub indices: Vec<u16>,
    pub texture: Option<(usize, usize, Vec<u8>)>,
    pub alpha: bool,
    pub muzzle: Vec3,
    pub clips: [Option<String>; 3],
    pub mag: u32,
    pub max_rounds: u32,
    pub refire_s: f32,
    pub pellets: u32,
    pub cone_deg: f32,
    pub auto: bool,
}

pub struct Weapons {
    pub list: Vec<WeaponOut>,
    pub hand_bone: i32,
    pub upper_bone: i32,
    pub tag: Mat4,
}

/// GML1.xtbl group -> ID -> clip (desktop arsenal.rs GroupClips).
fn gml_groups(t: &sr_tables::Table) -> HashMap<String, HashMap<String, String>> {
    fn walk(e: &sr_tables::Element, out: &mut HashMap<String, String>) {
        if let (Some(id), Some(file)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
            let clip = file.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase();
            out.entry(id.trim().to_ascii_lowercase()).or_insert(clip);
            return;
        }
        for c in &e.children {
            walk(c, out);
        }
    }
    let mut groups = HashMap::new();
    for r in t.records().iter().flat_map(|r| r.children_named("Groups")).flat_map(|g| g.children_named("Group")) {
        let Some(name) = r.text_at("group") else { continue };
        let mut ids = HashMap::new();
        walk(r, &mut ids);
        groups.insert(name.trim().to_ascii_lowercase(), ids);
    }
    groups
}

fn group_chain(group: &str) -> Vec<String> {
    let g = group.to_ascii_lowercase();
    let tail: &[&str] = match g.as_str() {
        "mac10" | "smg" | "revolver" => &["pistol"],
        "spas12" | "sawedoff" => &["shot gun", "ak"],
        "shot gun" | "sniper" | "rpg" => &["ak"],
        "melee 2h" | "knife" | "nightstick" | "stun gun" | "pimpslap" | "pimp" | "thrown" => &["melee 1h", "melee"],
        "melee 1h" => &["melee"],
        _ => &[],
    };
    let mut out = vec![g.clone()];
    out.extend(tail.iter().map(|s| s.to_string()));
    out.push("default".into());
    out
}

pub fn collect(assets: &Assets, packs: &sr_formats::vpp::PackSet, tables: &sr_tables::TableSet, rig: &sr_anim::Rig) -> Weapons {
    let gml = tables.get("GML1").map(|t| gml_groups(&t)).unwrap_or_default();
    let weapons = tables.get("weapons").ok();
    let tag = rig.tags.iter().find(|t| RIGHT_HAND.iter().any(|n| t.name.eq_ignore_ascii_case(n)));
    let hand_bone = tag.map(|t| t.bone).or_else(|| RIGHT_HAND.iter().find_map(|n| rig.find(n))).map_or(-1, |b| b as i32);
    let tag_m = tag.map_or(Mat4::IDENTITY, |t| Mat4::from_translation(t.translation) * Mat4::from_mat3(t.rotation.transpose()));
    let upper_bone = rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("spine")).map_or(-1, |b| b as i32);
    println!(
        "weapons: hand bone {hand_bone} ({:?}, tag {:?}), upper body from bone {upper_bone} ({:?})",
        rig.bones.get(hand_bone.max(0) as usize).map(|b| &b.name),
        tag.map(|t| &t.name),
        rig.bones.get(upper_bone.max(0) as usize).map(|b| &b.name)
    );
    let mut list = Vec::new();
    // s15 cine15: cutscene held items replace the game list when CS_ITEMS is set
    let cs_items = CS_ITEMS.lock().unwrap().clone();
    let table: Vec<(String, Vec<String>)> = cs_items.clone().unwrap_or_else(|| WEAPONS.iter().map(|(n, f)| ((*n).to_owned(), f.iter().map(|x| (*x).to_owned()).collect())).collect());
    for (wname, files) in &table {
        let wname = wname.as_str();
        let rec = weapons.as_ref().and_then(|t| t.records().iter().find(|r| r.text_at("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case(wname))).cloned());
        let s = |p: &str| rec.as_ref().and_then(|r| r.text_at(p)).unwrap_or("").trim().to_owned();
        let u = |p: &str, d: u32| rec.as_ref().and_then(|r| r.i64_at(p)).and_then(|n| u32::try_from(n).ok()).unwrap_or(d);
        let f = |p: &str, d: f32| rec.as_ref().and_then(|r| r.f32_at(p)).unwrap_or(d);
        let group = s("Animation_Group");
        let chain = group_chain(&group);
        let resolve = |ids: &[&str]| -> Option<String> {
            for id in ids {
                for g in &chain {
                    if let Some(c) = gml.get(g).and_then(|m| m.get(*id)) {
                        return Some(c.clone());
                    }
                }
            }
            None
        };
        let clips = if cs_items.is_some() { [None, None, None] } else { [resolve(&["stand ready", "combat stand"]), resolve(&["stand fire", "attack a", "throw item"]), resolve(&["reload"])] }; // s15 cine15
        // mesh
        let Some((file, data)) = files.iter().find_map(|f| packs.read(f).ok().map(|d| (f.as_str(), d))) else {
            println!("  {wname}: no mesh");
            continue;
        };
        let Ok(parsed) = mesh::parse(&data) else {
            println!("  {wname}: mesh parse failed");
            continue;
        };
        let Some(lod) = parsed.lods.first() else { continue };
        let g = mesh::lod_geometry(&data, lod);
        let n = g.positions.len();
        if n == 0 || n > 65535 {
            continue;
        }
        // grip into the palm (desktop combat.rs: centre of the lowest 40 % of the vertices, x = 0)
        let mut ys: Vec<f32> = g.positions.iter().map(|p| p[1]).collect();
        ys.sort_by(f32::total_cmp);
        let cut = ys[(n * 2 / 5).min(n - 1)];
        let low: Vec<Vec3> = g.positions.iter().map(|p| Vec3::from(*p)).filter(|p| p.y <= cut).collect();
        let grip = low.iter().copied().sum::<Vec3>() / low.len().max(1) as f32;
        let grip = Vec3::new(0.0, grip.y, grip.z);
        let verts: Vec<[u8; 24]> = (0..n)
            .map(|i| {
                let mut v = [0u8; 24];
                let uv = g.uvs.get(i).copied().unwrap_or_default();
                v[0..4].copy_from_slice(&uv[0].to_le_bytes());
                v[4..8].copy_from_slice(&uv[1].to_le_bytes());
                let nn = g.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                for k in 0..3 {
                    v[8 + k] = ((nn[k].clamp(-1.0, 1.0) * 127.0).round() as i8) as u8;
                }
                let p = Vec3::from(g.positions[i]) - grip;
                for k in 0..3 {
                    v[12 + k * 4..16 + k * 4].copy_from_slice(&p[k].to_le_bytes());
                }
                v
            })
            .collect();
        let mut indices = Vec::new();
        let mut tex_name = None;
        for (first, count, material) in &g.draws {
            indices.extend(g.indices[*first as usize..(*first + *count) as usize].iter().map(|i| *i as u16));
            if tex_name.is_none() {
                tex_name = match parsed.material_plan(*material as usize) {
                    mesh::MaterialPlan::Standard { diffuse } => diffuse,
                    mesh::MaterialPlan::Paint { dirt } => dirt,
                    _ => None,
                };
            }
        }
        let peg = file.replace(".smesh_xbox2", ".peg_xbox2");
        let texture = tex_name.as_deref().and_then(|t| assets.texture(std::slice::from_ref(&peg), t)).map(|t| (t.width, t.height, t.rgba.clone()));
        let (mn, mx) = (Vec3::from(g.min) - grip, Vec3::from(g.max) - grip);
        let c = (mn + mx) * 0.5;
        let muzzle = Vec3::new(c.x, c.y, mx.z);
        let trig = s("Trigger_Type").to_ascii_lowercase();
        let w = WeaponOut {
            name: wname.to_owned(),
            verts,
            indices,
            alpha: texture.as_ref().is_some_and(|t| t.2.chunks_exact(4).any(|p| p[3] < 128)),
            texture,
            muzzle,
            clips,
            mag: u("Magazine_Size", 0),
            max_rounds: u("Max_Rounds", 0),
            refire_s: u("Refire_Delay", 300) as f32 / 1000.0,
            pellets: u("Shots_Per_Round", 1).max(1),
            cone_deg: f("Fire_Cone_Angle", 0.0),
            auto: trig.contains("auto"),
        };
        println!(
            "  {wname}: {file} {} verts {} tris, tex {:?}, group {group:?}, clips {:?}, mag {} max {} refire {:.2}s pellets {} cone {} trigger {trig:?}",
            n, w.indices.len() / 3, tex_name, w.clips, w.mag, w.max_rounds, w.refire_s, w.pellets, w.cone_deg
        );
        list.push(w);
    }
    Weapons { list, hand_bone, upper_bone, tag: tag_m }
}
