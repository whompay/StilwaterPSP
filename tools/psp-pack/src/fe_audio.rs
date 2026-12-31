// SPDX-License-Identifier: Apache-2.0
//! FE (front end) audio for the PSP: retail XACT cues decoded with the desktop
//! `stilwater-audio` SoundStore (FFmpeg XMA2, as the desktop exe does) and written
//! as raw PCM the PSP streams from the Memory Stick (`src/audio.rs`):
//! mono, signed 16-bit little endian, 22050 Hz, no header.
//!
//! `psp-pack <packfiles> fe-audio <out dir>` writes
//! * `tss_intro.pcm`  the tss_intro cutscene soundtrack: every stem of the
//!   CUTSCENES cue (`CUT_TSS_INTRO[_V<n>]_<k>`, highest V, all from t = 0; the desktop
//!   cutscene/audio_cs.rs `stems()` rule) mixed down;
//! * `menu_music.pcm` the first track of music.xtbl's SYS_FE_MUSIC set (bank "Music Other",
//!   desktop sfx.rs parse_tables; the desktop picks a random one);
//! * `sfx_scroll.pcm`, `sfx_select.pcm`, `sfx_back.pcm` = SYS_MENU_SCROLL / _SELECT / _BACK
//!   (desktop sfx.rs menu_key), found in the foley banks like the desktop sfx loader does.

use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use stilwater_audio::{BankInput, SoundClip, SoundStore};

pub const RATE: u32 = 22050;

pub(crate) fn load_bank(packs: &PackSet, bank: &str) -> Option<SoundStore> {
    let xsb = packs.read(&format!("{bank}.xsb")).ok()?;
    let parsed = sr_xact::SoundBank::parse(&xsb).ok()?;
    let mut waves: Vec<(String, Vec<u8>)> = Vec::new();
    for w in &parsed.wave_bank_names {
        let cands = [w.clone(), format!("{w}.xwb")];
        match cands.iter().find_map(|c| packs.read(c).ok()) {
            Some(b) => waves.push((w.clone(), b)),
            None => println!("  audio: wave bank {w} (from {bank}.xsb) not in packs"),
        }
    }
    let input = BankInput { bank_name: bank, xsb: &xsb, wave_banks: waves.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect() };
    match SoundStore::new(vec![input]) {
        Ok(s) => Some(s),
        Err(e) => {
            println!("  audio: bank {bank}: {e}");
            None
        }
    }
}

/// Desktop cutscene/audio_cs.rs `stems`: exact cue, else `cut_<cue>_[v<n>_]<k>` with the highest n.
fn stems(names: &[String], cue: &str) -> Vec<String> {
    if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(cue)) {
        return vec![n.clone()];
    }
    let pre = format!("cut_{}_", cue.to_ascii_lowercase());
    let mut best: Option<(u32, Vec<String>)> = None;
    for n in names {
        let l = n.to_ascii_lowercase();
        let Some(rest) = l.strip_prefix(&pre) else { continue };
        let (ver, k) = match rest.split_once('_') {
            Some((v, k)) if v.starts_with('v') => (v[1..].parse::<u32>().unwrap_or(0), k),
            Some(_) => continue,
            None => (0, rest),
        };
        if k.parse::<u32>().is_err() {
            continue;
        }
        match &mut best {
            Some((bv, list)) if *bv == ver => list.push(n.clone()),
            Some((bv, _)) if *bv > ver => {}
            _ => best = Some((ver, vec![n.clone()])),
        }
    }
    let mut v = best.map(|b| b.1).unwrap_or_default();
    v.sort();
    v
}

/// Clip (any rate / channels) -> mono f32 at RATE (box low-pass + linear interpolation).
pub(crate) fn to_mono(c: &SoundClip) -> Vec<f32> {
    let ch = c.channels.max(1) as usize;
    let frames = c.pcm.len() / ch;
    let mono: Vec<f32> = (0..frames).map(|i| (0..ch).map(|k| c.pcm[i * ch + k] as f32).sum::<f32>() / ch as f32).collect();
    let step = c.sample_rate as f64 / RATE as f64;
    let n = (frames as f64 / step) as usize;
    let half = (step * 0.5).max(0.5);
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let a = (x - half).max(0.0) as usize;
            let b = ((x + half) as usize).min(frames.saturating_sub(1));
            let mut s = 0.0;
            for k in a..=b {
                s += mono[k];
            }
            s / (b - a + 1) as f32
        })
        .collect()
}

fn write_pcm(path: &str, samples: &[f32], gain: f32) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())) * gain;
    // soft guard: never clip (mixing stems can exceed full scale)
    let g = if peak > 32000.0 { gain * 32000.0 / peak } else { gain };
    let mut b = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        b.extend_from_slice(&((s * g).clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, &b).expect("write pcm");
    println!("  wrote {path}: {:.2} s, peak {:.0}, gain {:.2}", samples.len() as f32 / RATE as f32, peak, g);
}

/// The legal / title backgrounds of the desktop frontend.rs (LEGAL_PEG / TITLE_PEG) as RGB PPM files
/// (`tools/video/make_stills.py` turns them into one-frame SWP images).
fn stills(packs: &PackSet, out_dir: &str) {
    for (peg, tex, file) in [("startup-interface.peg_xbox2", "startup_loading.tga", "legal"), ("interface-startup.peg_xbox2", "interface-startup.tga", "title")] {
        let Ok(d) = packs.read(peg) else {
            println!("  {peg}: not found");
            continue;
        };
        let Ok(entries) = sr_formats::peg::entries(&d) else { continue };
        let Some(e) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(tex)) else {
            println!("  {tex} not in {peg}: {:?}", entries.iter().map(|e| &e.name).collect::<Vec<_>>());
            continue;
        };
        match sr_formats::peg::decode(&d, e) {
            Ok(t) => {
                let mut b = format!("P6\n{} {}\n255\n", t.width, t.height).into_bytes();
                for px in t.rgba.chunks(4) {
                    b.extend_from_slice(&px[..3]);
                }
                std::fs::write(format!("{out_dir}/{file}.ppm"), b).expect("write ppm");
                println!("  still {file}: {tex} {}x{}", t.width, t.height);
            }
            Err(err) => println!("  {tex}: {err}"),
        }
    }
}

/// s18 miss18: only the soundtracks of `list` (cue, file) -> `<out_dir>/<file>.pcm` (psp-pack 'fe-cue <out> CUE=file,..').
pub fn build_cues(packs: &PackSet, out_dir: &str, list: &[(String, String)]) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let Some(mut store) = load_bank(packs, "CUTSCENES") else {
        println!("  no CUTSCENES bank");
        return;
    };
    let names = store.cue_names("CUTSCENES");
    for (cue, file) in list {
        let list = stems(&names, cue);
        println!("  CUTSCENES: {} cues, {cue} stems {list:?}", names.len());
        let mut mix: Vec<f32> = Vec::new();
        for s in &list {
            match store.load("CUTSCENES", s) {
                Ok(c) => {
                    let m = to_mono(&c);
                    println!("  stem {s}: {} Hz {} ch -> {:.2} s", c.sample_rate, c.channels, m.len() as f32 / RATE as f32);
                    if m.len() > mix.len() {
                        mix.resize(m.len(), 0.0);
                    }
                    for (d, v) in mix.iter_mut().zip(&m) {
                        *d += v;
                    }
                }
                Err(e) => println!("  stem {s}: {e}"),
            }
        }
        if !mix.is_empty() {
            write_pcm(&format!("{out_dir}/{file}.pcm"), &mix, 1.0);
        } else {
            println!("  {cue}: no stems - no {file}.pcm (CUTSCENES cues with 'MAIN': {:?})", names.iter().filter(|n| n.to_ascii_uppercase().contains("MAIN")).take(20).collect::<Vec<_>>());
        }
    }
}

pub fn build(packs: &PackSet, out_dir: &str) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    stills(packs, out_dir);
    // ---- cutscene soundtracks (s8 cine8: + the tss01 mission cutscenes) ----
    if let Some(mut store) = load_bank(packs, "CUTSCENES") {
      let names = store.cue_names("CUTSCENES");
      for (cue, file) in [("TSS_INTRO", "tss_intro"), ("TSS01_SCENE01", "tss01_scene01"), ("TSS01_SCENE02", "tss01_scene02"), ("TSS01_SCENE03", "tss01_scene03")] {
        let list = stems(&names, cue);
        println!("  CUTSCENES: {} cues, {cue} stems {list:?}", names.len());
        let mut mix: Vec<f32> = Vec::new();
        for s in &list {
            match store.load("CUTSCENES", s) {
                Ok(c) => {
                    let m = to_mono(&c);
                    println!("  stem {s}: {} Hz {} ch -> {:.2} s", c.sample_rate, c.channels, m.len() as f32 / RATE as f32);
                    if m.len() > mix.len() {
                        mix.resize(m.len(), 0.0);
                    }
                    for (d, v) in mix.iter_mut().zip(&m) {
                        *d += v;
                    }
                }
                Err(e) => println!("  stem {s}: {e}"),
            }
        }
        if !mix.is_empty() {
            write_pcm(&format!("{out_dir}/{file}.pcm"), &mix, 1.0);
        }
      }
    }
    // ---- menu music: music.xtbl SYS_FE_MUSIC (Filename = Music Other cue) ----
    let music = packs.read("music.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut tracks: Vec<String> = Vec::new();
    if let Some(i) = music.find("<Name>SYS_FE_MUSIC</Name>") {
        let end = music[i..].find("</Tracks>").map_or(music.len(), |e| i + e);
        let mut rest = &music[i..end];
        while let Some(a) = rest.find("<Filename>") {
            let r = &rest[a + 10..];
            let Some(b) = r.find("</Filename>") else { break };
            let n = r[..b].trim();
            let n = if n.to_ascii_lowercase().ends_with(".wav") { &n[..n.len() - 4] } else { n };
            tracks.push(n.to_owned());
            rest = &r[b..];
        }
    }
    println!("  SYS_FE_MUSIC tracks: {tracks:?}");
    if let Some(mut store) = load_bank(packs, "Music Other") {
        let names = store.cue_names("Music Other");
        for t in &tracks {
            let Some(real) = names.iter().find(|n| n.eq_ignore_ascii_case(t)).cloned() else {
                println!("  track {t}: not in Music Other");
                continue;
            };
            match store.load("Music Other", &real) {
                Ok(c) => {
                    println!("  menu music = {real}");
                    write_pcm(&format!("{out_dir}/menu_music.pcm"), &to_mono(&c), 1.0);
                    break;
                }
                Err(e) => println!("  track {real}: {e}"),
            }
        }
    }
    // ---- menu sounds: cue -> bank index over the foley banks (desktop sfx.rs loader) ----
    let mut index: HashMap<String, String> = HashMap::new();
    let xsbs: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    for n in &xsbs {
        let bank = n.trim_end_matches(".xsb").to_owned();
        if bank.starts_with("VOC_") || bank == "CUTSCENES" || (bank.starts_with("Music ") && bank != "Music Other") {
            continue;
        }
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
        for c in x.list_cues() {
            index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| bank.clone());
        }
    }
    let mut stores: HashMap<String, SoundStore> = HashMap::new();
    for (cue, file) in [("SYS_MENU_SCROLL", "sfx_scroll"), ("SYS_MENU_SELECT", "sfx_select"), ("SYS_MENU_BACK", "sfx_back")] {
        let Some(bank) = index.get(cue).cloned() else {
            println!("  {cue}: no bank");
            continue;
        };
        if !stores.contains_key(&bank) {
            if let Some(s) = load_bank(packs, &bank) {
                stores.insert(bank.clone(), s);
            }
        }
        let Some(store) = stores.get_mut(&bank) else { continue };
        let Some(real) = store.cue_names(&bank).into_iter().find(|n| n.eq_ignore_ascii_case(cue)) else { continue };
        let gain = store.cue_gain(&bank, &real);
        match store.load(&bank, &real) {
            Ok(c) => {
                println!("  {cue} from bank {bank} (cue gain {gain:.2})");
                write_pcm(&format!("{out_dir}/{file}.pcm"), &to_mono(&c), gain);
            }
            Err(e) => println!("  {cue}: {e}"),
        }
    }
}
