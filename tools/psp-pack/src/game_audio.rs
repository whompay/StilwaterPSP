// SPDX-License-Identifier: Apache-2.0
//! In-game audio for the PSP (s7): retail XACT cues -> raw PCM (mono s16le 22050 Hz,
//! like fe_audio.rs) that src/sound.rs loads into RAM (one-shots) or streams (ambience).
//!
//! `psp-pack <packfiles> game-audio <out dir>` writes, from the same tables the desktop uses:
//! * `fire_<weapon>.pcm` / `reload_<weapon>.pcm`: weapons.xtbl Fire_Sound / Reload_Sound of
//!   the PSP wheel weapons (desktop combat.rs audio12);
//! * `imp_hg.pcm` / `imp_rf.pcm`: bullet on concrete (desktop sfx.rs impact);
//! * `step_walk_l/r.pcm`, `step_run_l/r.pcm`, `land.pcm`: PC_WALK/RUN_LEFT/RIGHT_co, PC_LAND_co
//!   (desktop sfx.rs foot_frame; concrete = the foley.xtbl "_co_" variation);
//! * `explosion.pcm`: the rocket's explosion;
//! * `amb_day.pcm`: AMB_EXT_WALLA_CITY1_1, the desktop's on-foot day bed (streamed, looped).

use crate::fe_audio::{load_bank, to_mono, RATE};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use stilwater_audio::SoundStore;

/// weapons.xtbl names of the PSP wheel (src/hud.rs SLOTS).
const WEAPONS: [&str; 6] = ["baseball_bat", "glock", "tec9", "pump_action_shotgun", "ak47", "rpg_launcher"];

fn field<'a>(b: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let a = b.find(&open)? + open.len();
    let e = b[a..].find(&format!("</{tag}>"))?;
    Some(b[a..a + e].trim())
}

fn blocks<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find(&open) {
        let r = &rest[a + open.len()..];
        let Some(e) = r.find(&close) else { break };
        out.push(&r[..e]);
        rest = &r[e + close.len()..];
    }
    out
}

struct Lib<'a> {
    packs: &'a PackSet,
    index: HashMap<String, String>,
    stores: HashMap<String, SoundStore>,
}

impl Lib<'_> {
    /// First cue of `names` that exists, as mono f32 (cue gain applied), max `max_s` seconds.
    fn load(&mut self, names: &[String], max_s: f32) -> Option<(String, Vec<f32>)> {
        for n in names {
            let Some(bank) = self.index.get(&n.to_ascii_uppercase()).cloned() else { continue };
            if !self.stores.contains_key(&bank) {
                if let Some(s) = load_bank(self.packs, &bank) {
                    self.stores.insert(bank.clone(), s);
                }
            }
            let Some(store) = self.stores.get_mut(&bank) else { continue };
            let Some(real) = store.cue_names(&bank).into_iter().find(|c| c.eq_ignore_ascii_case(n)) else { continue };
            let gain = store.cue_gain(&bank, &real);
            match store.load(&bank, &real) {
                Ok(c) => {
                    let mut m = to_mono(&c);
                    m.truncate((max_s * RATE as f32) as usize);
                    // 10 ms fade-out at a cut
                    let n = m.len();
                    for k in 0..220.min(n) {
                        m[n - 1 - k] *= k as f32 / 220.0;
                    }
                    for v in &mut m {
                        *v *= gain;
                    }
                    println!("  {real} (bank {bank}, gain {gain:.2}): {:.2} s", m.len() as f32 / RATE as f32);
                    return Some((real, m));
                }
                Err(e) => println!("  {real}: {e}"),
            }
        }
        println!("  none of {names:?}");
        None
    }
}

fn write(path: &str, samples: &[f32], gain: f32) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())) * gain;
    let g = if peak > 30000.0 { gain * 30000.0 / peak } else { gain };
    let mut b = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        b.extend_from_slice(&((s * g).clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, &b).expect("write pcm");
}

/// s35 homie35: `whistle.pcm` = SFX_RECRUIT_WHISTLE, the player's whistle on the recruit button (foley.xtbl: SFX_WHISTLE_3.wav).
pub fn homie(packs: &PackSet, out_dir: &str) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let mut lib = Lib { packs, index: index(packs), stores: HashMap::new() };
    match lib.load(&["SFX_RECRUIT_WHISTLE".into(), "SFX_WHISTLE_3".into()], 1.5) {
        Some((_, m)) => {
            write(&format!("{out_dir}/whistle.pcm"), &m, 1.0);
            println!("whistle.pcm: {} bytes", m.len() * 2);
        }
        None => println!("whistle: NOT FOUND, cues with WHISTLE: {:?}", lib.index.iter().filter(|(k, _)| k.contains("WHISTLE")).collect::<Vec<_>>()),
    }
}

/// Cue name (upper case) -> its bank.
fn index(packs: &PackSet) -> HashMap<String, String> {
    let mut index: HashMap<String, String> = HashMap::new();
    let xsbs: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    for n in &xsbs {
        let bank = n.trim_end_matches(".xsb").to_owned();
        if bank.starts_with("VOC_") || bank == "CUTSCENES" || bank.starts_with("Music ") {
            continue;
        }
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
        for c in x.list_cues() {
            index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| bank.clone());
        }
    }
    println!("game audio: {} cues in {} banks", index.len(), xsbs.len());
    index
}

pub fn build(packs: &PackSet, out_dir: &str) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let index = index(packs);
    let read = |n: &str| packs.read(n).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let weapons = read("weapons.xtbl");
    let foley = read("foley.xtbl");
    let mut lib = Lib { packs, index, stores: HashMap::new() };
    let out = |n: &str| format!("{out_dir}/{n}.pcm");
    let mut total = 0usize;
    let mut put = |lib: &mut Lib, file: &str, names: Vec<String>, max_s: f32, gain: f32| {
        if let Some((_, m)) = lib.load(&names, max_s) {
            total += m.len() * 2;
            write(&out(file), &m, gain);
        }
    };
    // ---- weapons ----
    for w in WEAPONS {
        let rec = blocks(&weapons, "Weapon").into_iter().find(|b| field(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(w)));
        let Some(rec) = rec else {
            println!("  weapon {w}: not in weapons.xtbl");
            continue;
        };
        let (fire, reload) = (field(rec, "Fire_Sound").unwrap_or(""), field(rec, "Reload_Sound").unwrap_or(""));
        println!(" {w}: fire {fire:?} reload {reload:?}");
        if !fire.is_empty() {
            put(&mut lib, &format!("fire_{w}"), vec![fire.to_owned()], 2.0, 1.0);
        }
        if !reload.is_empty() {
            put(&mut lib, &format!("reload_{w}"), vec![reload.to_owned()], 2.5, 1.0);
        }
    }
    // ---- impacts, explosion ----
    put(&mut lib, "imp_hg", vec!["IMP_HG_HIT_co".into(), "IMP_HG_HIT_CO".into()], 1.0, 0.8);
    put(&mut lib, "imp_rf", vec!["IMP_RF_HIT_co".into(), "IMP_RF_HIT_CO".into()], 1.0, 0.8);
    let mut explo: Vec<String> = lib.index.keys().filter(|k| k.contains("EXPLO")).cloned().collect();
    explo.sort_by_key(|k| (!k.contains("ROCKET") && !k.contains("RPG"), !k.contains("LARGE") && !k.contains("BIG"), k.clone()));
    println!("  explosion cues: {:?}", explo.iter().take(12).collect::<Vec<_>>());
    put(&mut lib, "explosion", explo, 3.0, 1.0);
    // ---- footsteps: concrete variation of the foley.xtbl sets ----
    for (name, file) in [("PC_WALK_LEFT", "step_walk_l"), ("PC_WALK_RIGHT", "step_walk_r"), ("PC_RUN_LEFT", "step_run_l"), ("PC_RUN_RIGHT", "step_run_r"), ("PC_LAND", "land")] {
        let mut names = vec![format!("{name}_co"), format!("{name}_CO")];
        if let Some(b) = blocks(&foley, "Foley").into_iter().find(|b| field(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(name))) {
            for ms in blocks(b, "Material_Sound_Set") {
                for f in blocks(ms, "Filename") {
                    if f.contains("_co_") {
                        names.push(f.trim_end_matches(".wav").to_owned());
                    }
                }
            }
        }
        names.push(name.to_owned());
        put(&mut lib, file, names, 0.8, 1.0);
    }
    // ---- ambience bed (streamed, looped) ----
    put(&mut lib, "amb_day", vec!["AMB_EXT_WALLA_CITY1_1".into()], 120.0, 1.0);
    println!("game audio: {} KiB written to {out_dir}", total / 1024);
}
