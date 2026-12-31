// SPDX-License-Identifier: Apache-2.0
//! s8: the first mission (tss01 "Canonized") for the PSP, SCALED DOWN (user): 3 of the 5
//! retail fighters (waves 1 / 2+3) and 4 of the CTS spectators.
//!
//! `psp-pack <packfiles> mission <out dir> [max_tex]` writes
//! * `mission_<n>.pak`: one SWC1 pak per retail char type the kept humans use
//!   (TS_X_M_Thug1-01 / TS_X_M_Thug2-01, lowest LOD, small textures, 15 fps clips;
//!   the second look borrows the first look's clips like ped_*.pak);
//! * `mission.txt`: the look lines (same tokens as peds.txt, prefixed `look`), the retail
//!   navpoints the PSP needs (tss01.cts + mission_start.cts, ENGINE space = x mirrored,
//!   yaw = -orient), the kept humans (`actor <name> <look> <thug|spec> <wave> <nav>`) and
//!   the thug punches (`punch <role> <impact s> <clip s>` from melee.xtbl + GML1 Default).

use sr_character::Assets;
use std::sync::Arc;

/// (retail human, wave) kept for the PSP: wave 1 = thug1, wave 2 = thug2 + thug3 (retail 1 / 2+3 / 4+5).
/// s11 miss11: + the retail wave 3 (thug4 + thug5, same two char types: no extra pak, ~0 RAM).
const THUGS: [(&str, u8); 5] = [("tss01_thug1", 1), ("tss01_thug2", 2), ("tss01_thug3", 2), ("tss01_thug4", 3), ("tss01_thug5", 3)];
/// 4 of the 8 retail spectators (spec1/3/5/6 stand round the ring: north-west, north, east, south).
const SPECS: [&str; 4] = ["tss01_spec1", "tss01_spec3", "tss01_spec5", "tss01_spec6"];
/// Navpoints written to mission.txt besides the humans' start navs.
/// s11 miss11: + saintsrow.cts saintsrow_prologue_start (retail new-game start after tss_intro) and
/// saintsrow_church_gps (the retail post-intro waypoint).
const NAVS: [&str; 5] = ["mission_start_tss01", "tss01_player_church_start", "mission_start_tss01a", "saintsrow_prologue_start", "saintsrow_church_gps"];

#[derive(Default, Debug)]
struct Obj {
    kind: String,
    name: String,
    fields: Vec<(String, String)>,
}

/// Tiny `.cts` reader: `$Kind: "name"` starts an object, `$Key: value` / `+Key: value` add fields.
fn parse_cts(text: &str) -> Vec<Obj> {
    let mut out: Vec<Obj> = Vec::new();
    let kinds = ["Navpoint", "Human", "Trigger", "Group", "Vehicle", "Mover", "Camera", "Item", "Respawn"];
    for line in text.lines() {
        let l = line.trim();
        if !(l.starts_with('$') || l.starts_with('+')) {
            continue;
        }
        let Some((k, v)) = l[1..].split_once(':') else { continue };
        let (k, v) = (k.trim().to_string(), v.trim().trim_matches('"').to_string());
        if l.starts_with('$') && kinds.contains(&k.as_str()) {
            out.push(Obj { kind: k, name: v, fields: Vec::new() });
        } else if let Some(o) = out.last_mut() {
            o.fields.push((k, v));
        }
    }
    out
}

fn field<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.fields.iter().find(|f| f.0.eq_ignore_ascii_case(k)).map(|f| f.1.as_str())
}

fn nums(s: &str) -> Vec<f32> {
    s.split(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '[' || c == ']' || c == ',').filter_map(|t| t.parse().ok()).collect()
}

fn anims(packs: &sr_formats::vpp::PackSet) -> Vec<String> {
    let mut v: Vec<String> = packs.by_extension("anim_xbox2").map(|(_, e)| e.name.trim_end_matches(".anim_xbox2").to_ascii_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "tss01.cts", "saintsrow.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("mission: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let mut txt = String::from("# s8 tss01 (psp-pack mission): look / nav <name> x y z yaw (engine space) / actor <name> <look> <thug|spec> <wave> <nav> / punch <role> <impact> <len>\n");
    // humans -> char types -> looks
    let mut humans: Vec<(&str, &str, u8, String, String)> = Vec::new(); // name, kind, wave, char type, nav
    for (h, w) in THUGS {
        if let Some(o) = find("Human", h) {
            humans.push((h, "thug", w, field(o, "Char type").unwrap_or("").to_string(), field(o, "Start nav").unwrap_or("").to_string()));
        }
    }
    for h in SPECS {
        if let Some(o) = find("Human", h) {
            humans.push((h, "spec", 0, field(o, "Char type").unwrap_or("").to_string(), field(o, "Start nav").unwrap_or("").to_string()));
        }
    }
    println!("mission: {} cts objects, kept humans {:?}", objs.len(), humans);
    let mut types: Vec<String> = Vec::new();
    for h in &humans {
        if !types.contains(&h.3) {
            types.push(h.3.clone());
        }
    }
    // navpoints
    let mut navs: Vec<String> = NAVS.iter().map(|s| s.to_string()).collect();
    navs.extend(humans.iter().map(|h| h.4.clone()));
    for n in &navs {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n, -p[0], p[1], p[2], -a);
                }
            }
            None => println!("mission: no navpoint {n}"),
        }
    }
    // clips
    let all = anims(&packs);
    for k in ["cheer", "taunt", "_mc_", "fight", "flnch", "_kd"] {
        let m: Vec<&String> = all.iter().filter(|n| n.starts_with("gml1") && n.contains(k)).take(40).collect();
        println!("anims gml1 *{k}*: {m:?}");
    }
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let book = crate::melee::book(&tables);
    let mv = |n: &str| book.iter().find(|m| m.name == n);
    let pick = |c: &[&str]| c.iter().find(|n| all.iter().any(|a| a == *n)).map(|s| s.to_string());
    let assets = Assets::from_packset(packs.clone());
    let mut donor: Option<(String, usize)> = None; // anim set, look index
    for (n, ty) in types.iter().enumerate() {
        let mut spec = match sr_character::assemble::npc_spec(&assets, ty) {
            Ok(s) => s,
            Err(e) => {
                println!("mission look {ty}: {e}");
                continue;
            }
        };
        let set = spec.anim_set.to_ascii_lowercase();
        let s = |x: &str| format!("{set}_{x}");
        let (p1, p2) = (mv("punch1r"), mv("punch1l"));
        // the first look's anim set decides the clips (borrowers use them)
        let set = donor.as_ref().map_or(set.clone(), |d| d.0.clone());
        let s = |x: &str| format!("{set}_{x}");
        let roles: Vec<(&str, Option<String>)> = vec![
            ("idle", pick(&[&s("bs_sd"), "gml1_bs_sd"])),
            ("walk", pick(&[&s("bs_walk"), "gml1_bs_walk"])),
            ("run", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("flee", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("dead", pick(&["gml1_fl_bk", "gml1_fl_dead"])),
            ("punch1", p1.map(|m| m.clip.clone())),
            ("punch2", p2.map(|m| m.clip.clone())),
            ("flinch", pick(&["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm", "gml1_mc_rd_flnch_bhh"])),
            ("stance", pick(&["gml1_mc_rd", "gml1_bs_sd"])),
            ("cheer", pick(&["gml1_bs_sd_taunt_a", "gml1_bs_sd"])),
        ];
        println!("mission look {n} {ty}: rig {} set {set} roles {roles:?}", spec.rig);
        let mut ch = None;
        for lod in [2usize, 1, 0] {
            spec.lod = lod;
            if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
                let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
                if v > 0 {
                    println!("  lod {lod}: {v} verts");
                    ch = Some(c);
                    break;
                }
            }
        }
        let Some(ch) = ch else {
            println!("  no mesh");
            continue;
        };
        // RAM: every look borrows the first look's clips (all TS_X_M thug rigs have 64 bones; the PSP
        // pose_clip checks the bone count and falls back to the bind pose otherwise)
        let borrow = donor.as_ref().map(|d| d.1);
        let mut clips: Vec<String> = Vec::new();
        for (_, c) in &roles {
            if let Some(c) = c {
                if !clips.contains(c) {
                    clips.push(c.clone());
                }
            }
        }
        *crate::player::PED_CLIPS.lock().unwrap() = Some(if borrow.is_some() { Vec::new() } else { clips });
        let file = format!("mission_{n}.pak");
        crate::player::build_full(packs.clone(), &format!("{out_dir}/{file}"), max_tex, Some(ch), None);
        if donor.is_none() {
            donor = Some((set.clone(), n));
        }
        let names: Vec<String> = roles.iter().map(|(r, c)| format!("{r}={}", c.clone().unwrap_or_default())).collect();
        txt += &format!("look {file} clips=mission_{}.pak {ty} {set} {}\n", borrow.unwrap_or(n), names.join(" "));
    }
    *crate::player::PED_CLIPS.lock().unwrap() = None;
    for (role, name) in [("punch1", "punch1r"), ("punch2", "punch1l")] {
        if let Some(m) = mv(name) {
            txt += &format!("punch {role} {:.3} {:.3}\n", m.impact.0, m.combo_start);
        }
    }
    for h in &humans {
        let look = types.iter().position(|t| *t == h.3).unwrap_or(0);
        txt += &format!("actor {} {} {} {} {}\n", h.0, look, h.1, h.2, h.4);
    }
    std::fs::write(format!("{out_dir}/mission.txt"), &txt).expect("mission.txt");
    print!("{txt}");
}

// ---------------------------------------------------------------------------------------------
// s17 miss17: tss01a "Back to Basics" (retail order after tss01), SCALED DOWN for the PSP.
// `psp-pack <packfiles> tss01a <out dir> [max_tex]` writes
// * `tss01a_<n>.pak`: SWC1 looks of the retail humans (VK_X_M_Thug1-02 = tss01a_vk1..6, TS_W_M_Troy-01
//   = tss01a_troy), lowest LOD; the second look borrows the first look's clips (same 64-bone rig, logged);
// * `tss01a.pak`: TEXT (despite the name: the runner's *.pak copy takes it) in mission.txt format:
//   look / nav / actor (<name> <look> <vk|troy> <group> <nav>) / punch / string lines.

/// retail tss01a.cts humans: (name, group) - group 1 = vk1+vk2, 2 = vk3+vk4, 3 = vk5+vk6, 0 = Troy.
const TSS01A_HUMANS: [(&str, u8); 7] = [("tss01a_troy", 0), ("tss01a_vk1", 1), ("tss01a_vk2", 1), ("tss01a_vk3", 2), ("tss01a_vk4", 2), ("tss01a_vk5", 3), ("tss01a_vk6", 3)];
/// retail navpoints the PSP flow uses (tss01a.cts + mission_start.cts).
const TSS01A_NAVS: [&str; 9] = ["mission_start_tss01a", "tss01a_gun_gps", "tss01a_vk1_gps", "tss01a_vk2_gps", "tss01a_vk3_gps", "tss01a_fnf_gps", "tss01a_fb_gps", "tss01a_freckle_bitches", "tss01a_troy_walk"];
/// retail US_Strings.txt lines used (tags stripped on the PSP).
const TSS01A_STRINGS: [&str; 12] = [
    "MSN_TSS01A_DISPLAY_NAME", "MSN_TSS01A_BUY_GUN", "MSN_TSS01A_KILL_VKS", "MSN_TSS01A_GET_CAR", "MSN_TSS01A_GO_TO_FF",
    "MSN_TSS01A_FORGIVE_DONE", "MSN_TSS01A_DROP_OFF", "MSN_TSS02_ABANDON_TROY", "MSN_LC07_FAIL_TROY", "MSN_TSS01A_CLERK_DIED",
    "MSN_TSS01A_GO_GUN", "MSN_TSS01A_STORY",
];

pub fn build_tss01a(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "tss01a.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("tss01a: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let mut txt = String::from("# s17 tss01a (psp-pack tss01a): look / nav <name> x y z yaw (engine space) / actor <name> <look> <vk|troy> <group> <nav> / punch / string KEY=text\n");
    let mut humans: Vec<(&str, u8, String, String)> = Vec::new(); // name, group, char type, nav
    for (h, g) in TSS01A_HUMANS {
        match find("Human", h) {
            Some(o) => humans.push((h, g, field(o, "Char type").unwrap_or("").to_string(), field(o, "Start nav").unwrap_or("").to_string())),
            None => println!("tss01a: no human {h}"),
        }
    }
    println!("tss01a: {} cts objects, humans {:?}", objs.len(), humans);
    // VK look first (6 users = the clip donor), Troy second
    let mut types: Vec<String> = Vec::new();
    for h in humans.iter().filter(|h| h.1 != 0).chain(humans.iter().filter(|h| h.1 == 0)) {
        if !types.contains(&h.2) {
            types.push(h.2.clone());
        }
    }
    let mut navs: Vec<String> = TSS01A_NAVS.iter().map(|s| s.to_string()).collect();
    navs.extend(humans.iter().map(|h| h.3.clone()));
    for n in &navs {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n, -p[0], p[1], p[2], -a);
                }
            }
            None => println!("tss01a: no navpoint {n}"),
        }
    }
    let all = anims(&packs);
    for k in ["pistol", "pst", "1h", "_gun", "fire", "shoot", "aim"] {
        let m: Vec<&String> = all.iter().filter(|n| n.starts_with("gml1") && n.contains(k)).take(30).collect();
        println!("anims gml1 *{k}*: {m:?}");
    }
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let book = crate::melee::book(&tables);
    let mv = |n: &str| book.iter().find(|m| m.name == n);
    let pick = |c: &[&str]| c.iter().find(|n| all.iter().any(|a| a == *n)).map(|s| s.to_string());
    let assets = Assets::from_packset(packs.clone());
    let mut donor: Option<(String, usize, String)> = None; // anim set, look index, rig
    for (n, ty) in types.iter().enumerate() {
        let mut spec = match sr_character::assemble::npc_spec(&assets, ty) {
            Ok(s) => s,
            Err(e) => {
                println!("tss01a look {ty}: {e}");
                continue;
            }
        };
        let own_set = spec.anim_set.to_ascii_lowercase();
        let set = donor.as_ref().map_or(own_set.clone(), |d| d.0.clone());
        let s = |x: &str| format!("{set}_{x}");
        let (p1, p2) = (mv("punch1r"), mv("punch1l"));
        let roles: Vec<(&str, Option<String>)> = vec![
            ("idle", pick(&[&s("bs_sd"), "gml1_bs_sd"])),
            ("walk", pick(&[&s("bs_walk"), "gml1_bs_walk"])),
            ("run", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("flee", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("dead", pick(&["gml1_fl_bk", "gml1_fl_dead"])),
            ("punch1", p1.map(|m| m.clip.clone())),
            ("punch2", p2.map(|m| m.clip.clone())),
            ("flinch", pick(&["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm", "gml1_mc_rd_flnch_bhh"])),
            ("stance", pick(&["gml1_ps_rd", "gml1_mc_rd", "gml1_bs_sd"])), // s17: VKs / Troy carry berettas (pistol ready)
            ("cheer", pick(&["gml1_bs_sd_taunt_a", "gml1_bs_sd"])),
        ];
        println!("tss01a look {n} {ty}: rig {} own set {own_set} clips set {set} roles {roles:?}", spec.rig);
        if let Some(d) = &donor {
            if d.2 != spec.rig {
                println!("  WARNING: rig {} differs from the donor rig {} (PSP pose_clip checks the bone count)", spec.rig, d.2);
            }
        }
        let mut ch = None;
        for lod in [2usize, 1, 0] {
            spec.lod = lod;
            if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
                let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
                if v > 0 {
                    println!("  lod {lod}: {v} verts");
                    ch = Some(c);
                    break;
                }
            }
        }
        let Some(ch) = ch else {
            println!("  no mesh");
            continue;
        };
        let borrow = donor.as_ref().map(|d| d.1);
        let mut clips: Vec<String> = Vec::new();
        for c in roles.iter().filter_map(|r| r.1.as_ref()) {
            if !clips.contains(c) {
                clips.push(c.clone());
            }
        }
        *crate::player::PED_CLIPS.lock().unwrap() = Some(if borrow.is_some() { Vec::new() } else { clips });
        let file = format!("tss01a_{n}.pak");
        crate::player::build_full(packs.clone(), &format!("{out_dir}/{file}"), max_tex, Some(ch), None);
        if donor.is_none() {
            donor = Some((set.clone(), n, spec.rig.clone()));
        }
        let names: Vec<String> = roles.iter().map(|(r, c)| format!("{r}={}", c.clone().unwrap_or_default())).collect();
        txt += &format!("look {file} clips=tss01a_{}.pak {ty} {set} {}\n", borrow.unwrap_or(n), names.join(" "));
    }
    *crate::player::PED_CLIPS.lock().unwrap() = None;
    for (role, name) in [("punch1", "punch1r"), ("punch2", "punch1l")] {
        if let Some(m) = mv(name) {
            txt += &format!("punch {role} {:.3} {:.3}\n", m.impact.0, m.combo_start);
        }
    }
    for h in &humans {
        let look = types.iter().position(|t| *t == h.2).unwrap_or(0);
        txt += &format!("actor {} {} {} {} {}\n", h.0, look, if h.1 == 0 { "troy" } else { "vk" }, h.1, h.3);
    }
    // retail strings (US_Strings.txt in misc.vpp: UTF-16 'KEY=text'), <tags> stripped
    match packs.read("US_Strings.txt").or_else(|_| packs.read("us_strings.txt")) {
        Ok(b) => {
            let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let s = String::from_utf16_lossy(&u);
            for k in TSS01A_STRINGS {
                let pre = format!("{k}=");
                if let Some(l) = s.lines().find(|l| l.trim_start_matches('\u{feff}').starts_with(&pre)) {
                    let mut v = String::new();
                    let mut tag = false;
                    for c in l.trim_start_matches('\u{feff}')[pre.len()..].chars() {
                        match c {
                            '<' => tag = true,
                            '>' => tag = false,
                            _ if !tag => v.push(c),
                            _ => {}
                        }
                    }
                    txt += &format!("string {k}={}\n", v.trim());
                } else {
                    println!("tss01a: no string {k}");
                }
            }
        }
        Err(e) => println!("tss01a: US_Strings.txt: {e}"),
    }
    std::fs::write(format!("{out_dir}/tss01a.pak"), &txt).expect("tss01a.pak");
    print!("{txt}");
}

// ------------------------------------------------------------------------------------------------
// s18 miss18: tss02 "Reclamation" (retail tss02.lua / tss02.cts), SCALED DOWN for the PSP:
// Troy + Julius, the three gang lieutenants (tss02_wrleader2 / tss02_lcleader / tss02_vkleader) and the two
// nearest men of the same char type each (9 enemies of the retail 30), the retail police car model
// (car_4dr_police01 -> tss02_cop.pak via cars::build_named), navs + retail strings -> tss02.pak (text).
// `psp-pack <packfiles> tss02 <out dir> [max_tex]`.

const TSS02_LEADERS: [(&str, u8); 3] = [("tss02_wrleader2", 1), ("tss02_lcleader", 2), ("tss02_vkleader", 3)];
/// men per lieutenant (nearest of the same char type; retail has 6-12 per gang + the gangs fight each other)
const TSS02_MEN: usize = 2;
const TSS02_NAVS: [&str; 10] = [
    "mission_start_tss02", "tss02_$n_start", "tss02_$execute lua script000", "tss02_troy_dest", "tss02_julius_dest",
    "tss02_cop_car", "tss02_cop_car2", "saintsrow_church1_gps", "tss02_$nav000", "tss02_$nav001",
];
const TSS02_STRINGS: [&str; 14] = [
    "MSN_TSS02_DISPLAY_NAME", "MSN_TSS02_WAIT", "MSN_TSS02_GOTO_DOCKS", "MSN_TSS02_KILL", "MSN_TSS02_FIND_CAR",
    "MSN_TSS02_LOSE_TAIL", "MSN_TSS02_DROP_OFF", "MSN_TSS02_ABANDON_TROY", "MSN_TSS02_ABANDON_JULIUS",
    "MSN_TSS02_TROY_DEAD", "MSN_TSS02_JULIUS_DEAD", "MSN_TSS02_PICK_UP", "MSN_TSS02_COPS", "MSN_TSS02_STORY",
];

/// Look paks `<prefix>_<n>.pak` for `types` (the first look holds the clips, the others borrow them, as
/// build_tss01a); returns the `look ...` lines.
fn mission_looks(packs: &Arc<sr_formats::vpp::PackSet>, out_dir: &str, prefix: &str, types: &[String], max_tex: usize) -> String {
    mission_looks_ex(packs, out_dir, prefix, types, max_tex, false)
}

/// s21 story21: `split_rigs` = a FEMALE look (own anim set p?f* / g?f*, e.g. pfl1_high_heels) gets its own clips
/// (vk01's hostages next to the male VKs) instead of borrowing the first (male) look's; male looks of other rigs still
/// borrow (64 bones each; job 21501 first gave every rig its own clips = ~400 KiB RAM each).
fn mission_looks_ex(packs: &Arc<sr_formats::vpp::PackSet>, out_dir: &str, prefix: &str, types: &[String], max_tex: usize, split_rigs: bool) -> String {
    let mut txt = String::new();
    let mut donors: Vec<(String, usize, String)> = Vec::new(); // s21 story21
    let all = anims(packs);
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let book = crate::melee::book(&tables);
    let mv = |n: &str| book.iter().find(|m| m.name == n);
    let pick = |c: &[&str]| c.iter().find(|n| all.iter().any(|a| a == *n)).map(|s| s.to_string());
    let assets = Assets::from_packset(packs.clone());
    let mut donor: Option<(String, usize, String)> = None;
    for (n, ty) in types.iter().enumerate() {
        let mut spec = match sr_character::assemble::npc_spec(&assets, ty) {
            Ok(s) => s,
            Err(e) => {
                println!("{prefix} look {ty}: {e}");
                continue;
            }
        };
        let own_set = spec.anim_set.to_ascii_lowercase();
        if split_rigs {
            // s21 story21: the donor of this rig (None = this look becomes one)
            let key = if own_set.as_bytes().get(1) == Some(&b'f') { "female" } else { "male" };
            donor = donors.iter().find(|d| d.2 == key).cloned();
        }
        let set = donor.as_ref().map_or(own_set.clone(), |d| d.0.clone());
        let s = |x: &str| format!("{set}_{x}");
        let (p1, p2) = (mv("punch1r"), mv("punch1l"));
        let roles: Vec<(&str, Option<String>)> = vec![
            ("idle", pick(&[&s("bs_sd"), "gml1_bs_sd"])),
            ("walk", pick(&[&s("bs_walk"), "gml1_bs_walk"])),
            ("run", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("flee", pick(&[&s("bs_run"), "gml1_bs_run"])),
            ("dead", pick(&["gml1_fl_bk", "gml1_fl_dead"])),
            ("punch1", p1.map(|m| m.clip.clone())),
            ("punch2", p2.map(|m| m.clip.clone())),
            ("flinch", pick(&["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm", "gml1_mc_rd_flnch_bhh"])),
            ("stance", pick(&["gml1_ps_rd", "gml1_mc_rd", "gml1_bs_sd"])),
            ("cheer", pick(&["gml1_bs_sd_taunt_a", "gml1_bs_sd"])),
        ];
        println!("{prefix} look {n} {ty}: rig {} own set {own_set} clips set {set}", spec.rig);
        if let Some(d) = &donor {
            if d.2 != spec.rig {
                println!("  WARNING: rig {} differs from the donor rig {}", spec.rig, d.2);
            }
        }
        let mut ch = None;
        for lod in [2usize, 1, 0] {
            spec.lod = lod;
            if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
                let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
                if v > 0 {
                    println!("  lod {lod}: {v} verts");
                    ch = Some(c);
                    break;
                }
            }
        }
        let Some(ch) = ch else {
            println!("  no mesh");
            continue;
        };
        let borrow = donor.as_ref().map(|d| d.1);
        let mut clips: Vec<String> = Vec::new();
        for c in roles.iter().filter_map(|r| r.1.as_ref()) {
            if !clips.contains(c) {
                clips.push(c.clone());
            }
        }
        *crate::player::PED_CLIPS.lock().unwrap() = Some(if borrow.is_some() { Vec::new() } else { clips });
        let file = format!("{prefix}_{n}.pak");
        crate::player::build_full(packs.clone(), &format!("{out_dir}/{file}"), max_tex, Some(ch), None);
        if donor.is_none() {
            donor = Some((set.clone(), n, spec.rig.clone()));
            donors.push((set.clone(), n, String::from(if own_set.as_bytes().get(1) == Some(&b'f') { "female" } else { "male" }))); // s21 story21
        }
        let names: Vec<String> = roles.iter().map(|(r, c)| format!("{r}={}", c.clone().unwrap_or_default())).collect();
        txt += &format!("look {file} clips={prefix}_{}.pak {ty} {set} {}\n", borrow.unwrap_or(n), names.join(" "));
    }
    *crate::player::PED_CLIPS.lock().unwrap() = None;
    for (role, name) in [("punch1", "punch1r"), ("punch2", "punch1l")] {
        if let Some(m) = mv(name) {
            txt += &format!("punch {role} {:.3} {:.3}\n", m.impact.0, m.combo_start);
        }
    }
    txt
}

fn retail_strings(packs: &sr_formats::vpp::PackSet, keys: &[&str]) -> String {
    let mut txt = String::new();
    match packs.read("US_Strings.txt").or_else(|_| packs.read("us_strings.txt")) {
        Ok(b) => {
            let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let s = String::from_utf16_lossy(&u);
            for k in keys {
                let pre = format!("{k}=");
                if let Some(l) = s.lines().find(|l| l.trim_start_matches('\u{feff}').starts_with(&pre)) {
                    let mut v = String::new();
                    let mut tag = false;
                    for c in l.trim_start_matches('\u{feff}')[pre.len()..].chars() {
                        match c {
                            '<' => tag = true,
                            '>' => tag = false,
                            _ if !tag => v.push(c),
                            _ => {}
                        }
                    }
                    txt += &format!("string {k}={}\n", v.trim());
                } else {
                    println!("no string {k}");
                }
            }
        }
        Err(e) => println!("US_Strings.txt: {e}"),
    }
    txt
}

pub fn build_tss02(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "tss02.cts", "saintsrow.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("tss02: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let nav_pos = |name: &str| find("Navpoint", name).map(|o| nums(field(o, "Pos").unwrap_or(""))).filter(|p| p.len() == 3);
    let human = |name: &str| find("Human", name).map(|o| (field(o, "Char type").unwrap_or("").to_string(), field(o, "Start nav").unwrap_or("").to_string()));
    // name, role, group, char type, nav
    let mut actors: Vec<(String, &str, u8, String, String)> = Vec::new();
    for (h, role) in [("tss02_troy", "troy"), ("tss02_julius", "julius")] {
        match human(h) {
            Some((ty, nav)) => actors.push((h.to_string(), role, 0, ty, nav)),
            None => println!("tss02: no human {h}"),
        }
    }
    for (leader, g) in TSS02_LEADERS {
        let Some((ty, nav)) = human(leader) else {
            println!("tss02: no leader {leader}");
            continue;
        };
        let Some(lp) = nav_pos(&nav) else { continue };
        actors.push((leader.to_string(), "leader", g, ty.clone(), nav.clone()));
        // the nearest men of the same char type (not the scripted rocket car driver / the dead VK)
        let mut men: Vec<(f32, String, String)> = objs
            .iter()
            .filter(|o| o.kind == "Human" && !o.name.contains("leader") && !o.name.contains("rocket") && !o.name.contains("vkdead"))
            .filter(|o| field(o, "Char type").is_some_and(|t| t == ty))
            .filter_map(|o| {
                let nav = field(o, "Start nav")?.to_string();
                let p = nav_pos(&nav)?;
                Some(((p[0] - lp[0]).hypot(p[2] - lp[2]), o.name.clone(), nav))
            })
            .collect();
        men.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (d, n, nav) in men.into_iter().take(TSS02_MEN) {
            println!("tss02: {leader} man {n} {d:.1} m");
            actors.push((n, "thug", g, ty.clone(), nav));
        }
    }
    println!("tss02: {} cts objects, actors {:?}", objs.len(), actors.iter().map(|a| (&a.0, a.1, a.2, &a.3)).collect::<Vec<_>>());
    // looks: the gang men first (clip donor), Troy / Julius after
    let mut types: Vec<String> = Vec::new();
    for a in actors.iter().filter(|a| a.2 != 0).chain(actors.iter().filter(|a| a.2 == 0)) {
        if !types.contains(&a.3) {
            types.push(a.3.clone());
        }
    }
    let mut txt = String::from("# s18 tss02 (psp-pack tss02): look / nav <name> x y z yaw (engine space, ' ' -> '_') / actor <name> <look> <troy|julius|leader|thug> <group 1 WR 2 LC 3 VK> <nav> / car <file> <model> / punch / string KEY=text\n");
    let mut navs: Vec<String> = TSS02_NAVS.iter().map(|s| s.to_string()).collect();
    navs.extend(actors.iter().map(|a| a.4.clone()));
    for n in &navs {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n.replace(' ', "_"), -p[0], p[1], p[2], -a);
                }
            }
            None => println!("tss02: no navpoint {n}"),
        }
    }
    txt += &mission_looks(&packs, out_dir, "tss02", &types, max_tex);
    for a in &actors {
        let look = types.iter().position(|t| *t == a.3).unwrap_or(0);
        txt += &format!("actor {} {} {} {} {}\n", a.0, look, a.1, a.2, a.4.replace(' ', "_"));
    }
    // the retail police car (tss02_cop_car / _car2 type)
    if crate::cars::build_named(packs.clone(), out_dir, &["car_4dr_police01"], "tss02_cop", 64, None) > 0 {
        txt += "car tss02_cop_0.pak car_4dr_police01\n";
    }
    txt += &retail_strings(&packs, &TSS02_STRINGS);
    std::fs::write(format!("{out_dir}/tss02.pak"), &txt).expect("tss02.pak");
    print!("{txt}");
}

// ------------------------------------------------------------------------------------------------
// s21 story21: vk01 "Aisha's Favor" (the first Vice Kings mission), SCALED DOWN for the PSP.
// vk01.pak text: nav (engine space, ' ' -> '_') / look / actor <name> <look> <role> <nav> / car <file> <model> /
// string KEY=text. Roles: guard (warehouse), pushback (after the rescue), keyman (the pimp), club (his men),
// girl (hostage1/2 + Aisha). Looks: VK_X_M_Thug1-01 (every VK incl. Thug1-02 / Killa: RAM), VK_B_M_Pimp,
// PD_W_F_HO-01 (all three girls; Aisha's own PD_X_F_GenericYoung-03 dropped: RAM). Kidnapper car car_4dr_std01.

const VK01_NAVS: [&str; 15] = [
    "mission_start_vk01", "vk01_$n_post_cut_warp", "vk01_$n_car_kidnapper", "vk01_$n_start_chase", "vk01_car_gps",
    "vk01_$n_parking000", "vk01_$n_parking001", "vk01_$n_parking002", "vk01_$n_warehouse_enter", "vk01_brothel_gps",
    "vk01_club_gps", "vk01_$n_keyman", "vk01_$n_ho_drop_off", "vk01_church_gps", "vk01_$n_locked_door",
];
/// (human, role); the club: 2 of the 5 retail Killas (RAM)
const VK01_HUMANS: [(&str, &str); 14] = [
    ("vk01_$c_guard01", "guard"), ("vk01_$c_guard02", "guard"), ("vk01_$c_guard03", "guard"), ("vk01_$c_guard04", "guard"),
    ("vk01_$c_pushback01", "pushback"), ("vk01_$c_pushback02", "pushback"), ("vk01_$c_pushback03", "pushback"), ("vk01_$c_pushback04", "pushback"),
    ("vk01_$c_keyman", "keyman"), ("vk01_$c_table01", "club"), ("vk01_$c_bar01", "club"),
    ("vk01_$c_hostage1", "girl"), ("vk01_$c_hostage2", "girl"), ("vk01_$c_ho_in_car", "girl"),
];
// s36 play36: + the third girl's own body (its portrait was hers already)
const VK01_LOOKS: [&str; 4] = ["VK_X_M_Thug1-01", "VK_B_M_Pimp", "PD_W_F_HO-01", "PD_X_F_GenericYoung-03"];
const VK01_STRINGS: [&str; 24] = [
    "MSN_VK01_DISPLAY_NAME", "MSN_VK01_FOLLOW", "MSN_VK01_FOLLOW2", "MSN_VK01_CLOSE", "MSN_VK01_FAR", "MSN_VK01_GOOD",
    "MSN_VK01_RESCUE_GIRLS", "MSN_VK01_RESCUE_GIRLS_3", "MSN_VK01_RESCUE_GIRLS2", "MSN_VK01_RETURN_TO_SR", "MSN_VK01_GIRLS_LEFT",
    "MSN_VK01_KILL_KEYMAN", "MSN_VK01_GET_KEY", "MSN_VK01_RELEASE_HOS", "MSN_VK01_FAIL_HO_DEATH", "MSN_VK01_FAIL_KIDNAPPER_DEATH",
    "MSN_VK01_FAIL_KCAR_DEATH", "MSN_VK01_FAIL_TOO_CLOSE", "MSN_VK01_FAIL_TOO_FAR", "MSN_VK01_FAIL_CAR_DESTROYED",
    "MSN_VK01_FAIL_DETECTED", "MISSION_FAILURE_DIED_TEXT", "MSN_VK01_STORY", "VK1_TRIGGER_OPEN_DOOR",
];

pub fn build_vk01(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "vk01.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("vk01: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let types: Vec<String> = VK01_LOOKS.iter().map(|s| s.to_string()).collect();
    let look_of = |ty: &str| -> usize {
        if ty.eq_ignore_ascii_case("VK_B_M_Pimp") {
            1
        } else if ty.eq_ignore_ascii_case("PD_X_F_GenericYoung-03") {
            3 // s36 play36
        } else if ty.starts_with("PD_") {
            2
        } else {
            0
        }
    };
    let mut txt = String::from("# s21 vk01 (psp-pack vk01): nav <name> x y z yaw (engine space, ' ' -> '_') / look / actor <name> <look> <guard|pushback|keyman|club|girl> <nav> / car <file> <model> / punch / string KEY=text\n");
    let mut actors: Vec<(String, usize, &str, String)> = Vec::new();
    for (h, role) in VK01_HUMANS {
        match find("Human", h) {
            Some(o) => {
                let ty = field(o, "Char type").unwrap_or("");
                actors.push((h.to_string(), look_of(ty), role, field(o, "Start nav").unwrap_or("").to_string()));
                println!("vk01: {h} {role} {ty} -> look {}", look_of(ty));
            }
            None => println!("vk01: no human {h}"),
        }
    }
    let mut navs: Vec<String> = VK01_NAVS.iter().map(|s| s.to_string()).collect();
    for i in 0..=48 {
        navs.push(format!("vk01_$npath{i:03}"));
    }
    navs.extend(actors.iter().map(|a| a.3.clone()));
    for n in &navs {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n.replace(' ', "_"), -p[0], p[1], p[2], -a);
                }
            }
            None => println!("vk01: no navpoint {n}"),
        }
    }
    txt += &mission_looks_ex(&packs, out_dir, "vk01", &types, max_tex, true);
    for a in &actors {
        txt += &format!("actor {} {} {} {}\n", a.0, a.1, a.2, a.3.replace(' ', "_"));
    }
    // the kidnapper's car (vk01_$v_car_kidnapper)
    if crate::cars::build_named(packs.clone(), out_dir, &["car_4dr_std01"], "vk01_car", 64, None) > 0 {
        txt += "car vk01_car_0.pak car_4dr_std01\n";
    }
    txt += &retail_strings(&packs, &VK01_STRINGS);
    std::fs::write(format!("{out_dir}/vk01.pak"), &txt).expect("vk01.pak");
    print!("{txt}");
}

// ------------------------------------------------------------------------------------------------
// s21 story21: vk02 (the second Vice Kings mission), SCALED DOWN for the PSP. vk02.pak text: nav / look /
// car <file> <retail name> (Aisha's car first, then the stalker's van) / string KEY=text. Look: VK_B_F_Aisha only
// (the van driver AC_W_M_Paparrazi rides unseen; the tanker / semi / police props of the stalker cutscene: not built).

const VK02_NAVS: [&str; 14] = [
    "mission_start_vk02", "vk02_record_studio", "vk02_garage", "vk02_$n_pos_on_road", "vk02_chase_van",
    "vk02_player_post_cutscene", "vk02_det_car", "vk02_$nav000", "vk02_$nav001", "vk02_van_driver", "vk02_samson_gps",
    "vk02_studio_gps", "vk02_garage_open", "vk02_garage_cam",
];
const VK02_STRINGS: [&str; 14] = [
    "MSN_VK02_DISPLAY_NAME", "MSN_VK02_USE_CAR", "MSN_VK02_GOTO_GARAGE", "MSN_VK02_GARAGE_ARRIVAL", "MSN_VK02_GO_FAST",
    "MSN_VK02_AISHA_ABANDONED", "MSN_VK02_LOSE_STALKER", "MSN_VK02_GOTO_STUDIO", "MSN_VK02_EXITS_CAR",
    "MSN_VK02_FAIL_CAR_DESTROYED", "MSN_VK02_FAIL_AISHA_DEATH", "MSN_VK02_FAIL_TIMER_EXPIRED", "MSN_VK02_LOSE_STALKER2",
    "MISSION_FAILURE_DIED_TEXT",
];

pub fn build_vk02(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "vk02.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("vk02: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let mut txt = String::from("# s21 vk02 (psp-pack vk02): nav <name> x y z yaw (engine space, ' ' -> '_') / look / car <file> <retail name> / string KEY=text\n");
    for n in VK02_NAVS {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n.replace(' ', "_"), -p[0], p[1], p[2], -a);
                }
            }
            None => println!("vk02: no navpoint {n}"),
        }
    }
    match find("Human", "vk02_rap_artist") {
        Some(o) => println!("vk02: vk02_rap_artist {}", field(o, "Char type").unwrap_or("?")),
        None => println!("vk02: no human vk02_rap_artist"),
    }
    let types = vec![String::from("VK_B_F_Aisha")];
    txt += &mission_looks_ex(&packs, out_dir, "vk02", &types, max_tex, true);
    for (k, name) in ["car_4dr_luxury01", "van_4dr_news01"].iter().enumerate() {
        if crate::cars::build_named(packs.clone(), out_dir, &[name], &format!("vk02_car{k}"), 64, None) > 0 {
            txt += &format!("car vk02_car{k}_0.pak {name}\n");
        }
    }
    txt += &retail_strings(&packs, &VK02_STRINGS);
    std::fs::write(format!("{out_dir}/vk02.pak"), &txt).expect("vk02.pak");
    print!("{txt}");
}

// ------------------------------------------------------------------------------------------------
// s28 lc28: lc01 'Crack Down' (the first Los Carnales mission), SCALED DOWN for the PSP. lc01.pak text: nav / look /
// actor <name> <look> <role> <nav> / string KEY=text. Looks: LC_X_M_Killa1-01 (clip donor) + LC_X_M_Thug2-02 (borrows).

const LC01_NAVS: [&str; 10] = [
    "mission_start_lc01", "lc01_post_cut_warp", "lc01_lab_two", "lc01_lab_three", "lc01_l2_drug", "lc01_l3_drug",
    "lc01_l2_gps", "lc01_l3_gps", "lc01_$execute lua script001", "lc01_$execute lua script002",
];
/// (retail human, role): ext2 / ext3 = the lab's exterior group, int2 / int3 = interior group
const LC01_HUMANS: [(&str, &str); 12] = [
    ("lc01_l2_patrol1", "ext2"), ("lc01_l2_guard1", "ext2"), ("lc01_l3_patrol1", "ext3"), ("lc01_l3_patrol2", "ext3"),
    ("lc01_l3_guard1", "ext3"), ("lc01_l2_int1", "int2"), ("lc01_l2_int2", "int2"), ("lc01_l2_int3", "int2"),
    ("lc01_l2_int4", "int2"), ("lc01_l3_int1", "int3"), ("lc01_l3_int2", "int3"), ("lc01_l3_int3", "int3"),
];
const LC01_LOOKS: [&str; 2] = ["LC_X_M_Killa1-01", "LC_X_M_Thug2-02"];
const LC01_STRINGS: [&str; 6] = [
    "MSN_LC01_DISPLAY_NAME", "MSN_LC01_START", "MSN_LC01_ARRIVAL", "MSN_LC01_DESTROYED", "MSN_LC01_OBJECTIVE",
    "MISSION_FAILURE_DIED_TEXT",
];

pub fn build_lc01(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut objs = Vec::new();
    for f in ["mission_start.cts", "lc01.cts"] {
        match packs.read(f) {
            Ok(b) => objs.extend(parse_cts(&String::from_utf8_lossy(&b))),
            Err(e) => println!("lc01: {f}: {e}"),
        }
    }
    let find = |kind: &str, name: &str| objs.iter().find(|o| o.kind == kind && o.name.eq_ignore_ascii_case(name));
    let types: Vec<String> = LC01_LOOKS.iter().map(|s| s.to_string()).collect();
    let mut txt = String::from("# s28 lc28 lc01 (psp-pack lc01): nav <name> x y z yaw (engine space, ' ' -> '_') / look / actor <name> <look> <ext2|ext3|int2|int3> <nav> / string KEY=text\n");
    let mut actors: Vec<(String, usize, &str, String)> = Vec::new();
    for (h, role) in LC01_HUMANS {
        match find("Human", h) {
            Some(o) => {
                let ty = field(o, "Char type").unwrap_or("");
                let look = LC01_LOOKS.iter().position(|l| l.eq_ignore_ascii_case(ty)).unwrap_or(0);
                actors.push((h.to_string(), look, role, field(o, "Start nav").unwrap_or("").to_string()));
                println!("lc01: {h} {role} {ty} -> look {look}");
            }
            None => println!("lc01: no human {h}"),
        }
    }
    let mut navs: Vec<String> = LC01_NAVS.iter().map(|s| s.to_string()).collect();
    for l in ["l2_patrol1", "l2_patrol2", "l3_patrol1", "l3_patrol2"] {
        for k in 1..=4 {
            navs.push(format!("lc01_{l}_nav{k}"));
        }
    }
    navs.extend(actors.iter().map(|a| a.3.clone()));
    navs.dedup();
    for n in &navs {
        match find("Navpoint", n) {
            Some(o) => {
                let p = nums(field(o, "Pos").unwrap_or(""));
                let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
                if p.len() == 3 {
                    txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n.replace(' ', "_"), -p[0], p[1], p[2], -a);
                }
            }
            None => println!("lc01: no navpoint {n}"),
        }
    }
    txt += &mission_looks_ex(&packs, out_dir, "lc01", &types, max_tex, true);
    for a in &actors {
        txt += &format!("actor {} {} {} {}\n", a.0, a.1, a.2, a.3.replace(' ', "_"));
    }
    txt += &retail_strings(&packs, &LC01_STRINGS);
    std::fs::write(format!("{out_dir}/lc01.pak"), &txt).expect("lc01.pak");
    print!("{txt}");
}
