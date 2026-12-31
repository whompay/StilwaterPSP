// SPDX-License-Identifier: Apache-2.0
//! s18 save18: save / load the game progress on the PSP.
//!
//! One slot, a small text file on the Memory Stick (ms0:/PSP/stilwater-save.txt):
//! `stilwater-psp-save <version>` first, `key value` lines, and an `end <fnv32>` checksum line
//! over everything before it. Unknown keys are skipped (newer minor data), a newer version or a
//! bad checksum / missing cash or position = damaged (fail soft: the menu says so, NEW GAME works).
//!
//! Written atomically: the new text goes to stilwater-save.tmp and is read back + verified; the
//! old good save is kept as stilwater-save.bak; then the old save is removed and the .tmp renamed
//! (direct write if the rename fails). Loading tries save -> .bak -> .tmp.
//!
//! Saved: missions done (tss01, tss01a, ... in completion order), cash, respect, unlocks (retail
//! unlockable names), owned guns + magazine / reserve + the equipped slot, position + facing,
//! where it was saved, the creator look (creator_retail PlayerLook::to_text) and the outfit
//! (cloth17's ms0:/PSP/stilwater-cloth.txt lines).
//!
//! Saving: at a retail save point (hud.pak POI table, save spots; cribs once tss01a unlocked the
//! crib) on foot, no mission running: "Press [triangle] to save game."; and an autosave after each
//! mission win (mission code calls `mission_done`). Loading: main menu LOAD GAME (frontend.rs).
//! NEW GAME resets the progress and the outfit file.

use alloc::{format, string::String, vec::Vec};
use core::cell::UnsafeCell;
use glam::Vec3;
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::hud::HudUi;
use crate::world::World;

/// QA build with STILWATER_QA_SAVE too: 3 boots driven by ms0:/PSP/stilwater-s18save-phase.txt
/// (none = 1: new game, win tss01 -> autosave, save point save; 2: LOAD GAME + checks, then the
/// files are damaged on purpose; 3: LOAD GAME -> damaged dialog -> NEW GAME is fresh).
pub const QA_SAVE: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_SAVE").is_some();

const PATH: &str = "ms0:/PSP/stilwater-save.txt";
const BAK: &str = "ms0:/PSP/stilwater-save.bak";
const TMP: &str = "ms0:/PSP/stilwater-save.tmp";
/// cloth17's worn list (cloth.rs SAVE), read by cloth::attach at boot.
const CLOTH: &str = "ms0:/PSP/stilwater-cloth.txt";
const QA_PHASE: &str = "ms0:/PSP/stilwater-s18save-phase.txt";
const QA_LOG: &str = "ms0:/PSP/stilwater-s18save-log.txt";
const MAGIC: &str = "stilwater-psp-save";
const VERSION: u32 = 1;
/// Distance (m, flat) from a save point / crib at which the prompt shows (GUESSED, retail trigger ~2 m).
const SAVE_R: f32 = 2.5;
/// s35 map35: cribs: the Saints Row Loft's save spot is inside its building, the nearest ground the PSP collision has is
/// the pavement 3.3 m away (GUESSED: saving from there; retail: go in).
const CRIB_R: f32 = 4.0;
/// s27 save27: the prompt only within this height of the save spot's y (retail trigger box 0..2 m high; the
/// church roof is 7 m above its save spot).
const SAVE_DY: f32 = 2.0;
/// s27 save27: save spot glow columns drawn within this distance (flat m).
const MARK_R: f32 = 70.0;
/// s27 save27: QA route env STILWATER_QA_SAVE27 (with QA_BITMAP): 2 boots, ms0:/PSP/stilwater-s27save-phase.txt
/// (1 = LOAD the crafted save, walk in the church west door to the save spot, Triangle, a city save spot;
/// 2 = LOAD again -> at the church spot?).
pub const QA_SAVE27: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_SAVE27").is_some();
/// s35 map35: build env STILWATER_QA_LOAD: any QA route starts with LOAD GAME of the save on the stick
pub const QA_LOAD: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_LOAD").is_some();
const QA27_PHASE: &str = "ms0:/PSP/stilwater-s27save-phase.txt";
const QA27_LOG: &str = "ms0:/PSP/stilwater-s27save-log.txt";
/// s27 save27: retail saintsrow.cts 'saintsrow_$church_save000' (engine x/z; y = retail navpoint y).
const CHURCH_SAVE: [f32; 3] = [732.04, -2.06, 81.70];
const POI_SAVE: u8 = 1;
const POI_CRIB: u8 = 2;

/// s35 map35: the retail cribs (cribs.xtbl, all four Locked=true) and the mission whose unlockable opens each
/// (unlockables.xtbl: tss01a / lc10 / vk09 / wr09, Type Crib), at their '*_$crib_save000' spots (engine x, z).
/// Only tss01a is on the PSP so far. Bit i of crib_mask() = CRIBS[i].
const CRIBS: [(&str, f32, f32); 4] = [
    ("tss01a", 656.41, -159.20),   // Saints Row Loft
    ("lc10", -509.76, 973.52),     // Lopez Mansion
    ("vk09", 890.12, -1252.44),    // King Penthouse
    ("wr09", -351.01, -2114.17),   // Price Mansion (hud.pak also has its stronghold save 54 m away as a crib)
];
const GATE_ALWAYS: u8 = 0xff;
const GATE_NEVER: u8 = 0xfe;
/// s35 map35: build env STILWATER_RETAIL_SAVES: the save points like retail too. In the retail cts every 'save spot' but
/// the church is +Disabled until its stronghold is taken (trigger_enable in the district lua); the PSP has no
/// strongholds, so only the church + the unlocked cribs would be left. Off = every city save point works (as before).
const RETAIL_SAVES: bool = option_env!("STILWATER_RETAIL_SAVES").is_some();

/// s35 map35: which story step opens the save point / crib at (x, z). The ONE rule for the radar, the pause map (hud.rs),
/// the glow and saving there (step / cards below).
pub fn spot_gate(cat: u8, x: f32, z: f32) -> u8 {
    let near = |cx: f32, cz: f32, r: f32| (x - cx) * (x - cx) + (z - cz) * (z - cz) < r * r;
    if cat == POI_CRIB {
        CRIBS.iter().position(|c| near(c.1, c.2, 80.0)).map_or(GATE_NEVER, |i| i as u8)
    } else if cat == POI_SAVE && RETAIL_SAVES && !near(CHURCH_SAVE[0], CHURCH_SAVE[2], 5.0) {
        GATE_NEVER
    } else {
        GATE_ALWAYS
    }
}

/// s35 map35: the unlocked cribs (bit i = CRIBS[i]).
pub fn crib_mask() -> u8 {
    CRIBS.iter().enumerate().filter(|(_, c)| done(c.0) || unlocked(c.0)).fold(0, |m, (i, _)| m | 1 << i)
}

pub fn gate_open(cribs: u8, gate: u8) -> bool {
    match gate {
        GATE_ALWAYS => true,
        GATE_NEVER => false,
        i => cribs & (1 << i) != 0,
    }
}

fn log(s: &str) {
    crate::frontend::log(s);
    if QA_SAVE || QA_SAVE27 {
        qa_log(s);
    }
}

fn ram() -> (u32, u32) {
    unsafe { (sceKernelTotalFreeMemSize() as u32 / 1024, sceKernelMaxFreeMemSize() as u32 / 1024) }
}

#[derive(Clone, Default, Debug)]
pub struct Progress {
    pub missions: Vec<String>,
    pub respect: i32,
    pub unlocks: Vec<String>,
    /// s21 story21: activity levels done [hitman, chop shop] + the respect they earned (key 'act'; older saves: 0)
    pub act: [u8; 2],
    pub act_respect: i32,
}

#[derive(Clone, Default, Debug)]
pub struct Data {
    pub progress: Progress,
    pub cash: i32,
    pub pos: [f32; 3],
    pub facing: f32,
    /// (slot, magazine, reserve) of every owned slot
    pub guns: Vec<(usize, u32, u32)>,
    pub selected: Option<usize>,
    /// where it was saved ("save point", "crib", "mission tss01")
    pub at: String,
    /// creator look, PlayerLook::to_text with ';' for the line breaks
    pub look: String,
    /// stilwater-cloth.txt lines
    pub cloth: Vec<String>,
}

/// What the main menu finds on the Memory Stick.
pub enum Probe {
    None,
    Damaged,
    /// summary line for the LOAD GAME dialog
    Valid(String),
}

struct State {
    progress: Progress,
    look: String,
    loaded: Option<Data>,
    loading: bool,
    /// autosave asked (reason)
    pending: Option<String>,
    /// save points / cribs (x, z, category, s27 save27: retail y or NaN)
    points: Vec<(f32, f32, u8, f32)>,
    /// s27 save27: last step()'s mission-running flag (the glow hides during a mission)
    busy: bool,
    qa27: Qa27,
    near: bool,
    blocked: Option<&'static str>,
    msg: Option<(String, f32)>,
    qa_phase: u8,
    qa_t: u32,
}

struct Cell(UnsafeCell<Option<State>>);
// SAFETY: main thread only (game loop, front end, mission code).
unsafe impl Sync for Cell {}
static STATE: Cell = Cell(UnsafeCell::new(None));

fn st() -> &'static mut State {
    unsafe {
        (*STATE.0.get()).get_or_insert_with(|| State {
            progress: Progress::default(),
            look: String::new(),
            loaded: None,
            loading: false,
            pending: None,
            points: Vec::new(),
            busy: false,
            qa27: Qa27::default(),
            near: false,
            blocked: None,
            msg: None,
            qa_phase: 0,
            qa_t: 0,
        })
    }
}

// ------------------------------------------------------------------ text format

fn fnv(b: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &x in b {
        h ^= x as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], ";")
}

pub fn to_text(d: &Data) -> String {
    let mut s = format!("{MAGIC} {VERSION}\n");
    s.push_str("missions");
    for m in &d.progress.missions {
        s.push(' ');
        s.push_str(m);
    }
    s.push('\n');
    s.push_str(&format!("respect {}\n", d.progress.respect));
    s.push_str("unlocks");
    for u in &d.progress.unlocks {
        s.push(' ');
        s.push_str(u);
    }
    s.push('\n');
    s.push_str(&format!("act {} {} {}\n", d.progress.act[0], d.progress.act[1], d.progress.act_respect)); // s21 story21
    s.push_str(&format!("cash {}\n", d.cash));
    s.push_str(&format!("pos {:.3} {:.3} {:.3} {:.4}\n", d.pos[0], d.pos[1], d.pos[2], d.facing));
    for &(slot, mag, res) in &d.guns {
        s.push_str(&format!("gun {slot} {mag} {res}\n"));
    }
    match d.selected {
        Some(i) => s.push_str(&format!("selected {i}\n")),
        None => s.push_str("selected -\n"),
    }
    s.push_str(&format!("at {}\n", one_line(&d.at)));
    if !d.look.is_empty() {
        s.push_str(&format!("look {}\n", one_line(&d.look)));
    }
    for c in &d.cloth {
        s.push_str(&format!("cloth {}\n", one_line(c)));
    }
    let sum = fnv(s.as_bytes());
    s.push_str(&format!("end {sum:08x}\n"));
    s
}

pub fn parse(raw: &[u8]) -> Result<Data, &'static str> {
    let t = core::str::from_utf8(raw).map_err(|_| "not text")?;
    let e = t.rfind("\nend ").ok_or("no end line")?;
    let body = &t[..e + 1];
    let sum = t[e + 5..].trim();
    if u32::from_str_radix(sum, 16).ok() != Some(fnv(body.as_bytes())) {
        return Err("checksum");
    }
    let mut lines = body.lines();
    let mut head = lines.next().ok_or("empty")?.split_whitespace();
    if head.next() != Some(MAGIC) {
        return Err("not a save");
    }
    let v: u32 = head.next().and_then(|v| v.parse().ok()).ok_or("bad version")?;
    if v == 0 || v > VERSION {
        return Err("newer version");
    }
    let mut d = Data::default();
    let (mut have_cash, mut have_pos) = (false, false);
    for l in lines {
        let l = l.trim_end_matches('\r');
        let (k, rest) = l.split_once(' ').unwrap_or((l, ""));
        match k {
            "missions" => d.progress.missions = rest.split_whitespace().map(String::from).collect(),
            "unlocks" => d.progress.unlocks = rest.split_whitespace().map(String::from).collect(),
            "respect" => d.progress.respect = rest.trim().parse().map_err(|_| "bad respect")?,
            // s21 story21: activity progress
            "act" => {
                let v: Vec<i32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if v.len() != 3 || !(0..=8).contains(&v[0]) || !(0..=8).contains(&v[1]) {
                    return Err("bad act");
                }
                d.progress.act = [v[0] as u8, v[1] as u8];
                d.progress.act_respect = v[2];
            }
            "cash" => {
                d.cash = rest.trim().parse().map_err(|_| "bad cash")?;
                have_cash = true;
            }
            "pos" => {
                let v: Vec<f32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if v.len() != 4 || !v.iter().all(|x| x.is_finite() && x.abs() < 10_000.0) {
                    return Err("bad position");
                }
                d.pos = [v[0], v[1], v[2]];
                d.facing = v[3];
                have_pos = true;
            }
            "gun" => {
                let v: Vec<u32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if v.len() != 3 || v[0] >= 8 {
                    return Err("bad gun");
                }
                d.guns.push((v[0] as usize, v[1], v[2]));
            }
            "selected" => d.selected = rest.trim().parse::<usize>().ok().filter(|&s| s < 8),
            "at" => d.at = String::from(rest),
            "look" => d.look = String::from(rest),
            "cloth" => d.cloth.push(String::from(rest)),
            _ => {} // a newer minor version's key
        }
    }
    if !have_cash || !have_pos {
        return Err("no cash / position");
    }
    Ok(d)
}

// ------------------------------------------------------------------ files

fn cpath(p: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(p.len() + 1);
    v.extend_from_slice(p.as_bytes());
    v.push(0);
    v
}

pub fn write_file(path: &str, data: &[u8]) -> bool { // s35 map35: pub (qa35)
    let c = cpath(path);
    unsafe {
        let fd = sceIoOpen(c.as_ptr(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::TRUNC, 0o666);
        if fd.0 < 0 {
            return false;
        }
        let n = sceIoWrite(fd, data.as_ptr().cast(), data.len());
        sceIoClose(fd);
        n >= 0 && n as usize == data.len()
    }
}

fn remove(path: &str) -> i32 {
    let c = cpath(path);
    unsafe { sceIoRemove(c.as_ptr()) }
}

fn rename(from: &str, to: &str) -> i32 {
    let (a, b) = (cpath(from), cpath(to));
    unsafe { sceIoRename(a.as_ptr(), b.as_ptr()) }
}

/// Atomic save (see the module notes). True = the save on the stick is the new one.
fn write_save(d: &Data) -> bool {
    let t0 = unsafe { sceKernelGetSystemTimeWide() };
    let text = to_text(d);
    if !write_file(TMP, text.as_bytes()) {
        log("save: write .tmp FAILED (Memory Stick full / missing?)");
        return false;
    }
    if !crate::video::read_all(TMP).is_some_and(|r| r == text.as_bytes() && parse(&r).is_ok()) {
        log("save: .tmp read back does not match: not saved");
        return false;
    }
    // the previous good save stays as .bak (load falls back to it)
    if let Some(old) = crate::video::read_all(PATH) {
        if parse(&old).is_ok() && !write_file(BAK, &old) {
            log("save: .bak write failed (kept going)");
        }
    }
    remove(PATH);
    let r = rename(TMP, PATH);
    if r < 0 {
        log(&format!("save: rename .tmp -> save failed 0x{:08x}: direct write", r as u32));
        if !write_file(PATH, text.as_bytes()) {
            log("save: direct write FAILED");
            return false;
        }
        remove(TMP);
    }
    let ok = crate::video::read_all(PATH).is_some_and(|r| r == text.as_bytes());
    let us = unsafe { sceKernelGetSystemTimeWide() } - t0;
    let (f, l) = ram();
    log(&format!("save: wrote {} B ({}) ok {ok} in {} ms, rename {}, missions {:?}, cash {}, respect {}, pos {:?}, guns {:?}, cloth {} lines, free {f} KiB, largest {l} KiB", text.len(), d.at, us / 1000, r >= 0, d.progress.missions, d.cash, d.progress.respect, d.pos, d.guns, d.cloth.len()));
    ok
}

/// Best readable save: Ok(data, which file) / Err(true = a file exists but none is readable).
fn read_best() -> Result<(Data, &'static str), bool> {
    let mut seen = false;
    for p in [PATH, BAK, TMP] {
        let Some(raw) = crate::video::read_all(p) else { continue };
        seen = true;
        match parse(&raw) {
            Ok(d) => return Ok((d, p)),
            Err(e) => log(&format!("save: {p} unreadable: {e} ({} B)", raw.len())),
        }
    }
    Err(seen)
}

// ------------------------------------------------------------------ front end

/// Main menu: is there a save to load?
pub fn probe() -> Probe {
    crate::qa35::boot(); // s35 map35 QA
    if QA_SAVE {
        qa_boot();
    }
    match read_best() {
        Ok((d, p)) => {
            log(&format!("save: found {p}: missions {:?}, cash {}, at {}", d.progress.missions, d.cash, d.at));
            Probe::Valid(format!("Missions {}   Cash ${}   Respect {}", d.progress.missions.len(), d.cash, d.progress.respect + d.progress.act_respect)) // s21 story21: + activities
        }
        Err(true) => Probe::Damaged,
        Err(false) => Probe::None,
    }
}

/// LOAD GAME chosen: the save becomes the game to start (console.rs: creator / intro skipped).
/// False = nothing readable (the menu shows the damaged dialog).
pub fn begin_load() -> bool {
    let Ok((d, p)) = read_best() else { return false };
    // the outfit file cloth::attach reads at boot
    let cloth: String = d.cloth.iter().map(|l| format!("{l}\n")).collect();
    if cloth.is_empty() {
        remove(CLOTH);
    } else if !write_file(CLOTH, cloth.as_bytes()) {
        log("save: outfit file write failed (default outfit)");
    }
    let s = st();
    s.progress = d.progress.clone();
    s.look = d.look.clone();
    s.loading = true;
    s.pending = None;
    log(&format!("save: LOAD {p}: missions {:?}, cash {}, respect {}, unlocks {:?}, at {}, pos {:?}", d.progress.missions, d.cash, d.progress.respect, d.progress.unlocks, d.at, d.pos));
    s.loaded = Some(d);
    true
}

/// NEW GAME: empty progress, default outfit (the save file itself stays until the next save).
pub fn new_game() {
    let s = st();
    s.progress = Progress::default();
    s.look.clear();
    s.loaded = None;
    s.loading = false;
    s.pending = None;
    let r = remove(CLOTH);
    log(&format!("save: NEW GAME: progress reset, outfit file removed ({})", if r >= 0 { "was there" } else { "none" }));
}

/// Started from a save (console.rs: no creator / intro).
pub fn loading() -> bool {
    st().loading
}

/// The saved creator look text (None = not loading / none saved).
pub fn look_text() -> Option<String> {
    let s = st();
    (s.loading && !s.look.is_empty()).then(|| s.look.clone())
}

/// creator.rs: the look the game starts with (kept for the next save).
pub fn set_look(text: String) {
    st().look = one_line(&text);
}

// ------------------------------------------------------------------ game

/// hud.pak POIs: save spots + cribs (console.rs, next to comp::set_ui).
pub fn set_points(pak: Option<&crate::ui::UiPak>) {
    let s = st();
    s.points = pak
        .map(|p| {
            let ys = p.pois_y(); // s27 save27: retail y (newer hud.pak)
            p.pois().into_iter().enumerate().filter(|(_, q)| q.4 == POI_SAVE || q.4 == POI_CRIB).map(|(i, q)| (q.0, q.1, q.4, ys.get(i).copied().flatten().unwrap_or(f32::NAN))).collect()
        })
        .unwrap_or_default();
    // s27 save27: an older hud.pak has no y: the church spot gets the retail one (the roof is 7 m above it)
    for p in s.points.iter_mut().filter(|p| p.3.is_nan() && (p.0 - CHURCH_SAVE[0]).hypot(p.1 - CHURCH_SAVE[2]) < 1.0) {
        p.3 = CHURCH_SAVE[1];
    }
    log(&format!("save: {} save points, {} cribs, {} with y", s.points.iter().filter(|p| p.2 == POI_SAVE).count(), s.points.iter().filter(|p| p.2 == POI_CRIB).count(), s.points.iter().filter(|p| !p.3.is_nan()).count()));
}

/// After HudUi::set_guns: put the loaded game in (position, cash, guns). Once.
pub fn apply(world: &mut World, game: &mut Game, hud: &mut HudUi) {
    let s = st();
    let Some(d) = s.loaded.take() else { return };
    let at = Vec3::new(d.pos[0], d.pos[1], d.pos[2]);
    world.stream_height(at);
    // s27 save27: the fine (layered) collision tiles first, so place() finds the church floor and not its roof
    let mut n = 0;
    while world.stream_fine(at, true) > 0 && n < 64 {
        n += 1;
    }
    let at = crate::game::place(world, at);
    game.teleport(at, d.facing);
    game.cash = d.cash;
    game.health = 1.0;
    hud.owned = [false; 8];
    for &(slot, mag, res) in &d.guns {
        hud.owned[slot] = true;
        if let Some(g) = hud.guns[slot] {
            let max = hud.max_rounds[slot].max(g.mag);
            hud.ammo[slot] = (mag.min(g.mag), res.min(max));
        }
    }
    if !d.guns.is_empty() {
        hud.owned[7] |= crate::hud::START_OWNED[7]; // the drink slot is never lost
    } else {
        hud.owned = crate::hud::START_OWNED;
    }
    hud.selected = d.selected.filter(|&i| hud.owned[i]);
    let (f, l) = ram();
    log(&format!("save: applied: player {at:?} facing {:.2}, cash {}, owned {:?}, ammo {:?}, selected {:?}, free {f} KiB, largest {l} KiB", d.facing, game.cash, hud.owned, hud.ammo, hud.selected));
}

/// Mission done (mission code, on a win): progress + an autosave as soon as the game is free.
/// `cash` is already paid into Game::cash by the mission; `respect` adds up here.
pub fn mission_done(name: &str, cash: i32, respect: i32, unlocks: &[&str]) {
    let s = st();
    if !s.progress.missions.iter().any(|m| m == name) {
        s.progress.missions.push(String::from(name));
        s.progress.respect += respect;
    }
    for u in unlocks {
        if !s.progress.unlocks.iter().any(|x| x == u) {
            s.progress.unlocks.push(String::from(*u));
        }
    }
    s.pending = Some(format!("mission {name}"));
    log(&format!("save: mission {name} done (cash {cash}, respect {respect}, unlocks {unlocks:?}): autosave pending"));
}

/// s21 story21: an activity level won (activity.rs finish): levels done + activity respect (totals) + an autosave
/// as soon as the game is free (like mission_done; cash is already in Game::cash).
pub fn activity_done(what: &str, hit: u8, chop: u8, respect: i32) {
    let s = st();
    s.progress.act = [hit, chop];
    s.progress.act_respect = respect;
    s.pending = Some(format!("activity {what}"));
    log(&format!("save: activity {what} done (hitman {hit}, chop {chop}, activity respect {respect}): autosave pending"));
}

/// s21 story21: the activity progress of the game being played (a loaded game's; zeros on a new game).
pub fn activity() -> ([u8; 2], i32) {
    let s = st();
    (s.progress.act, s.progress.act_respect)
}

/// s35 map35 QA: mark a mission done in the running game (no autosave, no screens).
pub fn qa_done(name: &str, unlocks: &[&str]) {
    let s = st();
    s.progress.missions.push(String::from(name));
    s.progress.unlocks.extend(unlocks.iter().map(|u| String::from(*u)));
}

/// Mission already done (a loaded game; mission open() skips to Done).
pub fn done(name: &str) -> bool {
    st().progress.missions.iter().any(|m| m == name)
}

pub fn unlocked(name: &str) -> bool {
    st().progress.unlocks.iter().any(|u| u == name)
}

/// comp17 open item: retail Natural Leader ('00_city', the first tss01 unlock screen) = homie limit 1.
/// Stored + reported only: the PSP has no homie system yet.
#[allow(dead_code)]
pub fn homie_limit() -> u32 {
    if unlocked("00_city") { 1 } else { 0 }
}

fn snapshot(game: &Game, hud: &HudUi, at: &str) -> Data {
    let s = st();
    let cloth = crate::video::read_all(CLOTH)
        .map(|r| core::str::from_utf8(&r).unwrap_or("").lines().map(|l| String::from(l.trim_end_matches('\r'))).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default();
    Data {
        progress: s.progress.clone(),
        cash: game.cash,
        pos: [game.player.x, game.player.y, game.player.z],
        facing: game.facing,
        guns: (0..8).filter(|&i| hud.owned[i]).map(|i| (i, hud.ammo[i].0, hud.ammo[i].1)).collect(),
        selected: hud.selected,
        at: String::from(at),
        look: s.look.clone(),
        cloth,
    }
}

/// Every frame on foot / driving (after the store step): the autosave, the save point prompt and
/// Triangle. `busy` = a mission runs; `inside` = in a store. Returns `pressed` without Triangle
/// when it saved.
pub fn step(pressed: CtrlButtons, game: &Game, hud: &HudUi, busy: bool, inside: bool, wheel: bool, dt: f32) -> CtrlButtons {
    let s = st();
    if let Some((_, t)) = s.msg.as_mut() {
        *t -= dt;
        if *t <= 0.0 {
            s.msg = None;
        }
    }
    if s.pending.is_some() && !busy && !inside {
        let why = s.pending.take().unwrap_or_default();
        let ok = write_save(&snapshot(game, hud, &why));
        st().msg = Some((String::from(if ok { "Progress saved" } else { "Could not save the game" }), 3.0));
    }
    let s = st();
    let cribs = crib_mask(); // s35 map35
    s.busy = busy; // s27 save27
    let (px, py, pz) = (game.player.x, game.player.y, game.player.z);
    let at = |&(x, z, c, y): &(f32, f32, u8, f32)| (x - px).hypot(z - pz) < (if c == POI_CRIB { CRIB_R } else { SAVE_R }) && (y.is_nan() || (py - y).abs() < SAVE_DY) /* s27 save27: + height */ && gate_open(cribs, spot_gate(c, x, z)); // s35 map35: + unlocked
    s.near = !game.in_car && !inside && s.points.iter().any(&at);
    s.blocked = (s.near && busy).then_some("You can't save during a mission.");
    if s.near && !busy && !wheel && pressed.contains(CtrlButtons::TRIANGLE) {
        let crib = s.points.iter().any(|p| p.2 == POI_CRIB && at(p));
        let ok = write_save(&snapshot(game, hud, if crib { "crib" } else { "save point" }));
        st().msg = Some((String::from(if ok { "Game Saved" } else { "Could not save the game" }), 3.0));
        return pressed & !CtrlButtons::TRIANGLE;
    }
    pressed
}

/// The prompt action for shop.rs build_prompt ("Press [triangle] to save game."), None = none.
pub fn prompt() -> Option<&'static str> {
    let s = st();
    (s.near && s.blocked.is_none() && s.msg.is_none()).then_some("save game")
}

/// s27 save27: a glow column at every save spot (and crib once open) within MARK_R, at the retail y (older hud.pak:
/// the ground under it nearest the player's height). Green = save (GUESSED look: no retail 3D save marker found in
/// the data; mission starts are purple, activities orange). Hidden in a car's interior / store and during a mission.
pub fn cards(world: &World, game: &Game, time: f32, out: &mut Vec<crate::fxcard::ParticleCard>) {
    use crate::fxcard::ParticleCard;
    let s = st();
    if s.busy || crate::interior::inside() {
        return;
    }
    let cribs = crib_mask(); // s35 map35
    let pulse = 0.75 + 0.25 * (time * 2.5).sin();
    for &(x, z, c, y) in &s.points {
        if (x - game.player.x).hypot(z - game.player.z) > MARK_R || !gate_open(cribs, spot_gate(c, x, z)) {
            continue;
        }
        let y = if y.is_nan() { world.player_ground(x, z, game.player.y + 1.0) } else { Some(y) };
        let Some(y) = y else { continue };
        let m = Vec3::new(x, y, z);
        out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.2, size: 0.8, colour: [0.15 * pulse, 0.95 * pulse, 0.35 * pulse, 1.0], additive: true, ..ParticleCard::default() });
        out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.4, size: 0.3, colour: [0.7, 1.0, 0.75, 1.0], additive: true, ..ParticleCard::default() });
        out.push(ParticleCard { pos: m + Vec3::Y * 0.25, size: 1.5, colour: [0.1 * pulse, 0.75 * pulse, 0.3 * pulse, 1.0], additive: true, ..ParticleCard::default() });
    }
}

/// "Game Saved" / blocked text (hud font).
pub fn build(out: &mut Vec<crate::sr_ui::UiQuad>, font: Option<&crate::sr_ui::FontAtlas>) {
    let Some(f) = font else { return };
    let s = st();
    let (t, c) = match (&s.msg, s.blocked) {
        (Some((m, left)), _) => (m.as_str(), [1.0, 0.82, 0.25, left.min(0.5) * 2.0]),
        (None, Some(b)) => (b, [0.95, 0.95, 0.95, 1.0]),
        _ => return,
    };
    crate::sr_ui::text(out, f, t, 240.0, 196.0, 14.0, c, crate::sr_ui::Align::Center);
}

// ------------------------------------------------------------------ QA (STILWATER_QA_SAVE)

fn qa_log(s: &str) {
    let c = cpath(if QA_SAVE27 { QA27_LOG } else { QA_LOG });
    unsafe {
        let fd = sceIoOpen(c.as_ptr(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::APPEND, 0o666);
        if fd.0 >= 0 {
            let p = st().qa_phase;
            let line = format!("[phase {p}] {s}\n");
            sceIoWrite(fd, line.as_ptr().cast(), line.len());
            sceIoClose(fd);
        }
    }
}

pub fn qa_phase() -> u8 {
    let s = st();
    if s.qa_phase == 0 {
        s.qa_phase = match crate::video::read_all(QA_PHASE).as_deref() {
            Some(b"2") => 2,
            Some(b"3") => 3,
            Some(b"done") => 4,
            _ => 1,
        };
    }
    s.qa_phase
}

fn qa_set_phase(p: &str) {
    write_file(QA_PHASE, p.as_bytes());
    log(&format!("save18 QA: next boot = phase {p}"));
}

/// Phase 1 starts with no save on the stick.
fn qa_boot() {
    let s = st();
    if s.qa_t != 0 {
        return;
    }
    s.qa_t = 1;
    if qa_phase() == 1 {
        remove(PATH);
        remove(BAK);
        remove(TMP);
        log("save18 QA phase 1: old save files removed");
    }
}

/// Main menu pad for phases 2 / 3 (None = the normal front-end QA pad).
pub fn qa_fe(main: bool, f: u32, cursor: usize) -> Option<CtrlButtons> {
    if (crate::vk01::QA_VK01 || crate::vk02::QA_VK02 /* s21 story21 */ || QA_SAVE27 /* s27 save27 */ || crate::lc01::QA_LC01 /* s28 lc28 */ || crate::qa35::loads() /* s35 map35 */ || QA_LOAD) && main {
        // s21 story21: QA_VK01 LOADs the save on the stick (a game with tss02 done) like phase 2
        return Some(match f {
            50 if cursor == 0 => CtrlButtons::DOWN,
            60 | 90 => CtrlButtons::CROSS,
            _ => CtrlButtons::empty(),
        });
    }
    if !QA_SAVE || !main || !matches!(qa_phase(), 2 | 3) {
        return None;
    }
    Some(match f {
        50 if cursor == 0 => CtrlButtons::DOWN,
        60 => CtrlButtons::CROSS, // LOAD GAME
        90 => CtrlButtons::CROSS, // phase 2: load; phase 3: close the damaged dialog
        110 => CtrlButtons::UP,
        130 => CtrlButtons::CROSS, // phase 3: NEW GAME
        _ => CtrlButtons::empty(),
    })
}

pub fn qa_fe_shot(main: bool, f: u32) -> Option<&'static core::ffi::CStr> {
    if !QA_SAVE || !main || f != 75 {
        return None;
    }
    match qa_phase() {
        2 => Some(c"ms0:/PSP/stilwater-s18save-p2-loadask.bmp"),
        3 => Some(c"ms0:/PSP/stilwater-s18save-p3-damaged.bmp"),
        _ => None,
    }
}

/// In-game pad: phase 1 stands at the save point and presses Triangle; phases 2/3 stand still.
pub fn qa_input(frame: u32, qa_done: Option<u32>) -> Option<CtrlButtons> {
    if !QA_SAVE {
        return None;
    }
    match qa_phase() {
        1 => {
            let d = qa_done?;
            (frame >= d + 30 && frame < d + 120).then(|| if frame == d + 70 { CtrlButtons::TRIANGLE } else { CtrlButtons::empty() })
        }
        _ => (frame < 300).then_some(CtrlButtons::empty()),
    }
}

/// QA steps (teleports, checks, the damaged files) - console.rs after the shop QA step.
pub fn qa_step(frame: u32, qa_done: Option<u32>, world: &mut World, game: &mut Game, hud: &mut HudUi, player: Option<&mut crate::player::Player>, mission: Option<&crate::mission::Mission>) {
    if !QA_SAVE {
        return;
    }
    let mut player = player;
    let state = |game: &Game, hud: &HudUi, player: Option<&crate::player::Player>| {
        let (f, l) = ram();
        format!(
            "player {:?} facing {:.2} cash {} owned {:?} ammo {:?} selected {:?} tss01 {:?} tss01a {:?} progress {:?} cloth {:?} free {f} KiB largest {l} KiB",
            game.player,
            game.facing,
            game.cash,
            hud.owned,
            hud.ammo,
            hud.selected,
            mission.map(|m| m.state),
            mission.and_then(|m| m.next.as_ref().map(|n| n.phase)),
            st().progress,
            player.map(crate::cloth::stats)
        )
    };
    match qa_phase() {
        1 => {
            let Some(d) = qa_done else { return };
            if frame == d + 30 {
                // a cap from the clothing catalog + the SMG slot, then to the nearest save point
                if let Some(p) = player.as_deref_mut() {
                    if let Some(e) = crate::cloth::catalog(p).iter().find(|e| e.3.to_ascii_lowercase().contains("cap")).map(|e| e.0) {
                        crate::cloth::wear(p, e);
                    }
                }
                if hud.guns[2].is_some() {
                    hud.owned[2] = true;
                    hud.ammo[2] = (7, 21);
                    hud.selected = Some(2);
                }
                let s = st();
                let near = s.points.iter().filter(|p| p.2 == POI_SAVE).min_by(|a, b| {
                    let da = (a.0 - game.player.x).hypot(a.1 - game.player.z);
                    let db = (b.0 - game.player.x).hypot(b.1 - game.player.z);
                    da.partial_cmp(&db).unwrap_or(core::cmp::Ordering::Equal)
                });
                if let Some(&(x, z, _, _)) = near {
                    let at = Vec3::new(x + 0.6, game.player.y, z);
                    world.stream_height(at);
                    let at = crate::game::place(world, at);
                    game.teleport(at, game.facing);
                    log(&format!("save18 QA phase 1 f{frame}: at save point ({x:.1}, {z:.1}) -> {at:?}"));
                } else {
                    log("save18 QA phase 1: NO save point in hud.pak");
                }
                log(&format!("save18 QA phase 1 f{frame} before save: {}", state(game, hud, player.as_deref())));
            }
            if frame == d + 110 {
                log(&format!("save18 QA phase 1 f{frame} after save: {}", state(game, hud, player.as_deref())));
                if let Some(raw) = crate::video::read_all(PATH) {
                    log(&format!("save18 QA phase 1 save file:\n{}", core::str::from_utf8(&raw).unwrap_or("?")));
                }
                qa_set_phase("2");
            }
        }
        2 => {
            if frame == 10 || frame == 250 {
                log(&format!("save18 QA phase 2 f{frame} loaded: {}", state(game, hud, player.as_deref())));
            }
            if frame == 260 {
                // damage both files on purpose: the save cut in half, the backup with one digit changed
                if let Some(raw) = crate::video::read_all(PATH) {
                    write_file(PATH, &raw[..raw.len() / 2]);
                    let mut b = raw.clone();
                    if let Some(i) = b.iter().position(|c| c.is_ascii_digit()) {
                        b[i] = if b[i] == b'9' { b'1' } else { b[i] + 1 };
                    }
                    write_file(BAK, &b);
                    remove(TMP);
                    log("save18 QA phase 2: save cut in half, backup with a changed digit");
                }
                qa_set_phase("3");
            }
        }
        3 => {
            if frame == 10 || frame == 250 {
                log(&format!("save18 QA phase 3 f{frame} (new game after a damaged save): {}", state(game, hud, player.as_deref())));
            }
            if frame == 260 {
                qa_set_phase("done");
            }
        }
        _ => {}
    }
}

pub fn qa_shot(frame: u32, qa_done: Option<u32>) -> Option<&'static core::ffi::CStr> {
    if !QA_SAVE {
        return None;
    }
    match qa_phase() {
        1 => {
            let d = qa_done?;
            if frame == d + 60 {
                Some(c"ms0:/PSP/stilwater-s18save-p1-prompt.bmp")
            } else if frame == d + 85 {
                Some(c"ms0:/PSP/stilwater-s18save-p1-saved.bmp")
            } else {
                None
            }
        }
        2 if frame == 60 => Some(c"ms0:/PSP/stilwater-s18save-p2-loaded.bmp"),
        2 if frame == 240 => Some(c"ms0:/PSP/stilwater-s18save-p2-loaded2.bmp"),
        3 if frame == 60 => Some(c"ms0:/PSP/stilwater-s18save-p3-newgame.bmp"),
        _ => None,
    }
}

// ------------------------------------------------------------------ s27 save27 QA (STILWATER_QA_SAVE27)

#[derive(Default)]
struct Qa27 {
    phase: u8,
    leg: usize,
    arrive: Option<u32>,
    leg_t: u32,
    mshot: bool,
    shot: Option<&'static core::ffi::CStr>,
    city: Option<Vec3>,
}

fn qa27_phase() -> u8 {
    let q = &mut st().qa27;
    if q.phase == 0 {
        q.phase = match crate::video::read_all(QA27_PHASE).as_deref() {
            Some(b"2") => 2,
            Some(b"done") => 3,
            _ => 1,
        };
    }
    q.phase
}

fn qa27_teleport(world: &mut World, game: &mut Game, at: Vec3, facing: f32) -> Vec3 {
    world.stream_height(at);
    let mut n = 0;
    while world.stream_fine(at, true) > 0 && n < 64 {
        n += 1;
    }
    let p = crate::game::place(world, at);
    game.teleport(p, facing);
    p
}

/// QA pad (held, stick) + teleports; console.rs input section. None = not this build / route over.
pub fn qa27_input(frame: u32, world: &mut World, game: &mut Game) -> Option<(CtrlButtons, glam::Vec2)> {
    if !QA_SAVE27 {
        return None;
    }
    let phase = qa27_phase();
    let pos = Vec3::new(game.player.x, game.player.y, game.player.z);
    let spot = Vec3::from_array(CHURCH_SAVE);
    let none = Some((CtrlButtons::empty(), glam::Vec2::ZERO));
    let (f, l) = ram();
    if phase == 2 {
        if frame == 30 || frame == 90 {
            let flat = (pos.x - spot.x).hypot(pos.z - spot.z);
            let ok = flat < 1.5 && (pos.y - spot.y).abs() < 0.7;
            log(&format!("save27 QA phase 2 f{frame}: loaded player {pos:?} = {flat:.2} m flat / dy {:.2} from the church save spot -> {} (progress {:?}, near {}, free {f} KiB, largest {l} KiB)", pos.y - spot.y, if ok { "PASS" } else { "FAIL" }, st().progress, st().near));
        }
        if frame == 60 {
            st().qa27.shot = Some(c"ms0:/PSP/stilwater-s27save-p2-loaded.bmp");
        }
        if frame == 100 {
            write_file(QA27_PHASE, b"done");
            log("save27 QA: next boot = done");
        }
        return (frame < 400).then_some((CtrlButtons::empty(), glam::Vec2::ZERO));
    }
    if phase != 1 {
        return None;
    }
    if frame < 60 {
        return none;
    }
    if frame == 60 {
        log(&format!("save27 QA phase 1 f60: loaded {pos:?}, {} save points (church spot y {:?}), free {f} KiB, largest {l} KiB", st().points.len(), st().points.iter().find(|p| (p.0 - spot.x).hypot(p.1 - spot.z) < 1.0).map(|p| p.3)));
        let p = qa27_teleport(world, game, Vec3::new(730.0, -3.9, 72.0), 0.0);
        log(&format!("save27 QA phase 1 f60: by the church front {p:?}"));
        return none;
    }
    if frame == 70 {
        // census: the collision ground at each save spot (its retail y) + a floor map round the church front
        for &(x, z, c, y) in &st().points {
            let mut n = 0;
            while world.stream_fine(Vec3::new(x, y, z), true) > 0 && n < 64 {
                n += 1;
            }
            log(&format!("save27 census: cat {c} spot ({x:.1}, {y:.2}, {z:.1}): player_ground at y+1 {:?}, street {:?}", world.player_ground(x, z, y + 1.0), world.height(x, z)));
        }
        let mut n = 0;
        while world.stream_fine(Vec3::new(732.0, -2.0, 78.0), true) > 0 && n < 64 {
            n += 1;
        }
        log("save27 floor map x 712..751 (cols), z 60..96 (rows); ground for y -1: ' ' none, '_' < -3.5, 's' < -2.5, 'F' < -1.5, 'f' < 0, '#' higher; 'S' = the save spot");
        for zi in 60..97 {
            let mut row = String::new();
            for xi in 712..752 {
                let (x, z) = (xi as f32 + 0.5, zi as f32 + 0.5);
                if (x - spot.x).abs() <= 0.5 && (z - spot.z).abs() <= 0.5 {
                    row.push('S');
                    continue;
                }
                row.push(match world.player_ground(x, z, -1.0) {
                    None => ' ',
                    Some(h) if h < -3.5 => '_',
                    Some(h) if h < -2.5 => 's',
                    Some(h) if h < -1.5 => 'F',
                    Some(h) if h < 0.0 => 'f',
                    _ => '#',
                });
            }
            log(&format!("z{zi:3} {row}"));
        }
        return none;
    }
    if frame == 80 {
        // on the street at the foot of the church's south porch stairs, facing east (the floor map of j27301)
        let p = qa27_teleport(world, game, Vec3::new(726.0, -3.9, 69.0), -core::f32::consts::FRAC_PI_2);
        log(&format!("save27 QA phase 1 f80: street by the porch stairs {p:?}"));
        return none;
    }
    if frame < 100 {
        return none;
    }
    // up the porch stairs (z ~69; their side walls block at z >= 70.25), past the porch pillar (x 733.7-734.5, z 72-74)
    // through the door gap at x 735-738, up the corridor to the save spot (path checked offline on ground.pak: fine_sim.py)
    const LEGS: [[f32; 2]; 4] = [[733.0, 69.0], [735.8, 71.0], [735.8, 76.0], [CHURCH_SAVE[0], CHURCH_SAVE[2]]];
    let q = &mut st().qa27;
    if q.arrive.is_none() {
        let tgt = LEGS[q.leg];
        let w = glam::Vec2::new(tgt[0] - pos.x, tgt[1] - pos.z);
        let last = q.leg + 1 == LEGS.len();
        q.leg_t += 1;
        if last && w.length() < 5.0 && !q.mshot {
            q.mshot = true;
            q.shot = Some(c"ms0:/PSP/stilwater-s27save-p1-marker.bmp");
            log(&format!("save27 QA phase 1 f{frame}: marker shot from {pos:?} ({:.1} m)", w.length()));
        }
        if q.leg_t > 240 && !last {
            log(&format!("save27 QA phase 1 f{frame}: WALK FAIL leg {} stuck at {pos:?} -> teleport to its end", q.leg));
            let p = qa27_teleport(world, game, Vec3::new(tgt[0], spot.y, tgt[1]), game.facing);
            log(&format!("save27 QA phase 1 f{frame}: -> {p:?}"));
            let q = &mut st().qa27;
            q.leg += 1;
            q.leg_t = 0;
            return none;
        }
        if frame % 15 == 0 {
            log(&format!("save27 QA phase 1 f{frame}: leg {} pos {pos:?} left {:.2} near {} prompt {:?}", q.leg, w.length(), st().near, prompt()));
        }
        let q = &mut st().qa27;
        if w.length() < if last { 0.3 } else { 0.7 } {
            if last {
                q.arrive = Some(frame);
                log(&format!("save27 QA phase 1 f{frame}: AT the church save spot {pos:?}"));
                return none;
            }
            log(&format!("save27 QA phase 1 f{frame}: leg {} reached at {pos:?}", q.leg));
            q.leg += 1;
            q.leg_t = 0;
            return none;
        }
        if frame > 1200 {
            log(&format!("save27 QA phase 1 f{frame}: FAIL stuck at {pos:?} leg {}", q.leg));
            q.arrive = Some(frame);
            return none;
        }
        let w = w.normalize_or_zero();
        let d = Vec3::new(w.x, 0.0, w.y);
        let view = crate::sr1::forward(game.camera_yaw);
        let k = if last && w.length() > 0.0 { 0.55 } else { 1.0 }; // walk the last leg (no overshoot)
        return Some((CtrlButtons::empty(), glam::Vec2::new(d.dot(crate::sr1::right(view)), -d.dot(view)) * k));
    }
    let a = q.arrive.unwrap_or(frame);
    let t = frame - a;
    let mut pad = CtrlButtons::empty();
    match t {
        25 => {
            q.shot = Some(c"ms0:/PSP/stilwater-s27save-p1-prompt.bmp");
            log(&format!("save27 QA phase 1 f{frame}: at the spot: near {} prompt {:?} blocked {:?} pos {pos:?}", st().near, prompt(), st().blocked));
        }
        40 => pad = CtrlButtons::TRIANGLE,
        55 => {
            q.shot = Some(c"ms0:/PSP/stilwater-s27save-p1-saved.bmp");
            log(&format!("save27 QA phase 1 f{frame}: after Triangle: msg {:?}", st().msg.as_ref().map(|m| m.0.clone())));
        }
        70 => {
            if let Some(raw) = crate::video::read_all(PATH) {
                let t = core::str::from_utf8(&raw).unwrap_or("?");
                log(&format!("save27 QA phase 1 save file (head):\n{}", t.lines().filter(|l| !l.starts_with("look") && !l.starts_with("cloth")).collect::<Vec<_>>().join("\n")));
            } else {
                log("save27 QA phase 1: FAIL no save file");
            }
        }
        90 => {
            // another retail save spot in the city (keep them working): 4 m south of it, facing north
            // retail save spot north of the church (j27301 census: its floor is in the PSP collision at its y)
            let c = st().points.iter().find(|p| p.2 == POI_SAVE && (p.0 - 745.43).hypot(p.1 - 564.21) < 1.0).map(|p| Vec3::new(p.0, if p.3.is_nan() { 8.1 } else { p.3 }, p.1));
            st().qa27.city = c;
            if let Some(c) = c {
                let p = qa27_teleport(world, game, c - Vec3::Z * 4.0, core::f32::consts::PI);
                log(&format!("save27 QA phase 1 f{frame}: city save spot {c:?}: teleport to {p:?}"));
            } else {
                log("save27 QA phase 1: no city save spot with y (older hud.pak?)");
            }
        }
        200 => q.shot = Some(c"ms0:/PSP/stilwater-s27save-p1-city-marker.bmp"),
        210 => {
            if let Some(c) = q.city {
                let p = qa27_teleport(world, game, c + Vec3::X * 0.3, core::f32::consts::PI);
                log(&format!("save27 QA phase 1 f{frame}: onto the city save spot {p:?}"));
            }
        }
        240 => {
            q.shot = Some(c"ms0:/PSP/stilwater-s27save-p1-city-prompt.bmp");
            log(&format!("save27 QA phase 1 f{frame}: city spot: near {} prompt {:?} pos {pos:?}", st().near, prompt()));
        }
        250 => {
            write_file(QA27_PHASE, b"2");
            log("save27 QA: next boot = phase 2 (LOAD)");
        }
        _ => {}
    }
    Some((pad, glam::Vec2::ZERO)) // the rest of the run: hands off the pad
}

/// The QA shot asked for this frame (console.rs after drawing).
pub fn qa27_shot() -> Option<&'static core::ffi::CStr> {
    if !QA_SAVE27 {
        return None;
    }
    st().qa27.shot.take()
}
