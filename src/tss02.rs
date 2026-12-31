// SPDX-License-Identifier: Apache-2.0
//! s18 miss18: the third story mission, tss02 "Reclamation" (retail order tss01 -> tss01a -> tss02),
//! SCALED DOWN for the PSP (USER: playable > complete).
//!
//! Retail (research/interiors/lua/tss02.lua + tss02.cts + mission_global.lua tss02_init): marker
//! `mission_start_tss02` at the church (retail: unlocked by Julius's call once the Saints have enough respect +
//! the Saints Row stronghold); start -> "Wait for Troy and Julius." (both walk out of the church, join the party,
//! undismissable, 5000 HP) -> "Take Troy and Julius with you to the docks." (trigger tss02_enter_docks) ->
//! the three-gang turf war at the docks: "Kill the three gang lieutenants." (tss02_wrleader2 / tss02_lcleader /
//! tss02_vkleader, kill markers) -> police 2.5 stars: cop car tss02_cop_car chases at once, tss02_cop_car2 10 s
//! later ("Get into a 4-door car." if needed, "Lose the cops!"; a cop is lost > 150 m away / dead / wrecked)
//! -> 5 s -> "Drop Julius and Troy off at the church." (trigger tss02_pickup) -> cutscene tss_main_story_intro
//! -> mission_end_success (no cash / respect: mission_add 0, 0; tss02a_success unlocks the activities).
//! Fails: Troy / Julius dead or dismissed (abandoned), the player killed.
//! PSP: no respect / stronghold / phone: tss02 is open right after tss01a ("Go pick up Julius and Troy at the
//! church."); 3 lieutenants + their 2 nearest men each (9 of the retail 30; the gangs do not fight each other,
//! they all go for the player when he comes within NOTICE_R); no notoriety system: the two cop cars are
//! scripted (retail car_4dr_police01 model, tss02_cop.pak; they steer at the player, shoot when he is on foot
//! near them) and are lost > 150 m away or after LOSE_AFTER s more than 90 m away (GUESSED stand-in for the
//! notoriety cool-down) or after GIVE_UP s; Troy + Julius can't die, ride in the player's car (hidden), shoot
//! the gangs (GUESSED rate); no voice lines. Data: tss02.pak (text) + tss02_<n>.pak looks + tss02_cop_0.pak.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::peds::{KIND_ALLY, KIND_THUG, Peds};
use crate::world::World;

/// retail mission_add("tss02", ..., 0, 0, ...): no cash / respect
pub const REWARD: (i32, i32) = (0, 0);
const TRIGGER_R: f32 = 1.6;
/// retail delay(0.5) + delay(6.5) + party_add: the two join after this (s)
const JOIN_AT: f32 = 7.0;
/// docks trigger (retail box 5 x 5.5 m; GUESSED a bit wider for a car), drop-off (box 5 x 5.5 m + car)
const DOCKS_R: f32 = 7.0;
const DROP_R: f32 = 5.0;
/// a gang comes for the player within this distance (GUESSED; retail AttackPlayerOnSight)
const NOTICE_R: f32 = 30.0;
const RIDE_R: f32 = 12.0;
const ABANDON: f32 = 120.0;
const CATCH_UP: f32 = 35.0;
/// allies' shots (GUESSED): every RATE s each, range, chance, damage (thug health 160)
const ALLY_RATE: f32 = 1.3;
const ALLY_RANGE: f32 = 18.0;
const ALLY_HIT: f32 = 0.45;
const ALLY_DMG: f32 = 45.0;
const LOSE_AT: f32 = 0.1;
/// cops: lost beyond LOST_R (retail 150 m), or after LOSE_AFTER s beyond FAR_R (GUESSED), all after GIVE_UP s
const LOST_R: f32 = 150.0;
const FAR_R: f32 = 90.0;
const LOSE_AFTER: f32 = 10.0;
const GIVE_UP: f32 = 90.0;
/// retail delay(10) before tss02_cop_car2
const COP2_AT: f32 = 10.0;
/// retail vehicle_degrade_control(2, 2, 2): weaker cops (GUESSED as a throttle cap)
const COP_THROTTLE: f32 = 0.8;
/// cops' shots at the player on foot (GUESSED): range, every s, chance, damage
const COP_RANGE: f32 = 22.0;
const COP_RATE: f32 = 1.2;
const COP_HIT: f32 = 0.35;
const COP_DMG: f32 = 0.04;
/// police car paint (GUESSED: the model's own black / white texture under a white tint)
const COP_PAINT: [f32; 3] = [0.92, 0.92, 0.92];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// marker at mission_start_tss02 (the church)
    Ready,
    /// "Wait for Troy and Julius."
    Wait,
    /// "Take Troy and Julius with you to the docks."
    Docks,
    /// "Kill the three gang lieutenants."
    Kill,
    /// "Lose the cops!"
    Cops,
    /// "Drop Julius and Troy off at the church."
    DropOff,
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
    pub end: Option<End>,
    /// retail failure reason (MISSION FAILED screen help text)
    pub fail_line: String,
}

struct Actor {
    name: String,
    look: usize,
    /// 0 troy, 1 julius, 2 leader, 3 thug
    role: u8,
    group: u8,
    nav: String,
}

#[derive(Clone, Copy, Default)]
struct Cop {
    /// Cars chase id (1 / 2); 0 = not spawned yet
    id: u8,
    gone: bool,
    far_t: f32,
    stuck_t: f32,
    reverse_t: f32,
    shoot_cool: f32,
}

pub struct Tss02 {
    txt: String,
    navs: Vec<(String, Vec3, f32)>,
    actors: Vec<Actor>,
    strings: Vec<(String, String)>,
    car_file: Option<String>,
    pub phase: Phase,
    pub t: f32,
    armed: bool,
    pub tries: u32,
    /// peds.list indices: Troy, Julius, the gang (actor order without the two)
    allies: [Option<usize>; 2],
    gang: Vec<(usize, u8, bool)>,
    in_car: [bool; 2],
    ally_cool: [f32; 2],
    noticed: [bool; 4],
    cops: [Cop; 2],
    cop_model: Option<usize>,
    pub msg: Option<(String, String, f32, bool)>,
    pub kills: u32,
    said: bool,
    blip_on: bool,
    pub run_t: f32,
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

/// s18 miss18: list index of cop car `id` (Car.chase, cars.rs)
fn chase_index(cs: &crate::cars::Cars, id: u8) -> Option<usize> {
    (id != 0).then(|| cs.list.iter().position(|c| c.chase == id)).flatten()
}

fn remove_chase(cs: &mut crate::cars::Cars, id: u8) {
    if id != 0 {
        cs.list.retain(|c| c.chase != id || c.driven);
    }
}

fn wrap(a: f32) -> f32 {
    let mut a = a % core::f32::consts::TAU;
    if a > core::f32::consts::PI {
        a -= core::f32::consts::TAU;
    } else if a < -core::f32::consts::PI {
        a += core::f32::consts::TAU;
    }
    a
}

impl Tss02 {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("tss02.pak")?;
        let txt = String::from(core::str::from_utf8(&raw).ok()?);
        let mut navs = Vec::new();
        let mut actors = Vec::new();
        let mut strings = Vec::new();
        let mut car_file = None;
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
                Some("actor") if t.len() >= 6 => actors.push(Actor {
                    name: String::from(t[1]),
                    look: t[2].parse().unwrap_or(0),
                    role: match t[3] {
                        "troy" => 0,
                        "julius" => 1,
                        "leader" => 2,
                        _ => 3,
                    },
                    group: t[4].parse().unwrap_or(0),
                    nav: String::from(t[5]),
                }),
                Some("car") if t.len() >= 2 => car_file = Some(String::from(t[1])),
                _ => {}
            }
        }
        let m = Self {
            txt,
            navs,
            actors,
            strings,
            car_file,
            phase: Phase::Ready,
            t: 0.0,
            armed: false,
            tries: 0,
            allies: [None; 2],
            gang: Vec::new(),
            in_car: [false; 2],
            ally_cool: [0.0, 0.6],
            noticed: [false; 4],
            cops: [Cop::default(); 2],
            cop_model: None,
            msg: None,
            kills: 0,
            said: false,
            blip_on: false,
            run_t: 0.0,
        };
        if m.nav("mission_start_tss02").is_none() || m.nav("tss02_$execute_lua_script000").is_none() {
            log("tss02: tss02.pak has no mission_start_tss02 / docks trigger nav - no tss02");
            return None;
        }
        log(&format!("tss02: ready, {} navs, {} actors, {} strings, cop car {:?}", m.navs.len(), m.actors.len(), m.strings.len(), m.car_file));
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
            "MSN_TSS02_DISPLAY_NAME" => "Reclamation",
            "MSN_TSS02_PICK_UP" => "Go pick up Julius and Troy at the church.",
            "MSN_TSS02_WAIT" => "Wait for Troy and Julius.",
            "MSN_TSS02_GOTO_DOCKS" => "Take Troy and Julius with you to the docks.",
            "MSN_TSS02_KILL" => "Kill the three gang lieutenants.",
            "MSN_TSS02_FIND_CAR" => "Get into a 4-door car.",
            "MSN_TSS02_LOSE_TAIL" => "Lose the cops!",
            "MSN_TSS02_DROP_OFF" => "Drop Julius and Troy off at the church.",
            "MSN_TSS02_ABANDON_TROY" => "Troy was abandoned.",
            "MSN_TSS02_ABANDON_JULIUS" => "Julius was abandoned",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn objective(&mut self, key: &str) {
        let t = self.s(key);
        log(&format!("tss02: objective {key} '{t}'"));
        self.say(&t, "", 7.0, false); // retail mission_help_table Duration 7.0
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.phase == Phase::Ready).then(|| self.nav("mission_start_tss02").map(|n| n.0)).flatten()
    }

    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Ready | Phase::Done)
    }

    fn leaders(&self) -> impl Iterator<Item = usize> + '_ {
        self.gang.iter().filter(|g| g.2).map(|g| g.0)
    }

    /// Living lieutenants (retail INGAME_EFFECT_KILL markers + MINIMAP_ICON_KILL).
    pub fn kill_markers<'a>(&'a self, peds: &'a Peds) -> impl Iterator<Item = Vec3> + 'a {
        self.leaders().filter(move |&i| self.phase == Phase::Kill && !peds.is_dead(i)).filter_map(move |i| peds.pos_of(i))
    }

    fn blip(&self) -> Option<(f32, f32)> {
        let n = match self.phase {
            Phase::Ready | Phase::Wait => "mission_start_tss02",
            Phase::Docks => "tss02_$execute_lua_script000",
            Phase::DropOff => "tss02_$n_start",
            _ => return None,
        };
        self.nav(n).map(|(p, _)| (p.x, p.z))
    }

    fn set_blip(&mut self) {
        crate::hud::set_mission_blip(self.blip());
    }

    /// Once per frame after tss01a is done (on foot AND in a car; not in a store menu / pause).
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_out: bool, dt: f32) -> Frame {
        let mut out = Frame::default();
        let inside = crate::interior::inside() || crate::interior::busy();
        match self.phase {
            Phase::Done => return out,
            Phase::Ready => {
                if !self.blip_on {
                    self.blip_on = true;
                    self.set_blip();
                    if self.tries == 0 {
                        // retail tss02_cellphone: Julius calls, waypoint to the church (PSP: no phone, the line only)
                        self.objective("MSN_TSS02_PICK_UP");
                    }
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
                    log(&format!("tss02: start (marker), try {}", self.tries + 1));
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
        // Troy + Julius: ride in the player's car, else follow on foot (side by side)
        let side = crate::sr1::right(crate::sr1::forward(game.facing));
        for k in 0..2 {
            let Some(ai) = self.allies[k] else { continue };
            if self.phase == Phase::Wait {
                continue;
            }
            if game.in_car && !self.in_car[k] && peds.pos_of(ai).is_some_and(|p| flat(p, game.player) < RIDE_R) {
                self.in_car[k] = true;
                if k == 0 { peds.hidden = Some(ai) } else { peds.hidden2 = Some(ai) }
                log(&format!("tss02: {} gets in the car", ["Troy", "Julius"][k]));
            } else if !game.in_car && self.in_car[k] {
                self.in_car[k] = false;
                if k == 0 { peds.hidden = None } else { peds.hidden2 = None }
                let at = crate::homie35::beside_car(k, game.player, game.facing); // s35 homie35 (was: Troy in the middle of the car)
                peds.put(ai, world, at, game.facing);
            }
            if self.in_car[k] {
                peds.put(ai, world, game.player, game.facing);
            } else {
                let target = game.player + side * if k == 0 { 0.9 } else { -0.9 };
                if peds.pos_of(ai).is_some_and(|p| flat(p, game.player) > CATCH_UP) {
                    let back = crate::sr1::forward(game.facing) * -3.0 + side * if k == 0 { 1.0 } else { -1.0 };
                    peds.put(ai, world, game.player + back, game.facing);
                    log(&format!("tss02: {} caught up (was > {CATCH_UP} m behind)", ["Troy", "Julius"][k]));
                }
                peds.follow_player(ai, world, target, dt);
                if peds.pos_of(ai).is_some_and(|p| flat(p, game.player) > ABANDON) {
                    let line = self.s(if k == 0 { "MSN_TSS02_ABANDON_TROY" } else { "MSN_TSS02_ABANDON_JULIUS" });
                    return self.end(peds, cars.as_deref_mut(), game, End::Failed, &line, out);
                }
            }
        }
        // the gang fight goes on while any of them attacks (also during the chase: retail release_to_world)
        let fighting = self.gang.iter().any(|g| !peds.is_dead(g.0) && !peds.idle_thug(g.0));
        if matches!(self.phase, Phase::Kill | Phase::Cops | Phase::DropOff) && fighting {
            let shots0 = peds.shots;
            let dmg = if game.in_car { 0.0 } else { peds.fight(world, game.player, dt) };
            out.shots += peds.shots - shots0;
            if dmg > 0.0 {
                game.health = (game.health - dmg).max(0.0);
                out.dmg += dmg;
            }
            // allies shoot the nearest attacking gang member
            for k in 0..2 {
                self.ally_cool[k] -= dt;
                let (Some(ai), false) = (self.allies[k], self.in_car[k]) else { continue };
                if self.ally_cool[k] > 0.0 {
                    continue;
                }
                self.ally_cool[k] = ALLY_RATE;
                let Some(ap) = peds.pos_of(ai) else { continue };
                let target = self.gang.iter().map(|g| g.0).filter(|&v| !peds.is_dead(v) && !peds.idle_thug(v)).filter_map(|v| peds.pos_of(v).map(|p| (v, flat(p, ap)))).filter(|(_, d)| *d < ALLY_RANGE).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((v, _)) = target {
                    out.shots += 1;
                    let r = ((self.run_t * 7919.0 + k as f32 * 31.0) as u32 % 100) as f32 / 100.0;
                    if r < ALLY_HIT && peds.hurt(v, ALLY_DMG, ap) {
                        log(&format!("tss02: {} shot a gang member (ped {v})", ["Troy", "Julius"][k]));
                    }
                }
            }
        }
        if game.health < LOSE_AT && self.phase != Phase::Wait {
            let line = String::from("You died."); // retail MISSION_FAILURE_DIED_TEXT
            return self.end(peds, cars.as_deref_mut(), game, End::Failed, &line, out);
        }
        match self.phase {
            Phase::Wait => {
                // retail: Julius + Troy walk to tss02_julius_dest / tss02_troy_dest, join after 7 s
                for (k, dest) in ["tss02_troy_dest", "tss02_julius_dest"].iter().enumerate() {
                    if let (Some(ai), Some((d, _))) = (self.allies[k], self.nav(dest)) {
                        peds.follow_player(ai, world, d, dt);
                    }
                }
                if self.t >= JOIN_AT {
                    for k in 0..2 {
                        if let Some(ai) = self.allies[k] {
                            if peds.pos_of(ai).is_some_and(|p| flat(p, game.player) > 6.0) {
                                let at = game.player + side * if k == 0 { 1.5 } else { -1.5 };
                                peds.put(ai, world, at, game.facing);
                                log(&format!("tss02: {} put next to the player (did not get there in {JOIN_AT} s)", ["Troy", "Julius"][k]));
                            }
                        }
                    }
                    self.phase = Phase::Docks;
                    self.t = 0.0;
                    self.objective("MSN_TSS02_GOTO_DOCKS");
                    self.set_blip();
                    log(&format!("tss02: Troy + Julius joined, free {} KiB, largest {} KiB", free().0, free().1));
                }
            }
            Phase::Docks => {
                if let Some((d, _)) = self.nav("tss02_$execute_lua_script000") {
                    if flat(game.player, d) < DOCKS_R {
                        log(&format!("tss02: at the docks after {:.1} s (in car {})", self.run_t, game.in_car));
                        self.spawn_gang(world, peds);
                        self.phase = Phase::Kill;
                        self.t = 0.0;
                        self.objective("MSN_TSS02_KILL");
                        crate::hud::set_mission_blip(None);
                    }
                }
            }
            Phase::Kill => {
                // a gang (lieutenant + his men) comes for the player when he is near any of them
                for g in 1..=3u8 {
                    if self.noticed[g as usize] {
                        continue;
                    }
                    let near = self.gang.iter().filter(|e| e.1 == g).any(|e| !peds.is_dead(e.0) && peds.pos_of(e.0).is_some_and(|p| flat(p, game.player) < NOTICE_R));
                    let hit = self.gang.iter().filter(|e| e.1 == g).any(|e| !peds.idle_thug(e.0) && !peds.is_dead(e.0));
                    if near || hit {
                        self.noticed[g as usize] = true;
                        for e in self.gang.iter().filter(|e| e.1 == g) {
                            peds.activate(e.0);
                        }
                        log(&format!("tss02: gang {} attacks ({}), free {} KiB, largest {} KiB", ["", "WR", "LC", "VK"][g as usize], if near { "near" } else { "hit" }, free().0, free().1));
                    }
                }
                let kills = self.leaders().filter(|&i| peds.is_dead(i)).count() as u32;
                if kills != self.kills {
                    self.kills = kills;
                    log(&format!("tss02: lieutenant down ({kills}/3), health {:.2}, t {:.1}", game.health, self.t));
                }
                if kills >= self.leaders().count() as u32 {
                    log(&format!("tss02: all lieutenants dead after {:.1} s, health {:.2}, free {} KiB, largest {} KiB", self.run_t, game.health, free().0, free().1));
                    self.phase = Phase::Cops;
                    self.t = 0.0;
                    self.said = false;
                    self.cops = [Cop::default(); 2];
                    if let Some(cs) = cars.as_deref_mut() {
                        self.cop_model = self.car_file.as_deref().and_then(|f| cs.add_model(f, "car_4dr_police01"));
                        log(&format!("tss02: cop car model {:?} ({:?}), free {} KiB, largest {} KiB", self.cop_model, self.car_file, free().0, free().1));
                        self.spawn_cop(0, world, peds, cs, game);
                    }
                    let in4 = game.in_car && driving.and_then(|i| cars.as_deref().and_then(|c| c.model_name(i))).is_some_and(|n| !n.contains("2dr"));
                    if !in4 {
                        self.objective("MSN_TSS02_FIND_CAR"); // retail: not in a car or < 4 seats
                    }
                }
            }
            Phase::Cops => {
                if self.t >= 1.0 && !self.said {
                    self.said = true;
                    let (a, car) = (self.s("MSN_TSS02_LOSE_TAIL"), self.s("MSN_TSS02_FIND_CAR"));
                    log(&format!("tss02: objective MSN_TSS02_LOSE_TAIL '{a}'"));
                    // retail: "Get into a 4-door car." (if shown) stays up, "Lose the cops!" under it
                    if self.msg.as_ref().is_some_and(|m| m.0 == car) {
                        self.say(&car, &a, 7.0, false);
                    } else {
                        self.say(&a, "", 7.0, false);
                    }
                }
                if let Some(cs) = cars.as_deref_mut() {
                    if self.t >= COP2_AT && self.cops[1].id == 0 {
                        self.spawn_cop(1, world, peds, cs, game);
                    }
                    for k in 0..2 {
                        let d = self.cop_step(k, world, cs, game, dt);
                        if d > 0.0 {
                            game.health = (game.health - d).max(0.0);
                            out.dmg += d;
                            out.shots += 1;
                        }
                    }
                }
                let spawned = self.cops.iter().filter(|c| c.id != 0).count();
                let all_gone = (spawned == 2 || cars.is_none()) && self.cops.iter().all(|c| c.gone || c.id == 0);
                if (all_gone || self.t > GIVE_UP) && self.phase == Phase::Cops {
                    log(&format!("tss02: cops lost after {:.1} s ({}), health {:.2}", self.t, if all_gone { "both gone" } else { "gave up" }, game.health));
                    if let Some(cs) = cars.as_deref_mut() {
                        self.drop_cops(cs);
                    }
                    crate::hud::set_target_blips(&[]);
                    self.phase = Phase::DropOff;
                    self.t = 0.0;
                }
            }
            Phase::DropOff => {
                // retail: delay(5) -> "Drop Julius and Troy off at the church."
                if self.t >= 5.0 && self.t - dt < 5.0 {
                    self.objective("MSN_TSS02_DROP_OFF");
                    self.set_blip();
                }
                if self.t >= 5.0 {
                    if let Some((c, _)) = self.nav("tss02_$n_start") {
                        let near = |k: usize| self.in_car[k] || self.allies[k].and_then(|a| peds.pos_of(a)).is_some_and(|p| flat(p, c) < 8.0);
                        if flat(game.player, c) < DROP_R && near(0) && near(1) {
                            log(&format!("tss02: Troy + Julius dropped off at the church after {:.1} s", self.run_t));
                            return self.end(peds, cars.as_deref_mut(), game, End::Win, "", out);
                        }
                    }
                }
            }
            _ => {}
        }
        // radar: lieutenants (kill) / cop cars
        let mut b = [(0.0f32, 0.0f32); 6];
        let mut n = 0;
        if self.phase == Phase::Kill {
            for i in self.leaders() {
                if !peds.is_dead(i) && n < 6 {
                    if let Some(p) = peds.pos_of(i) {
                        b[n] = (p.x, p.z);
                        n += 1;
                    }
                }
            }
            crate::hud::set_target_blips(&b[..n]);
        } else if self.phase == Phase::Cops {
            if let Some(cs) = cars.as_deref() {
                for c in self.cops.iter().filter(|c| c.id != 0 && !c.gone) {
                    if let Some(car) = chase_index(cs, c.id).and_then(|i| cs.car(i)) {
                        b[n] = (car.pos.x, car.pos.z);
                        n += 1;
                    }
                }
            }
            crate::hud::set_target_blips(&b[..n]);
        }
        out
    }

    /// Start: the mission looks (gangs + Troy + Julius), the two at their retail navs, "Wait for Troy and Julius."
    fn start(&mut self, world: &World, peds: &mut Peds, game: &mut Game) -> bool {
        self.tries += 1;
        let (f0, l0) = free();
        log(&format!("tss02: start try {}, free {f0} KiB, largest {l0} KiB, ped looks {} (mission {})", self.tries, peds.looks(), peds.mission));
        crate::hud::set_mission_blip(None);
        let mut txt = self.txt.clone();
        txt.push_str("\nranged 1\n");
        if !peds.mission_begin(&txt) {
            log("tss02: no tss02 looks (tss02_<n>.pak) - abort, street looks back");
            peds.street_reload();
            self.tries -= 1;
            self.armed = false;
            self.set_blip();
            return false;
        }
        let (f1, l1) = free();
        log(&format!("tss02: looks loaded ({} looks), free {f1} KiB, largest {l1} KiB (street looks out: {} KiB more)", peds.looks(), f1 - f0));
        self.allies = [None; 2];
        self.gang.clear();
        self.in_car = [false; 2];
        self.noticed = [false; 4];
        self.kills = 0;
        self.run_t = 0.0;
        for k in 0..2u8 {
            let Some(a) = self.actors.iter().find(|a| a.role == k) else {
                log(&format!("tss02: no {} actor - skipped", ["Troy", "Julius"][k as usize]));
                continue;
            };
            let at = self.nav(&a.nav).map_or(game.player, |n| n.0);
            let (look, name) = (a.look, a.name.clone());
            peds.mission_spawn(world, at, game.facing, look, KIND_ALLY);
            self.allies[k as usize] = Some(peds.list.len() - 1);
            log(&format!("tss02: {name} comes out at {at:?}"));
        }
        game.health = 1.0;
        self.phase = Phase::Wait;
        self.t = 0.0;
        let (name, wait) = (self.s("MSN_TSS02_DISPLAY_NAME"), self.s("MSN_TSS02_WAIT"));
        log(&format!("tss02: objective MSN_TSS02_WAIT '{wait}'"));
        self.say(&name, &wait, 7.0, false);
        crate::hud::set_static_pois(false);
        true
    }

    /// At the docks: the three lieutenants + their men at the retail navs, standing until noticed.
    fn spawn_gang(&mut self, world: &World, peds: &mut Peds) {
        self.gang.clear();
        for a in self.actors.iter().filter(|a| a.role >= 2) {
            let Some((p, yaw)) = self.nav(&a.nav) else { continue };
            peds.mission_spawn(world, p, yaw, a.look, KIND_THUG);
            self.gang.push((peds.list.len() - 1, a.group, a.role == 2));
        }
        log(&format!("tss02: {} gang members spawned ({} lieutenants), free {} KiB, largest {} KiB", self.gang.len(), self.leaders().count(), free().0, free().1));
    }

    /// A cop car: tss02_cop_car / _car2 if 30-150 m from the player, else a curb 45-80 m away (retail
    /// teleport_vehicle_notoriety_pos for car 2).
    fn spawn_cop(&mut self, k: usize, world: &World, peds: &Peds, cs: &mut crate::cars::Cars, game: &Game) {
        let nav = self.nav(if k == 0 { "tss02_cop_car" } else { "tss02_cop_car2" }).filter(|(p, _)| (30.0..LOST_R).contains(&flat(*p, game.player)));
        let fr = |x: f32| x - x.floor();
        let r = (fr(self.run_t * 0.37), fr(self.run_t * 0.11 + k as f32 * 0.5), 0.5);
        let spot = nav.or_else(|| peds.curb_spot(world, game.player, 45.0, 80.0, r));
        let Some((p, _)) = spot else {
            log(&format!("tss02: cop car {} has no spawn spot - skipped", k + 1));
            self.cops[k] = Cop { id: k as u8 + 1, gone: true, ..Cop::default() };
            return;
        };
        let to = game.player - p;
        let yaw = to.x.atan2(to.z);
        let model = self.cop_model.unwrap_or(0);
        let Some(i) = cs.spawn_kept(world, model, p, yaw, COP_PAINT) else {
            log(&format!("tss02: cop car {} not spawned (model {model})", k + 1));
            self.cops[k] = Cop { id: k as u8 + 1, gone: true, ..Cop::default() };
            return;
        };
        if let Some(c) = cs.list.get_mut(i) {
            c.chase = k as u8 + 1; // s18 miss18 (cars.rs): driven by cop_step, not slid by slide_loose
        }
        self.cops[k] = Cop { id: k as u8 + 1, ..Cop::default() };
        log(&format!("tss02: cop car {} spawned at {p:?} ({} m away, car {i}, model {model}), free {} KiB, largest {} KiB", k + 1, flat(p, game.player) as i32, free().0, free().1));
    }

    /// One cop car's frame: steer at the player, shoot him on foot nearby; lost far away. Returns player damage.
    fn cop_step(&mut self, k: usize, world: &World, cs: &mut crate::cars::Cars, game: &Game, dt: f32) -> f32 {
        let c = self.cops[k];
        if c.id == 0 || c.gone {
            return 0.0;
        }
        let Some(i) = chase_index(cs, c.id) else {
            self.cops[k].gone = true;
            log(&format!("tss02: cop car {} gone (removed)", k + 1));
            return 0.0;
        };
        let Some(car) = cs.car(i).copied() else { return 0.0 };
        if car.driven {
            // the player took the cop car (retail: unjackable only until the chase starts)
            log(&format!("tss02: cop car {} taken by the player", k + 1));
            if let Some(c) = cs.list.get_mut(i) {
                c.chase = 0;
                c.keep = false;
            }
            self.cops[k].gone = true;
            return 0.0;
        }
        let d = flat(car.pos, game.player);
        let mut cop = c;
        cop.far_t = if d > FAR_R { cop.far_t + dt } else { 0.0 };
        if d > LOST_R || cop.far_t > LOSE_AFTER {
            log(&format!("tss02: cop car {} lost ({} m away, far for {:.1} s)", k + 1, d as i32, cop.far_t));
            remove_chase(cs, c.id);
            cop.gone = true;
            self.cops[k] = cop;
            return 0.0;
        }
        let to = game.player - car.pos;
        let want = to.x.atan2(to.z);
        let diff = wrap(want - car.yaw);
        let (mut steer, mut thr, mut brk) = ((-diff * 2.0).clamp(-1.0, 1.0), COP_THROTTLE, 0.0);
        if d < 9.0 {
            thr = 0.0;
            brk = 1.0;
        } else if diff.abs() > 1.6 && car.speed > 6.0 {
            thr = 0.3;
        }
        // stuck against a wall: reverse a bit with the wheel turned the other way
        if thr > 0.0 && car.speed.abs() < 1.0 {
            cop.stuck_t += dt;
        } else {
            cop.stuck_t = 0.0;
        }
        if cop.stuck_t > 1.5 {
            cop.stuck_t = 0.0;
            cop.reverse_t = 1.2;
        }
        if cop.reverse_t > 0.0 {
            cop.reverse_t -= dt;
            thr = 0.0;
            brk = 1.0;
            steer = -steer;
        }
        cs.drive(i, world, steer, thr, brk, false, dt, None);
        // shots at the player on foot (retail cops get out and shoot; PSP: from the car)
        let mut dmg = 0.0;
        cop.shoot_cool -= dt;
        if !game.in_car && d < COP_RANGE && cop.shoot_cool <= 0.0 {
            cop.shoot_cool = COP_RATE;
            let r = ((self.run_t * 6271.0 + k as f32 * 17.0) as u32 % 100) as f32 / 100.0;
            if r < COP_HIT {
                dmg = COP_DMG;
            }
        }
        self.cops[k] = cop;
        dmg
    }

    fn drop_cops(&mut self, cs: &mut crate::cars::Cars) {
        for id in 1..=2u8 {
            remove_chase(cs, id);
        }
        if let Some(m) = self.cop_model.take() {
            // the model's other cars too (the player's, if he took a cop car: he is out of it at the drop-off / fail)
            if !cs.list.iter().any(|c| c.driven && c.model() == m) {
                cs.drop_model(m);
            } else {
                self.cop_model = Some(m);
                log("tss02: the player drives a cop car - model kept");
            }
        }
        log(&format!("tss02: cop cars + model out, free {} KiB, largest {} KiB", free().0, free().1));
    }

    /// Win / fail: actors + looks out (the street looks come back through Mission::street_release).
    fn end(&mut self, peds: &mut Peds, cars: Option<&mut crate::cars::Cars>, game: &mut Game, e: End, line: &str, mut out: Frame) -> Frame {
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        peds.mission_drop();
        if let Some(cs) = cars {
            self.drop_cops(cs);
        }
        self.allies = [None; 2];
        self.gang.clear();
        self.in_car = [false; 2];
        out.end = Some(e);
        out.fail_line = String::from(line);
        let (f, l) = free();
        match e {
            End::Win => {
                self.phase = Phase::Done;
                game.cash += REWARD.0;
                crate::hud::set_mission_blip(None);
                log(&format!("tss02: COMPLETE after {:.1} s, cash {}, free {f} KiB, largest {l} KiB", self.run_t, game.cash));
            }
            End::Failed => {
                self.phase = Phase::Ready;
                self.armed = false;
                self.blip_on = false;
                game.health = 1.0;
                self.say("MISSION FAILED!", line, 5.0, true);
                log(&format!("tss02: FAILED ('{line}') try {}, free {f} KiB, largest {l} KiB", self.tries));
            }
        }
        out
    }

    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        self.nav(name).map(|n| n.0)
    }

    /// QA: living lieutenants first, then the other living gang members
    pub fn qa_targets(&self, peds: &Peds) -> Vec<Vec3> {
        let mut v: Vec<Vec3> = self.leaders().filter(|&i| !peds.is_dead(i)).filter_map(|i| peds.pos_of(i)).collect();
        if v.is_empty() {
            v = self.gang.iter().filter(|g| !peds.is_dead(g.0)).filter_map(|g| peds.pos_of(g.0)).collect();
        }
        v
    }

    pub fn qa_allies(&self, peds: &Peds) -> [Option<Vec3>; 2] {
        [self.allies[0].and_then(|a| peds.pos_of(a)), self.allies[1].and_then(|a| peds.pos_of(a))]
    }

    /// s35 homie35: HUD portraits (they join when the wait is over)
    pub fn party35(&self, peds: &Peds, p: &mut crate::homie35::Party) {
        for (a, head) in self.allies.iter().zip([crate::homie35::TROY, crate::homie35::JULIUS]) {
            if let Some(i) = a.filter(|_| self.phase != Phase::Wait) {
                p.add(head, peds.health35(i));
            }
        }
    }

    pub fn qa_in_car(&self) -> [bool; 2] {
        self.in_car
    }

    pub fn qa_cops(&self, cs: Option<&crate::cars::Cars>) -> [Option<Vec3>; 2] {
        let f = |c: &Cop| cs.and_then(|cs| chase_index(cs, c.id).and_then(|i| cs.car(i)).map(|c| c.pos)).filter(|_| c.id != 0 && !c.gone);
        [f(&self.cops[0]), f(&self.cops[1])]
    }
}

// ------------------------------------------------------------------------------------------------
// s18 miss18 QA (STILWATER_QA_TSS02, after the tss01a QA route won tss01a): tss02 to the end with QA
// teleports: onto the marker -> wait -> next to a parked car, Triangle -> car put at the docks -> out of the
// car -> 4 m from each living lieutenant, fire -> next to a car, Triangle -> wait for the cop -> the car put
// 200 m away near the church (cops lost) -> drop-off spot -> complete. Shots ms0:/PSP/stilwater-qa-t2_NN.bmp.

use psp::sys::CtrlButtons;

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    pub shot: Option<&'static core::ffi::CStr>,
    pub done: bool,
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
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, frame: u32, t: &Tss02, peds: &Peds, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, game: &mut Game, world: &mut World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done {
            return None;
        }
        let mut b = CtrlButtons::empty();
        let st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("t2 QA f{frame}: stage {} phase {:?} t {:.1} player {:?} in car {} health {:.2} allies {:?} (in car {:?}) targets {} cops {:?} free {f} KiB largest {l} KiB", self.stage, t.phase, t.t, game.player, game.in_car, game.health, t.qa_allies(peds), t.qa_in_car(), t.qa_targets(peds).len(), t.qa_cops(cars.as_deref())));
        }
        if t.running() && game.health < 0.3 {
            log(&format!("t2 QA f{frame}: health {:.2} -> 1.0 (QA)", game.health));
            game.health = 1.0;
        }
        // a car next to the player: put the player beside the nearest one and press Triangle
        let get_car = |tm: u32, b: &mut CtrlButtons, game: &mut Game, cars: Option<&mut crate::cars::Cars>| {
            if let Some(cs) = cars {
                if cs.near(game.player, 1.6).is_some() {
                    if tm % 4 == 0 {
                        *b = CtrlButtons::TRIANGLE;
                    }
                } else if tm % 40 == 0 {
                    // s19 story19: not a chase (cop) car - QA took cop car 1 in 19004
                    let pl = game.player;
                    if let Some(c) = cs.list.iter().filter(|c| c.chase == 0 && (c.pos.y - pl.y).abs() < 2.0 && flat(c.pos, pl) < 150.0).min_by(|a, b| flat(a.pos, pl).total_cmp(&flat(b.pos, pl))).copied() {
                        let at = c.pos + Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin()) * 1.6;
                        let y = world.height_near(at.x, at.z, c.pos.y).unwrap_or(c.pos.y);
                        game.teleport(Vec3::new(at.x, y, at.z), c.yaw);
                        log(&format!("t2 QA f{frame}: next to a car at {:?}", c.pos));
                    }
                }
            }
        };
        let put_car = |cars: Option<&mut crate::cars::Cars>, world: &mut World, to: Vec3| {
            if let (Some(ci), Some(cs)) = (driving, cars) {
                world.stream_height(to);
                // s21 story21: game::place (ground near the nav's own y): height_near put the car on the church roof (y 16.4)
                let p = crate::game::place(world, to);
                let (to, y) = (p, p.y);
                if let Some(c) = cs.list.get_mut(ci) {
                    c.pos = Vec3::new(to.x, y, to.z);
                    c.speed = 0.0;
                    c.vel = Vec3::ZERO;
                }
                log(&format!("t2 QA f{frame}: car put at {to:?} y {y:.2}"));
            }
        };
        match self.stage {
            // tss01a done: away from the marker, then onto it
            0 => {
                if t.phase != Phase::Ready {
                    self.next(1);
                } else if let Some(m) = t.qa_nav("mission_start_tss02") {
                    if game.in_car && tm % 30 == 10 {
                        b = CtrlButtons::TRIANGLE; // out of the tss01a car
                    }
                    if !game.in_car && tm == 120 {
                        world.stream_height(m);
                        let at = crate::game::place(world, m + Vec3::new(6.0, 0.0, 0.0));
                        game.teleport(at, face(m - at));
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_01.bmp");
                        log(&format!("t2 QA f{frame}: 6 m from the tss02 marker"));
                    }
                    if !game.in_car && tm >= 220 && tm % 120 == 100 {
                        let at = crate::game::place(world, m);
                        game.teleport(at, game.facing);
                        log(&format!("t2 QA f{frame}: on the tss02 marker {at:?}"));
                    }
                    if tm > 1500 {
                        log(&format!("t2 QA f{frame}: FAIL tss02 did not start"));
                        self.done = true;
                    }
                }
            }
            // wait for the two (shot of them coming out)
            1 => {
                if tm == 90 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_02.bmp");
                }
                if t.phase == Phase::Docks && tm > 60 {
                    self.next(2);
                }
            }
            // a car, Troy + Julius in it, to the docks
            2 => {
                if driving.is_none() {
                    get_car(tm, &mut b, game, cars.as_deref_mut());
                } else if t.qa_in_car() != [true, true] {
                    if tm % 120 == 0 {
                        log(&format!("t2 QA f{frame}: waiting for the two to get in (in car {:?})", t.qa_in_car()));
                    }
                } else if let Some(d) = t.qa_nav("tss02_$execute_lua_script000") {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_03.bmp");
                    put_car(cars.as_deref_mut(), world, d + Vec3::new(2.0, 0.0, 0.0));
                    self.next(3);
                }
                if tm > 3000 {
                    log(&format!("t2 QA f{frame}: FAIL no car / allies"));
                    self.done = true;
                }
            }
            3 => {
                if tm == 90 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_04.bmp");
                }
                if t.phase == Phase::Kill && tm > 100 {
                    self.next(4);
                } else if tm > 600 {
                    log(&format!("t2 QA f{frame}: FAIL docks not reached"));
                    self.done = true;
                }
            }
            // out of the car, the lieutenants
            4 => {
                if game.in_car {
                    if tm % 20 == 0 {
                        b = CtrlButtons::TRIANGLE;
                    }
                } else if t.phase != Phase::Kill {
                    log(&format!("t2 QA f{frame}: lieutenants done, phase {:?}", t.phase));
                    self.next(5);
                } else if let Some(v) = t.qa_targets(peds).iter().copied().min_by(|a, c| flat(*a, game.player).total_cmp(&flat(*c, game.player))) {
                    if tm % 90 == 40 || flat(v, game.player) > 12.0 && tm % 30 == 0 {
                        let (sn, cs) = ((tm / 90) as f32 * core::f32::consts::FRAC_PI_2 + 0.4).sin_cos();
                        world.stream_height(v);
                        let at = v + Vec3::new(cs, 0.0, sn) * 4.0;
                        let y = world.player_ground(at.x, at.z, v.y + 0.5).unwrap_or(v.y);
                        game.teleport(Vec3::new(at.x, y, at.z), face(v - at));
                        log(&format!("t2 QA f{frame}: 4 m from a lieutenant at {v:?}"));
                    }
                    let d = v - game.player;
                    if Vec3::new(d.x, 0.0, d.z).length() > 0.5 {
                        game.facing = face(d);
                        game.camera_yaw = game.facing;
                    }
                    b = CtrlButtons::LTRIGGER;
                    if tm % 90 > 45 && tm % 4 < 2 {
                        b |= CtrlButtons::TRIANGLE;
                    }
                    if tm % 300 == 80 {
                        self.shot = Some(if tm < 600 { c"ms0:/PSP/stilwater-qa-t2_05.bmp" } else { c"ms0:/PSP/stilwater-qa-t2_06.bmp" });
                    }
                }
                if tm > 7200 {
                    log(&format!("t2 QA f{frame}: FAIL lieutenants alive after 4 min"));
                    self.done = true;
                }
            }
            // cops: into a car, let a cop come close (shot), then far away
            5 => {
                if driving.is_none() {
                    get_car(tm, &mut b, game, cars.as_deref_mut());
                } else {
                    let cops = t.qa_cops(cars.as_deref());
                    let near = cops.iter().flatten().any(|p| flat(*p, game.player) < 30.0);
                    if (near || tm > 900) && self.shot.is_none() && tm % 1000 != 999 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_07.bmp");
                        log(&format!("t2 QA f{frame}: cop shot (near {near}) cops {cops:?}"));
                        self.next(6);
                    }
                }
                if tm > 3000 {
                    log(&format!("t2 QA f{frame}: FAIL no car for the chase"));
                    self.done = true;
                }
            }
            6 => {
                // wait for cop 2 (10 s), then 200+ m away: the church drop-off area
                if tm == 600 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_08.bmp");
                }
                if tm == 700 && t.t < 11.0 {
                    // s35 map35: at a high fps 700 frames end before cop 2 comes (10 s): he then spawned at the church (j35202)
                    self.timer -= 1;
                } else if tm == 700 {
                    if let Some(c) = t.qa_nav("tss02_$n_start") {
                        put_car(cars.as_deref_mut(), world, c + Vec3::new(30.0, 0.0, 0.0));
                    }
                }
                if t.phase == Phase::DropOff {
                    log(&format!("t2 QA f{frame}: cops lost"));
                    self.next(7);
                } else if tm > 4000 {
                    log(&format!("t2 QA f{frame}: FAIL cops not lost"));
                    self.done = true;
                }
            }
            7 => {
                if tm == 330 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_09.bmp");
                }
                if tm == 360 {
                    if let Some(c) = t.qa_nav("tss02_$n_start") {
                        put_car(cars.as_deref_mut(), world, c + Vec3::new(1.0, 0.0, 0.0));
                    }
                }
                if t.phase == Phase::Done {
                    log(&format!("t2 QA f{frame}: tss02 DONE, cash {}", game.cash));
                    self.next(8);
                } else if tm > 1500 {
                    log(&format!("t2 QA f{frame}: FAIL not dropped off"));
                    self.done = true;
                }
            }
            _ => {
                if tm == 200 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t2_10.bmp");
                }
                if tm > 210 {
                    self.done = true;
                    log(&format!("t2 QA f{frame}: route done"));
                }
            }
        }
        Some((b, st))
    }
}
