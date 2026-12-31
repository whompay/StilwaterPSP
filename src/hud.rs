// SPDX-License-Identifier: Apache-2.0
//! The retail SR1 HUD on the PSP: the desktop `sr-ui` layout (radar with the
//! painted map, health / sprint cluster, weapon disc, cash) fed from the PSP
//! game, plus the hold-to-open weapon radial (desktop combat.rs wheel20 rules:
//! opens after 0.18 s, the stick picks one of 8 slots clockwise from 12 o'clock,
//! releasing equips).

use alloc::{borrow::ToOwned, string::String, vec::Vec};
use glam::Vec2;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::sr_ui::{Hud, HudState, UiQuad, WselSlot};
use crate::ui::UiPak;
use crate::sr_ui::{RadarBlip, Sprite};
use core::cell::UnsafeCell;

// ---------------------------------------------------------------- s8 (cine8): map / radar icons
// Static icons come from hud.pak (psp-pack hud.rs POI table: retail .cts store triggers, save
// spots, cribs.xtbl, mission_start.cts); the mission code sets the mission start / objective /
// enemy blips through the functions below. Drawn on the radar (sr-ui RadarBlip, desktop hud18)
// and on the pause map (menu.rs). Engine space (x mirrored, like game.player).

pub const POI_STORE: u8 = 0;
pub const POI_SAVE: u8 = 1;
pub const POI_CRIB: u8 = 2;
pub const POI_MISSION: u8 = 3;
/// Desktop hud.rs POI_RANGE_M / POI_SCALE, radar_pois.rs START_RANGE_M.
const POI_RANGE_M: f32 = 300.0;
const POI_SCALE: f32 = 0.8;
const START_RANGE_M: f32 = 450.0;
/// Most enemy blips kept (miss8: max 3 thugs at a time on the PSP).
const MAX_TARGETS: usize = 8;

struct Poi {
    x: f32,
    z: f32,
    sprite: Sprite,
    cat: u8,
    name: String,
    /// s35 map35: save::spot_gate of a save point / crib (which story step opens it)
    gate: u8,
}

struct Blips {
    pois: Vec<Poi>,
    pois_on: bool,
    /// None = never set: show the tss01 start (the first mission) until the mission code says otherwise.
    mission: Option<Option<(f32, f32)>>,
    objective: Option<(f32, f32)>,
    targets: Vec<(f32, f32)>,
    /// s18 act18: activity start icons (retail map_start_hitman / map_start_chopshop cells of hud_sheet_03)
    acts: Vec<(f32, f32, Sprite)>,
    /// s27 map27: story-derived map state (refresh_story_blips, every frame from console.rs); None = never
    /// refreshed (no mission.txt): the old single mission slot with its tss01 fallback.
    story: Option<Story>,
}

/// s27 map27: what the story state says the map shows (Mission::story_starts / story_running, save crib unlock).
struct Story {
    /// every available mission start (retail map_start_mission_<gang> icon at mission_start_<name>)
    starts: Vec<(&'static str, f32, f32, Sprite)>,
    /// a story mission or an activity runs: only its waypoint / targets (retail hides starts, stores, saves)
    running: bool,
    /// a STORY mission runs (its mission slot = waypoint is shown; an activity alone does not show it)
    story_run: bool,
    /// s35 map35: which cribs are unlocked (save::crib_mask, the same rule as saving there)
    cribs: u8,
}

struct Store(UnsafeCell<Option<Blips>>);
// SAFETY: the PSP game loop is single-threaded (only the main thread touches the HUD).
unsafe impl Sync for Store {}
static BLIPS: Store = Store(UnsafeCell::new(None));

fn blips() -> &'static mut Blips {
    unsafe { (*BLIPS.0.get()).get_or_insert_with(|| Blips { pois: Vec::new(), pois_on: true, mission: None, objective: None, targets: Vec::new(), acts: Vec::new(), story: None /* s27 map27 */ }) }
}

fn sheet3(x: u16, y: u16) -> Sprite {
    let (w, h) = crate::sr_ui::MAP_ICONS.iter().find(|(_, px)| px[0] == x && px[1] == y).map_or((38, 38), |(_, px)| (px[2], px[3]));
    Sprite { texture: "hud_sheet_03.tga", px: [x, y, w, h], atlas: [512, 512] }
}

/// Load the static icons from hud.pak (HudUi::new does this).
fn load_pois(pak: &UiPak) {
    let b = blips();
    b.pois = pak.pois().into_iter().map(|(x, z, cx, cy, cat, name)| Poi { x, z, sprite: sheet3(cx, cy), cat, name, gate: crate::save::spot_gate(cat, x, z) /* s35 map35 */ }).collect();
}

/// Mission start marker (retail `map_start_mission_*` icon, pinned to the radar ring); None = hidden.
pub fn set_mission_blip(pos: Option<(f32, f32)>) {
    blips().mission = Some(pos);
}
/// Objective / destination dot (retail map_other_waypoint, tinted); None = hidden.
pub fn set_objective_blip(pos: Option<(f32, f32)>) {
    blips().objective = pos;
}
/// Enemy blips (retail map_act_kill, red); empty = none. Keeps the first 8.
pub fn set_target_blips(pos: &[(f32, f32)]) {
    let b = blips();
    b.targets.clear();
    b.targets.extend(pos.iter().take(MAX_TARGETS).copied());
}
/// s18 act18: activity start icons (x, z, hud_sheet_03 cell x, y); empty = none.
pub fn set_activity_pois(list: &[(f32, f32, u16, u16)]) {
    let b = blips();
    b.acts.clear();
    b.acts.extend(list.iter().map(|&(x, z, cx, cy)| (x, z, sheet3(cx, cy))));
}
/// Stores / save points on or off (e.g. while a mission runs).
pub fn set_static_pois(on: bool) {
    blips().pois_on = on;
}
/// s27 map27: the ONE refresh of the mission-start / crib / store icons, derived from story state. console.rs calls
/// it every frame (cheap compare; the list is rebuilt only when it changes, logged): covers mission win, fail/retry,
/// LOAD GAME, NEW GAME, activities starting / ending. `starts` = (mission name, engine x, z) of every available start.
pub fn refresh_story_blips(starts: &[(&'static str, f32, f32)], story_run: bool, act_run: bool, cribs: u8) -> bool {
    let running = story_run || act_run;
    let b = blips();
    let first = b.story.is_none();
    let st = b.story.get_or_insert_with(|| Story { starts: Vec::with_capacity(8), running: false, story_run: false, cribs: 0 });
    let same = st.starts.len() == starts.len() && st.starts.iter().zip(starts).all(|(a, n)| a.0 == n.0 && a.1 == n.1 && a.2 == n.2);
    if same && st.running == running && st.story_run == story_run && st.cribs == cribs && !first {
        return false;
    }
    if !same {
        st.starts.clear();
        for &(name, x, z) in starts {
            // retail icon per gang (hud.pak POI of the same mission, else by the name prefix like psp-pack mission_icon)
            let sp = b.pois.iter().find(|p| p.cat == POI_MISSION && p.name.eq_ignore_ascii_case(name)).map(|p| p.sprite.clone()).unwrap_or_else(|| {
                if name.starts_with("vk") {
                    sheet3(149, 197)
                } else if name.starts_with("lc") {
                    sheet3(149, 149)
                } else if name.starts_with("wr") {
                    sheet3(149, 245)
                } else {
                    crate::sr_ui::sprites::BLIP_MISSION_3SS
                }
            });
            st.starts.push((name, x, z, sp));
        }
    }
    st.running = running;
    st.story_run = story_run;
    st.cribs = cribs;
    let names: Vec<&str> = st.starts.iter().map(|s| s.0).collect();
    crate::frontend::log(&alloc::format!("map27: story blips: starts {names:?}, running {running} (story {story_run}, activity {act_run}), cribs {cribs:#06b}, activity starts {}", b.acts.len())); // s35 map35: + activity starts, crib bits
    true
}

/// s27 map27 QA: what the pause map shows now (current_blips(None)) per kind, for the QA log.
pub fn qa_blip_summary() -> String {
    let v = current_blips(None);
    let cell = |b: &RadarBlip, x: u16, y: u16| b.sprite.texture == "hud_sheet_03.tga" && b.sprite.px[0] == x && b.sprite.px[1] == y;
    let (mut st, mut crib, mut save, mut m3, mut mvk, mut other) = (0, 0, 0, 0, 0, 0);
    let (mut mlc, mut act) = (0, 0); // s35 map35
    for b in &v {
        if cell(b, 341, 197) {
            crib += 1;
        } else if cell(b, 293, 437) {
            save += 1;
        } else if cell(b, 149, 101) {
            m3 += 1;
        } else if cell(b, 149, 197) {
            mvk += 1;
        } else if cell(b, 149, 149) {
            mlc += 1; // s35 map35
        } else if cell(b, 101, 245) || cell(b, 101, 5) {
            act += 1; // s35 map35: Hitman / Chop Shop starts
        } else if b.sprite.texture == "hud_sheet_03.tga" && b.sprite.px[0] < 100 {
            st += 1;
        } else {
            other += 1;
        }
    }
    let starts: Vec<(&str, i32, i32)> = blips().story.as_ref().map(|s| s.starts.iter().map(|q| (q.0, q.1 as i32, q.2 as i32)).collect()).unwrap_or_default();
    alloc::format!("{} blips: stores {st} saves {save} cribs {crib} 3ss-start {m3} vk-start {mvk} lc-start {mlc} activities {act} other {other}; story starts {starts:?} running {:?}", v.len(), blips().story.as_ref().map(|s| (s.running, s.cribs)))
}

/// Retail `mission_start_<name>` navpoint (mission_start.cts, engine x/z) from hud.pak.
pub fn mission_start(name: &str) -> Option<(f32, f32)> {
    blips().pois.iter().find(|p| p.cat == POI_MISSION && p.name.eq_ignore_ascii_case(name)).map(|p| (p.x, p.z))
}

/// Objective tint (desktop front25: retail cyan GPS dot; GUESSED value).
const OBJECTIVE_TINT: [f32; 4] = [0.35, 0.85, 1.0, 1.0];

/// This frame's icons (later = on top): stores / save points, mission start, objective, enemies.
/// `near` = only icons within their radar range of `player` (the radar); None = all (pause map).
pub fn current_blips(player: Option<[f32; 2]>) -> Vec<RadarBlip> {
    let mut out = Vec::new();
    current_blips_into(&mut out, player);
    out
}

/// s16 act16: current_blips into a reused Vec (the HUD calls this every frame).
pub fn current_blips_into(out: &mut Vec<RadarBlip>, player: Option<[f32; 2]>) {
    let b = blips();
    out.clear();
    let near = |x: f32, z: f32, r: f32| player.is_none_or(|p| (x - p[0]).hypot(z - p[1]) <= r);
    // s27 map27: with story state (refresh_story_blips) everything below is derived from it; else the old flags
    let (statics, cribs, idle) = match b.story.as_ref() {
        Some(st) => (!st.running, if st.running { 0 } else { st.cribs }, !st.running),
        None => (b.pois_on, 0, true),
    };
    if statics {
        for p in &b.pois {
            // retail map30 gates: stores + save points always, each crib once its own mission unlocked it (s35 map35),
            // mission starts through the story list below.
            let show = p.cat == POI_STORE || ((p.cat == POI_SAVE || p.cat == POI_CRIB) && crate::save::gate_open(cribs, p.gate));
            if show && near(p.x, p.z, POI_RANGE_M) {
                out.push(RadarBlip { x: p.x, z: p.z, sprite: p.sprite.clone(), scale: POI_SCALE, range: POI_RANGE_M, clamp: false, colour: [1.0; 4] });
            }
        }
    }
    // s18 act18: activity starts (like the mission start: shown within START_RANGE_M, pinned to the ring)
    // s27 map27: hidden while a story mission / activity runs (retail)
    for (x, z, sp) in b.acts.iter().filter(|_| idle) {
        if near(*x, *z, START_RANGE_M) {
            out.push(RadarBlip { x: *x, z: *z, sprite: sp.clone(), scale: POI_SCALE, range: START_RANGE_M, clamp: true, colour: [1.0; 4] });
        }
    }
    if let Some(st) = b.story.as_ref() {
        // s27 map27: idle = every available start; running = the mission slot is that mission's waypoint
        if !st.running {
            for (_, x, z, sp) in &st.starts {
                if near(*x, *z, START_RANGE_M) {
                    out.push(RadarBlip { x: *x, z: *z, sprite: sp.clone(), scale: POI_SCALE, range: START_RANGE_M, clamp: true, colour: [1.0; 4] });
                }
            }
        } else if let Some(Some((x, z))) = b.mission.filter(|_| st.story_run) {
            out.push(RadarBlip { x, z, sprite: crate::sr_ui::sprites::BLIP_MISSION_3SS, scale: POI_SCALE, range: START_RANGE_M, clamp: true, colour: [1.0; 4] });
        }
    } else {
        let mission = match b.mission {
            Some(m) => m.map(|m| (m, None)),
            None => b.pois.iter().find(|p| p.cat == POI_MISSION && p.name == "tss01").map(|p| ((p.x, p.z), Some(p.sprite.clone()))),
        };
        if let Some(((x, z), sp)) = mission {
            let sprite = sp.unwrap_or(crate::sr_ui::sprites::BLIP_MISSION_3SS);
            out.push(RadarBlip { x, z, sprite, scale: POI_SCALE, range: START_RANGE_M, clamp: true, colour: [1.0; 4] });
        }
    }
    // s27 map27: objective / enemy blips only while something runs (no stale waypoint after a mission / activity)
    if let Some((x, z)) = b.objective.filter(|_| !idle || b.story.is_none()) {
        out.push(RadarBlip { x, z, sprite: crate::sr_ui::sprites::BLIP_WAYPOINT, scale: 0.56, range: 1.0e6, clamp: true, colour: OBJECTIVE_TINT });
    }
    for &(x, z) in b.targets.iter().filter(|_| !idle || b.story.is_none()) {
        out.push(RadarBlip { x, z, sprite: crate::sr_ui::sprites::BLIP_KILL, scale: 0.8, range: 1.0e6, clamp: true, colour: [1.0; 4] });
    }
}

/// PSP: HUD drawn 1.25x the retail 1:1-at-720p size (480x272 screen held close; GUESSED, tuned by eye).
pub const HUD_SCALE: f32 = 1.25;
pub const WIDTH: u32 = 480;
pub const HEIGHT: u32 = 272;

/// wheel20 (desktop combat.rs): hold time before the radial opens.
const WHEEL_OPEN_S: f32 = 0.18;
/// Stick deflection before a slot highlights (desktop WHEEL_DEAD / WHEEL_DIR_MAX = 30 / 90).
const WHEEL_DEAD: f32 = 0.33;

/// The desktop arsenal slot order (arsenal.rs SLOTS) and a sandbox loadout (the PSP
/// build has no shops / pickups yet, so every slot starts filled; NOT retail).
pub const SLOTS: [(&str, Option<&str>); 8] = [
    ("Melee", Some("baseball_bat")),
    ("Pistol", Some("glock")),
    ("SMG", Some("tec9")),
    ("Shotgun", Some("pump_action_shotgun")),
    ("Rifle", Some("ak47")),
    ("Thrown", Some("molotov")),
    ("Special", Some("rpg_launcher")),
    ("Drink", Some("40oz")),
];

#[derive(Default)]
struct Wheel {
    held: bool,
    held_t: f32,
    open: bool,
    highlight: Option<usize>,
}

/// Sandbox gun table (GUESSED numbers, not weapons.xtbl): magazine, starting reserve,
/// seconds between shots, automatic, pellets per shot, spread (radians), reload seconds.
#[derive(Clone, Copy)]
pub struct Gun {
    pub mag: u32,
    pub reserve: u32,
    pub rate: f32,
    pub auto: bool,
    pub pellets: u32,
    pub spread: f32,
    pub reload: f32,
    /// RPG: one big flash at the impact.
    pub rocket: bool,
    /// player.pak weapon index (mesh + retail clips).
    pub weapon: Option<usize>,
}

pub fn gun(slot: usize) -> Option<Gun> {
    let g = |mag, reserve, rate, auto, pellets, spread, reload, rocket| Some(Gun { mag, reserve, rate, auto, pellets, spread, reload, rocket, weapon: None });
    match slot {
        1 => g(12, 60, 0.18, false, 1, 0.01, 1.1, false),  // pistol
        2 => g(30, 120, 0.08, true, 1, 0.04, 1.4, false),  // SMG
        3 => g(6, 30, 0.8, false, 6, 0.09, 1.8, false),    // shotgun
        4 => g(30, 120, 0.11, true, 1, 0.02, 1.6, false),  // rifle
        6 => g(1, 6, 1.2, false, 1, 0.0, 2.0, true),       // RPG
        _ => None,
    }
}

pub struct HudUi {
    pub hud: Hud,
    /// (magazine, reserve) per slot.
    pub ammo: [(u32, u32); 8],
    cooldown: f32,
    reloading: f32,
    /// Per slot: the retail gun (player.pak weapons) or the sandbox fallback.
    pub guns: [Option<Gun>; 8],
    /// Set by `fire_step` on the frame a reload starts.
    pub reload_started: bool,
    pub state: HudState,
    wheel: Wheel,
    /// Equipped slot (None = fists).
    pub selected: Option<usize>,
    cash_t: f32,
    pub visible: bool,
    /// s12 shop12: slots the player owns (Friendly Fire sells the rest); max rounds per slot.
    pub owned: [bool; 8],
    pub max_rounds: [u32; 8],
}

/// s12 shop12: new-game loadout (was: every slot filled, sandbox). Pistol (the QA route equips it)
/// + the drink; bat, SMG, shotgun, rifle, RPG are bought at Friendly Fire (shop.rs).
pub const START_OWNED: [bool; 8] = [false, true, false, false, false, false, false, true];

impl HudUi {
    pub fn new(pak: Option<&UiPak>) -> Self {
        let mut hud = Hud::new();
        hud.config.show_debug = false;
        if let Some(p) = pak {
            load_pois(p);
            for t in &p.textures {
                hud.add_texture(&t.name);
            }
            hud.font_big = p.font("px_hdg.vf3_xbox2");
            hud.font_big_outline = p.font("px_hdgoutline.vf3_xbox2");
        }
        let ammo = core::array::from_fn(|i| gun(i).map_or((0, 0), |g| (g.mag, g.reserve)));
        Self { hud, ammo, cooldown: 0.0, reloading: 0.0, guns: core::array::from_fn(gun), reload_started: false, state: HudState::default(), wheel: Wheel::default(), selected: None, cash_t: 0.0, visible: true, owned: START_OWNED, max_rounds: core::array::from_fn(|i| gun(i).map_or(0, |g| g.mag + g.reserve)) }
    }

    /// s35 homie35: the follower portraits left of the health ring; the strings / list change only when the party does.
    pub fn set_party(&mut self, p: &crate::homie35::Party) {
        let s = &mut self.state;
        let same = s.followers.len() == p.n && s.follower_max == p.max && s.followers.iter().zip(&p.list).all(|(f, h)| f.head == h.0);
        if !same {
            crate::frontend::log(&alloc::format!("homie35: HUD faces {:?}, circles {}", p.list[..p.n].iter().map(|h| h.0).collect::<Vec<_>>(), p.max));
            s.followers.clear();
            s.followers.extend(p.list[..p.n].iter().map(|h| crate::sr_ui::FollowerSlot { head: String::from(h.0), health: h.1, down: None }));
            s.follower_max = p.max;
            crate::homie35::shown(p.max);
        }
        for (f, h) in s.followers.iter_mut().zip(&p.list) {
            f.health = h.1;
        }
    }

    /// True while R holds the radial: the nub steers the wheel, not the player.
    pub fn wheel_held(&self) -> bool {
        self.wheel.held
    }
    pub fn wheel_open(&self) -> bool {
        self.wheel.open
    }

    /// Advance the radial (real time). `held` = R, `stick` = nub (-1..1, y down).
    pub fn wheel_step(&mut self, held: bool, stick: Vec2, dt: f32) {
        let w = &mut self.wheel;
        if held {
            w.held = true;
            w.held_t += dt;
            if !w.open && w.held_t >= WHEEL_OPEN_S {
                w.open = true;
                w.highlight = None;
            }
            if w.open && stick.length() >= WHEEL_DEAD {
                let ang = stick.x.atan2(-stick.y).to_degrees().rem_euclid(360.0);
                w.highlight = Some(((ang / 45.0).round() as usize) % 8);
            }
            return;
        }
        if !w.held {
            return;
        }
        let (was_open, hl) = (w.open, w.highlight);
        *w = Wheel::default();
        if let (true, Some(i)) = (was_open, hl) {
            self.selected = if SLOTS[i].1.is_some() && self.owned[i] { Some(i) } else { None }; // s12 shop12: owned only
        }
    }

    fn slots(&self) -> Vec<WselSlot> {
        SLOTS
            .iter()
            .enumerate()
            .map(|(i, (label, weapon))| WselSlot {
                category: (*label).to_owned(),
                weapon: weapon.filter(|_| self.owned[i]).map(|w| w.to_owned()).or_else(|| (i == 0).then(|| "fist".to_owned())), // s12 shop12
                ammo: self.guns[i].filter(|_| self.owned[i]).map(|_| self.ammo[i]),
                selected: self.selected == Some(i) || (i == 0 && self.selected.is_none()),
                highlight: self.wheel.open && self.wheel.highlight == Some(i),
            })
            .collect()
    }

    /// The equipped gun, if any.
    pub fn gun(&self) -> Option<Gun> {
        self.selected.filter(|&i| self.owned[i]).and_then(|i| self.guns[i]) // s12 shop12
    }

    /// Use the retail guns: `defs[slot]` = (player.pak weapon index, magazine, max rounds,
    /// refire s, pellets, cone degrees, automatic, reload clip seconds, rocket).
    pub fn set_guns(&mut self, defs: [Option<(usize, u32, u32, f32, u32, f32, bool, f32, bool)>; 8]) {
        for (i, d) in defs.iter().enumerate() {
            if let Some((w, mag, max, refire, pellets, cone, auto, reload, rocket)) = *d {
                let mag = mag.max(1);
                let g = Gun { mag, reserve: max.saturating_sub(mag).min(mag * 6), rate: refire.max(0.05), auto, pellets: pellets.max(1), spread: cone.to_radians() * 0.5 + 0.004, reload: reload.max(0.3), rocket, weapon: Some(w) };
                self.guns[i] = Some(g);
                self.ammo[i] = (g.mag, g.reserve);
                self.max_rounds[i] = max.max(mag); // s12 shop12
            }
        }
    }

    pub fn reloading(&self) -> bool {
        self.reloading > 0.0
    }

    /// Trigger (Triangle) and reload (Circle); returns the gun when it fires this frame.
    pub fn fire_step(&mut self, held: bool, pressed: bool, reload: bool, dt: f32) -> Option<Gun> {
        self.cooldown = (self.cooldown - dt).max(0.0);
        self.reload_started = false;
        let i = self.selected?;
        let g = self.guns[i]?;
        if self.reloading > 0.0 {
            self.reloading -= dt;
            if self.reloading <= 0.0 {
                let (m, r) = &mut self.ammo[i];
                let take = (g.mag - *m).min(*r);
                *m += take;
                *r -= take;
                self.reloading = 0.0;
            }
            return None;
        }
        let (m, r) = self.ammo[i];
        if (reload && m < g.mag && r > 0) || (m == 0 && r > 0 && (held || pressed)) {
            self.reloading = g.reload;
            self.reload_started = true;
            return None;
        }
        let want = if g.auto { held } else { pressed };
        if !want || self.cooldown > 0.0 || m == 0 {
            return None;
        }
        self.ammo[i].0 -= 1;
        self.cooldown = g.rate;
        Some(g)
    }

    pub fn weapon(&self) -> Option<&'static str> {
        self.selected.and_then(|i| SLOTS[i].1)
    }

    /// Lay out this frame's HUD (screen pixels).
    pub fn build(&mut self, game: &Game, radar_rotates: bool, dt: f32, out: &mut Vec<UiQuad>) {
        if !self.visible {
            return;
        }
        self.cash_t += dt;
        let wsel = if self.wheel.open { self.slots() } else { Vec::new() };
        let s = &mut self.state;
        s.position = game.player.to_array();
        s.yaw_deg = game.camera_yaw.to_degrees();
        s.health = game.health.clamp(0.0, 1.0); // s8 miss8: mission damage
        s.sprint = game.stamina;
        // s8 miss8: mission reward; the cash pops up again when it changes
        if s.cash != game.cash as _ {
            self.cash_t = 0.0;
        }
        s.cash = game.cash as _;
        // retail: the cash shows for ~4 s after it changes (and at the start), then fades
        s.cash_alpha = (1.0 - (self.cash_t - 4.0) / 0.5).clamp(0.0, 1.0);
        // s16 act16: weapon / ammo text / blips rewritten in place (no new String / Vec per frame)
        let weapon = self.selected.and_then(|i| SLOTS[i].1);
        if s.weapon.as_deref() != weapon {
            s.weapon = weapon.map(String::from);
        }
        s.ammo_text.clear();
        match self.selected.filter(|&i| self.guns[i].is_some()) {
            Some(_) if self.reloading > 0.0 => s.ammo_text.push_str("RELOAD"),
            Some(i) => {
                use core::fmt::Write as _;
                let _ = write!(s.ammo_text, "{}/{}", self.ammo[i].0, self.ammo[i].1);
            }
            None => s.ammo_text.push_str("x1"),
        }
        s.wsel = wsel;
        current_blips_into(&mut s.blips, Some([game.player.x, game.player.z]));
        s.wsel_alpha = if self.wheel.open { 1.0 } else { 0.0 };
        self.hud.config.map_rotates = radar_rotates;
        self.hud.build_into(out, &self.state, WIDTH, HEIGHT);
    }
}
