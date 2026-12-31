// SPDX-License-Identifier: Apache-2.0
//! s18 act18: the first activities on the PSP, SCALED DOWN (USER: playable > complete):
//! Hitman 'Projects Hitman' (retail vk_hitman01) LVL 1 and Chop Shop 'Docks and Warehouses Chop Shop'
//! (retail lc_chop01) LVL 1.
//!
//! `psp-pack <packfiles> activity <out dir> [max_tex]` writes
//! * `act_0.pak`: SWC1 look of the LVL 1 hit target (vk_hitman01.xtbl Target 1 Target_char_info#Target_variant),
//!   lowest LOD, its own clips (like tss01a_<n>.pak);
//! * `act_car_0.pak`: SWV1 car of the LVL 1 wanted vehicle (lc_chop01.xtbl Wanted/Vehicle 1 Type), cars.rs format;
//! * `activity.pak`: TEXT (the runner's *.pak copy takes it): `nav <name> x y z yaw` (ENGINE space = x mirrored,
//!   yaw = -orient), `look ...` (peds.txt tokens), `hit <lvl> <name> <char> <weapon> <cash> <respect>`,
//!   `chop <lvl> <type> <debug name> <cash> <respect> <car pak>`, `spot chop <parking nav>`, `string KEY=text`.

use sr_character::Assets;
use std::sync::Arc;

pub const HITMAN: &str = "vk_hitman01";
pub const CHOP: &str = "lc_chop01";
/// the wanted car stands at the retail parking.cts spot closest to this distance (m) from the chop shop
/// (retail: wanted cars drive in the ambient traffic; PSP: parked, GUESSED distance)
const SPOT_DIST: f32 = 170.0;

const STRINGS: [&str; 26] = [
    "ACT_HITMAN_VK", "ACT_HITMAN_NAME", "ACT_HITMAN_LIST", "ACT_HITMAN_START_MSG", "ACT_HITMAN_KILL_MSG", "HITMAN_SUCCESS",
    "ACT_HITMAN_COMPLETE_MSG", "HITMAN_START", "MAP_ICON_HITMAN", "ACT_LEVEL_1",
    "ACT_CHOP_LC_CHOP01", "ACT_CHOP_SHOP_NAME", "CHOP_SHOP_NAME", "ACT_CHOP_LIST", "ACT_CHOP_SHOP_APPROACH_CAR_MSG", "ACT_CHOP_SHOP_DELIVER_CAR_MSG",
    "ACT_CHOP_SHOP_CARS_ON_MAP_MSG", "ACT_CHOP_NOT_WANTED", "CHOP_SHOP_START", "MAP_ICON_CHOP_SHOP", "CHOP_SHOP_SUCCESS_SUB_TEXT",
    "ACTIVITY_SUCCESS_SUB_TEXT", "ACTIVITY_FAILURE_SUB_TEXT", "ACT_CHOP_BRING_CAR", "ACTIVITY_CANCEL_SUB_TEXT", "HUD_CONTINUE_TEXT",
];

struct Obj {
    kind: String,
    name: String,
    fields: Vec<(String, String)>,
}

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

/// (retail pos, orient) of a navpoint
fn nav(o: &Obj) -> Option<([f32; 3], f32)> {
    let p = nums(field(o, "Pos")?);
    let a = nums(field(o, "Orient").unwrap_or("")).first().copied().unwrap_or(0.0);
    (p.len() == 3).then(|| ([p[0], p[1], p[2]], a))
}

/// `<tag>text</tag>` inside `block` (first match)
fn tag<'a>(block: &'a str, t: &str) -> Option<&'a str> {
    let a = block.find(&format!("<{t}>"))? + t.len() + 2;
    let b = block[a..].find(&format!("</{t}>"))? + a;
    Some(block[a..b].trim())
}

/// all `<t>...</t>` blocks
fn blocks<'a>(s: &'a str, t: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let (open, close) = (format!("<{t}>"), format!("</{t}>"));
    let mut at = 0;
    while let Some(a) = s[at..].find(&open) {
        let a = at + a + open.len();
        let Some(b) = s[a..].find(&close) else { break };
        out.push(&s[a..a + b]);
        at = a + b + close.len();
    }
    out
}

fn anims(packs: &sr_formats::vpp::PackSet) -> Vec<String> {
    let mut v: Vec<String> = packs.by_extension("anim_xbox2").map(|(_, e)| e.name.trim_end_matches(".anim_xbox2").to_ascii_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut txt = String::from("# s18 act18 (psp-pack activity): nav / look / hit / chop / spot / string\n");
    // ---- retail tables (raw xtbl text)
    let read = |f: &str| packs.read(f).map(|b| String::from_utf8_lossy(&b).to_string());
    let hit_x = read(&format!("{HITMAN}.xtbl")).unwrap_or_else(|e| {
        println!("activity: {HITMAN}.xtbl: {e}");
        String::new()
    });
    let chop_x = read(&format!("{CHOP}.xtbl")).unwrap_or_else(|e| {
        println!("activity: {CHOP}.xtbl: {e}");
        String::new()
    });
    let targets = blocks(&hit_x, "Target");
    let wanted = blocks(&chop_x, "Vehicle");
    println!("activity: {HITMAN} {} targets, {CHOP} {} wanted cars", targets.len(), wanted.len());
    let t1 = targets.first().copied().unwrap_or("");
    let (t_name, t_char, t_var, t_weapon) = (tag(t1, "Target_name").unwrap_or("Dick"), tag(t1, "Target_char_info").unwrap_or("PD_B_M_Bouncer-01"), tag(t1, "Target_variant"), tag(t1, "Target_weapon").unwrap_or("knife"));
    let (t_cash, t_resp) = (tag(t1, "Target_cash").unwrap_or("100"), tag(t1, "Target_respect").unwrap_or("700"));
    let w1 = wanted.first().copied().unwrap_or("");
    let (c_type, c_dbg, c_cash, c_resp) = (tag(w1, "Type").unwrap_or("sp_hearse01"), tag(w1, "DebugText").unwrap_or("Reaper"), tag(w1, "Cash").unwrap_or("1500"), tag(w1, "Respect").unwrap_or("700"));
    println!("activity: hit LVL 1 {t_name} {t_char}#{t_var:?} {t_weapon} ${t_cash} {t_resp}; chop LVL 1 {c_type} '{c_dbg}' ${c_cash} {c_resp}");
    // ---- navs
    let mut objs = Vec::new();
    for f in [format!("{HITMAN}.cts"), format!("{CHOP}.cts"), String::from("parking.cts")] {
        match packs.read(&f) {
            Ok(b) => {
                let o = parse_cts(&String::from_utf8_lossy(&b));
                println!("activity: {f}: {} objects", o.len());
                objs.extend(o);
            }
            Err(e) => println!("activity: {f}: {e}"),
        }
    }
    let mut want: Vec<String> = vec![format!("{HITMAN}_$activate"), format!("{HITMAN}_$warp-nav"), format!("{CHOP}_start"), format!("{CHOP}_delivery")];
    for k in 0..8 {
        want.push(format!("{HITMAN}_$n_L1_mark_{k:04}"));
    }
    for n in &want {
        match objs.iter().find(|o| o.kind == "Navpoint" && o.name.eq_ignore_ascii_case(n)).and_then(nav) {
            Some((p, a)) => txt += &format!("nav {} {:.4} {:.4} {:.4} {:.4}\n", n, -p[0], p[1], p[2], -a),
            None if n.contains("_mark_") => {}
            None => println!("activity: no navpoint {n}"),
        }
    }
    // the wanted car's spot: a retail parking.cts navpoint ~SPOT_DIST m from the chop shop, same ground level
    if let Some((s, _)) = objs.iter().find(|o| o.kind == "Navpoint" && o.name.eq_ignore_ascii_case(&format!("{CHOP}_start"))).and_then(nav) {
        let best = objs
            .iter()
            .filter(|o| o.kind == "Navpoint" && o.name.to_ascii_lowercase().starts_with("parking_"))
            .filter_map(|o| nav(o).map(|n| (o, n)))
            .filter(|(_, (p, _))| (p[1] - s[1]).abs() < 4.0)
            .map(|(o, (p, a))| (o, p, a, ((p[0] - s[0]).hypot(p[2] - s[2]) - SPOT_DIST).abs()))
            .min_by(|a, b| a.3.total_cmp(&b.3));
        match best {
            Some((o, p, a, _)) => {
                println!("activity: chop spot {} at {:?} ({:.0} m from the shop)", o.name, p, (p[0] - s[0]).hypot(p[2] - s[2]));
                txt += &format!("nav chop_spot {:.4} {:.4} {:.4} {:.4}\n", -p[0], p[1], p[2], -a);
                txt += &format!("spot chop {}\n", o.name);
            }
            None => println!("activity: no parking spot near {CHOP}"),
        }
    }
    // ---- the hit target's look (own clips)
    let assets = Assets::from_packset(packs.clone());
    let all = anims(&packs);
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let book = crate::melee::book(&tables);
    let mv = |n: &str| book.iter().find(|m| m.name == n);
    let pick = |c: &[&str]| c.iter().find(|n| all.iter().any(|a| a == *n)).map(|s| s.to_string());
    let preset = match t_var {
        Some(v) if !v.is_empty() => format!("{t_char}#{v}"),
        _ => t_char.to_string(),
    };
    let spec = sr_character::assemble::npc_spec(&assets, &preset).or_else(|e| {
        println!("activity: {preset}: {e} - without the variant");
        sr_character::assemble::npc_spec(&assets, t_char)
    });
    match spec {
        Ok(mut spec) => {
            let set = spec.anim_set.to_ascii_lowercase();
            let s = |x: &str| format!("{set}_{x}");
            let roles: Vec<(&str, Option<String>)> = vec![
                ("idle", pick(&[&s("bs_sd"), "pml1_bs_sd", "gml1_bs_sd"])),
                ("walk", pick(&[&s("bs_walk"), "pml1_bs_walk", "gml1_bs_walk"])),
                ("run", pick(&[&s("bs_run"), "pml1_bs_run", "gml1_bs_run"])),
                ("flee", pick(&[&s("bs_cw_run"), &s("bs_run"), "gml1_bs_run"])),
                ("dead", pick(&["gml1_fl_bk", "gml1_fl_dead"])),
                ("punch1", mv("punch1r").map(|m| m.clip.clone())),
                ("punch2", mv("punch1l").map(|m| m.clip.clone())),
                ("flinch", pick(&["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm", "gml1_mc_rd_flnch_bhh"])),
                ("stance", pick(&["gml1_mc_rd", "gml1_bs_sd"])), // retail knife: melee ready
                ("cheer", pick(&[&s("bs_sd"), "gml1_bs_sd"])), // waiting at his mark: just stands
            ];
            println!("activity look {preset}: rig {} set {set} roles {roles:?}", spec.rig);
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
            if let Some(ch) = ch {
                let mut clips: Vec<String> = Vec::new();
                for c in roles.iter().filter_map(|r| r.1.as_ref()) {
                    if !clips.contains(c) {
                        clips.push(c.clone());
                    }
                }
                *crate::player::PED_CLIPS.lock().unwrap() = Some(clips);
                crate::player::build_full(packs.clone(), &format!("{out_dir}/act_0.pak"), max_tex, Some(ch), None);
                *crate::player::PED_CLIPS.lock().unwrap() = None;
                let names: Vec<String> = roles.iter().map(|(r, c)| format!("{r}={}", c.clone().unwrap_or_default())).collect();
                txt += &format!("look act_0.pak clips=act_0.pak {t_char} {set} {}\n", names.join(" "));
                for (role, name) in [("punch1", "punch1r"), ("punch2", "punch1l")] {
                    if let Some(m) = mv(name) {
                        txt += &format!("punch {role} {:.3} {:.3}\n", m.impact.0, m.combo_start);
                    }
                }
                std::fs::metadata(format!("{out_dir}/act_0.pak")).map(|m| println!("  act_0.pak {} KiB", m.len() / 1024)).ok();
            } else {
                println!("  no mesh for {preset}");
            }
        }
        Err(e) => println!("activity: hit target look {t_char}: {e}"),
    }
    txt += &format!("hit 1 {} {t_char} {t_weapon} {t_cash} {t_resp}\n", t_name.replace(' ', "_"));
    // ---- the wanted car (cars.rs SWV1 format)
    crate::cars::build_named(packs.clone(), out_dir, &[c_type], "act_car", max_tex, None); // miss18 split (act_car_0.pak)
    txt += &format!("chop 1 {c_type} {} {c_cash} {c_resp} act_car_0.pak\n", c_dbg.replace(' ', "_"));
    // ---- retail strings (US_Strings.txt UTF-16 'KEY=text'), <tags> stripped
    match packs.read("US_Strings.txt").or_else(|_| packs.read("us_strings.txt")) {
        Ok(b) => {
            let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let s = String::from_utf16_lossy(&u);
            for k in STRINGS {
                let pre = format!("{k}=");
                if let Some(l) = s.lines().find(|l| l.trim_start_matches('\u{feff}').starts_with(&pre)) {
                    let mut v = String::new();
                    let mut tg = false;
                    for c in l.trim_start_matches('\u{feff}')[pre.len()..].chars() {
                        match c {
                            '<' => tg = true,
                            '>' => tg = false,
                            _ if !tg => v.push(c),
                            _ => {}
                        }
                    }
                    txt += &format!("string {k}={}\n", v.trim());
                } else {
                    println!("activity: no string {k}");
                }
            }
        }
        Err(e) => println!("activity: US_Strings.txt: {e}"),
    }
    std::fs::write(format!("{out_dir}/activity.pak"), &txt).expect("activity.pak");
    print!("{txt}");
}
