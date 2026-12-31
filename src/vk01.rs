// SPDX-License-Identifier: Apache-2.0
//! s21 story21: the first Vice Kings mission, vk01 "Aisha's Favor" (retail order tss02 -> vk01), SCALED DOWN
//! for the PSP (USER: playable > complete; first mission of a full gang storyline).
//!
//! Retail (research/interiors/lua/vk01.lua + vk01.cts + mission_global.lua vk01_init / vk01_main): marker
//! `mission_start_vk01` at the church once tss02 is done (+ Gat's phone call) -> cutscene VK01_scene01 -> the
//! player at `vk01_$n_post_cut_warp`: "Get a car and follow the kidnapper." -> within 70 m of the kidnapper's car
//! (trigger vk01_$t_start_chase) it drives the 49-node path vk01_$npath000..048 to the warehouse (speed override
//! 45, 30 while the player is far): "Follow the kidnapper, but don't get too close." with the tailing distance
//! display (too close / close + 30 s timer -> "You've been spotted"-fail MSN_VK01_FAIL_TOO_CLOSE, far + 30 s timer
//! -> MSN_VK01_FAIL_TOO_FAR) -> cutscene vk01_kidnapper -> "Take out any resistance, but do not harm the girls."
//! (warehouse guards) -> locked door -> "Go to Tee'N'Ay and kill the pimp with the key." (VK_B_M_Pimp + 5 Killas
//! in the club) -> "Grab the key." -> "Go back to the warehouse and release the girls." -> door -> recruit the
//! three girls (hostage1/2 + Aisha), 4 VKs push back, a VK car attacks at the exit -> "Take the girls back to the
//! church." (vk01_$t_ho_drop_off, all girls) -> mission_end_success (cash 0, props 0; vk01_success only hands
//! Red Light to the Saints). Fails: a girl / the kidnapper killed, the kidnapper's car destroyed, spotted / lost.
//! PSP (GUESSED / SIMPLIFIED, logged): no cutscenes (RAM; logged as skipped); the kidnapper's car (retail
//! car_4dr_std01, vk01_car_0.pak) is moved along the retail path (kinematic, 13 m/s, 8 m/s while the player is
//! far; the kidnapper + Aisha ride inside, not drawn), cannot be destroyed; tailing: < 10 m for 2 s = spotted,
//! < 25 m or > 75 m starts the retail 30 s timer (distance + timer on the objective line); the warehouse and the
//! club interiors are roofs in the PSP height map -> everything happens OUTSIDE: the 'door' is a marker at the
//! warehouse's west wall, the guards / girls / push-back VKs / the pimp + 2 men stand at PSP street spots next to
//! the retail places (constants below); the key = walk onto the pimp's body; a girl joins when the player walks
//! up to her and presses D-pad up (s35 homie35: retail recruit button, one press = all in range), rides in the player's car (hidden) like Troy; girls can't die (KIND_ALLY);
//! every VK uses the VK_X_M_Thug1-01 look, all girls PD_W_F_HO-01 (RAM); no exit-attack car, no voice lines.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::fxcard::ParticleCard;
use crate::game::Game;
use crate::peds::{KIND_ALLY, KIND_THUG, Peds};
use crate::world::World;

/// retail mission_add("vk01", ..., 0, VK1_PROPS_REWARD = 0, ...): no cash / respect
pub const REWARD: (i32, i32) = (0, 0);
/// QA build with STILWATER_QA_VK01: LOAD GAME (a save with tss02 done) -> vk01 to the end (Qa below)
pub const QA_VK01: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_VK01").is_some();
/// + STILWATER_QA_VK01LOSE: the first try lets the kidnapper get away (MSN_VK01_FAIL_TOO_FAR screen), then retry
/// + STILWATER_QA_VK01DRIVE: the player's car really drives the chase (steers along the kidnapper's trail), no teleports behind him
const QA_CHASE35: bool = QA_VK01 && option_env!("STILWATER_QA_VK01DRIVE").is_some();
/// + STILWATER_QA_VK01CAR (s35 homie35): the girls are recruited from the car
const QA_CAR: bool = QA_VK01 && option_env!("STILWATER_QA_VK01CAR").is_some();
const QA_LOSE: bool = QA_VK01 && option_env!("STILWATER_QA_VK01LOSE").is_some();
const TRIGGER_R: f32 = 1.6;
/// retail vk01_$t_start_chase sphere radius
const CHASE_R: f32 = 70.0;
/// tailing (retail distance_display_on(kidnapper, 10, 10000, 25, 75) + VK1_tailing_time_allowance_secs = 30)
const TOO_CLOSE: f32 = 10.0;
const TOO_CLOSE_FOR: f32 = 2.0;
const CLOSE: f32 = 25.0;
const FAR: f32 = 75.0;
const TAIL_TIME: f32 = 30.0;
/// no tailing checks right after the car pulls away (GUESSED)
const GRACE: f32 = 5.0;
/// kidnapper car speeds (retail override 45 / 30 'mph'; GUESSED m/s for the PSP streets)
const SPEED: f32 = 13.0;
const SPEED_FAR: f32 = 8.0;
/// enemies notice the player within this (retail hearing distance 15-20 m)
const NOTICE_R: f32 = 20.0;
const RIDE_R: f32 = 12.0;
const CATCH_UP: f32 = 35.0;
const DROP_R: f32 = 5.0;
const KEY_R: f32 = 1.8;
const LOSE_AT: f32 = 0.1;
/// chase id of the kidnapper's car (cars.rs Car.chase; tss02 uses 1 / 2)
const CHASE_ID: u8 = 3;
/// grey paint (GUESSED; retail car_4dr_std01 variant)
const CAR_PAINT: [f32; 3] = [0.35, 0.36, 0.38];
/// PSP street spots (engine space, y = street; GUESSED next to the retail interior navs, checked on the PSP height
/// map with tools/vkgrid.py): the warehouse 'door' (west wall), the guards, the girls, the push-back VKs, the
/// kidnapper's parked car, the pimp + his men on the street west of Tee'N'Ay.
const DOOR: [f32; 3] = [-60.0, -4.0, -152.0];
const GUARDS: [[f32; 3]; 4] = [[-66.0, -4.0, -156.0], [-70.0, -4.0, -150.0], [-68.0, -4.0, -162.0], [-72.0, -4.0, -144.0]];
const GIRLS: [[f32; 3]; 3] = [[-62.0, -4.0, -152.0], [-62.0, -4.0, -150.0], [-62.0, -4.0, -154.0]];
const PUSHBACK: [[f32; 3]; 4] = [[-76.0, -4.0, -138.0], [-80.0, -4.0, -140.0], [-72.0, -4.0, -136.0], [-84.0, -4.0, -136.0]];
const CAR_END: [f32; 3] = [-68.0, -4.0, -146.0];
const KEYMAN: [f32; 3] = [54.0, -4.0, -228.0];
const CLUB: [[f32; 3]; 2] = [[50.0, -4.0, -230.0], [48.0, -4.0, -216.0]];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// marker at mission_start_vk01 (the church)
    Ready,
    /// "Get a car and follow the kidnapper." (the car waits)
    Follow,
    /// the car drives, "Follow the kidnapper, but don't get too close."
    Chase,
    /// at the warehouse: guards, the locked door
    Door,
    /// "Go to Tee'N'Ay and kill the pimp with the key."
    Keyman,
    /// "Grab the key."
    Key,
    /// "Go back to the warehouse and release the girls."
    Release,
    /// girls out: rescue them, "Take the girls back to the church."
    Rescue,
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

struct Actor {
    look: usize,
    role: String,
}

pub struct Vk01 {
    txt: String,
    navs: Vec<(String, Vec3, f32)>,
    actors: Vec<Actor>,
    strings: Vec<(String, String)>,
    car_file: Option<String>,
    path: Vec<Vec3>,
    pub phase: Phase,
    pub t: f32,
    armed: bool,
    pub tries: u32,
    pub run_t: f32,
    pub msg: Option<(String, String, f32, bool)>,
    blip_on: bool,
    car_model: Option<usize>,
    /// distance along the path, the car's segment
    along: f32,
    seg: usize,
    /// tailing: (state 0 good / 1 close / 2 far, timer left, too-close time)
    tail: (u8, f32, f32),
    /// peds.list indices
    guards: Vec<usize>,
    club: Vec<usize>,
    keyman: Option<usize>,
    pushback: Vec<usize>,
    girls: [Option<usize>; 3],
    joined: [bool; 3],
    in_car: [bool; 3],
    noticed: [bool; 3],
    key_at: Option<Vec3>,
    said: bool,
    /// s21 story21 (USER 19:35 'drives through obstacles'): the kidnapper's car drives with the car physics:
    /// (stuck, reverse, blocked, avoid) timers, collider-overlap frames (logged), nudges to the next node
    drv: (f32, f32, f32, f32),
    overlaps: u32,
    nudges: u32,
    /// s35 drive35: (where, for how long) the car has not got 12 m further: bouncing off something never counted as stuck
    stall: (Vec3, f32),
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

fn wrap_a(mut a: f32) -> f32 {
    // s21 story21
    while a > core::f32::consts::PI {
        a -= core::f32::consts::TAU;
    }
    while a < -core::f32::consts::PI {
        a += core::f32::consts::TAU;
    }
    a
}

fn chase_index(cs: &crate::cars::Cars) -> Option<usize> {
    cs.list.iter().position(|c| c.chase == CHASE_ID)
}

impl Vk01 {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("vk01.pak")?;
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
                Some("actor") if t.len() >= 5 => actors.push(Actor { look: t[2].parse().unwrap_or(0), role: String::from(t[3]) }),
                Some("car") if t.len() >= 2 => car_file = Some(String::from(t[1])),
                _ => {}
            }
        }
        let mut m = Self {
            txt,
            navs,
            actors,
            strings,
            car_file,
            path: Vec::new(),
            phase: Phase::Ready,
            t: 0.0,
            armed: false,
            tries: 0,
            run_t: 0.0,
            msg: None,
            blip_on: false,
            car_model: None,
            along: 0.0,
            seg: 0,
            tail: (0, 0.0, 0.0),
            guards: Vec::new(),
            club: Vec::new(),
            keyman: None,
            pushback: Vec::new(),
            girls: [None; 3],
            joined: [false; 3],
            in_car: [false; 3],
            noticed: [false; 3],
            key_at: None,
            said: false,
            drv: (0.0, 0.0, 0.0, 0.0),
            overlaps: 0,
            nudges: 0,
            stall: (Vec3::ZERO, 0.0),
        };
        // the kidnapper's route: his car's nav, the 49 retail path nodes, parking001, the PSP parking spot
        let mut path = Vec::new();
        if let Some((p, _)) = m.nav("vk01_$n_car_kidnapper") {
            path.push(p);
        }
        for i in 0..=48 {
            if let Some((p, _)) = m.nav(&format!("vk01_$npath{i:03}")) {
                path.push(p);
            }
        }
        if let Some((p, _)) = m.nav("vk01_$n_parking001") {
            path.push(p);
        }
        // s35 drive35: round the two concrete blocks before the parking spot (solid on the fine map since s33: the car rammed the first one for ever)
        path.push(Vec3::new(-53.0, -4.0, -119.0));
        path.push(Vec3::new(-64.5, -4.0, -131.0));
        path.push(v3(CAR_END));
        m.path = path;
        if m.nav("mission_start_vk01").is_none() || m.path.len() < 10 {
            log("vk01: vk01.pak has no mission_start_vk01 / path - no vk01");
            return None;
        }
        log(&format!("vk01: ready, {} navs, {} actors, {} strings, path {} nodes, car {:?}", m.navs.len(), m.actors.len(), m.strings.len(), m.path.len(), m.car_file));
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
            "MSN_VK01_DISPLAY_NAME" => "Aisha's Favor",
            "MSN_VK01_FOLLOW" => "Get a car and follow the kidnapper.",
            "MSN_VK01_FOLLOW2" => "Follow the kidnapper, but don't get too close.",
            "MSN_VK01_CLOSE" => "Back off before he notices you.",
            "MSN_VK01_FAR" => "Catch up before he gets away.",
            "MSN_VK01_GOOD" => "You're good, hold this distance.",
            "MSN_VK01_RESCUE_GIRLS_3" => "Take out any resistance, but do not harm the girls.",
            "MSN_VK01_KILL_KEYMAN" => "Go to Tee'N'Ay and kill the pimp with the key.",
            "MSN_VK01_GET_KEY" => "Grab the key.",
            "MSN_VK01_RELEASE_HOS" => "Go back to the warehouse and release the girls.",
            "MSN_VK01_RETURN_TO_SR" => "Take the girls back to the church.",
            "MSN_VK01_GIRLS_LEFT" => "Don't leave anyone behind.",
            "MSN_VK01_FAIL_TOO_CLOSE" => "You got too close.",
            "MSN_VK01_FAIL_TOO_FAR" => "You've lost him.",
            "MISSION_FAILURE_DIED_TEXT" => "You died.",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn objective(&mut self, key: &str) {
        let t = self.s(key);
        log(&format!("vk01: objective {key} '{t}'"));
        self.say(&t, "", 7.0, false); // retail mission_help_table Duration 7.0
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.phase == Phase::Ready).then(|| self.nav("mission_start_vk01").map(|n| n.0)).flatten()
    }

    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Ready | Phase::Done)
    }

    /// Kill markers: the living pimp (Keyman), the attacking VKs otherwise.
    pub fn kill_markers<'a>(&'a self, peds: &'a Peds) -> impl Iterator<Item = Vec3> + 'a {
        let k = self.keyman.filter(|&i| self.phase == Phase::Keyman && !peds.is_dead(i));
        k.into_iter().filter_map(move |i| peds.pos_of(i))
    }

    /// Location markers (purple columns): the door, the key, the drop-off.
    pub fn cards(&self, time: f32, out: &mut Vec<ParticleCard>) {
        let at = match self.phase {
            Phase::Door | Phase::Release => Some(v3(DOOR)),
            Phase::Key => self.key_at,
            Phase::Rescue if self.joined.iter().all(|j| *j) => self.nav("vk01_$n_ho_drop_off").map(|n| n.0),
            _ => None,
        };
        if let Some(m) = at {
            let pulse = 0.75 + 0.25 * (time * 3.0).sin();
            let c = if self.phase == Phase::Key { [0.2 * pulse, 0.9 * pulse, 0.3 * pulse, 1.0] } else { [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0] };
            out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [c[0] * 0.9, c[1] * 0.9, c[2] * 0.9, 1.0], additive: true, ..ParticleCard::default() });
        }
    }

    fn blip(&self, car: Option<Vec3>) -> Option<(f32, f32)> {
        let p = match self.phase {
            Phase::Ready => self.nav("mission_start_vk01").map(|n| n.0),
            Phase::Follow | Phase::Chase => car.or_else(|| self.nav("vk01_car_gps").map(|n| n.0)),
            Phase::Door | Phase::Release => Some(v3(DOOR)),
            Phase::Keyman => Some(v3(KEYMAN)),
            Phase::Key => self.key_at,
            Phase::Rescue => {
                if self.joined.iter().all(|j| *j) {
                    self.nav("vk01_$n_ho_drop_off").map(|n| n.0)
                } else {
                    Some(v3(GIRLS[0]))
                }
            }
            Phase::Done => None,
        };
        p.map(|p| (p.x, p.z))
    }

    /// Once per frame after tss02 is done (on foot AND in a car; not in a store menu / pause).
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_out: bool, dt: f32) -> Frame {
        let mut out = Frame::default();
        let inside = crate::interior::inside() || crate::interior::busy();
        let _ = driving;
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
                    log(&format!("vk01: start (marker), try {}", self.tries + 1));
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
        // the girls: follow on foot, ride in the player's car (hidden), catch up when far behind
        let side = crate::sr1::right(crate::sr1::forward(game.facing));
        for k in 0..3 {
            let (Some(gi), true) = (self.girls[k], self.joined[k]) else { continue };
            let off = [1.0f32, -1.0, 0.0][k];
            if game.in_car && !self.in_car[k] && peds.pos_of(gi).is_some_and(|p| flat(p, game.player) < RIDE_R) {
                self.in_car[k] = true;
                match k {
                    0 => peds.hidden = Some(gi),
                    1 => peds.hidden2 = Some(gi),
                    _ => peds.hidden3 = Some(gi),
                }
                log(&format!("vk01: girl {k} gets in the car"));
            } else if !game.in_car && self.in_car[k] {
                self.in_car[k] = false;
                match k {
                    0 => peds.hidden = None,
                    1 => peds.hidden2 = None,
                    _ => peds.hidden3 = None,
                }
                peds.put(gi, world, crate::homie35::beside_car(k, game.player, game.facing), game.facing); // s35 homie35 (girl 0 stood in the middle of the car)
            }
            if self.in_car[k] {
                peds.put(gi, world, game.player, game.facing);
            } else {
                if peds.pos_of(gi).is_some_and(|p| flat(p, game.player) > CATCH_UP) {
                    let back = crate::sr1::forward(game.facing) * -3.0 + side * off;
                    peds.put(gi, world, game.player + back, game.facing);
                    log(&format!("vk01: girl {k} caught up (was > {CATCH_UP} m behind)"));
                }
                let target = game.player + side * (off * 0.9) - crate::sr1::forward(game.facing) * if k == 2 { 1.2 } else { 0.0 };
                peds.follow_player(gi, world, target, dt);
            }
        }
        // VKs: a group comes for the player when he is near any of them or one is hurt; the fight
        let groups: [&Vec<usize>; 3] = [&self.guards, &self.club, &self.pushback];
        let mut wake: [bool; 3] = [false; 3];
        for (g, list) in groups.iter().enumerate() {
            if self.noticed[g] || list.is_empty() {
                continue;
            }
            let mut all: Vec<usize> = (*list).clone();
            if g == 1 {
                all.extend(self.keyman);
            }
            let near = all.iter().any(|&e| !peds.is_dead(e) && peds.pos_of(e).is_some_and(|p| flat(p, game.player) < NOTICE_R));
            let hit = all.iter().any(|&e| !peds.idle_thug(e) && !peds.is_dead(e));
            wake[g] = near || hit;
        }
        for g in 0..3 {
            if wake[g] {
                self.noticed[g] = true;
                let mut all: Vec<usize> = [&self.guards, &self.club, &self.pushback][g].clone();
                if g == 1 {
                    all.extend(self.keyman);
                }
                for e in all {
                    peds.activate(e);
                }
                log(&format!("vk01: {} attack, free {} KiB, largest {} KiB", ["warehouse guards", "the pimp + his men", "push-back VKs"][g], free().0, free().1));
            }
        }
        let fighting = self.guards.iter().chain(self.club.iter()).chain(self.pushback.iter()).chain(self.keyman.iter()).any(|&e| !peds.is_dead(e) && !peds.idle_thug(e));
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
            return self.end(peds, cars.as_deref_mut(), game, End::Failed, &line, out);
        }
        let mut car_pos = None;
        match self.phase {
            Phase::Follow => {
                if let Some(c) = cars.as_deref().and_then(|cs| chase_index(cs).and_then(|i| cs.car(i))) {
                    car_pos = Some(c.pos);
                }
                let start = self.nav("vk01_$n_start_chase").map_or(self.path[0], |n| n.0);
                if flat(game.player, start) < CHASE_R && self.t > 1.0 {
                    log(&format!("vk01: chase starts (player {} m from the start_chase nav, in car {}) after {:.1} s", flat(game.player, start) as i32, game.in_car, self.run_t));
                    self.phase = Phase::Chase;
                    self.t = 0.0;
                    self.along = 0.0;
                    self.seg = 0;
                    self.drv = (0.0, 0.0, 0.0, 0.0);
                    self.overlaps = 0;
                    self.nudges = 0;
                    self.tail = (0, 0.0, 0.0);
                    self.said = false;
                    self.objective("MSN_VK01_FOLLOW2");
                }
            }
            Phase::Chase => {
                let Some(cs) = cars.as_deref_mut() else {
                    return out;
                };
                let Some(ci) = chase_index(cs) else {
                    log("vk01: the kidnapper's car is gone - chase skipped");
                    self.arrive(world, peds, game, None);
                    return out;
                };
                let cp = cs.car(ci).map_or(self.path[0], |c| c.pos);
                let d = flat(cp, game.player);
                let speed = if d > FAR { SPEED_FAR } else { SPEED };
                // QA_LOSE: the first try stops the player's car (the kidnapper gets away)
                let arrived = self.drive_car(cs, ci, world, peds, speed, dt);
                car_pos = cs.car(ci).map(|c| c.pos);
                if arrived {
                    log(&format!("vk01: the kidnapper arrived at the warehouse after {:.1} s (player {} m behind; car physics: collider-overlap frames {}, nudges {})", self.t, d as i32, self.overlaps, self.nudges)); // s21 story21
                    self.arrive(world, peds, game, Some(cs));
                } else if self.t > GRACE {
                    // tailing (retail on_tailing_*): 0 good, 1 close, 2 far
                    if d < TOO_CLOSE {
                        self.tail.2 += dt;
                    } else {
                        self.tail.2 = 0.0;
                    }
                    if self.tail.2 > TOO_CLOSE_FOR {
                        let line = self.s("MSN_VK01_FAIL_TOO_CLOSE");
                        log(&format!("vk01: spotted ({} m)", d as i32));
                        return self.end(peds, Some(cs), game, End::Failed, &line, out);
                    }
                    let st = if d < CLOSE { 1 } else if d > FAR { 2 } else { 0 };
                    if st != self.tail.0 {
                        self.tail.0 = st;
                        self.tail.1 = TAIL_TIME;
                        let key = ["MSN_VK01_GOOD", "MSN_VK01_CLOSE", "MSN_VK01_FAR"][st as usize];
                        log(&format!("vk01: tailing {} ({} m)", ["good", "close", "far"][st as usize], d as i32));
                        let t = self.s(key);
                        self.say(&t, "", 4.0, false);
                    }
                    if st != 0 {
                        self.tail.1 -= dt;
                        if self.tail.1 <= 0.0 {
                            let key = if st == 1 { "MSN_VK01_FAIL_TOO_CLOSE" } else { "MSN_VK01_FAIL_TOO_FAR" };
                            let line = self.s(key);
                            log(&format!("vk01: tailing timer ran out ({}, {} m)", ["", "close", "far"][st as usize], d as i32));
                            return self.end(peds, Some(cs), game, End::Failed, &line, out);
                        }
                    }
                    // the retail distance display + hud timer on the objective line
                    let head = match &self.msg {
                        Some(m) if m.2 > 1.0 => m.0.clone(),
                        _ => self.s("MSN_VK01_FOLLOW2"),
                    };
                    let line = if st != 0 { format!("{} m   0:{:02}", d as i32, self.tail.1.max(0.0) as i32) } else { format!("{} m", d as i32) };
                    let left = self.msg.as_ref().map_or(1.0, |m| m.2.max(1.0));
                    self.say(&head, &line, left, false);
                }
            }
            Phase::Door => {
                if !game.in_car && flat(game.player, v3(DOOR)) < TRIGGER_R {
                    log(&format!("vk01: at the locked door after {:.1} s: the pimp has the key", self.run_t));
                    self.spawn_club(world, peds);
                    self.phase = Phase::Keyman;
                    self.t = 0.0;
                    self.objective("MSN_VK01_KILL_KEYMAN");
                }
            }
            Phase::Keyman => {
                if let Some(k) = self.keyman.filter(|&k| peds.is_dead(k)) {
                    self.key_at = peds.pos_of(k);
                    log(&format!("vk01: the pimp is dead after {:.1} s, key at {:?}", self.run_t, self.key_at));
                    self.phase = Phase::Key;
                    self.t = 0.0;
                    self.objective("MSN_VK01_GET_KEY");
                } else if self.keyman.is_none() {
                    self.key_at = Some(v3(KEYMAN));
                    self.phase = Phase::Key;
                }
            }
            Phase::Key => {
                if let Some(k) = self.key_at {
                    if !game.in_car && flat(game.player, k) < KEY_R {
                        log(&format!("vk01: got the key after {:.1} s", self.run_t));
                        self.phase = Phase::Release;
                        self.t = 0.0;
                        self.objective("MSN_VK01_RELEASE_HOS");
                    }
                }
            }
            Phase::Release => {
                if !game.in_car && flat(game.player, v3(DOOR)) < TRIGGER_R {
                    log(&format!("vk01: door opened after {:.1} s: the girls come out", self.run_t));
                    self.spawn_girls(world, peds, game);
                    self.phase = Phase::Rescue;
                    self.t = 0.0;
                    // s35 homie35: retail mission_help_table_nag("vk01_recruit") = MSN_VK01_RESCUE_GIRLS "Press <recruit> to rescue
                    // the girls." = the prompt (shop.rs build_recruit), shown as long as they can be recruited
                    self.say("", "", 0.0, false); // the old objective goes
                    self.said = false;
                    crate::homie35::load_whistle();
                }
            }
            Phase::Rescue => {
                // s35 homie35: the recruit button (D-pad up), one press = everyone in range, on foot or from the car. Was: a girl
                // joined when the player came within 3 m; they come out 2 m from him, so all three joined at once, unseen.
                let hit = crate::homie35::take_press();
                if hit {
                    crate::homie35::whistle();
                }
                // away from girls that still wait: retail nag
                let left = (0..3).any(|k| !self.joined[k] && self.girls[k].is_some());
                if left && flat(game.player, v3(DOOR)) > 15.0 {
                    if !self.said {
                        self.said = true;
                        self.objective("MSN_VK01_GIRLS_LEFT");
                    }
                } else if left {
                    self.said = false;
                }
                for k in 0..3 {
                    let Some(gi) = self.girls[k] else { continue };
                    if hit && !self.joined[k] && peds.pos_of(gi).is_some_and(|p| crate::homie35::in_range(game, p)) {
                        self.joined[k] = true;
                        self.said = false;
                        log(&format!("vk01: girl {k} rescued ({} of 3, recruit button, in car {})", self.joined.iter().filter(|j| **j).count(), game.in_car));
                        if self.pushback.is_empty() {
                            // retail vk01_ho_recruited: the first rescue brings the push-back VKs
                            self.spawn_pushback(world, peds);
                        }
                        if self.joined.iter().all(|j| *j) {
                            self.objective("MSN_VK01_RETURN_TO_SR");
                        }
                    }
                }
                if self.joined.iter().all(|j| *j) {
                    if let Some((c, _)) = self.nav("vk01_$n_ho_drop_off") {
                        let near = |k: usize| self.in_car[k] || self.girls[k].and_then(|g| peds.pos_of(g)).is_some_and(|p| flat(p, c) < 8.0);
                        if flat(game.player, c) < DROP_R {
                            if near(0) && near(1) && near(2) {
                                log(&format!("vk01: the girls dropped off at the church after {:.1} s", self.run_t));
                                return self.end(peds, cars.as_deref_mut(), game, End::Win, "", out);
                            } else if !self.said {
                                self.said = true;
                                self.objective("MSN_VK01_GIRLS_LEFT");
                            }
                        } else {
                            self.said = false;
                        }
                    }
                }
            }
            _ => {}
        }
        // radar: the objective blip, the living attackers
        crate::hud::set_mission_blip(self.blip(car_pos));
        let mut b = [(0.0f32, 0.0f32); 8];
        let mut n = 0;
        for &e in self.guards.iter().chain(self.club.iter()).chain(self.pushback.iter()).chain(self.keyman.iter()) {
            if n < 8 && !peds.is_dead(e) && !peds.idle_thug(e) {
                if let Some(p) = peds.pos_of(e) {
                    b[n] = (p.x, p.z);
                    n += 1;
                }
            }
        }
        if self.phase == Phase::Keyman && n < 8 {
            if let Some(p) = self.keyman.and_then(|k| peds.pos_of(k)) {
                b[n] = (p.x, p.z);
                n += 1;
            }
        }
        crate::hud::set_target_blips(&b[..n]);
        out
    }

    /// s21 story21 (USER 19:35: the car 'is just driving through obstacles'): the kidnapper's car drives the
    /// retail path with the PLAYER's car physics (cars.rs drive: height-map walls / colliders, other cars), steering
    /// at a point 10 m ahead on the path, throttle to `target` m/s, slower in sharp corners, braking behind cars /
    /// peds in its lane (swerves after 3 s blocked), reverses when stuck; > 10 s stuck or > 30 m off the path ->
    /// nudged to the next node (logged). True = parked at the end of the path.
    #[allow(clippy::too_many_arguments)]
    fn drive_car(&mut self, cs: &mut crate::cars::Cars, ci: usize, world: &World, peds: &Peds, target: f32, dt: f32) -> bool {
        let Some(c) = cs.car(ci).copied() else { return true };
        let n = self.path.len();
        // progress: past the next node (or within 6 m of it)
        while self.seg + 1 < n {
            let (a, b) = (self.path[self.seg], self.path[self.seg + 1]);
            let ab = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
            let past = Vec3::new(c.pos.x - b.x, 0.0, c.pos.z - b.z).dot(ab) > 0.0;
            if flat(c.pos, b) < 6.0 || past {
                self.seg += 1;
            } else {
                break;
            }
        }
        let last = self.path[n - 1];
        let dl = flat(c.pos, last);
        if self.seg + 1 >= n || (self.seg + 2 >= n && dl < 5.0) {
            cs.drive(ci, world, 0.0, 0.0, 1.0, false, dt, None);
            return dl < 8.0 && c.speed.abs() < 1.5 || dl < 3.0;
        }
        // look-ahead point 10 m along the path from the next node backwards
        let (a, b) = (self.path[self.seg], self.path[self.seg + 1]);
        let ab = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        let len = ab.length().max(0.01);
        let along = (Vec3::new(c.pos.x - a.x, 0.0, c.pos.z - a.z).dot(ab) / len).clamp(0.0, len);
        let mut left = 10.0f32;
        let (mut s, mut at, mut aim) = (self.seg, along, b);
        while s + 1 < n {
            let (p, q) = (self.path[s], self.path[s + 1]);
            let l = flat(p, q).max(0.01);
            if at + left <= l {
                aim = p + (q - p) * ((at + left) / l);
                break;
            }
            left -= l - at;
            at = 0.0;
            s += 1;
            aim = q;
        }
        let off = {
            let cp = a + (b - a) * (along / len);
            flat(cp, c.pos)
        };
        // corner ahead: slow down
        let mut want_v = target;
        if self.seg + 2 < n {
            let bc = self.path[self.seg + 2] - b;
            let turn = wrap_a(bc.x.atan2(bc.z) - ab.x.atan2(ab.z)).abs();
            if turn > 0.7 && flat(c.pos, b) < 18.0 {
                want_v = want_v.min(6.5);
            }
        }
        // the lane ahead: other cars, peds
        let fw = Vec3::new(c.yaw.sin(), 0.0, c.yaw.cos());
        let rt = Vec3::new(fw.z, 0.0, -fw.x);
        let mut block = f32::MAX;
        for (j, o) in cs.list.iter().enumerate() {
            if j == ci {
                continue;
            }
            let r = Vec3::new(o.pos.x - c.pos.x, 0.0, o.pos.z - c.pos.z);
            let (ah, lat) = (r.dot(fw), r.dot(rt).abs());
            if ah > 0.0 && ah < 14.0 && lat < 2.4 && (o.pos.y - c.pos.y).abs() < 3.0 {
                block = block.min(ah);
            }
        }
        for (j, pd) in peds.list.iter().enumerate() {
            if peds.is_dead(j) || peds.hidden == Some(j) || peds.hidden2 == Some(j) || peds.hidden3 == Some(j) {
                continue;
            }
            let r = Vec3::new(pd.pos.x - c.pos.x, 0.0, pd.pos.z - c.pos.z);
            let (ah, lat) = (r.dot(fw), r.dot(rt).abs());
            if ah > 0.0 && ah < 10.0 && lat < 1.6 && (pd.pos.y - c.pos.y).abs() < 3.0 {
                block = block.min(ah);
            }
        }
        let (mut stuck, mut rev, mut blocked, mut avoid) = self.drv;
        if avoid > 0.0 {
            avoid -= dt;
            aim += rt * 3.5; // swerve right round a parked car / a standing ped
        } else if block < 14.0 {
            want_v = if block < 7.0 { 0.0 } else { want_v.min(4.0) };
            blocked += dt;
            if blocked > 3.0 {
                blocked = 0.0;
                avoid = 2.5;
                log(&format!("vk01: kidnapper car blocked {:.0} m ahead at {:?} - swerves", block, c.pos));
            }
        } else {
            blocked = 0.0;
        }
        let to = aim - c.pos;
        let diff = wrap_a(to.x.atan2(to.z) - c.yaw);
        let mut steer = (-diff * 2.0).clamp(-1.0, 1.0);
        let (mut thr, mut brk) = (((want_v - c.speed) * 0.35).clamp(0.0, 1.0), 0.0f32);
        if c.speed > want_v + 1.0 {
            brk = ((c.speed - want_v) * 0.25).clamp(0.2, 1.0);
            thr = 0.0;
        }
        if want_v == 0.0 {
            thr = 0.0;
            brk = 1.0;
        }
        // stuck (pushing into a wall / collider): reverse with the wheel the other way
        if thr > 0.2 && c.speed.abs() < 0.8 {
            stuck += dt;
        } else if c.speed.abs() > 2.0 {
            stuck = 0.0;
        }
        if stuck > 1.5 && rev <= 0.0 {
            rev = 1.3;
        }
        if rev > 0.0 {
            rev -= dt;
            thr = 0.0;
            brk = 1.0;
            steer = -steer;
        }
        // s35 drive35
        if flat(c.pos, self.stall.0) > 12.0 || want_v == 0.0 {
            self.stall = (c.pos, 0.0);
        } else {
            self.stall.1 += dt;
        }
        if self.stall.1 > 15.0 {
            stuck = 11.0;
            self.stall.1 = 0.0;
        }
        if stuck > 10.0 || off > 30.0 {
            // last resort: onto the next node (never seen on the retail path in QA if this stays 0)
            let q = self.path[(self.seg + 1).min(n - 1)];
            let y = world.height_near(q.x, q.z, q.y + 0.5).filter(|h| (h - q.y).abs() < 1.5).unwrap_or(q.y);
            self.nudges += 1;
            log(&format!("vk01: kidnapper car stuck {:.1} s / {:.0} m off the path at {:?} - nudged to node {} {q:?} (nudge {})", stuck, off, c.pos, self.seg + 1, self.nudges));
            if let Some(m) = cs.list.get_mut(ci) {
                m.pos = Vec3::new(q.x, y, q.z);
                m.yaw = ab.x.atan2(ab.z);
                m.speed = 0.0;
                m.vel = Vec3::ZERO;
                m.spin = 0.0;
            }
            stuck = 0.0;
            rev = 0.0;
        } else {
            cs.drive(ci, world, steer, thr, brk, false, dt, None);
        }
        self.drv = (stuck, rev, blocked, avoid);
        // QA/log: the car body inside a wall / collider (the height map 1.5 m over its floor at its centre)
        if let Some(p) = cs.car(ci).map(|c| c.pos) {
            if world.height_near(p.x, p.z, p.y + 0.5).is_some_and(|h| h > p.y + 1.5) {
                self.overlaps += 1;
                if self.overlaps < 20 || self.overlaps % 100 == 0 {
                    log(&format!("vk01: kidnapper car overlaps a collider at {p:?} (frame count {})", self.overlaps));
                }
            }
        }
        false
    }


    /// Start: mission looks, the kidnapper's car at its nav, the player at the post-cutscene warp.
    fn start(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars: Option<&mut crate::cars::Cars>) -> bool {
        self.tries += 1;
        let (f0, l0) = free();
        log(&format!("vk01: start try {}, free {f0} KiB, largest {l0} KiB, ped looks {} (mission {})", self.tries, peds.looks(), peds.mission));
        crate::hud::set_mission_blip(None);
        let mut txt = self.txt.clone();
        txt.push_str("\nranged 1\n");
        if !peds.mission_begin(&txt) {
            log("vk01: no vk01 looks (vk01_<n>.pak) - abort, street looks back");
            peds.street_reload();
            self.tries -= 1;
            self.armed = false;
            self.blip_on = false;
            return false;
        }
        let (f1, l1) = free();
        log(&format!("vk01: looks loaded ({} looks), free {f1} KiB, largest {l1} KiB", peds.looks()));
        log("vk01: cutscene VK01_scene01 skipped (not built for the PSP: RAM)");
        self.guards.clear();
        self.club.clear();
        self.pushback.clear();
        self.keyman = None;
        self.girls = [None; 3];
        self.joined = [false; 3];
        self.in_car = [false; 3];
        self.noticed = [false; 3];
        self.key_at = None;
        self.run_t = 0.0;
        // the kidnapper's car (its own model, vk01_car_0.pak)
        if let Some(cs) = cars {
            if self.car_model.is_none() {
                self.car_model = self.car_file.as_deref().and_then(|f| cs.add_model(f, "car_4dr_std01"));
            }
            let (f2, l2) = free();
            log(&format!("vk01: kidnapper car model {:?} ({:?}), free {f2} KiB, largest {l2} KiB", self.car_model, self.car_file));
            let model = self.car_model.unwrap_or(0);
            let (p, yaw) = (self.path[0], {
                let d = self.path[1] - self.path[0];
                d.x.atan2(d.z)
            });
            match cs.spawn_kept(world, model, p, yaw, CAR_PAINT) {
                Some(i) => {
                    if let Some(c) = cs.list.get_mut(i) {
                        c.chase = CHASE_ID;
                    }
                    log(&format!("vk01: kidnapper car at {p:?} (car {i}, model {model})"));
                }
                None => log("vk01: kidnapper car NOT spawned"),
            }
        } else {
            log("vk01: no cars (RAM) - no kidnapper car, the chase is skipped");
        }
        // retail teleport("#PLAYER#", "vk01_$n_post_cut_warp")
        if let Some((p, yaw)) = self.nav("vk01_$n_post_cut_warp") {
            let at = crate::game::place(world, p);
            let mut f = yaw + core::f32::consts::PI;
            if f > core::f32::consts::PI {
                f -= core::f32::consts::TAU;
            }
            game.teleport(at, f);
        }
        game.health = 1.0;
        self.phase = Phase::Follow;
        self.t = 0.0;
        let (name, follow) = (self.s("MSN_VK01_DISPLAY_NAME"), self.s("MSN_VK01_FOLLOW"));
        log(&format!("vk01: objective MSN_VK01_FOLLOW '{follow}'"));
        self.say(&name, &follow, 7.0, false);
        crate::hud::set_static_pois(false);
        true
    }

    /// The car is at the warehouse (retail cutscene vk01_kidnapper skipped): the guards outside, the door marker.
    fn arrive(&mut self, world: &World, peds: &mut Peds, game: &Game, cs: Option<&mut crate::cars::Cars>) {
        log("vk01: cutscene vk01_kidnapper skipped (not built for the PSP: RAM)");
        if let Some(cs) = cs {
            if let Some(ci) = chase_index(cs) {
                if let Some(c) = cs.list.get_mut(ci) {
                    c.speed = 0.0;
                    c.chase = 0; // parked now (keep = true: not despawned while the mission runs)
                }
            }
        }
        let look = self.actors.iter().find(|a| a.role == "guard").map_or(0, |a| a.look);
        for g in GUARDS {
            let p = crate::game::place(world, v3(g));
            let to = p - v3(DOOR);
            peds.mission_spawn(world, p, to.x.atan2(to.z), look, KIND_THUG);
            self.guards.push(peds.list.len() - 1);
        }
        self.phase = Phase::Door;
        self.t = 0.0;
        self.objective("MSN_VK01_RESCUE_GIRLS_3");
        log(&format!("vk01: {} guards at the warehouse, player {:?}, free {} KiB, largest {} KiB", self.guards.len(), game.player, free().0, free().1));
    }

    fn spawn_club(&mut self, world: &World, peds: &mut Peds) {
        let klook = self.actors.iter().find(|a| a.role == "keyman").map_or(1, |a| a.look);
        let clook = self.actors.iter().find(|a| a.role == "club").map_or(0, |a| a.look);
        let p = crate::game::place(world, v3(KEYMAN));
        peds.mission_spawn(world, p, 1.57, klook, KIND_THUG);
        self.keyman = Some(peds.list.len() - 1);
        for c in CLUB {
            let p = crate::game::place(world, v3(c));
            peds.mission_spawn(world, p, 1.57, clook, KIND_THUG);
            self.club.push(peds.list.len() - 1);
        }
        log(&format!("vk01: the pimp + {} men outside Tee'N'Ay, free {} KiB, largest {} KiB", self.club.len(), free().0, free().1));
    }

    fn spawn_girls(&mut self, world: &World, peds: &mut Peds, game: &Game) {
        for (k, g) in GIRLS.iter().enumerate() {
            // s36 play36: each girl her own look (was the first one's for all three); a look that did not load = the first girl's
            let first = self.actors.iter().find(|a| a.role == "girl").map_or(2, |a| a.look);
            let look = self.actors.iter().filter(|a| a.role == "girl").nth(k).map_or(first, |a| a.look);
            let look = if look < peds.looks() { look } else { first };
            let p = crate::game::place(world, v3(*g));
            let to = game.player - p;
            peds.mission_spawn(world, p, to.x.atan2(to.z), look, KIND_ALLY);
            self.girls[k] = Some(peds.list.len() - 1);
        }
        log(&format!("vk01: 3 girls out of the warehouse, free {} KiB, largest {} KiB", free().0, free().1));
    }

    fn spawn_pushback(&mut self, world: &World, peds: &mut Peds) {
        let look = self.actors.iter().find(|a| a.role == "pushback").map_or(0, |a| a.look);
        for g in PUSHBACK {
            let p = crate::game::place(world, v3(g));
            let to = v3(DOOR) - p;
            peds.mission_spawn(world, p, to.x.atan2(to.z), look, KIND_THUG);
            let i = peds.list.len() - 1;
            peds.activate(i); // retail attack(thug)
            self.pushback.push(i);
        }
        self.noticed[2] = true;
        log(&format!("vk01: {} push-back VKs attack, free {} KiB, largest {} KiB", self.pushback.len(), free().0, free().1));
    }

    fn drop_car(&mut self, cs: &mut crate::cars::Cars) {
        if let Some(m) = self.car_model.take() {
            if !cs.list.iter().any(|c| c.driven && c.model() == m) {
                cs.drop_model(m);
            } else {
                // the player drives the kidnapper's car: keep it (the model stays until the next try / mission)
                cs.list.retain(|c| c.model() != m || c.driven);
                self.car_model = Some(m);
                log("vk01: the player drives the kidnapper's car - model kept");
            }
        } else {
            cs.list.retain(|c| c.chase != CHASE_ID);
        }
        log(&format!("vk01: kidnapper car out, free {} KiB, largest {} KiB", free().0, free().1));
    }

    /// Win / fail: actors + looks + the kidnapper's car out (street looks come back through Mission::street_release).
    fn end(&mut self, peds: &mut Peds, cars: Option<&mut crate::cars::Cars>, game: &mut Game, e: End, line: &str, mut out: Frame) -> Frame {
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        peds.mission_drop();
        if let Some(cs) = cars {
            self.drop_car(cs);
        }
        self.guards.clear();
        self.club.clear();
        self.pushback.clear();
        self.keyman = None;
        self.girls = [None; 3];
        self.joined = [false; 3];
        self.in_car = [false; 3];
        out.end = Some(e);
        out.fail_line = String::from(line);
        let (f, l) = free();
        match e {
            End::Win => {
                self.phase = Phase::Done;
                game.cash += REWARD.0;
                crate::hud::set_mission_blip(None);
                log(&format!("vk01: COMPLETE after {:.1} s, cash {}, free {f} KiB, largest {l} KiB", self.run_t, game.cash));
            }
            End::Failed => {
                self.phase = Phase::Ready;
                self.armed = false;
                self.blip_on = false;
                game.health = 1.0;
                self.say("MISSION FAILED!", line, 5.0, true);
                log(&format!("vk01: FAILED ('{line}') try {}, free {f} KiB, largest {l} KiB", self.tries));
            }
        }
        out
    }

    // ---- QA helpers
    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        self.nav(name).map(|n| n.0)
    }

    /// QA: living hostile VKs that are attacking or standing (pimp first in Keyman)
    pub fn qa_targets(&self, peds: &Peds) -> Vec<Vec3> {
        let mut v: Vec<Vec3> = Vec::new();
        if self.phase == Phase::Keyman {
            v.extend(self.keyman.filter(|&k| !peds.is_dead(k)).and_then(|k| peds.pos_of(k)));
        }
        for &e in self.guards.iter().chain(self.pushback.iter()).chain(self.club.iter()) {
            if !peds.is_dead(e) {
                v.extend(peds.pos_of(e));
            }
        }
        v
    }

    pub fn qa_girls(&self, peds: &Peds) -> [Option<Vec3>; 3] {
        [0, 1, 2].map(|k| self.girls[k].filter(|_| !self.joined[k]).and_then(|g| peds.pos_of(g)))
    }

    /// s35 homie35: HUD portraits, first recruited first; three circles from the open door on (retail party_allow_max_followers)
    pub fn party35(&self, peds: &Peds, p: &mut crate::homie35::Party) {
        if self.phase != Phase::Rescue {
            return;
        }
        p.max = 3;
        for k in 0..3 {
            if let Some(g) = self.girls[k].filter(|_| self.joined[k]) {
                p.add(crate::homie35::VK01_GIRLS[k], peds.health35(g));
            }
        }
    }

    /// s35 homie35: a girl waits in range of the recruit button?
    pub fn recruits35(&self, peds: &Peds, game: &Game) -> bool {
        self.phase == Phase::Rescue && (0..3).any(|k| !self.joined[k] && self.girls[k].and_then(|g| peds.pos_of(g)).is_some_and(|p| crate::homie35::in_range(game, p)))
    }

    pub fn qa_joined(&self) -> ([bool; 3], [bool; 3]) {
        (self.joined, self.in_car)
    }

    pub fn qa_car(&self, cs: Option<&crate::cars::Cars>) -> Option<Vec3> {
        cs.and_then(|cs| chase_index(cs).and_then(|i| cs.car(i)).map(|c| c.pos))
    }

    /// s21 story21: the kidnapper car's path segment
    pub fn qa_seg(&self) -> usize {
        self.seg
    }

    pub fn qa_key(&self) -> Option<Vec3> {
        self.key_at
    }
}

// ------------------------------------------------------------------------------------------------
// s21 story21 QA (STILWATER_QA_VK01; the run LOADs a save with tss02 done, frontend via save::qa_fe):
// onto the marker -> next to a parked car + Triangle -> the car put 40 m from the start_chase nav -> the chase
// (the player's car is put 40 m behind the kidnapper every 2 s; QA_LOSE: the first try stays put = lost) ->
// out of the car, 4 m from each guard + fire -> door -> 4 m from the pimp / his men + fire -> the key -> door ->
// next to each girl -> the push-back VKs -> a car -> put at the drop-off -> complete. Shots stilwater-qa-vk_NN.bmp.

use psp::sys::CtrlButtons;

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    pub shot: Option<&'static core::ffi::CStr>,
    pub done: bool,
    lost_once: bool,
    /// s35 drive35 (STILWATER_QA_VK01DRIVE): the kidnapper's trail, the point steered at, cars put back, frames against a wall
    trail: Vec<Vec3>,
    trail_at: usize,
    puts: u32,
    /// s35 homie35: frames of the rescue step, 0 run / 1 ride / 2 out of the car / 3 back to the drop-off, frames of that part
    s35: u32,
    ride35: u8,
    r35: u32,
    /// frames standing with gas / frames left backing off, times backed off
    rev: (u32, u32),
    backs: u32,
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
    pub fn step(&mut self, frame: u32, t: &Vk01, peds: &Peds, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, game: &mut Game, world: &mut World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done || !QA_VK01 {
            return None;
        }
        let mut b = CtrlButtons::empty();
        let mut st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("vk QA f{frame}: stage {} phase {:?} t {:.1} player {:?} in car {} health {:.2} kidnapper car {:?} targets {} girls {:?} joined {:?} free {f} KiB largest {l} KiB", self.stage, t.phase, t.t, game.player, game.in_car, game.health, t.qa_car(cars.as_deref()), t.qa_targets(peds).len(), t.qa_girls(peds), t.qa_joined()));
        }
        if t.running() && game.health < 0.3 {
            log(&format!("vk QA f{frame}: health {:.2} -> 1.0 (QA)", game.health));
            game.health = 1.0;
        }
        let get_car = |tm: u32, b: &mut CtrlButtons, game: &mut Game, world: &mut World, cars: Option<&mut crate::cars::Cars>| {
            if let Some(cs) = cars {
                if cs.near(game.player, 1.6).is_some_and(|i| cs.list.get(i).is_some_and(|c| c.chase == 0 && !c.keep)) {
                    if tm % 4 == 0 {
                        *b = CtrlButtons::TRIANGLE;
                    }
                } else if tm % 40 == 0 {
                    let pl = game.player;
                    if let Some(c) = cs.list.iter().filter(|c| c.chase == 0 && !c.keep && (c.pos.y - pl.y).abs() < 2.0 && flat(c.pos, pl) < 150.0).min_by(|a, b| flat(a.pos, pl).total_cmp(&flat(b.pos, pl))).copied() {
                        let at = c.pos + Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin()) * 1.6;
                        world.stream_height(at);
                        let y = world.height_near(at.x, at.z, c.pos.y).unwrap_or(c.pos.y);
                        game.teleport(Vec3::new(at.x, y, at.z), c.yaw);
                        log(&format!("vk QA f{frame}: next to a car at {:?}", c.pos));
                    }
                }
            }
        };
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
                log(&format!("vk QA f{frame}: car put at {p:?}"));
            }
        };
        // 4 m from the nearest target, aim + fire (tss02 QA pattern)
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
                } else if let Some(m) = t.qa_nav("mission_start_vk01") {
                    if game.in_car && tm % 30 == 10 {
                        b = CtrlButtons::TRIANGLE;
                    }
                    if !game.in_car && tm == 150 {
                        walk_to(game, world, m + Vec3::new(6.0, 0.0, 0.0));
                        let d = m - game.player;
                        game.facing = face(d);
                        game.camera_yaw = game.facing;
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_01.bmp");
                        log(&format!("vk QA f{frame}: 6 m from the vk01 marker"));
                    }
                    if !game.in_car && tm >= 240 && tm % 120 == 0 {
                        walk_to(game, world, m);
                        log(&format!("vk QA f{frame}: on the vk01 marker {:?}", game.player));
                    }
                    if tm > 1800 {
                        log(&format!("vk QA f{frame}: FAIL vk01 did not start"));
                        self.done = true;
                    }
                }
            }
            // a car, then near the kidnapper's car
            1 => {
                if tm == 60 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_02.bmp");
                }
                if t.phase == Phase::Chase {
                    self.next(2);
                } else if driving.is_none() {
                    if tm > 90 {
                        get_car(tm, &mut b, game, world, cars.as_deref_mut());
                    }
                } else if tm % 200 == 100 {
                    if let Some(c) = t.qa_car(cars.as_deref()).or_else(|| t.qa_nav("vk01_$n_car_kidnapper")) {
                        put_car(cars.as_deref_mut(), world, c + Vec3::new(0.0, 0.0, 45.0), Some(core::f32::consts::PI));
                    }
                }
                if tm > 3000 {
                    log(&format!("vk QA f{frame}: FAIL chase did not start"));
                    self.done = true;
                }
            }
            // the chase: keep 40 m behind (or stay put on the QA_LOSE first try)
            2 => {
                if tm == 200 || tm == 900 {
                    self.shot = Some(if tm == 200 { c"ms0:/PSP/stilwater-qa-vk_03.bmp" } else { c"ms0:/PSP/stilwater-qa-vk_04.bmp" });
                }
                // s21 story21: chase shots along the whole route (car physics check, USER 19:35)
                const CS: [&core::ffi::CStr; 8] = [c"ms0:/PSP/stilwater-qa-vkc1.bmp", c"ms0:/PSP/stilwater-qa-vkc2.bmp", c"ms0:/PSP/stilwater-qa-vkc3.bmp", c"ms0:/PSP/stilwater-qa-vkc4.bmp", c"ms0:/PSP/stilwater-qa-vkc5.bmp", c"ms0:/PSP/stilwater-qa-vkc6.bmp", c"ms0:/PSP/stilwater-qa-vkc7.bmp", c"ms0:/PSP/stilwater-qa-vkc8.bmp"];
                if tm % 1300 == 650 && ((tm / 1300) as usize) < CS.len() && !(QA_LOSE && !self.lost_once) {
                    self.shot = Some(CS[(tm / 1300) as usize]);
                    log(&format!("vk QA f{frame}: chase shot {} kidnapper car {:?} seg {}", tm / 1300 + 1, t.qa_car(cars.as_deref()), t.qa_seg()));
                }
                let lose = QA_LOSE && !self.lost_once;
                if t.phase == Phase::Ready {
                    log(&format!("vk QA f{frame}: chase failed (lose try {lose})"));
                    self.lost_once = true;
                    self.next(0);
                } else if t.phase != Phase::Chase {
                    log(&format!("vk QA f{frame}: chase over, phase {:?}", t.phase));
                    self.next(3);
                } else if QA_CHASE35 && !lose {
                    unsafe { psp::sys::sceKernelDelayThread(30_000) };
                    let mut far = None;
                    if let (Some(k), Some(ci), Some(cs)) = (t.qa_car(cars.as_deref()), driving, cars.as_deref()) {
                        if self.trail.last().is_none_or(|p| flat(*p, k) > 4.0) {
                            self.trail.push(k);
                        }
                        if let Some(c) = cs.car(ci) {
                            while self.trail_at + 1 < self.trail.len() && flat(self.trail[self.trail_at], c.pos) < 5.0 + c.speed.max(0.0) * 0.25 {
                                self.trail_at += 1;
                            }
                            let to = self.trail[self.trail_at] - c.pos;
                            let l = (to.x * to.x + to.z * to.z).sqrt().max(0.1);
                            let side = (to.z * c.yaw.sin() - to.x * c.yaw.cos()) / l;
                            let ahead = (to.x * c.yaw.sin() + to.z * c.yaw.cos()) / l;
                            let d = flat(k, c.pos);
                            let mut want = (12.0 + (d - 32.0) * 0.6).clamp(0.0, 24.0);
                            if ahead < 0.8 {
                                want = want.min(8.0);
                            }
                            st.x = if ahead < 0.0 { side.signum() } else { (side * 2.5).clamp(-1.0, 1.0) };
                            if c.speed < want {
                                b = CtrlButtons::CROSS;
                            } else if c.speed > want + 2.0 && c.speed > 1.0 {
                                b = CtrlButtons::SQUARE;
                            }
                            // against something: back off with the wheel the other way
                            self.rev.0 = if c.speed.abs() < 1.0 && want > 1.0 { self.rev.0 + 1 } else if c.speed > 3.0 { 0 } else { self.rev.0 };
                            if self.rev.0 > 25 {
                                self.rev = (0, 40);
                                self.backs += 1;
                                log(&format!("vk35 f{frame}: backs off at ({:.0},{:.0})", c.pos.x, c.pos.z));
                            }
                            if self.rev.1 > 0 {
                                self.rev.1 -= 1;
                                b = CtrlButtons::SQUARE;
                                st.x = -st.x;
                            }
                            if tm % 30 == 0 {
                                log(&format!("vk35 f{frame}: d {d:.0} m, my car ({:.0},{:.1},{:.0}) speed {:.1} want {want:.0} gear {} turn {:.0} deg/s slide {:.1}, steer {:.2}, trail {}/{}, put back {}, backed off {}", c.pos.x, c.pos.y, c.pos.z, c.speed, c.st.gear, c.spin.to_degrees(), c.vel.length(), st.x, self.trail_at, self.trail.len(), self.puts, self.backs));
                            }
                            if d > 100.0 {
                                far = Some(k);
                            }
                        }
                    }
                    if let Some(k) = far {
                        self.puts += 1;
                        let i = self.trail.len().saturating_sub(9);
                        self.trail_at = i;
                        let p = self.trail.get(i).copied().unwrap_or(k);
                        put_car(cars.as_deref_mut(), world, p, Some((k.x - p.x).atan2(k.z - p.z)));
                    }
                } else if !lose && tm % 60 == 30 {
                    if let Some(c) = t.qa_car(cars.as_deref()) {
                        // behind the car on its path: 40 m back toward the player
                        let back = Vec3::new(game.player.x - c.x, 0.0, game.player.z - c.z);
                        let l = back.length();
                        if l > 1e-3 && !(30.0..55.0).contains(&l) {
                            let to = c + back * (40.0 / l);
                            put_car(cars.as_deref_mut(), world, to, Some((c.x - to.x).atan2(c.z - to.z)));
                        }
                    }
                }
                if tm > 30000 {
                    // s21 story21: QA runs ~120 fps: the 1 km chase takes ~90 s = ~11000 frames (job 21503 timed out at 7200)
                    log(&format!("vk QA f{frame}: FAIL chase never ended"));
                    self.done = true;
                }
            }
            // out of the car; the guards; the door
            3 => {
                if tm == 30 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_05.bmp");
                }
                if game.in_car {
                    if tm % 20 == 0 {
                        b = CtrlButtons::TRIANGLE;
                    }
                } else if t.phase != Phase::Door {
                    log(&format!("vk QA f{frame}: door done, phase {:?}", t.phase));
                    self.next(4);
                } else if let Some(v) = t.qa_targets(peds).iter().copied().min_by(|a, c| flat(*a, game.player).total_cmp(&flat(*c, game.player))) {
                    fight(tm, &mut b, game, world, v);
                    if tm == 200 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_06.bmp");
                    }
                } else if tm % 120 == 60 {
                    walk_to(game, world, v3(DOOR));
                    log(&format!("vk QA f{frame}: on the door {:?}", game.player));
                }
                if tm > 20000 {
                    log(&format!("vk QA f{frame}: FAIL door"));
                    self.done = true;
                }
            }
            // the pimp + his men; the key
            4 => {
                if t.phase == Phase::Keyman {
                    if let Some(v) = t.qa_targets(peds).first().copied() {
                        if tm == 60 {
                            // first a look at the pimp from 8 m
                            walk_to(game, world, v + Vec3::new(-8.0, 0.0, 0.0));
                            let d = v - game.player;
                            game.facing = face(d);
                            game.camera_yaw = game.facing;
                        } else if tm == 75 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_07.bmp");
                        } else if tm > 90 {
                            fight(tm, &mut b, game, world, v);
                        }
                    }
                } else if t.phase == Phase::Key {
                    if let Some(k) = t.qa_key() {
                        if tm % 60 == 30 {
                            walk_to(game, world, k);
                            log(&format!("vk QA f{frame}: onto the key {:?}", game.player));
                        }
                    }
                } else if t.phase == Phase::Release {
                    self.next(5);
                }
                if tm > 20000 {
                    log(&format!("vk QA f{frame}: FAIL pimp / key"));
                    self.done = true;
                }
            }
            // door again -> the girls; the push-back VKs
            5 => {
                if t.phase == Phase::Release {
                    if tm % 120 == 60 {
                        walk_to(game, world, v3(DOOR));
                    }
                } else if t.phase == Phase::Rescue {
                    let girls = t.qa_girls(peds);
                    // s35 homie35: 5 m from the girls (vk_08 = the prompt), D-pad up ONCE, the three faces (vk_09)
                    self.s35 += 1;
                    if self.s35 < 130 {
                        unsafe { psp::sys::sceKernelDelayThread(30_000) };
                    }
                    if QA_CAR {
                        if girls.iter().flatten().next().is_none() {
                            if self.r35 == 0 {
                                self.s35 = 0;
                            }
                            self.r35 += 1;
                            if self.r35 == 60 {
                                self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_18.bmp");
                            } else if self.r35 > 62 {
                                self.ride35 = 3;
                                self.next(6);
                            }
                        } else if driving.is_none() {
                            get_car(tm, &mut b, game, world, cars.as_deref_mut());
                            self.s35 = 0;
                        } else {
                            match self.s35 {
                                5 => put_car(cars.as_deref_mut(), world, v3(DOOR) + Vec3::new(-9.0, 0.0, 3.0), Some(core::f32::consts::PI)),
                                50 => {
                                    self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_17.bmp");
                                    log(&format!("vk QA f{frame}: in the car, prompt {}", crate::homie35::prompt()));
                                }
                                60 => b = CtrlButtons::UP,
                                120 => log(&format!("vk QA f{frame}: FAIL recruit from the car")),
                                _ => {}
                            }
                        }
                    } else if let Some(g) = girls.iter().flatten().next().copied() {
                        match self.s35 {
                            5 => {
                                walk_to(game, world, v3(DOOR) + Vec3::new(-7.0, 0.0, 0.0));
                                game.facing = face(g - game.player);
                                game.camera_yaw = game.facing;
                            }
                            40 => {
                                self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_08.bmp");
                                log(&format!("vk QA f{frame}: girls {girls:?} joined {:?} prompt {}", t.qa_joined().0, crate::homie35::prompt()));
                            }
                            70 => {
                                b = CtrlButtons::UP;
                                log(&format!("vk QA f{frame}: D-pad up"));
                            }
                            100 => log(&format!("vk QA f{frame}: FAIL D-pad up: still waiting {girls:?}")),
                            _ if self.s35 % 60 == 40 => b = CtrlButtons::UP,
                            _ => {}
                        }
                    } else if self.s35 < 130 {
                        if self.s35 == 85 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_09.bmp");
                        }
                    } else if let Some(v) = t.qa_targets(peds).iter().copied().min_by(|a, c| flat(*a, game.player).total_cmp(&flat(*c, game.player))) {
                        fight(tm, &mut b, game, world, v);
                    } else {
                        self.next(6);
                    }
                }
                if tm > 20000 {
                    log(&format!("vk QA f{frame}: FAIL girls / push-back"));
                    self.done = true;
                }
            }
            // a car with the girls, put at the drop-off
            // s35 homie35: first 4 s of running with the girls (vk_13), a short ride with them (vk_14), out again (vk_15)
            6 if self.ride35 < 3 => {
                unsafe { psp::sys::sceKernelDelayThread(30_000) };
                self.r35 += 1;
                let r = self.r35;
                if r % 15 == 0 {
                    let d = [0, 1, 2].map(|k| t.girls[k].and_then(|g| peds.pos_of(g)).map_or(-1.0, |p| flat(p, game.player)));
                    log(&format!("vk QA f{frame}: part {} girls {:.1} {:.1} {:.1} m away, player {:?}, in car {:?}", self.ride35, d[0], d[1], d[2], game.player, t.qa_joined().1));
                }
                match self.ride35 {
                    0 => {
                        if r == 1 {
                            walk_to(game, world, Vec3::new(-72.0, -4.0, -146.0));
                            game.facing = 0.0;
                            game.camera_yaw = 0.0;
                        }
                        if r > 30 && r < 150 {
                            st.y = -1.0;
                        }
                        if r == 120 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_13.bmp");
                        }
                        if r >= 190 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_16.bmp");
                            self.ride35 = 1;
                            self.r35 = 0;
                            self.timer = 0;
                        }
                    }
                    1 => {
                        if driving.is_none() {
                            if r > 130 && t.qa_joined().0 == [true; 3] && self.s35 == u32::MAX {
                                self.ride35 = 2;
                                self.r35 = 0;
                            } else {
                                get_car(tm, &mut b, game, world, cars.as_deref_mut());
                                self.r35 = 0;
                            }
                        } else {
                            self.s35 = u32::MAX;
                            let v = driving.and_then(|i| cars.as_deref().and_then(|c| c.car(i)).map(|c| c.speed)).unwrap_or(0.0);
                            if r < 50 {
                                b = CtrlButtons::CROSS;
                            } else if v > 0.5 && r < 130 {
                                b = CtrlButtons::SQUARE;
                            } else if r > 130 && r % 8 == 0 {
                                b = CtrlButtons::TRIANGLE;
                            }
                            if r == 45 {
                                self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_14.bmp");
                            }
                        }
                    }
                    _ => {
                        if r == 8 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_15.bmp");
                        }
                        if r > 60 {
                            self.ride35 = 3;
                            self.timer = 0;
                        }
                    }
                }
                if r > 3000 || tm > 6000 {
                    log(&format!("vk QA f{frame}: FAIL ride part {}", self.ride35));
                    self.ride35 = 3;
                    self.timer = 0;
                }
            }
            6 => {
                if driving.is_none() {
                    get_car(tm, &mut b, game, world, cars.as_deref_mut());
                } else if t.qa_joined().1 != [true, true, true] {
                    if tm % 120 == 0 {
                        log(&format!("vk QA f{frame}: waiting for the girls to get in {:?}", t.qa_joined()));
                    }
                    if tm == 400 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_10.bmp");
                    }
                } else if let Some(c) = t.qa_nav("vk01_$n_ho_drop_off") {
                    if tm % 300 == 0 {
                        put_car(cars.as_deref_mut(), world, c, None);
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_11.bmp");
                    }
                }
                if t.phase == Phase::Done {
                    log(&format!("vk QA f{frame}: vk01 DONE, cash {}", game.cash));
                    self.next(7);
                } else if tm > 4000 {
                    log(&format!("vk QA f{frame}: FAIL not dropped off"));
                    self.done = true;
                }
            }
            _ => {
                if tm == 200 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-vk_12.bmp");
                }
                if tm > 210 {
                    self.done = true;
                    log(&format!("vk QA f{frame}: route done"));
                }
            }
        }
        Some((b, st))
    }
}
