// SPDX-License-Identifier: Apache-2.0
//! s14 radio14: car radio + car sounds for the PSP.
//!
//! `psp-pack <packfiles> radio-list` prints the retail stations (radio.xtbl -> radio_groups.xtbl ->
//! music.xtbl, the desktop radio.rs tables), commercials and the car foley of cars.txt.
//!
//! `psp-pack <packfiles> radio <out dir> <station,station,...> [max MB per station]` writes one
//! `radio_<k>.rad` per station: the station's songs (DJ intro / outro mixed in over the song like
//! the desktop sfx_radio.rs plays them, song ducked) and some commercials, mono 22050 Hz
//! IMA ADPCM in 1024-byte blocks (4-byte header: i16 predictor, u8 step index, 0; then 2040 4-bit
//! samples, low nibble first), ~11 KB/s. Layout:
//!   "RAD1" u32 nseg, u32 rate, u32 block bytes, [u8; 32] station name, u32 data start, pad to 64;
//!   nseg x 48 bytes: u32 offset (bytes, from file start), u32 blocks, u32 samples, u32 kind
//!   (0 song, 1 commercial, 2 DJ talk / sweeper), [u8; 32] cue name; then the blocks.
//!
//! `psp-pack <packfiles> car-audio <out dir> [car,car,...]` writes the car sounds (raw PCM mono s16le
//! 22050 Hz like game_audio.rs) + `carsnd.txt`: per car the foley_engine.xtbl RPM layers
//! (loop region of each layer, RPM -> volume / rate table), engine start, horn loop, door; shared
//! skid loop and crash / ped impacts.

use crate::fe_audio::{load_bank, to_mono, RATE};
use sr_formats::vpp::PackSet;
use sr_tables::Table;
use std::collections::HashMap;
use stilwater_audio::SoundStore;

pub const BLOCK: usize = 1024;
/// car sounds sample rate (s14: half of RATE to keep them small)
pub const CAR_RATE: u32 = 11025;
pub const BLOCK_SAMPLES: usize = (BLOCK - 4) * 2;

// ---------------- IMA ADPCM ----------------
const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

fn ima_step(pred: &mut i32, idx: &mut i32, code: u8) {
    let step = STEP[*idx as usize];
    let mut d = step >> 3;
    if code & 4 != 0 {
        d += step;
    }
    if code & 2 != 0 {
        d += step >> 1;
    }
    if code & 1 != 0 {
        d += step >> 2;
    }
    *pred = if code & 8 != 0 { *pred - d } else { *pred + d }.clamp(-32768, 32767);
    *idx = (*idx + INDEX[(code & 7) as usize]).clamp(0, 88);
}

fn ima_code(pred: i32, idx: i32, s: i32) -> u8 {
    let step = STEP[idx as usize];
    let mut diff = s - pred;
    let mut code = 0u8;
    if diff < 0 {
        code = 8;
        diff = -diff;
    }
    if diff >= step {
        code |= 4;
        diff -= step;
    }
    if diff >= step >> 1 {
        code |= 2;
        diff -= step >> 1;
    }
    if diff >= step >> 2 {
        code |= 1;
    }
    code
}

/// i16 samples -> ADPCM blocks (state carried across blocks; each block header restates it).
pub fn encode(pcm: &[i16]) -> Vec<u8> {
    let nb = pcm.len().div_ceil(BLOCK_SAMPLES).max(1);
    let mut out = Vec::with_capacity(nb * BLOCK);
    let (mut pred, mut idx) = (0i32, 0i32);
    for b in 0..nb {
        out.extend_from_slice(&(pred as i16).to_le_bytes());
        out.push(idx as u8);
        out.push(0);
        for k in 0..BLOCK_SAMPLES / 2 {
            let mut byte = 0u8;
            for h in 0..2 {
                let i = b * BLOCK_SAMPLES + k * 2 + h;
                let s = pcm.get(i).copied().unwrap_or(0) as i32;
                let c = ima_code(pred, idx, s);
                ima_step(&mut pred, &mut idx, c);
                byte |= c << (4 * h);
            }
            out.push(byte);
        }
    }
    out
}

/// ADPCM blocks -> i16 (the PSP decoder, for the round-trip check).
pub fn decode(data: &[u8]) -> Vec<i16> {
    let mut out = Vec::with_capacity(data.len() / BLOCK * BLOCK_SAMPLES);
    for b in data.chunks_exact(BLOCK) {
        let mut pred = i16::from_le_bytes([b[0], b[1]]) as i32;
        let mut idx = (b[2] as i32).clamp(0, 88);
        for &byte in &b[4..] {
            for h in 0..2 {
                ima_step(&mut pred, &mut idx, (byte >> (4 * h)) & 15);
                out.push(pred as i16);
            }
        }
    }
    out
}

// ---------------- retail tables (desktop radio.rs, trimmed) ----------------
#[derive(Clone, Debug)]
struct MusicSet {
    name: String,
    tracks: Vec<String>,
    volume: f32,
}
#[derive(Clone, Debug)]
enum Kind {
    Song { song: String, intro: Option<(String, f32)>, outro: Option<(String, f32)>, ducking: f32 },
    Commercial,
    Other,
}
struct Tables {
    stations: Vec<(String, Vec<usize>)>,
    groups: Vec<(String, Kind)>,
    music: Vec<MusicSet>,
    commercials: Vec<String>,
}

fn cue(f: &str) -> String {
    let l = f.trim();
    let l = if l.to_ascii_lowercase().ends_with(".wav") { &l[..l.len() - 4] } else { l };
    l.to_ascii_uppercase()
}

impl Tables {
    fn load(packs: &PackSet) -> Option<Self> {
        let rt = Table::parse("radio.xtbl", &packs.read("radio.xtbl").ok()?).ok()?;
        let gt = Table::parse("radio_groups.xtbl", &packs.read("radio_groups.xtbl").ok()?).ok()?;
        let mt = Table::parse("music.xtbl", &packs.read("music.xtbl").ok()?).ok()?;
        let music: Vec<MusicSet> = mt
            .records()
            .iter()
            .filter_map(|r| {
                let name = r.text_at("Name")?.to_owned();
                let mut tracks = Vec::new();
                if let Some(ts) = r.path("Tracks") {
                    for t in ts.children_named("Music_Set") {
                        if let Some(f) = t.text_at("Track/Filename") {
                            tracks.push(cue(f));
                        }
                    }
                }
                Some(MusicSet { name, tracks, volume: r.text_at("Volume").and_then(|v| v.parse().ok()).unwrap_or(1.0) })
            })
            .collect();
        let num = |e: &sr_tables::Element, p: &str| e.text_at(p).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        let groups: Vec<(String, Kind)> = gt
            .records()
            .iter()
            .filter_map(|r| {
                let name = r.text_at("Name")?.to_owned();
                let k = if let Some(s) = r.path("Single") {
                    Kind::Song { song: s.text_at("Track").unwrap_or("").into(), intro: None, outro: None, ducking: num(s, "Ducking") }
                } else if let Some(s) = r.path("IntroSong") {
                    let i = s.text_at("Intro/IntroSet/Track").or_else(|| s.text_at("Intro/Track")).or_else(|| s.text_at("IntroSet/Track")).unwrap_or("");
                    Kind::Song { song: s.text_at("Song/Track").unwrap_or("").into(), intro: (!i.is_empty()).then(|| (i.to_owned(), num(s, "Intro/IntroSet/Offset"))), outro: None, ducking: num(s, "Song/Ducking") }
                } else if let Some(s) = r.path("SongOutro") {
                    let o = s.text_at("Outro/Track").unwrap_or("");
                    Kind::Song { song: s.text_at("Song/Track").unwrap_or("").into(), intro: None, outro: (!o.is_empty()).then(|| (o.to_owned(), num(s, "Outro/Offset").max(0.5))), ducking: 0.5 }
                } else if r.text_at("ComEvent").is_some() {
                    Kind::Commercial
                } else {
                    Kind::Other
                };
                Some((name, k))
            })
            .collect();
        let by_group: HashMap<String, usize> = groups.iter().enumerate().map(|(i, g)| (g.0.to_ascii_lowercase(), i)).collect();
        let mut stations = Vec::new();
        for r in rt.records() {
            let Some(name) = r.text_at("Name") else { continue };
            if !r.name.eq_ignore_ascii_case("Station") || name.eq_ignore_ascii_case("Event Testing") || name.to_ascii_uppercase().ends_with("_DEATH") {
                continue;
            }
            let mut pl = Vec::new();
            if let Some(p) = r.path("Playlist") {
                for e in p.children_named("Entry") {
                    if let Some(g) = e.text_at("Group").and_then(|g| by_group.get(&g.trim().to_ascii_lowercase())) {
                        pl.push(*g);
                    }
                }
            }
            stations.push((name.to_owned(), pl));
        }
        let mut commercials = Vec::new();
        if let Some(et) = packs.read("radio_events.xtbl").ok().and_then(|b| Table::parse("radio_events.xtbl", &b).ok()) {
            for r in et.records() {
                if r.text_at("EventType").is_some_and(|k| k.eq_ignore_ascii_case("Commercial")) {
                    if let Some(n) = r.text_at("Name") {
                        commercials.push(n.to_owned());
                    }
                }
            }
        }
        Some(Self { stations, groups, music, commercials })
    }
    fn set(&self, name: &str) -> Option<&MusicSet> {
        self.music.iter().find(|m| m.name.eq_ignore_ascii_case(name.trim()))
    }
}

// ---------------- cue loading ----------------
struct Lib<'a> {
    packs: &'a PackSet,
    index: HashMap<String, String>,
    stores: HashMap<String, SoundStore>,
}

impl<'a> Lib<'a> {
    fn new(packs: &'a PackSet, music: bool) -> Self {
        let mut index = HashMap::new();
        let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
        for n in &names {
            let bank = n.trim_end_matches(".xsb").to_owned();
            if bank.starts_with("VOC_") || bank == "CUTSCENES" || (bank.starts_with("Music") != music) {
                continue;
            }
            let Ok(b) = packs.read(n) else { continue };
            let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
            for c in x.list_cues() {
                index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| bank.clone());
            }
        }
        println!("radio14: {} cues indexed ({})", index.len(), if music { "music banks" } else { "sfx banks" });
        Self { packs, index, stores: HashMap::new() }
    }
    fn bank_of(&self, c: &str) -> Option<&String> {
        self.index.get(&c.to_ascii_uppercase())
    }
    /// Cue -> (mono f32 at RATE incl. cue gain, loop start, loop end in RATE samples).
    fn load(&mut self, c: &str) -> Option<(Vec<f32>, usize, Option<usize>)> {
        let bank = self.index.get(&c.to_ascii_uppercase())?.clone();
        if !self.stores.contains_key(&bank) {
            // keep at most one big music bank in memory
            if bank.starts_with("Music") {
                self.stores.retain(|k, _| !k.starts_with("Music"));
            }
            let s = load_bank(self.packs, &bank)?;
            self.stores.insert(bank.clone(), s);
        }
        let store = self.stores.get_mut(&bank)?;
        let real = store.cue_names(&bank).into_iter().find(|n| n.eq_ignore_ascii_case(c))?;
        let gain = store.cue_gain(&bank, &real);
        match store.load_variant(&bank, &real, 0) {
            Ok(clip) => {
                store.clear_cache();
                let k = RATE as f64 / clip.sample_rate.max(1) as f64;
                let ls = (clip.loop_start as f64 * k) as usize;
                let le = clip.loop_end.map(|e| (e as f64 * k) as usize);
                let mut m = to_mono(&clip);
                for v in &mut m {
                    *v *= gain;
                }
                Some((m, ls, le))
            }
            Err(e) => {
                println!("  {bank}/{real}: {e}");
                None
            }
        }
    }
}

fn to_i16(m: &[f32], gain: f32, peak_max: f32) -> (Vec<i16>, f32) {
    let peak = m.iter().fold(0.0f32, |a, s| a.max(s.abs())) * gain;
    let g = if peak > peak_max { gain * peak_max / peak } else { gain };
    (m.iter().map(|s| (s * g).clamp(-32768.0, 32767.0) as i16).collect(), g)
}

fn rms(p: &[i16]) -> f32 {
    if p.is_empty() {
        return 0.0;
    }
    (p.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / p.len() as f64).sqrt() as f32
}

// ---------------- radio-list ----------------
pub fn list(packs: &PackSet) {
    let Some(t) = Tables::load(packs) else {
        println!("radio14: radio tables missing");
        return;
    };
    let lib = Lib::new(packs, true);
    println!("radio14: {} stations, {} groups, {} music sets, {} commercials", t.stations.len(), t.groups.len(), t.music.len(), t.commercials.len());
    for (si, (name, pl)) in t.stations.iter().enumerate() {
        let mut songs = Vec::new();
        let (mut intros, mut outros, mut coms) = (0, 0, 0);
        let mut banks: HashMap<String, usize> = HashMap::new();
        for &g in pl {
            match &t.groups[g].1 {
                Kind::Song { song, intro, outro, .. } => {
                    if let Some(s) = t.set(song) {
                        for tr in &s.tracks {
                            if !songs.contains(tr) {
                                songs.push(tr.clone());
                                *banks.entry(lib.bank_of(tr).cloned().unwrap_or_else(|| "?".into())).or_default() += 1;
                            }
                        }
                    }
                    intros += intro.is_some() as usize;
                    outros += outro.is_some() as usize;
                }
                Kind::Commercial => coms += 1,
                Kind::Other => {}
            }
        }
        println!("station {si} '{name}': {} entries, {} distinct songs, {intros} DJ intros, {outros} outros, {coms} commercial slots, banks {banks:?}", pl.len(), songs.len());
        println!("   songs: {:?}", songs.iter().take(40).collect::<Vec<_>>());
    }
    println!("commercials: {:?}", t.commercials);
    let mut sizes: Vec<(String, u64)> = packs.by_extension("xwb").map(|(_, e)| (e.name.clone(), e.decoded_size as u64)).collect();
    sizes.sort();
    for (n, s) in sizes.iter().filter(|(n, _)| n.to_ascii_lowercase().starts_with("music")) {
        println!("  xwb {n}: {:.1} MB", *s as f64 / 1e6);
    }
    car_list(packs, &["car_4dr_standard08", "car_2dr_compact01", "car_4dr_taxi01"]);
}

// ---------------- car foley tables (desktop sfx.rs parse_tables) ----------------
fn blocks<'b>(text: &'b str, tag: &str) -> Vec<&'b str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(s) = text[at..].find(&open) {
        let s = at + s + open.len();
        let Some(e) = text[s..].find(&close) else { break };
        out.push(&text[s..s + e]);
        at = s + e + close.len();
    }
    out
}
fn field<'b>(block: &'b str, tag: &str) -> Option<&'b str> {
    let open = format!("<{tag}>");
    let s = block.find(&open)? + open.len();
    let e = block[s..].find('<')?;
    Some(block[s..s + e].trim()).filter(|v| !v.is_empty())
}

#[derive(Default, Clone, Debug)]
struct VehFoley {
    engine: String,
    start: String,
    horn: String,
    door: String,
}
struct CarTables {
    engines: HashMap<String, Vec<(String, Vec<(f32, f32, f32)>)>>,
    vehicles: HashMap<String, VehFoley>,
    horns: HashMap<String, String>,
}
fn car_tables(packs: &PackSet) -> CarTables {
    let read = |n: &str| packs.read(n).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut engines = HashMap::new();
    for e in blocks(&read("foley_engine.xtbl"), "Engine") {
        let Some(name) = field(e, "Name") else { continue };
        let mut layers = Vec::new();
        for f in blocks(e, "Engine_Foley") {
            let Some(c) = field(f, "Foley_Name") else { continue };
            let sets: Vec<(f32, f32, f32)> = blocks(f, "Foley_Set").iter().filter_map(|s| Some((field(s, "RPM")?.parse().ok()?, field(s, "Volume")?.parse().ok()?, field(s, "Rate")?.parse().ok()?))).collect();
            if !sets.is_empty() {
                layers.push((c.to_owned(), sets));
            }
        }
        engines.insert(name.to_ascii_uppercase(), layers);
    }
    let mut vehicles = HashMap::new();
    for v in blocks(&read("vehicles.xtbl"), "Vehicle") {
        let Some(name) = field(v, "Name") else { continue };
        let Some(f) = blocks(v, "Foley").into_iter().next() else { continue };
        let g = |k: &str| field(f, k).unwrap_or("").to_owned();
        vehicles.insert(name.to_ascii_lowercase(), VehFoley { engine: g("Engine"), start: g("Engine_Start"), horn: g("Horn"), door: g("Door_Close") });
    }
    let mut horns = HashMap::new();
    for h in blocks(&read("vehicle_horns.xtbl"), "Horns") {
        if let (Some(n), Some(l)) = (field(h, "Name"), field(h, "HornLoop")) {
            horns.insert(n.to_ascii_lowercase(), l.to_owned());
        }
    }
    CarTables { engines, vehicles, horns }
}

fn car_list(packs: &PackSet, cars: &[&str]) {
    let t = car_tables(packs);
    println!("car tables: {} engines, {} vehicles, {} horns", t.engines.len(), t.vehicles.len(), t.horns.len());
    for c in cars {
        let f = t.vehicles.get(&c.to_ascii_lowercase()).cloned().unwrap_or_default();
        println!("car {c}: {f:?} horn loop {:?}", t.horns.get(&f.horn.to_ascii_lowercase()));
        for (cue, sets) in t.engines.get(&f.engine.to_ascii_uppercase()).into_iter().flatten() {
            println!("   layer {cue}: {sets:?}");
        }
    }
}

// ---------------- radio build ----------------
struct Seg {
    name: String,
    kind: u32,
    pcm: Vec<i16>,
}

fn duck_env(len: usize, at: usize, dur: usize, duck: f32) -> impl Fn(usize) -> f32 {
    let ramp = (RATE as usize * 3) / 10;
    move |i: usize| {
        if dur == 0 || i + ramp < at || i > at + dur + ramp {
            return 1.0;
        }
        let k = if i < at {
            1.0 - (at - i) as f32 / ramp as f32
        } else if i > at + dur {
            1.0 - (i - at - dur) as f32 / ramp as f32
        } else {
            1.0
        };
        let _ = len;
        1.0 - duck * k.clamp(0.0, 1.0)
    }
}

pub fn build(packs: &PackSet, out_dir: &str, stations: &str, max_mb: f32) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let Some(t) = Tables::load(packs) else {
        println!("radio14: radio tables missing");
        return;
    };
    let mut lib = Lib::new(packs, true);
    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let mut rand = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut list_txt = String::new();
    for (k, want) in stations.split(',').map(|s| s.trim().replace('_', " ")).filter(|s| !s.is_empty()).enumerate() {
        let want = want.as_str();
        let Some((sname, pl)) = t.stations.iter().find(|(n, _)| n.eq_ignore_ascii_case(want) || n.to_ascii_lowercase().contains(&want.to_ascii_lowercase())) else {
            println!("radio14: station {want:?} not found");
            continue;
        };
        println!("radio14: station {k} '{sname}' ({} playlist entries)", pl.len());
        let budget = (max_mb * 1e6) as usize;
        let mut segs: Vec<Seg> = Vec::new();
        let mut bytes = 0usize;
        let mut done: Vec<String> = Vec::new();
        let mut coms = 0;
        for &g in pl {
            if bytes >= budget {
                break;
            }
            match &t.groups[g].1 {
                Kind::Song { song, intro, outro, ducking } => {
                    let Some(set) = t.set(song) else { continue };
                    let Some(tr) = set.tracks.iter().find(|c| !done.contains(c)).cloned() else { continue };
                    done.push(tr.clone());
                    let t0 = std::time::Instant::now();
                    let Some((mut m, _, _)) = lib.load(&tr) else {
                        println!("  song {tr}: not loaded");
                        continue;
                    };
                    for v in &mut m {
                        *v *= set.volume;
                    }
                    let len = m.len();
                    let mut dj = String::new();
                    // DJ intro over the song start (desktop: starts Offset s into the song, song ducked)
                    let mut over: Vec<(Vec<f32>, usize, f32)> = Vec::new();
                    if let Some((iset, off)) = intro {
                        if let Some(s) = t.set(iset).filter(|s| !s.tracks.is_empty()) {
                            let c = s.tracks[rand() as usize % s.tracks.len()].clone();
                            if let Some((mut d, _, _)) = lib.load(&c) {
                                for v in &mut d {
                                    *v *= set.volume;
                                }
                                over.push((d, (off.max(0.0) * RATE as f32) as usize, ducking.clamp(0.0, 0.9)));
                                dj += &format!(" intro {c}");
                            }
                        }
                    }
                    if let Some((oset, off)) = outro {
                        if let Some(s) = t.set(oset).filter(|s| !s.tracks.is_empty()) {
                            let c = s.tracks[rand() as usize % s.tracks.len()].clone();
                            if let Some((mut d, _, _)) = lib.load(&c) {
                                for v in &mut d {
                                    *v *= set.volume;
                                }
                                let at = len.saturating_sub((off * RATE as f32) as usize);
                                over.push((d, at, 0.5));
                                dj += &format!(" outro {c}");
                            }
                        }
                    }
                    for (d, at, duck) in &over {
                        let env = duck_env(len, *at, d.len(), *duck);
                        for (i, v) in m.iter_mut().enumerate() {
                            *v *= env(i);
                        }
                        for (i, s) in d.iter().enumerate() {
                            if let Some(v) = m.get_mut(at + i) {
                                *v += s;
                            }
                        }
                    }
                    let (pcm, gain) = to_i16(&m, 1.0, 30000.0);
                    bytes += pcm.len().div_ceil(BLOCK_SAMPLES) * BLOCK;
                    println!("  song {tr}: {:.1} s, rms {:.0}, gain {gain:.2}{dj} ({:.1} s)", pcm.len() as f32 / RATE as f32, rms(&pcm), t0.elapsed().as_secs_f32());
                    // kind: 1 commercial (COM_/CMP_ cues placed as Singles), 2 DJ talk / sweeper (< 50 s), 0 song
                    let up = tr.to_ascii_uppercase();
                    let kind = if up.starts_with("COM_") || up.starts_with("CMP_") { 1 } else if pcm.len() < 50 * RATE as usize { 2 } else { 0 };
                    segs.push(Seg { name: tr, kind, pcm });
                }
                Kind::Commercial if coms < 6 && !t.commercials.is_empty() => {
                    // one retail commercial (radio_events.xtbl EventType Commercial)
                    for _ in 0..8 {
                        let e = &t.commercials[rand() as usize % t.commercials.len()];
                        let Some(s) = t.set(e).filter(|s| !s.tracks.is_empty()) else { continue };
                        let c = s.tracks[rand() as usize % s.tracks.len()].clone();
                        if done.contains(&c) {
                            continue;
                        }
                        done.push(c.clone());
                        let Some((mut m, _, _)) = lib.load(&c) else { continue };
                        for v in &mut m {
                            *v *= s.volume;
                        }
                        let (pcm, _) = to_i16(&m, 1.0, 30000.0);
                        bytes += pcm.len().div_ceil(BLOCK_SAMPLES) * BLOCK;
                        println!("  commercial {c} ({e}): {:.1} s, rms {:.0}", pcm.len() as f32 / RATE as f32, rms(&pcm));
                        segs.push(Seg { name: c, kind: 1, pcm });
                        coms += 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        if segs.is_empty() {
            println!("radio14: station '{sname}': nothing decoded");
            continue;
        }
        // file
        let nseg = segs.len();
        let head = 64 + nseg * 48;
        let start = head.div_ceil(BLOCK) * BLOCK;
        let mut table = Vec::new();
        let mut data = Vec::new();
        let mut check = String::new();
        for s in &segs {
            let enc = encode(&s.pcm);
            let off = start + data.len();
            table.extend_from_slice(&(off as u32).to_le_bytes());
            table.extend_from_slice(&((enc.len() / BLOCK) as u32).to_le_bytes());
            table.extend_from_slice(&(s.pcm.len() as u32).to_le_bytes());
            table.extend_from_slice(&s.kind.to_le_bytes());
            let mut nm = [0u8; 32];
            let b = s.name.as_bytes();
            nm[..b.len().min(31)].copy_from_slice(&b[..b.len().min(31)]);
            table.extend_from_slice(&nm);
            // round trip: SNR of the ADPCM vs the PCM
            let dec = decode(&enc);
            let (mut e, mut p) = (0f64, 0f64);
            for (a, b) in s.pcm.iter().zip(&dec) {
                p += (*a as f64).powi(2);
                e += (*a as f64 - *b as f64).powi(2);
            }
            check += &format!("{:.0} ", 10.0 * (p / e.max(1.0)).log10());
            data.extend_from_slice(&enc);
        }
        let mut f = Vec::with_capacity(start + data.len());
        f.extend_from_slice(b"RAD1");
        f.extend_from_slice(&(nseg as u32).to_le_bytes());
        f.extend_from_slice(&RATE.to_le_bytes());
        f.extend_from_slice(&(BLOCK as u32).to_le_bytes());
        let mut nm = [0u8; 32];
        nm[..sname.len().min(31)].copy_from_slice(&sname.as_bytes()[..sname.len().min(31)]);
        f.extend_from_slice(&nm);
        f.extend_from_slice(&(start as u32).to_le_bytes());
        f.resize(64, 0);
        f.extend_from_slice(&table);
        f.resize(start, 0);
        f.extend_from_slice(&data);
        let path = format!("{out_dir}/radio_{k}.rad");
        std::fs::write(&path, &f).expect("write rad");
        let secs: usize = segs.iter().map(|s| s.pcm.len()).sum::<usize>() / RATE as usize;
        println!("radio14: wrote {path}: '{sname}', {nseg} segments ({} songs), {} min {} s, {:.1} MB; ADPCM SNR dB per segment: {check}", segs.iter().filter(|s| s.kind == 0).count(), secs / 60, secs % 60, f.len() as f64 / 1e6);
        list_txt += &format!("radio_{k}.rad {sname}\n");
        // a 20 s WAV of the decoded first segment from 60 s in (for the listen-back check on the PC)
        let first = decode(&data[..(segs[0].pcm.len().div_ceil(BLOCK_SAMPLES) * BLOCK)]);
        let a = (60 * RATE as usize).min(first.len().saturating_sub(1));
        let b = (a + 20 * RATE as usize).min(first.len());
        wav(&format!("{out_dir}/../../radio14_check_{k}.wav"), &first[a..b]);
    }
    std::fs::write(format!("{out_dir}/radio.txt"), list_txt).expect("radio.txt");
}

fn wav(path: &str, pcm: &[i16]) {
    let mut f = Vec::new();
    let n = (pcm.len() * 2) as u32;
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&(36 + n).to_le_bytes());
    f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&RATE.to_le_bytes());
    f.extend_from_slice(&(RATE * 2).to_le_bytes());
    f.extend_from_slice(&2u16.to_le_bytes());
    f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(b"data");
    f.extend_from_slice(&n.to_le_bytes());
    for s in pcm {
        f.extend_from_slice(&s.to_le_bytes());
    }
    let _ = std::fs::write(path, f);
}

// ---------------- car-audio ----------------
/// A loop of at most `max_s` seconds: the cue's loop region if it has one (else the whole clip),
/// cut at a zero crossing and cross-faded over 30 ms so the wrap is seamless.
fn make_loop(m: &[f32], ls: usize, le: Option<usize>, max_s: f32, rate: u32) -> Vec<f32> {
    let le = le.filter(|&e| e > ls + 1000 && e <= m.len()).unwrap_or(m.len());
    // no authored loop: skip the attack (first 100 ms)
    let ls = if le == m.len() && ls == 0 { (m.len() / 10).min(rate as usize / 10) } else { ls.min(le) };
    let max = (max_s * rate as f32) as usize;
    let mut v: Vec<f32> = m[ls..le].to_vec();
    if v.len() <= max {
        return v; // the authored loop as it is
    }
    v.truncate(max);
    // cross-fade: drop the first x samples, blend them into the tail -> tail ends where the head starts
    let x = (rate as usize * 4 / 100).min(v.len() / 4);
    let n = v.len();
    for i in 0..x {
        let k = (i + 1) as f32 / x as f32;
        v[n - x + i] = v[n - x + i] * (1.0 - k) + v[i] * k;
    }
    v.drain(..x);
    v
}

fn write_pcm(path: &str, m: &[f32], peak_max: f32) -> (usize, f32) {
    let (p, _) = to_i16(m, 1.0, peak_max);
    let mut b = Vec::with_capacity(p.len() * 2);
    for s in &p {
        b.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, &b).expect("write pcm");
    (b.len(), rms(&p))
}

pub fn car_build(packs: &PackSet, out_dir: &str, cars: &str) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let t = car_tables(packs);
    let mut lib = Lib::new(packs, false);
    let mut txt = format!("rate {CAR_RATE}\n");
    let mut total = 0usize;
    let mut done: HashMap<String, String> = HashMap::new();
    let mut put = |lib: &mut Lib, cue_name: &str, file: &str, looped: bool, max_s: f32, total: &mut usize, done: &mut HashMap<String, String>| -> Option<String> {
        if let Some(f) = done.get(&cue_name.to_ascii_uppercase()) {
            return Some(f.clone());
        }
        let (m, ls, le) = lib.load(cue_name)?;
        // s14: 11025 Hz (2:1 average) - RAM: car sounds stay resident / per car
        let m: Vec<f32> = m.chunks(2).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
        let (ls, le) = (ls / 2, le.map(|e| e / 2));
        let v = if looped { make_loop(&m, ls, le, max_s, CAR_RATE) } else { m[..m.len().min((max_s * CAR_RATE as f32) as usize)].to_vec() };
        // short fade-out at a cut one-shot
        let mut v = v;
        if !looped {
            let n = v.len();
            for k in 0..(CAR_RATE as usize / 50).min(n) {
                v[n - 1 - k] *= k as f32 / (CAR_RATE as f32 / 50.0);
            }
        }
        let (n, r) = write_pcm(&format!("{out_dir}/{file}.pcm"), &v, 28000.0);
        *total += n;
        println!("  {cue_name} -> {file}.pcm: {:.2} s (clip {:.2} s, loop {ls}..{le:?}), rms {r:.0}, {} KiB", v.len() as f32 / CAR_RATE as f32, m.len() as f32 / CAR_RATE as f32, n / 1024);
        done.insert(cue_name.to_ascii_uppercase(), file.to_owned());
        Some(file.to_owned())
    };
    for (ci, car) in cars.split(',').map(str::trim).filter(|s| !s.is_empty()).enumerate() {
        let f = t.vehicles.get(&car.to_ascii_lowercase()).cloned().unwrap_or_default();
        println!("radio14: car {car}: {f:?}");
        txt += &format!("car {car}\n");
        for (li, (c, sets)) in t.engines.get(&f.engine.to_ascii_uppercase()).into_iter().flatten().enumerate().take(3) {
            if let Some(file) = put(&mut lib, c, &format!("eng{ci}_{li}"), true, 0.6, &mut total, &mut done) {
                let tab: Vec<String> = sets.iter().map(|(r, v, k)| format!("{r}:{v}:{k}")).collect();
                txt += &format!("layer {file} {}\n", tab.join(","));
            }
        }
        if !f.start.is_empty() {
            if let Some(file) = put(&mut lib, &f.start, &format!("estart{ci}"), false, 1.2, &mut total, &mut done) {
                txt += &format!("start {file}\n");
            }
        }
        let horn = t.horns.get(&f.horn.to_ascii_lowercase()).cloned().unwrap_or_else(|| "CAR_OLD_HORN_1".into());
        if let Some(file) = put(&mut lib, &horn, &format!("horn{ci}"), true, 0.45, &mut total, &mut done) {
            txt += &format!("horn {file}\n");
        }
    }
    // shared
    txt += "shared\n";
    for (c, file, looped, max_s) in [("SKID_co", "skid", true, 0.6), ("IMP CAR LITE", "crash_lite", false, 0.8), ("IMP CAR HARD", "crash_hard", false, 1.0), ("SFX_RADIO_DIAL_A", "radio_dial", false, 0.35)] {
        if let Some(f) = put(&mut lib, c, file, looped, max_s, &mut total, &mut done) {
            txt += &format!("{file} {f}\n");
        }
    }
    // ped hit by a car: body impact cues (first one found)
    let mut ped: Vec<String> = lib.index.keys().filter(|k| (k.contains("BODY") || k.contains("PED")) && (k.contains("IMP") || k.contains("HIT") || k.contains("CAR"))).cloned().collect();
    ped.sort();
    println!("  ped impact candidates: {:?}", ped.iter().take(20).collect::<Vec<_>>());
    for c in ped.iter().filter(|k| k.contains("CAR")).chain(ped.iter()) {
        if let Some(f) = put(&mut lib, c, "ped_hit", false, 0.5, &mut total, &mut done) {
            txt += &format!("ped_hit {f}\n");
            break;
        }
    }
    std::fs::write(format!("{out_dir}/carsnd.txt"), &txt).expect("carsnd.txt");
    println!("radio14: car audio {} KiB total\n{txt}", total / 1024);
}
