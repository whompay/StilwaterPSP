// SPDX-License-Identifier: Apache-2.0
//! s21 story21: the second Vice Kings mission, vk02 "Rolling Thunder"-era Aisha mission (retail order vk01 -> vk02),
//! SCALED DOWN for the PSP. Name / texts = the retail strings MSN_VK02_* (vk02.pak; built-in copies GUESSED).
//!
//! Retail (research/interiors/lua/vk02.lua + vk02.cts): marker `mission_start_vk02` -> cutscene VK02_scene01 ->
//! Aisha (VK_B_F_Aisha, party member) + her car vk02_det_car (car_4dr_luxury01, protect marker): "use car" ->
//! the player drives, Aisha rides -> "go to the garage" (Samson's garage, trigger vk02_garage, in the car) ->
//! scripted garage cutscene (the door closes, a bomb is wired to the car) + cutscene vk02_stalker -> the car at
//! `vk02_$n_pos_on_road`, a 5:00 bomb timer (hud_timer_set VK2_bomb_timer_min * 60), car damage indicator
//! (fail below 75 % hit points), the stalker's news van (van_4dr_news01, driver AC_W_M_Paparrazi, unjackable,
//! torque x2) chases the player -> "lose the stalker" -> 15 s after the cutscene: the van driver dead / van
//! destroyed / player >= 190 m from the van -> the van flees, "go to the studio" -> within 5.15 m of
//! `vk02_record_studio` with the car -> cutscene vk02_scene02 -> mission_end_success (cash 0 / respect 0;
//! vk02_success: mission_unlock projects_sh_loft (a stronghold, no unlockable), hood vk_downtown02 to Playas).
//! Fails: the timer runs out (car detonates), the car below 75 %, Aisha killed / abandoned.
//! PSP (GUESSED / SIMPLIFIED, logged): no cutscenes (RAM, logged as skipped); Samson's garage is a roof in the
//! PSP height map (y 2.9 over the retail floor -3.9) -> the garage trigger is the retail GPS spot vk02_samson_gps
//! on the street in front of it (8 m); the van is a kinematic chase car (tss02 cop_step steering, rams: car
//! damage while it is within 4.5 m), its driver is not drawn and cannot be shot (lose it: >= 190 m, or it stays
//! > 120 m away for 6 s); damage + the bomb timer on the objective line; Aisha can't die (KIND_ALLY), abandoned =
//! the player on foot > 100 m from her; the tanker / semi / police props of the stalker cutscene are not spawned;
//! no voice lines.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::peds::{KIND_ALLY, Peds};
use crate::world::World;

/// retail mission_add("vk02", ..., cash 0, respect 0)
pub const REWARD: (i32, i32) = (0, 0);
/// QA route (env STILWATER_QA_VK02, a LOADed save with vk01 done)
pub const QA_VK02: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_VK02").is_some();
/// QA: the first try lets the bomb timer run out
const QA_LOSE: bool = QA_VK02 && option_env!("STILWATER_QA_VK02LOSE").is_some();
const TRIGGER_R: f32 = 1.6;
const RIDE_R: f32 = 12.0;
const CATCH_UP: f32 = 35.0;
const ABANDON_R: f32 = 100.0;
/// PSP: Samson's garage trigger round vk02_samson_gps (retail box 6 x 6 m inside the garage = PSP roof)
const GARAGE_R: f32 = 8.0;
/// retail vk02_MAX_EFFECTIVE_RANGE
const STUDIO_R: f32 = 5.15;
/// retail VK2_bomb_timer_min = 5.0 (QA_LOSE: 20 s on the first try)
const BOMB_TIME: f32 = 300.0;
/// retail vk02_chase_distance: delay(15) after the cutscene, then lost at >= 190 m
const LOSE_DELAY: f32 = 15.0;
const LOSE_R: f32 = 190.0;
/// PSP: the van also gives up when it stays > 120 m away for 6 s (it can get stuck on PSP collision)
const FAR_R: f32 = 120.0;
const FAR_FOR: f32 = 6.0;
/// retail on_damage("vk02_vehicle_damage_threshold", det_car, 0.75): car hit points 1.0 -> fail below 0.75
const CAR_FAIL: f32 = 0.75;
/// PSP: ram damage per second while the van is within RAM_R m of the car (GUESSED: ~5 s of contact = fail)
const RAM_R: f32 = 4.5;
const RAM_DPS: f32 = 0.05;
const VAN_THROTTLE: f32 = 0.85;
const LOSE_AT: f32 = 0.1;
const VAN_ID: u8 = 5;
const CAR_PAINT: [f32; 3] = [0.08, 0.08, 0.09];
const VAN_PAINT: [f32; 3] = [0.85, 0.85, 0.86];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// marker at mission_start_vk02
    Ready,
    /// "get in Aisha's car"
    Car,
    /// drive to Samson's garage
    Garage,
    /// the bomb timer, the stalker's van chases: lose it
    Stalker,
    /// the van is gone: drive to the recording studio
    Studio,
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
    pub fail_line: String,
}

pub struct Vk02 {
    txt: String,
    navs: Vec<(String, Vec3, f32)>,
    strings: Vec<(String, String)>,
    /// (file, retail name): the det car, the van
    car_files: Vec<(String, String)>,
    pub phase: Phase,
    pub t: f32,
    armed: bool,
    pub tries: u32,
    pub run_t: f32,
    pub msg: Option<(String, String, f32, bool)>,
    blip_on: bool,
    det_model: Option<usize>,
    van_model: Option<usize>,
    aisha: Option<usize>,
    in_car: bool,
    /// the bomb timer left, the car's hit points (1.0 = new)
    bomb: f32,
    hp: f32,
    far_t: f32,
    van_stuck: (f32, f32),
    said: bool,
    /// last whole second / percent shown on the objective line (no new String every frame)
    shown: (i32, i32),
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

fn wrap(mut a: f32) -> f32 {
    while a > core::f32::consts::PI {
        a -= core::f32::consts::TAU;
    }
    while a < -core::f32::consts::PI {
        a += core::f32::consts::TAU;
    }
    a
}

fn van_index(cs: &crate::cars::Cars) -> Option<usize> {
    cs.list.iter().position(|c| c.chase == VAN_ID)
}

impl Vk02 {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("vk02.pak")?;
        let txt = String::from(core::str::from_utf8(&raw).ok()?);
        let mut navs = Vec::new();
        let mut strings = Vec::new();
        let mut car_files = Vec::new();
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
                Some("car") if t.len() >= 3 => car_files.push((String::from(t[1]), String::from(t[2]))),
                _ => {}
            }
        }
        let m = Self {
            txt,
            navs,
            strings,
            car_files,
            phase: Phase::Ready,
            t: 0.0,
            armed: false,
            tries: 0,
            run_t: 0.0,
            msg: None,
            blip_on: false,
            det_model: None,
            van_model: None,
            aisha: None,
            in_car: false,
            bomb: BOMB_TIME,
            hp: 1.0,
            far_t: 0.0,
            van_stuck: (0.0, 0.0),
            said: false,
            shown: (-1, -1),
        };
        if m.nav("mission_start_vk02").is_none() || m.nav("vk02_record_studio").is_none() || m.nav("vk02_det_car").is_none() {
            log("vk02: vk02.pak has no mission_start_vk02 / studio / car nav - no vk02");
            return None;
        }
        log(&format!("vk02: ready, {} navs, {} strings, cars {:?}", m.navs.len(), m.strings.len(), m.car_files));
        Some(m)
    }

    fn nav(&self, name: &str) -> Option<(Vec3, f32)> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (n.1, n.2))
    }

    /// retail string (tags stripped by psp-pack), else a built-in GUESSED copy
    fn s(&self, key: &str) -> String {
        if let Some((_, v)) = self.strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            return v.clone();
        }
        String::from(match key {
            "MSN_VK02_DISPLAY_NAME" => "Aisha's Ride",
            "MSN_VK02_USE_CAR" => "Get in Aisha's car.",
            "MSN_VK02_GOTO_GARAGE" => "Take Aisha's car to Samson's garage.",
            "MSN_VK02_GARAGE_ARRIVAL" => "Get the car into the garage.",
            "MSN_VK02_LOSE_STALKER" => "Lose the stalker.",
            "MSN_VK02_LOSE_STALKER2" => "Lose the stalker before going to the studio.",
            "MSN_VK02_GOTO_STUDIO" => "Get Aisha to the recording studio.",
            "MSN_VK02_EXITS_CAR" => "Get back in the car.",
            "MSN_VK02_AISHA_ABANDONED" => "Aisha was abandoned.",
            "MSN_VK02_FAIL_CAR_DESTROYED" => "The car was destroyed.",
            "MSN_VK02_FAIL_AISHA_DEATH" => "Aisha died.",
            "MSN_VK02_FAIL_TIMER_EXPIRED" => "The bomb went off.",
            "MISSION_FAILURE_DIED_TEXT" => "You died.",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn objective(&mut self, key: &str) {
        let t = self.s(key);
        log(&format!("vk02: objective {key} '{t}'"));
        self.say(&t, "", 7.0, false); // retail mission_help_table Duration 7.0
        self.shown = (-1, -1);
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.phase == Phase::Ready).then(|| self.nav("mission_start_vk02").map(|n| n.0)).flatten()
    }

    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Ready | Phase::Done)
    }

    fn det_index(&self, cs: &crate::cars::Cars) -> Option<usize> {
        let m = self.det_model?;
        cs.list.iter().position(|c| c.model() == m && c.chase == 0)
    }

    /// Ground markers: the garage / studio spots.
    pub fn cards(&self, time: f32, out: &mut Vec<crate::fxcard::ParticleCard>) {
        let at = match self.phase {
            Phase::Garage => self.nav("vk02_samson_gps").map(|n| n.0),
            Phase::Studio => self.nav("vk02_record_studio").map(|n| n.0),
            _ => None,
        };
        if let Some(m) = at {
            let pulse = 0.75 + 0.25 * (time * 3.0).sin();
            let c = [0.95 * pulse, 0.8 * pulse, 0.2 * pulse, 1.0];
            out.push(crate::fxcard::ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..crate::fxcard::ParticleCard::default() });
            out.push(crate::fxcard::ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: c, additive: true, ..crate::fxcard::ParticleCard::default() });
        }
    }

    /// The van (kill marker).
    pub fn kill_markers(&self, cs: Option<&crate::cars::Cars>) -> Option<Vec3> {
        (self.phase == Phase::Stalker).then(|| cs.and_then(|cs| van_index(cs).and_then(|i| cs.car(i)).map(|c| c.pos))).flatten()
    }

    fn blip(&self, car: Option<Vec3>) -> Option<(f32, f32)> {
        let p = match self.phase {
            Phase::Ready => self.nav("mission_start_vk02").map(|n| n.0),
            Phase::Car => car,
            Phase::Garage => self.nav("vk02_samson_gps").map(|n| n.0),
            Phase::Stalker | Phase::Studio => self.nav("vk02_record_studio").map(|n| n.0),
            Phase::Done => None,
        };
        p.map(|p| (p.x, p.z))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_out: bool, dt: f32) -> Frame {
        let mut out = Frame::default();
        let inside = crate::interior::inside() || crate::interior::busy();
        match self.phase {
            Phase::Done => return out,
            Phase::Ready => {
                if !self.blip_on {
                    self.blip_on = true;
                    crate::hud::set_mission_blip(self.blip(None));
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
                    log(&format!("vk02: start (marker), try {}", self.tries + 1));
                    if self.start(world, peds, game, cars.as_deref_mut()) {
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
        let det = cars.as_deref().and_then(|cs| self.det_index(cs));
        let det_pos = det.and_then(|i| cars.as_deref().and_then(|cs| cs.car(i)).map(|c| c.pos));
        let in_det = det.is_some() && driving == det && game.in_car;
        // Aisha: rides in the car (hidden), follows on foot, catches up when far behind
        if let Some(ai) = self.aisha {
            if in_det && !self.in_car && peds.pos_of(ai).is_some_and(|p| flat(p, game.player) < RIDE_R) {
                self.in_car = true;
                peds.hidden = Some(ai);
                log(&format!("vk02: Aisha gets in the car after {:.1} s", self.run_t));
            } else if !game.in_car && self.in_car {
                self.in_car = false;
                peds.hidden = None;
                peds.put(ai, world, crate::homie35::beside_car(0, game.player, game.facing), game.facing); // s35 homie35 (was in the middle of the car)
            }
            if self.in_car {
                peds.put(ai, world, game.player, game.facing);
            } else if in_det {
                // she walks to the car (j21506: she stood 19 m away at her start nav and never got in)
                if peds.pos_of(ai).is_some_and(|p| flat(p, game.player) > CATCH_UP) {
                    let side = crate::sr1::right(crate::sr1::forward(game.facing));
                    peds.put(ai, world, game.player + side * 4.0, game.facing);
                    log("vk02: Aisha caught up (to the car)");
                }
                peds.follow_player(ai, world, game.player, dt);
            } else if !game.in_car {
                let dist = peds.pos_of(ai).map_or(0.0, |p| flat(p, game.player));
                if dist > ABANDON_R && self.phase != Phase::Car {
                    let line = self.s("MSN_VK02_AISHA_ABANDONED");
                    return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Failed, &line, out);
                }
                if dist > CATCH_UP && dist <= ABANDON_R {
                    let back = crate::sr1::forward(game.facing) * -3.0;
                    peds.put(ai, world, game.player + back, game.facing);
                    log("vk02: Aisha caught up");
                }
                let side = crate::sr1::right(crate::sr1::forward(game.facing));
                peds.follow_player(ai, world, game.player + side * 0.9, dt);
            }
        }
        // the player left the car (retail on_vehicle_exit -> mission_help_table_nag vk02_exits_car)
        if matches!(self.phase, Phase::Garage | Phase::Stalker | Phase::Studio) && !in_det {
            if !self.said {
                self.said = true;
                self.objective("MSN_VK02_EXITS_CAR");
            }
        } else if self.said && in_det {
            self.said = false;
            let key = match self.phase {
                Phase::Garage => "MSN_VK02_GOTO_GARAGE",
                Phase::Stalker => "MSN_VK02_LOSE_STALKER",
                _ => "MSN_VK02_GOTO_STUDIO",
            };
            self.objective(key);
        }
        if det.is_none() && self.phase != Phase::Car {
            // the car is gone (RAM / despawn): retail vehicle destroyed
            log("vk02: Aisha's car is gone");
            let line = self.s("MSN_VK02_FAIL_CAR_DESTROYED");
            return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Failed, &line, out);
        }
        if game.health < LOSE_AT {
            let line = self.s("MISSION_FAILURE_DIED_TEXT");
            return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Failed, &line, out);
        }
        match self.phase {
            Phase::Car => {
                if in_det && self.in_car {
                    log(&format!("vk02: in Aisha's car with her after {:.1} s", self.run_t));
                    self.phase = Phase::Garage;
                    self.t = 0.0;
                    self.objective("MSN_VK02_GOTO_GARAGE");
                }
            }
            Phase::Garage => {
                let g = self.nav("vk02_samson_gps").map_or(Vec3::ZERO, |n| n.0);
                if in_det && flat(game.player, g) < GARAGE_R {
                    if let Some(cs) = cars.as_deref_mut() {
                        self.garage(world, cs, det.unwrap_or(0), game);
                    }
                }
            }
            Phase::Stalker | Phase::Studio => {
                self.bomb -= dt;
                if self.bomb <= 0.0 {
                    log(&format!("vk02: the bomb timer ran out ({:.0} m from the studio)", self.nav("vk02_record_studio").map_or(0.0, |n| flat(n.0, game.player))));
                    let line = self.s("MSN_VK02_FAIL_TIMER_EXPIRED");
                    return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Failed, &line, out);
                }
                if let Some(cs) = cars.as_deref_mut() {
                    if self.phase == Phase::Stalker {
                        if let (Some(vi), Some(dp)) = (van_index(cs), det_pos) {
                            let vp = cs.car(vi).map_or(dp, |c| c.pos);
                            let d = flat(vp, dp);
                            if d < RAM_R && self.t > 2.0 {
                                let before = self.hp;
                                self.hp = (self.hp - RAM_DPS * dt).max(0.0);
                                if (before * 20.0) as i32 != (self.hp * 20.0) as i32 {
                                    log(&format!("vk02: the van rams the car, hit points {:.2}", self.hp));
                                }
                            }
                            self.far_t = if flat(vp, game.player) > FAR_R { self.far_t + dt } else { 0.0 };
                            if self.t > LOSE_DELAY && (flat(vp, game.player) >= LOSE_R || self.far_t > FAR_FOR) {
                                log(&format!("vk02: the stalker is lost after {:.1} s ({} m away, far for {:.1} s): the van flees", self.t, flat(vp, game.player) as i32, self.far_t));
                                cs.list.retain(|c| c.chase != VAN_ID || c.driven);
                                self.withdrawn();
                            } else {
                                self.van_step(world, cs, vi, dp, dt);
                            }
                        } else if self.t > LOSE_DELAY {
                            log("vk02: the van is gone: the stalker is lost");
                            self.withdrawn();
                        }
                    }
                }
                if self.hp < CAR_FAIL {
                    log(&format!("vk02: the car is wrecked (hit points {:.2})", self.hp));
                    let line = self.s("MSN_VK02_FAIL_CAR_DESTROYED");
                    return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Failed, &line, out);
                }
                let s = self.nav("vk02_record_studio").map_or(Vec3::ZERO, |n| n.0);
                let at_studio = det_pos.is_some_and(|p| flat(p, s) <= STUDIO_R + 1.0 && (p.y - s.y).abs() < 3.0);
                if at_studio && in_det {
                    if self.phase == Phase::Studio {
                        log(&format!("vk02: at the recording studio after {:.1} s (bomb {:.0} s left, hit points {:.2})", self.run_t, self.bomb, self.hp));
                        log("vk02: cutscene vk02_scene02 skipped (not built for the PSP: RAM)");
                        return self.end(world, peds, cars.as_deref_mut(), game, driving, End::Win, "", out);
                    } else if self.t > 1.0 && self.shown.1 != -2 {
                        self.objective("MSN_VK02_LOSE_STALKER2");
                        self.shown.1 = -2;
                    }
                }
                // the bomb timer + the car damage on the objective line (retail hud timer + damage indicator)
                let secs = self.bomb.max(0.0) as i32;
                let pct = (self.hp * 100.0) as i32;
                if secs != self.shown.0 && self.shown.1 != -2 && !self.said {
                    self.shown.0 = secs;
                    let head = match &self.msg {
                        Some(m) if m.2 > 1.0 => m.0.clone(),
                        _ => self.s(if self.phase == Phase::Stalker { "MSN_VK02_LOSE_STALKER" } else { "MSN_VK02_GOTO_STUDIO" }),
                    };
                    let line = format!("{}:{:02}   car {pct}%", secs / 60, secs % 60);
                    let left = self.msg.as_ref().map_or(1.5, |m| m.2.max(1.5));
                    self.say(&head, &line, left, false);
                } else if self.shown.1 == -2 && !at_studio {
                    self.shown.1 = -1;
                }
            }
            _ => {}
        }
        crate::hud::set_mission_blip(self.blip(det_pos));
        let vp = self.kill_markers(cars.as_deref());
        match vp {
            Some(p) => crate::hud::set_target_blips(&[(p.x, p.z)]),
            None => crate::hud::set_target_blips(&[]),
        }
        out
    }

    /// Samson's garage (retail vk02_garage_cutscene + cutscene vk02_stalker skipped): the car at pos_on_road,
    /// the bomb timer, the stalker's van.
    fn garage(&mut self, world: &World, cs: &mut crate::cars::Cars, det: usize, game: &mut Game) {
        log(&format!("vk02: at Samson's garage after {:.1} s: garage cutscene + vk02_stalker skipped (not built for the PSP: RAM), the bomb is in", self.run_t));
        if let Some((p, yaw)) = self.nav("vk02_$n_pos_on_road") {
            let at = crate::game::place(world, p);
            if let Some(c) = cs.list.get_mut(det) {
                c.pos = at;
                c.yaw = yaw;
                c.speed = 0.0;
                c.vel = Vec3::ZERO;
            }
            game.player = at;
        }
        self.hp = 1.0; // retail vehicle_repair(det_car, 1)
        self.bomb = if QA_LOSE && self.tries == 1 { 20.0 } else { BOMB_TIME };
        self.far_t = 0.0;
        self.van_stuck = (0.0, 0.0);
        let model = self.van_model.unwrap_or(0);
        let (vp, vyaw) = self.nav("vk02_chase_van").unwrap_or((game.player + Vec3::new(0.0, 0.0, 15.0), 0.0));
        let vp = crate::game::place(world, vp);
        match cs.spawn_kept(world, model, vp, vyaw, VAN_PAINT) {
            Some(i) => {
                if let Some(c) = cs.list.get_mut(i) {
                    c.chase = VAN_ID; // driven by van_step (cars.rs: not slid by slide_loose)
                }
                log(&format!("vk02: the stalker's van at {vp:?} (car {i}, model {model}), free {} KiB, largest {} KiB", free().0, free().1));
            }
            None => log("vk02: the stalker's van NOT spawned"),
        }
        self.phase = Phase::Stalker;
        self.t = 0.0;
        self.objective("MSN_VK02_LOSE_STALKER");
    }

    fn withdrawn(&mut self) {
        self.phase = Phase::Studio;
        self.t = 0.0;
        self.objective("MSN_VK02_GOTO_STUDIO");
    }

    /// The van steers at the player's car and rams it (tss02 cop_step steering, stuck -> reverse).
    fn van_step(&mut self, world: &World, cs: &mut crate::cars::Cars, vi: usize, target: Vec3, dt: f32) {
        let Some(car) = cs.car(vi).copied() else { return };
        let to = target - car.pos;
        let d = flat(target, car.pos);
        let want = to.x.atan2(to.z);
        let diff = wrap(want - car.yaw);
        let (mut steer, mut thr, mut brk) = ((-diff * 2.0).clamp(-1.0, 1.0), VAN_THROTTLE, 0.0);
        if diff.abs() > 1.6 && car.speed > 6.0 {
            thr = 0.3;
        }
        if d < 3.0 && car.speed > 8.0 {
            thr = 0.4;
        }
        let (mut stuck, mut rev) = self.van_stuck;
        if thr > 0.0 && car.speed.abs() < 1.0 && self.t > 2.0 {
            stuck += dt;
        } else {
            stuck = 0.0;
        }
        if stuck > 1.5 {
            stuck = 0.0;
            rev = 1.2;
        }
        if rev > 0.0 {
            rev -= dt;
            thr = 0.0;
            brk = 1.0;
            steer = -steer;
        }
        self.van_stuck = (stuck, rev);
        cs.drive(vi, world, steer, thr, brk, false, dt, None);
    }

    fn start(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars: Option<&mut crate::cars::Cars>) -> bool {
        self.tries += 1;
        let (f0, l0) = free();
        log(&format!("vk02: start try {}, free {f0} KiB, largest {l0} KiB, ped looks {} (mission {})", self.tries, peds.looks(), peds.mission));
        let Some(cs) = cars else {
            log("vk02: no cars (RAM) - vk02 needs Aisha's car, not started");
            self.tries -= 1;
            self.armed = false;
            return false;
        };
        crate::hud::set_mission_blip(None);
        if !peds.mission_begin(&self.txt) {
            log("vk02: no vk02 looks (vk02_<n>.pak) - abort, street looks back");
            peds.street_reload();
            self.tries -= 1;
            self.armed = false;
            self.blip_on = false;
            return false;
        }
        let (f1, l1) = free();
        log(&format!("vk02: looks loaded ({} looks), free {f1} KiB, largest {l1} KiB", peds.looks()));
        log("vk02: cutscene VK02_scene01 skipped (not built for the PSP: RAM)");
        // the two car models: Aisha's car (added first), the van (last: drop_model pops in reverse order)
        if self.det_model.is_none() {
            self.det_model = self.car_files.first().and_then(|(f, n)| cs.add_model(f, n));
        }
        if self.van_model.is_none() {
            self.van_model = self.car_files.get(1).and_then(|(f, n)| cs.add_model(f, n));
        }
        let (f2, l2) = free();
        log(&format!("vk02: car models det {:?} van {:?}, free {f2} KiB, largest {l2} KiB", self.det_model, self.van_model));
        let Some(dm) = self.det_model else {
            log("vk02: Aisha's car model not loaded (RAM) - abort");
            peds.mission_drop();
            peds.street_reload();
            self.tries -= 1;
            self.armed = false;
            self.blip_on = false;
            return false;
        };
        let (cp, cyaw) = self.nav("vk02_det_car").unwrap_or((game.player, 0.0));
        let cp = crate::game::place(world, cp);
        match cs.spawn_kept(world, dm, cp, cyaw, CAR_PAINT) {
            Some(i) => log(&format!("vk02: Aisha's car at {cp:?} (car {i}, model {dm})")),
            None => log("vk02: Aisha's car NOT spawned"),
        }
        // Aisha at vk02_$nav001 (retail start nav), joins at once (retail party_add)
        let (ap, ayaw) = self.nav("vk02_$nav001").unwrap_or((game.player + Vec3::new(1.5, 0.0, 0.0), 0.0));
        let ap = crate::game::place(world, ap);
        peds.mission_spawn(world, ap, ayaw, 0, KIND_ALLY);
        self.aisha = (!peds.list.is_empty()).then(|| peds.list.len() - 1);
        self.in_car = false;
        self.bomb = BOMB_TIME;
        self.hp = 1.0;
        self.said = false;
        self.shown = (-1, -1);
        // retail teleport("#PLAYER#", "mission_start_vk02")
        if let Some((p, yaw)) = self.nav("mission_start_vk02") {
            let at = crate::game::place(world, p);
            game.teleport(at, wrap(yaw + core::f32::consts::PI));
        }
        game.health = 1.0;
        self.run_t = 0.0;
        self.phase = Phase::Car;
        self.t = 0.0;
        let (name, use_car) = (self.s("MSN_VK02_DISPLAY_NAME"), self.s("MSN_VK02_USE_CAR"));
        log(&format!("vk02: objective MSN_VK02_USE_CAR '{use_car}'"));
        self.say(&name, &use_car, 7.0, false);
        crate::hud::set_static_pois(false);
        true
    }

    /// s35 homie35: HUD portrait (retail party_add at the start)
    pub fn party35(&self, peds: &Peds, p: &mut crate::homie35::Party) {
        if let Some(a) = self.aisha {
            p.add(crate::homie35::AISHA, peds.health35(a));
        }
    }

    fn drop_cars(&mut self, cs: &mut crate::cars::Cars) {
        cs.list.retain(|c| c.chase != VAN_ID);
        for m in [self.van_model.take(), self.det_model.take()].into_iter().flatten() {
            if !cs.list.iter().any(|c| c.driven && c.model() == m) {
                cs.drop_model(m);
            } else {
                log("vk02: the player still drives a vk02 car - model kept");
                if Some(m) != self.van_model {
                    self.det_model = Some(m);
                }
            }
        }
        log(&format!("vk02: car models out, free {} KiB, largest {} KiB", free().0, free().1));
    }

    /// Win / fail: the player out of Aisha's car, Aisha + looks + the two cars out (street looks come back
    /// through Mission::street_release).
    #[allow(clippy::too_many_arguments)]
    fn end(&mut self, world: &World, peds: &mut Peds, cars: Option<&mut crate::cars::Cars>, game: &mut Game, driving: Option<usize>, e: End, line: &str, mut out: Frame) -> Frame {
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        peds.mission_drop();
        if let Some(cs) = cars {
            // out of a vk02 car first (retail: scene02 / the car detonates); console recomputes `driving`
            if let Some(ci) = driving {
                let mine = cs.car(ci).is_some_and(|c| Some(c.model()) == self.det_model || Some(c.model()) == self.van_model);
                if mine {
                    if let Some((at, yaw)) = cs.exit(ci, world) {
                        game.player = at;
                        game.facing = yaw + core::f32::consts::PI;
                    }
                    game.in_car = false;
                }
            }
            self.drop_cars(cs);
        }
        self.aisha = None;
        self.in_car = false;
        out.end = Some(e);
        out.fail_line = String::from(line);
        let (f, l) = free();
        match e {
            End::Win => {
                self.phase = Phase::Done;
                game.cash += REWARD.0;
                crate::hud::set_mission_blip(None);
                if let Some((p, yaw)) = self.nav("vk02_player_post_cutscene") {
                    game.player = crate::game::place(world, p);
                    game.facing = yaw;
                }
                log(&format!("vk02: COMPLETE after {:.1} s, cash {}, free {f} KiB, largest {l} KiB", self.run_t, game.cash));
            }
            End::Failed => {
                self.phase = Phase::Ready;
                self.armed = false;
                self.blip_on = false;
                game.health = 1.0;
                self.say("MISSION FAILED!", line, 5.0, true);
                log(&format!("vk02: FAILED ('{line}') try {}, free {f} KiB, largest {l} KiB", self.tries));
            }
        }
        out
    }

    // ---- QA helpers
    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        self.nav(name).map(|n| n.0)
    }
    pub fn qa_det(&self, cs: Option<&crate::cars::Cars>) -> Option<(usize, Vec3, f32)> {
        let cs = cs?;
        let i = self.det_index(cs)?;
        cs.car(i).map(|c| (i, c.pos, c.yaw))
    }
    pub fn qa_van(&self, cs: Option<&crate::cars::Cars>) -> Option<Vec3> {
        cs.and_then(|cs| van_index(cs).and_then(|i| cs.car(i)).map(|c| c.pos))
    }
    pub fn qa_state(&self) -> (bool, f32, f32) {
        (self.in_car, self.bomb, self.hp)
    }
}

// ------------------------------------------------------------------------------------------------
// s21 story21 QA (STILWATER_QA_VK02; the run LOADs a save with vk01 done, frontend via save::qa_fe):
// onto the marker -> next to Aisha's car + Triangle -> the car put at the garage spot -> the stalker: the car put
// 30 m ahead of the van for 10 s (ram shots), then 250 m toward the studio (lost) -> the car put at the studio ->
// complete. QA_LOSE: the first try waits at the garage spot until the (20 s) bomb timer runs out.
// Shots stilwater-qa-v2_NN.bmp.

use psp::sys::CtrlButtons;

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    pub shot: Option<&'static core::ffi::CStr>,
    pub done: bool,
    lost_once: bool,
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
    pub fn step(&mut self, frame: u32, t: &Vk02, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, game: &mut Game, world: &mut World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done || !QA_VK02 {
            return None;
        }
        let mut b = CtrlButtons::empty();
        let st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("v2 QA f{frame}: stage {} phase {:?} t {:.1} player {:?} in car {} driving {:?} health {:.2} det {:?} van {:?} (aisha in car, bomb, hp) {:?} free {f} KiB largest {l} KiB", self.stage, t.phase, t.t, game.player, game.in_car, driving, game.health, t.qa_det(cars.as_deref()).map(|d| d.1), t.qa_van(cars.as_deref()), t.qa_state()));
        }
        if t.running() && game.health < 0.3 {
            game.health = 1.0;
        }
        let put_car = |cars: Option<&mut crate::cars::Cars>, world: &mut World, to: Vec3, yaw: Option<f32>| {
            if let (Some(ci), Some(cs)) = (driving, cars) {
                world.stream_height(to);
                let p = crate::game::place(world, to);
                if let Some(c) = cs.list.get_mut(ci) {
                    c.pos = p;
                    c.speed = 0.0;
                    c.vel = Vec3::ZERO;
                    if let Some(y) = yaw {
                        c.yaw = y;
                    }
                }
                log(&format!("v2 QA f{frame}: car put at {p:?}"));
            }
        };
        let walk_to = |game: &mut Game, world: &mut World, p: Vec3| {
            world.stream_height(p);
            let at = crate::game::place(world, p);
            game.teleport(at, game.facing);
        };
        match self.stage {
            // loaded game: onto the marker
            0 => {
                if t.phase != Phase::Ready {
                    self.next(1);
                } else if let Some(m) = t.qa_nav("mission_start_vk02") {
                    if game.in_car && tm % 30 == 10 {
                        b = CtrlButtons::TRIANGLE;
                    }
                    if !game.in_car && tm == 150 {
                        walk_to(game, world, m + Vec3::new(6.0, 0.0, 0.0));
                        let d = m - game.player;
                        game.facing = face(d);
                        game.camera_yaw = game.facing;
                        self.shot = Some(if self.lost_once { c"ms0:/PSP/stilwater-qa-v2_07.bmp" } else { c"ms0:/PSP/stilwater-qa-v2_01.bmp" });
                        log(&format!("v2 QA f{frame}: 6 m from the vk02 marker"));
                    }
                    if !game.in_car && tm >= 240 && tm % 120 == 0 {
                        walk_to(game, world, m);
                        log(&format!("v2 QA f{frame}: on the vk02 marker {:?}", game.player));
                    }
                    if tm > 1800 {
                        log(&format!("v2 QA f{frame}: FAIL vk02 did not start"));
                        self.done = true;
                    }
                }
            }
            // next to Aisha's car, in
            1 => {
                if tm == 60 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_02.bmp");
                }
                if t.phase != Phase::Car && t.phase != Phase::Ready {
                    self.next(2);
                } else if driving.is_none() {
                    if let Some((_, p, yaw)) = t.qa_det(cars.as_deref()) {
                        if tm % 40 == 0 && tm > 90 {
                            let at = p + Vec3::new(yaw.cos(), 0.0, -yaw.sin()) * 1.6;
                            walk_to(game, world, at);
                            game.facing = yaw;
                            log(&format!("v2 QA f{frame}: next to Aisha's car {p:?}"));
                        } else if tm % 4 == 0 && tm > 100 {
                            b = CtrlButtons::TRIANGLE;
                        }
                    }
                }
                if tm > 3000 {
                    log(&format!("v2 QA f{frame}: FAIL not in Aisha's car {:?}", t.qa_state()));
                    self.done = true;
                }
            }
            // to the garage
            2 => {
                if tm == 60 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_03.bmp");
                }
                if t.phase == Phase::Stalker {
                    self.next(3);
                } else if tm % 200 == 120 {
                    if let Some(g) = t.qa_nav("vk02_samson_gps") {
                        put_car(cars.as_deref_mut(), world, g + Vec3::new(-14.0, 0.0, 0.0), Some(core::f32::consts::FRAC_PI_2));
                    }
                } else if tm % 200 == 160 {
                    if let Some(g) = t.qa_nav("vk02_samson_gps") {
                        put_car(cars.as_deref_mut(), world, g, None);
                    }
                }
                if tm > 3000 {
                    log(&format!("v2 QA f{frame}: FAIL garage"));
                    self.done = true;
                }
            }
            // the stalker: 10 s near the van, then away (or the lose try: wait for the bomb)
            3 => {
                if tm == 90 || tm == 450 {
                    self.shot = Some(if tm == 90 { c"ms0:/PSP/stilwater-qa-v2_04.bmp" } else { c"ms0:/PSP/stilwater-qa-v2_05.bmp" });
                }
                let lose = QA_LOSE && !self.lost_once;
                if t.phase == Phase::Ready {
                    log(&format!("v2 QA f{frame}: failed (lose try {lose})"));
                    if tm < 400 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_06.bmp");
                    }
                    self.lost_once = true;
                    self.next(0);
                } else if t.phase == Phase::Studio {
                    self.next(4);
                } else if !lose && tm > 500 && tm % 120 == 0 {
                    // away toward the studio (the van loses us)
                    if let (Some(s), Some(v)) = (t.qa_nav("vk02_record_studio"), t.qa_van(cars.as_deref())) {
                        let d = Vec3::new(s.x - v.x, 0.0, s.z - v.z);
                        let l = d.length().max(1.0);
                        let to = v + d * (260.0f32.min(l - 20.0).max(0.0) / l);
                        put_car(cars.as_deref_mut(), world, to, Some(d.x.atan2(d.z)));
                    }
                }
                if tm > 12000 {
                    log(&format!("v2 QA f{frame}: FAIL stalker never lost"));
                    self.done = true;
                }
            }
            // to the studio
            4 => {
                if tm == 60 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_08.bmp");
                }
                if t.phase == Phase::Ready {
                    log(&format!("v2 QA f{frame}: failed in the studio stage (lose try {})", QA_LOSE && !self.lost_once));
                    self.lost_once = true;
                    self.next(0);
                } else if t.phase == Phase::Done {
                    log(&format!("v2 QA f{frame}: vk02 DONE, cash {}", game.cash));
                    self.next(5);
                } else if tm % 200 == 100 {
                    if let Some(s) = t.qa_nav("vk02_record_studio") {
                        put_car(cars.as_deref_mut(), world, s + Vec3::new(0.0, 0.0, 12.0), Some(core::f32::consts::PI));
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_09.bmp");
                    }
                } else if tm % 200 == 150 {
                    if let Some(s) = t.qa_nav("vk02_record_studio") {
                        put_car(cars.as_deref_mut(), world, s, None);
                    }
                }
                if tm > 4000 {
                    log(&format!("v2 QA f{frame}: FAIL not at the studio"));
                    self.done = true;
                }
            }
            _ => {
                if tm == 200 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-v2_10.bmp");
                }
                if tm > 210 {
                    self.done = true;
                    log(&format!("v2 QA f{frame}: route done"));
                }
            }
        }
        Some((b, st))
    }
}
