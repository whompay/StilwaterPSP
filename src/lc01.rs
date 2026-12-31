// SPDX-License-Identifier: Apache-2.0
//! s28 lc28: the first Los Carnales mission, lc01 "Crack Down" (retail: opens with vk01 / wr01 once tss02 is done),
//! SCALED DOWN for the PSP (USER: playable > complete, "more full/good experience").
//!
//! Retail (research/interiors/lua/lc01.lua + lc01.cts + mission_start.cts): marker `mission_start_lc01` in the church
//! -> cutscene lc01_scene01 -> teleport to mission_start_lc01 -> waypoint lc01_l2_gps, KILL icons at lc01_l2_drug /
//! lc01_l3_drug, both labs' exterior groups (patrols + a door guard, AttackPlayerOnSight) -> 2 s -> help
//! MSN_LC01_START "Go to the Carnales' drug labs and destroy their equipment." + objective MSN_LC01_OBJECTIVE
//! "Labs Left: %s". Within 100 m of a lab (lc01_lab_<n>_half) the interior group spawns + the KILL marker on the drug
//! still; walking into the lab (lc01_lab<n>_entry) = nag MSN_LC01_ARRIVAL "Destroy the lab equipment." + the guards
//! attack; destroying the mover lc01_l<n>_equipment (DrugStillA01/A02) = lab done, objective count down, waypoint to
//! the other lab; both done -> delay(3) -> mission_end_success (cash 0, respect 0; lc01_success hands lc_barrio03 +
//! lc_factory01 to the Saints, news NEWS_LC_LABSBLOWNUP). No mission-specific fail (dying = the generic fail).
//! PSP (GUESSED / SIMPLIFIED, logged): no cutscene (RAM, like vk01); both labs' interiors are ROOFS in the PSP height
//! map (lab 2 roof 7-12 m, lab 3 roof 19 m; s24 L1 grid) -> everything happens OUTSIDE, at PSP street spots next to
//! the retail entry triggers: the 'lab equipment' is a red kill column against the lab wall (no DrugStill mesh on the
//! PSP) with STILL_HP hit points (pistol 100 / shotgun pellet 40 / punch 34 / bat 100 / rocket or car blast = all);
//! the interior thugs stand round it; patrols stand at their first nav (no patrol walking; lab 3 patrol1 + the door
//! guard are moved off the roof); both labs' groups spawn only within HALF_R (RAM); notoriety not ported.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::fxcard::ParticleCard;
use crate::game::Game;
use crate::peds::{KIND_THUG, Peds};
use crate::world::World;

/// retail sr-mission db mission("lc01", 0, 0, ...): no cash / respect
pub const REWARD: (i32, i32) = (0, 0);
/// QA build with STILWATER_QA_LC01: LOAD GAME (a save with tss02 done) -> lc01 to the end (Qa below)
pub const QA_LC01: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_LC01").is_some();
const TRIGGER_R: f32 = 1.6;
/// retail lc01_lab_<n>_half sphere radius: the interior group + the KILL marker
const HALF_R: f32 = 100.0;
/// 'entry' (retail lc01_lab<n>_entry box): the player this close to the still = inside the lab (GUESSED)
const ENTRY_R: f32 = 9.0;
/// enemies notice the player within this (retail AttackPlayerOnSight; GUESSED like vk01)
const NOTICE_R: f32 = 22.0;
/// DrugStill hit points (GUESSED: 3 pistol shots, 9 punches)
const STILL_HP: f32 = 300.0;
/// a bullet counts when its ray passes this close to the still's centre (GUESSED, the still is ~1.5 m wide)
const STILL_RAD: f32 = 0.9;
const STILL_MID: f32 = 1.0;
/// retail delay(3) before mission_end_success
const WIN_DELAY: f32 = 3.0;
const LOSE_AT: f32 = 0.1;

/// Per lab (index 0 = retail lab 'two', 1 = lab 'three'): the PSP street spot of the equipment (engine space, against
/// the lab's west wall, next to the retail entry trigger lc01_$execute lua script001 / 002), the interior thugs round
/// it, the moved exterior spots (None = the retail nav is on the street). Checked on the s24 PSP height map (L1).
const STILL: [[f32; 3]; 2] = [[449.5, -0.4, 556.0], [65.5, -4.0, 492.0]];
const INT: [[[f32; 3]; 4]; 2] = [
    [[447.0, -0.4, 551.0], [446.0, -0.4, 557.5], [448.0, -0.4, 561.0], [444.0, -0.4, 554.0]],
    [[62.0, -4.0, 487.5], [61.0, -4.0, 494.0], [63.0, -4.0, 498.0], [0.0, 0.0, 0.0]],
];
/// lab 3: patrol1 walks the roof in retail (lc01_l3_patrol1_nav1..4 y -3.85 inside, PSP roof 19 m) + guard1 at the
/// door under the roof edge -> PSP street spots west of the lab
const L3_PATROL1: [f32; 3] = [56.0, -4.0, 500.0];
const L3_GUARD1: [f32; 3] = [64.0, -4.0, 486.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// marker at mission_start_lc01 (the church)
    Ready,
    /// both labs open
    Labs,
    /// both stills destroyed, the retail delay(3)
    Won,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    Win,
    Failed,
}

#[derive(Default)]
pub struct Frame {
    pub dmg: f32,
    pub shots: u32,
    pub cars_back: bool,
    /// a still blew up here (console: fx.explosion + sound)
    pub blast: Option<Vec3>,
    pub end: Option<End>,
    pub fail_line: String,
}

struct Actor {
    look: usize,
    role: String,
    nav: String,
}

#[derive(Clone, Default)]
struct Lab {
    /// groups spawned (player came within HALF_R)
    spawned: bool,
    entered: bool,
    noticed: bool,
    hp: f32,
    done: bool,
    /// peds.list indices (exterior + interior)
    thugs: Vec<usize>,
}

pub struct Lc01 {
    navs: Vec<(String, Vec3, f32)>,
    actors: Vec<Actor>,
    strings: Vec<(String, String)>,
    txt: String,
    pub phase: Phase,
    pub t: f32,
    armed: bool,
    pub tries: u32,
    pub run_t: f32,
    pub msg: Option<(String, String, f32, bool)>,
    blip_on: bool,
    labs: [Lab; 2],
    /// the lab the waypoint points at
    target: usize,
    started_help: bool,
}

fn log(s: &str) {
    crate::frontend::log(s);
}

fn free() -> (i32, i32) {
    unsafe { (psp::sys::sceKernelTotalFreeMemSize() as i32 / 1024, psp::sys::sceKernelMaxFreeMemSize() as i32 / 1024) }
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

impl Lc01 {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("lc01.pak")?;
        let txt = String::from(core::str::from_utf8(&raw).ok()?);
        let mut navs = Vec::new();
        let mut actors = Vec::new();
        let mut strings = Vec::new();
        for l in txt.lines() {
            if let Some(kv) = l.strip_prefix("string ") {
                if let Some((k, v)) = kv.split_once('=') {
                    strings.push((String::from(k), String::from(v)));
                }
                continue;
            }
            let t: Vec<&str> = l.split_whitespace().collect();
            match t.first().copied() {
                Some("nav") if t.len() >= 6 => {
                    let f = |i: usize| t[i].parse::<f32>().unwrap_or(0.0);
                    navs.push((String::from(t[1]), Vec3::new(f(2), f(3), f(4)), f(5)));
                }
                Some("actor") if t.len() >= 5 => actors.push(Actor { look: t[2].parse().unwrap_or(0), role: String::from(t[3]), nav: String::from(t[4]) }),
                _ => {}
            }
        }
        let m = Self { navs, actors, strings, txt, phase: Phase::Ready, t: 0.0, armed: false, tries: 0, run_t: 0.0, msg: None, blip_on: false, labs: [Lab::default(), Lab::default()], target: 0, started_help: false };
        if m.nav("mission_start_lc01").is_none() {
            log("lc01: lc01.pak has no mission_start_lc01 - no lc01");
            return None;
        }
        log(&format!("lc01: ready, {} navs, {} actors, {} strings", m.navs.len(), m.actors.len(), m.strings.len()));
        Some(m)
    }

    fn nav(&self, name: &str) -> Option<(Vec3, f32)> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (n.1, n.2))
    }

    /// retail string (tags stripped by psp-pack), else the built-in copy of the retail text
    fn s(&self, key: &str) -> String {
        if let Some((_, v)) = self.strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            return v.clone();
        }
        String::from(match key {
            "MSN_LC01_DISPLAY_NAME" => "Crack Down",
            "MSN_LC01_START" => "Go to the Carnales' drug labs and destroy their equipment.",
            "MSN_LC01_ARRIVAL" => "Destroy the lab equipment.",
            "MSN_LC01_DESTROYED" => "Lab equipment destroyed successfully.",
            "MSN_LC01_OBJECTIVE" => "Labs Left: %s",
            "MISSION_FAILURE_DIED_TEXT" => "You died.",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn left(&self) -> usize {
        self.labs.iter().filter(|l| !l.done).count()
    }

    /// retail objective_text("lc01_objective", 2 - count, 2): "Labs Left: N"
    fn objective_line(&self) -> String {
        self.s("MSN_LC01_OBJECTIVE").replace("%s", &format!("{}", self.left()))
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.phase == Phase::Ready).then(|| self.nav("mission_start_lc01").map(|n| n.0)).flatten()
    }

    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Ready | Phase::Done)
    }

    /// Kill columns: the equipment of every spawned lab not destroyed yet (retail INGAME_EFFECT_KILL on lc01_l<n>_drug).
    pub fn cards(&self, time: f32, peds: Option<&Peds>, out: &mut Vec<ParticleCard>) {
        if self.phase != Phase::Labs {
            return;
        }
        for (k, l) in self.labs.iter().enumerate() {
            if !l.spawned || l.done {
                continue;
            }
            let m = v3(STILL[k]);
            let pulse = 0.75 + 0.25 * (time * 4.0).sin();
            let hurt = 1.0 - l.hp / STILL_HP;
            let c = [1.0 * pulse, (0.15 + 0.3 * hurt) * pulse, 0.08 * pulse, 1.0];
            out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.2, size: 1.1, colour: c, additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * STILL_MID, size: 1.5, colour: [0.8 * pulse, 0.12 * pulse, 0.05 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * 2.6, size: 0.18, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
        }
        if let Some(pd) = peds {
            for l in self.labs.iter() {
                for &e in &l.thugs {
                    if !pd.is_dead(e) && !pd.idle_thug(e) {
                        if let Some(p) = pd.pos_of(e) {
                            out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                        }
                    }
                }
            }
        }
    }

    fn gps(&self, k: usize) -> Vec3 {
        let n = if k == 0 { "lc01_l2_gps" } else { "lc01_l3_gps" };
        self.nav(n).map_or(v3(STILL[k]), |n| n.0)
    }

    /// The player's bullet (eye, dir, wall distance t): true = it hit a still (damage applied).
    pub fn hit_ray(&mut self, eye: Vec3, dir: Vec3, t: f32, dmg: f32) -> bool {
        if self.phase != Phase::Labs {
            return false;
        }
        for k in 0..2 {
            let l = &self.labs[k];
            if !l.spawned || l.done {
                continue;
            }
            let c = v3(STILL[k]) + Vec3::Y * STILL_MID;
            let along = (c - eye).dot(dir);
            if along < 0.0 || along > t + 1.5 {
                continue;
            }
            if (eye + dir * along).distance(c) < STILL_RAD {
                self.damage(k, dmg, "bullet");
                return true;
            }
        }
        false
    }

    /// Fists / bat: the player at `at` facing `fwd` (unit, flat), reach `range` m.
    pub fn hit_melee(&mut self, at: Vec3, fwd: Vec3, range: f32, dmg: f32) -> bool {
        if self.phase != Phase::Labs {
            return false;
        }
        for k in 0..2 {
            let l = &self.labs[k];
            if !l.spawned || l.done {
                continue;
            }
            let d = v3(STILL[k]) - at;
            let fl = Vec3::new(d.x, 0.0, d.z);
            if fl.length() < range + 0.6 && fl.normalize_or(fwd).dot(fwd) > 0.3 && d.y.abs() < 2.0 {
                self.damage(k, dmg, "melee");
                return true;
            }
        }
        false
    }

    /// A rocket / car explosion at `at`: a still within 4.5 m is destroyed.
    pub fn hit_blast(&mut self, at: Vec3) {
        if self.phase != Phase::Labs {
            return;
        }
        for k in 0..2 {
            if self.labs[k].spawned && !self.labs[k].done && v3(STILL[k]).distance(at) < 4.5 {
                self.damage(k, STILL_HP, "blast");
            }
        }
    }

    fn damage(&mut self, k: usize, dmg: f32, how: &str) {
        let l = &mut self.labs[k];
        l.hp -= dmg;
        // the guards hear it (retail: the mover takes damage = combat)
        l.noticed = l.noticed || l.spawned;
        log(&format!("lc01: lab {} equipment hit ({how} {dmg:.0}), hp {:.0}", k + 2, l.hp.max(0.0)));
    }

    /// Once per frame after tss02 is done (on foot AND in a car; not in a store menu / pause).
    pub fn frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars_out: bool, dt: f32) -> Frame {
        let mut out = Frame::default();
        let inside = crate::interior::inside() || crate::interior::busy();
        match self.phase {
            Phase::Done => return out,
            Phase::Ready => {
                if !self.blip_on {
                    self.blip_on = true;
                }
                let Some(m) = self.marker() else { return out };
                if inside {
                    return out;
                }
                let d = flat(game.player, m);
                if d > 3.0 {
                    self.armed = true;
                }
                if self.armed && !game.in_car && d < TRIGGER_R && (game.player.y - m.y).abs() < 2.0 {
                    log(&format!("lc01: start (marker), try {}", self.tries + 1));
                    if self.start(world, peds, game) {
                        out.cars_back = cars_out;
                    }
                }
                return out;
            }
            _ => {}
        }
        self.run_t += dt;
        self.t += dt;
        if inside {
            return out;
        }
        if !self.started_help && self.t > 2.0 {
            // retail delay(2) -> mission_help_table("lc01_start") + objective_text
            self.started_help = true;
            let (h, o) = (self.s("MSN_LC01_START"), self.objective_line());
            log(&format!("lc01: help MSN_LC01_START '{h}', objective '{o}'"));
            self.say(&h, &o, 7.0, false);
        }
        if self.phase == Phase::Labs {
            for k in 0..2 {
                // retail lc01_lab_<n>_half: within 100 m the groups + the KILL marker (PSP: exterior too, RAM)
                if !self.labs[k].spawned && !self.labs[k].done && flat(game.player, v3(STILL[k])) < HALF_R {
                    self.spawn_lab(world, peds, k);
                }
                let l = &self.labs[k];
                if !l.spawned || l.done {
                    continue;
                }
                let d = flat(game.player, v3(STILL[k]));
                if !l.entered && d < ENTRY_R && !game.in_car {
                    self.labs[k].entered = true;
                    self.labs[k].noticed = true;
                    let a = self.s("MSN_LC01_ARRIVAL");
                    log(&format!("lc01: lab {} entered after {:.1} s: '{a}'", k + 2, self.run_t));
                    let o = self.objective_line();
                    self.say(&a, &o, 7.0, false);
                }
                let l = &self.labs[k];
                if !l.noticed {
                    let near = l.thugs.iter().any(|&e| !peds.is_dead(e) && peds.pos_of(e).is_some_and(|p| flat(p, game.player) < NOTICE_R && (p.y - game.player.y).abs() < 4.0));
                    let hit = l.thugs.iter().any(|&e| !peds.idle_thug(e) && !peds.is_dead(e)) || l.thugs.iter().any(|&e| peds.is_dead(e));
                    if near || hit {
                        self.labs[k].noticed = true;
                    }
                }
                if self.labs[k].noticed && self.labs[k].thugs.iter().any(|&e| peds.idle_thug(e)) {
                    for &e in &self.labs[k].thugs {
                        peds.activate(e);
                    }
                    log(&format!("lc01: lab {} guards attack, free {} KiB, largest {} KiB", k + 2, free().0, free().1));
                }
                if self.labs[k].hp <= 0.0 {
                    self.labs[k].done = true;
                    out.blast = Some(v3(STILL[k]) + Vec3::Y * STILL_MID);
                    let left = self.left();
                    let (h, o) = (self.s("MSN_LC01_DESTROYED"), self.objective_line());
                    log(&format!("lc01: lab {} equipment DESTROYED after {:.1} s, labs left {left}, free {} KiB, largest {} KiB", k + 2, self.run_t, free().0, free().1));
                    self.say(&h, &o, 7.0, false);
                    if left == 0 {
                        self.phase = Phase::Won;
                        self.t = 0.0;
                    } else {
                        self.target = 1 - k;
                    }
                }
            }
        }
        // the fight
        let fighting = self.labs.iter().flat_map(|l| l.thugs.iter()).any(|&e| !peds.is_dead(e) && !peds.idle_thug(e));
        if fighting {
            let shots0 = peds.shots;
            let dmg = if game.in_car { 0.0 } else { peds.fight(world, game.player, dt) };
            out.shots += peds.shots - shots0;
            if dmg > 0.0 {
                game.health = (game.health - dmg).max(0.0);
                out.dmg += dmg;
            }
        }
        if game.health < LOSE_AT {
            let line = self.s("MISSION_FAILURE_DIED_TEXT");
            return self.end(peds, game, End::Failed, &line, out);
        }
        if self.phase == Phase::Won && self.t >= WIN_DELAY {
            return self.end(peds, game, End::Win, "", out);
        }
        // radar: the waypoint (retail mission_waypoint_add lc01_l<n>_gps) + KILL icons on the labs not done + attackers
        let way = if self.phase == Phase::Labs {
            let k = self.target;
            if self.labs[k].spawned { Some(v3(STILL[k])) } else { Some(self.gps(k)) }
        } else {
            None
        };
        crate::hud::set_mission_blip(way.map(|p| (p.x, p.z)));
        let mut b = [(0.0f32, 0.0f32); 8];
        let mut n = 0;
        for k in 0..2 {
            if self.phase == Phase::Labs && !self.labs[k].done && k != self.target {
                b[n] = (STILL[k][0], STILL[k][2]);
                n += 1;
            }
        }
        for l in self.labs.iter() {
            for &e in &l.thugs {
                if n < 8 && !peds.is_dead(e) && !peds.idle_thug(e) {
                    if let Some(p) = peds.pos_of(e) {
                        b[n] = (p.x, p.z);
                        n += 1;
                    }
                }
            }
        }
        crate::hud::set_target_blips(&b[..n]);
        out
    }

    fn start(&mut self, world: &World, peds: &mut Peds, game: &mut Game) -> bool {
        self.tries += 1;
        let (f0, l0) = free();
        log(&format!("lc01: start try {}, free {f0} KiB, largest {l0} KiB, ped looks {} (mission {})", self.tries, peds.looks(), peds.mission));
        crate::hud::set_mission_blip(None);
        let mut txt = self.txt.clone();
        txt.push_str("\nranged 1\n");
        if !peds.mission_begin(&txt) {
            log("lc01: no lc01 looks (lc01_<n>.pak) - abort, street looks back");
            peds.street_reload();
            self.tries -= 1;
            self.armed = false;
            self.blip_on = false;
            return false;
        }
        let (f1, l1) = free();
        log(&format!("lc01: looks loaded ({} looks), free {f1} KiB, largest {l1} KiB", peds.looks()));
        log("lc01: cutscene lc01_scene01 skipped (not built for the PSP: RAM)");
        self.labs = [Lab { hp: STILL_HP, ..Lab::default() }, Lab { hp: STILL_HP, ..Lab::default() }];
        self.target = 0;
        self.run_t = 0.0;
        self.started_help = false;
        // retail teleport("#PLAYER#", "mission_start_lc01") after the cutscene (PSP: lc01_post_cut_warp in front of
        // the church, the retail start nav is inside it)
        if let Some((p, yaw)) = self.nav("lc01_post_cut_warp") {
            let at = crate::game::place(world, p);
            let mut f = yaw + core::f32::consts::PI;
            if f > core::f32::consts::PI {
                f -= core::f32::consts::TAU;
            }
            game.teleport(at, f);
        }
        game.health = 1.0;
        self.phase = Phase::Labs;
        self.t = 0.0;
        let name = self.s("MSN_LC01_DISPLAY_NAME");
        self.say(&name, "", 2.5, false);
        crate::hud::set_static_pois(false);
        true
    }

    fn spawn_lab(&mut self, world: &World, peds: &mut Peds, k: usize) {
        let (ext, int) = if k == 0 { ("ext2", "int2") } else { ("ext3", "int3") };
        let still = v3(STILL[k]);
        let mut spots: Vec<(Vec3, usize)> = Vec::new();
        for a in self.actors.iter().filter(|a| a.role == ext) {
            let p = if a.nav.ends_with("l3_patrol1_nav1") {
                v3(L3_PATROL1)
            } else if a.nav.ends_with("l3_guard1") {
                v3(L3_GUARD1)
            } else {
                match self.nav(&a.nav) {
                    Some(n) => n.0,
                    None => continue,
                }
            };
            spots.push((p, a.look));
        }
        let mut i = 0;
        for a in self.actors.iter().filter(|a| a.role == int) {
            if i < 4 && INT[k][i][0] != 0.0 {
                spots.push((v3(INT[k][i]), a.look));
            }
            i += 1;
        }
        for (p, look) in spots {
            let at = crate::game::place(world, p);
            let to = still - at;
            peds.mission_spawn(world, at, to.x.atan2(to.z) + core::f32::consts::PI, look, KIND_THUG);
            self.labs[k].thugs.push(peds.list.len() - 1);
        }
        self.labs[k].spawned = true;
        self.labs[k].hp = STILL_HP;
        log(&format!("lc01: lab {} groups spawned ({} Carnales), equipment at {still:?}, free {} KiB, largest {} KiB", k + 2, self.labs[k].thugs.len(), free().0, free().1));
    }

    fn end(&mut self, peds: &mut Peds, game: &mut Game, e: End, line: &str, mut out: Frame) -> Frame {
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        crate::hud::set_mission_blip(None);
        peds.mission_drop();
        for l in self.labs.iter_mut() {
            l.thugs.clear();
        }
        out.end = Some(e);
        out.fail_line = String::from(line);
        let (f, l) = free();
        match e {
            End::Win => {
                self.phase = Phase::Done;
                game.cash += REWARD.0;
                log(&format!("lc01: COMPLETE after {:.1} s, cash {}, free {f} KiB, largest {l} KiB", self.run_t, game.cash));
            }
            End::Failed => {
                self.phase = Phase::Ready;
                self.armed = false;
                self.blip_on = false;
                game.health = 1.0;
                self.say("MISSION FAILED!", line, 5.0, true);
                log(&format!("lc01: FAILED ('{line}') try {}, free {f} KiB, largest {l} KiB", self.tries));
            }
        }
        out
    }

    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        self.nav(name).map(|n| n.0)
    }

    pub fn qa_still(&self, k: usize) -> (Vec3, f32, bool, bool) {
        (v3(STILL[k]), self.labs[k].hp, self.labs[k].spawned, self.labs[k].done)
    }

    pub fn qa_targets(&self, peds: &Peds) -> Vec<Vec3> {
        self.labs.iter().flat_map(|l| l.thugs.iter()).filter(|&&e| !peds.is_dead(e)).filter_map(|&e| peds.pos_of(e)).collect()
    }

    pub fn qa_target_lab(&self) -> usize {
        self.target
    }
}

// ------------------------------------------------------------------------------------------------
// s28 lc28 QA (STILWATER_QA_LC01; the run LOADs a save with tss02 done, frontend via save::qa_fe):
// onto the marker -> walk (teleport hops) to the waypoint lab -> shoot the guards from 4 m (tss02 QA pattern) -> stand
// 5 m from the equipment, aim + fire until destroyed -> the other lab the same -> 3 s -> complete.
// + STILWATER_QA_LC01LOSE: the first try the QA bot lets the guards kill him (fail screen 'You died.'), then retry.
// Shots stilwater-qa-lc_NN.bmp.

use psp::sys::CtrlButtons;

const QA_LOSE: bool = QA_LC01 && option_env!("STILWATER_QA_LC01LOSE").is_some();

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    pub shot: Option<&'static core::ffi::CStr>,
    pub done: bool,
    lost_once: bool,
    /// the lab whose equipment the bot is on (stages 3 / 6)
    lab: usize,
}

fn face(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z) // sr1 facing: forward = (-sin, 0, -cos)
}

impl Qa {
    fn next(&mut self, s: u8) {
        self.stage = s;
        self.timer = 0;
    }

    /// Pad + teleports for this frame; None = not driving (the other routes go on).
    pub fn step(&mut self, frame: u32, t: &Lc01, peds: &Peds, game: &mut Game, world: &mut World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done || !QA_LC01 {
            return None;
        }
        let mut b = CtrlButtons::empty();
        let st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("lc QA f{frame}: stage {} phase {:?} t {:.1} player {:?} in car {} health {:.2} lab2 {:?} lab3 {:?} targets {} free {f} KiB largest {l} KiB", self.stage, t.phase, t.t, game.player, game.in_car, game.health, t.qa_still(0), t.qa_still(1), t.qa_targets(peds).len()));
        }
        let losing = QA_LOSE && !self.lost_once;
        if t.running() && game.health < 0.3 && !losing {
            log(&format!("lc QA f{frame}: health {:.2} -> 1.0 (QA)", game.health));
            game.health = 1.0;
        }
        let walk_to = |game: &mut Game, world: &mut World, p: Vec3| {
            world.stream_height(p);
            let at = crate::game::place(world, p);
            game.teleport(at, game.facing);
        };
        // 4 m from the nearest Carnale, aim + fire (vk01 QA pattern)
        let fight = |tm: u32, b: &mut CtrlButtons, game: &mut Game, world: &mut World, v: Vec3| {
            if tm % 90 == 40 || flat(v, game.player) > 12.0 && tm % 30 == 0 {
                let (sn, cs) = ((tm / 90) as f32 * core::f32::consts::FRAC_PI_2 + 0.4).sin_cos();
                world.stream_height(v);
                let at = v + Vec3::new(cs, 0.0, sn) * 4.0;
                let y = world.player_ground(at.x, at.z, v.y + 0.5).unwrap_or(v.y);
                game.teleport(Vec3::new(at.x, y, at.z), face(v - at));
            }
            let d = v - game.player;
            if Vec3::new(d.x, 0.0, d.z).length() > 0.5 {
                game.facing = face(d);
                game.camera_yaw = game.facing;
            }
            *b = CtrlButtons::LTRIGGER;
            if tm % 90 > 45 && tm % 4 < 2 {
                *b |= CtrlButtons::TRIANGLE;
            }
        };
        match self.stage {
            // loaded game: onto the marker
            0 => {
                if t.phase != Phase::Ready {
                    self.next(1);
                } else if let Some(m) = t.qa_nav("mission_start_lc01") {
                    if game.in_car && tm % 30 == 10 {
                        b = CtrlButtons::TRIANGLE;
                    }
                    if !game.in_car && tm == 150 {
                        walk_to(game, world, m + Vec3::new(-4.0, 0.0, 0.0));
                        let d = m - game.player;
                        game.facing = face(d);
                        game.camera_yaw = game.facing;
                        self.shot = Some(if self.lost_once { c"ms0:/PSP/stilwater-qa-lc_11.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_01.bmp" });
                        log(&format!("lc QA f{frame}: 4 m from the lc01 marker, player {:?} (marker {m:?})", game.player));
                    }
                    if !game.in_car && tm >= 240 && tm % 120 == 0 {
                        walk_to(game, world, m);
                        log(&format!("lc QA f{frame}: on the lc01 marker {:?}", game.player));
                    }
                    if tm > 1800 {
                        log(&format!("lc QA f{frame}: FAIL lc01 did not start"));
                        self.done = true;
                    }
                }
            }
            // started: the objective text, then to the target lab's gps / still (30 m hops)
            1 | 4 => {
                if tm == 90 {
                    self.shot = Some(if self.stage == 1 { c"ms0:/PSP/stilwater-qa-lc_02.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_07.bmp" });
                }
                let k = t.qa_target_lab();
                let (still, _, _, _) = t.qa_still(k);
                if tm > 120 && tm % 20 == 0 {
                    let d = still - game.player;
                    let dist = flat(still, game.player);
                    if dist > 40.0 {
                        let step = Vec3::new(d.x, 0.0, d.z).normalize() * 30.0;
                        walk_to(game, world, game.player + step);
                    } else {
                        // 25 m out on the street side (west) of the lab
                        walk_to(game, world, still + Vec3::new(-25.0, 0.0, 0.0));
                        game.facing = face(still - game.player);
                        game.camera_yaw = game.facing;
                        log(&format!("lc QA f{frame}: near lab {} ({:?})", k + 2, game.player));
                        self.next(self.stage + 1);
                    }
                }
                if tm > 6000 {
                    log(&format!("lc QA f{frame}: FAIL could not reach lab {}", k + 2));
                    self.done = true;
                }
            }
            // at a lab: a shot of it, then clear the Carnales (or let them win on the QA_LOSE first try)
            2 | 5 => {
                if tm == 30 {
                    self.shot = Some(if self.stage == 2 { c"ms0:/PSP/stilwater-qa-lc_03.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_08.bmp" });
                }
                if t.phase == Phase::Ready {
                    log(&format!("lc QA f{frame}: mission failed (lose try {losing})"));
                    self.lost_once = true;
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-lc_10.bmp");
                    self.next(0);
                } else if losing {
                    // stand at the still, do nothing
                    if tm > 60 && tm % 60 == 0 {
                        let k = t.qa_target_lab();
                        walk_to(game, world, t.qa_still(k).0 + Vec3::new(-3.0, 0.0, 0.0));
                    }
                } else if tm > 60 {
                    let pl = game.player;
                    let near = t.qa_targets(peds).into_iter().min_by(|a, c| flat(*a, pl).total_cmp(&flat(*c, pl)));
                    match near {
                        Some(v) => fight(tm, &mut b, game, world, v),
                        None => {
                            if tm % 30 == 0 {
                                log(&format!("lc QA f{frame}: lab Carnales down"));
                                self.next(self.stage + 1);
                            }
                        }
                    }
                    if tm == 400 {
                        self.shot = Some(if self.stage == 2 { c"ms0:/PSP/stilwater-qa-lc_04.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_09.bmp" });
                    }
                }
                if tm > 9000 {
                    log(&format!("lc QA f{frame}: FAIL lab fight"));
                    self.done = true;
                }
            }
            // the equipment: shot from 5 m (pistol; the fists path = console hit_melee, not driven by the bot)
            3 | 6 => {
                if tm == 1 {
                    let k = t.qa_target_lab();
                    self.lab = if t.qa_still(k).3 { 1 - k } else { k };
                }
                let k = self.lab;
                let (still, hp, _, done) = t.qa_still(k);
                let first = self.stage == 3;
                if tm == 10 {
                    walk_to(game, world, still + Vec3::new(-5.0, 0.0, 0.5));
                    game.facing = face(still - game.player);
                    game.camera_yaw = game.facing;
                    log(&format!("lc QA f{frame}: at lab {} equipment, hp {hp:.0}, player {:?}", k + 2, game.player));
                }
                if tm == 40 {
                    self.shot = Some(if first { c"ms0:/PSP/stilwater-qa-lc_05.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_12.bmp" });
                }
                if tm > 50 && !done {
                    game.facing = face(still - game.player);
                    game.camera_yaw = game.facing;
                    b = CtrlButtons::LTRIGGER;
                    if tm % 20 < 2 {
                        b |= CtrlButtons::TRIANGLE;
                    }
                }
                if done && tm % 10 == 0 {
                    self.shot = Some(if first { c"ms0:/PSP/stilwater-qa-lc_06.bmp" } else { c"ms0:/PSP/stilwater-qa-lc_13.bmp" });
                    log(&format!("lc QA f{frame}: lab {} equipment destroyed", k + 2));
                    self.next(if first { 4 } else { 7 });
                }
                if tm > 3000 {
                    log(&format!("lc QA f{frame}: FAIL equipment {} not destroyed (hp {hp:.0})", k + 2));
                    self.done = true;
                }
            }
            // the retail delay(3) -> complete
            _ => {
                if t.phase == Phase::Done {
                    log(&format!("lc QA f{frame}: lc01 COMPLETE"));
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-lc_14.bmp");
                    self.done = true;
                }
                if tm > 1200 {
                    log(&format!("lc QA f{frame}: FAIL no win after both labs"));
                    self.done = true;
                }
            }
        }
        Some((b, st))
    }
}
