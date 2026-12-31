// SPDX-License-Identifier: Apache-2.0
//! s7: pedestrians for the PSP. `psp-pack <packfiles> peds <out dir> [max_tex]` writes
//! `ped_<n>.pak` (one SWC1 player.pak each, player.rs build_full in ped mode: the NPC's
//! mesh at its lowest-cost LOD, small textures and only the clips a walker needs) and
//! `peds.txt` (one line per pak: file, clips=<pak with its clips>, character.xtbl name, anim set,
//! role=clip). Looks of one anim set share the clips of the set's first look (RAM).
//! `psp-pack <packfiles> peds-list` prints the retail anims a ped could use.

use sr_character::Assets;
use std::sync::Arc;

/// desktop peds.rs FALLBACK_PRESETS (used when the population tables do not resolve).
pub const PRESETS: [&str; 6] = [
    "PD_X_M_GenericYoung-01",
    "PD_X_F_GenericYoung-02",
    "PD_X_M_MiddleAge-01",
    "PD_X_F_MiddleAge-01",
    "PD_X_M_Poor-01",
    "PD_X_F_BusinessWoman-01",
];

fn anims(packs: &sr_formats::vpp::PackSet) -> Vec<String> {
    let mut v: Vec<String> = packs.by_extension("anim_xbox2").map(|(_, e)| e.name.trim_end_matches(".anim_xbox2").to_ascii_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

pub fn list(packs: &sr_formats::vpp::PackSet) {
    let all = anims(packs);
    println!("{} anims", all.len());
    for set in ["gml1", "gfl1", "pml1", "pfl1"] {
        let keys = ["dth", "death", "die", "dead", "cower", "flee", "hit", "flinch", "fl_", "ko", "walk", "run", "sd"];
        let m: Vec<&String> = all.iter().filter(|n| n.starts_with(set) && keys.iter().any(|k| n.contains(k))).collect();
        println!("{set}: {} matching: {:?}", m.len(), m);
    }
}

/// First existing anim of the candidates.
fn pick(all: &[String], cands: &[String]) -> Option<String> {
    cands.iter().find(|c| all.contains(c)).cloned()
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let all = anims(&packs);
    let assets = Assets::from_packset(packs.clone());
    let mut index = String::new();
    let (mut donors, mut donor_look): (Vec<String>, Vec<usize>) = (Vec::new(), Vec::new());
    for (n, preset) in PRESETS.iter().enumerate() {
        let mut spec = match sr_character::assemble::npc_spec(&assets, preset) {
            Ok(s) => s,
            Err(e) => {
                println!("ped {preset}: {e}");
                continue;
            }
        };
        let set = spec.anim_set.to_ascii_lowercase();
        let female = set.contains('f');
        let g = |s: &str| [format!("{set}_{s}"), format!("{}_{s}", if female { "gfl1" } else { "gml1" }), format!("gml1_{s}")];
        let roles: [(&str, Vec<String>); 5] = [
            ("idle", g("bs_sd").to_vec()),
            ("walk", [g("bs_walk").to_vec(), g("bs_walk_a").to_vec()].concat()),
            ("run", [g("bs_run").to_vec(), g("bs_jog").to_vec()].concat()),
            ("flee", [g("bs_cw_run").to_vec(), g("bs_runp_a").to_vec(), g("bs_run").to_vec()].concat()),
            ("dead", [g("fl_bk").to_vec(), g("fl_dead").to_vec()].concat()),
        ];
        let chosen: Vec<(&str, Option<String>)> = roles.iter().map(|(r, c)| (*r, pick(&all, c))).collect();
        println!("ped {n} {preset}: rig {} set {set} clips {chosen:?}", spec.rig);
        let mut clips: Vec<String> = chosen.iter().filter_map(|(_, c)| c.clone()).collect();
        clips.dedup();
        // cheapest LOD that exists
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
        // clips once per anim set: the first look of a set carries them, the others borrow
        let donor = donors.iter().position(|d: &String| *d == set);
        if donor.is_none() {
            donors.push(set.clone());
        }
        let donor_n = donor.map_or(n, |d| donor_look[d]);
        if donor.is_none() {
            donor_look.push(n);
        }
        *crate::player::PED_CLIPS.lock().unwrap() = Some(if donor.is_some() { Vec::new() } else { clips });
        let file = format!("ped_{n}.pak");
        crate::player::build_full(packs.clone(), &format!("{out_dir}/{file}"), max_tex, Some(ch), None);
        let names: Vec<String> = chosen.iter().map(|(r, c)| format!("{r}={}", c.clone().unwrap_or_default())).collect();
        index += &format!("{file} clips=ped_{donor_n}.pak {preset} {set} {}\n", names.join(" "));
    }
    *crate::player::PED_CLIPS.lock().unwrap() = None;
    std::fs::write(format!("{out_dir}/peds.txt"), &index).expect("peds.txt");
    print!("{index}");
}
