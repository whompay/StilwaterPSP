// SPDX-License-Identifier: Apache-2.0
//! s17 miss17: the second story mission, tss01a "Back to Basics" (retail order after tss01 "Canonized"),
//! SCALED DOWN for the PSP (USER: playable > complete).
//!
//! Retail (research/interiors/lua/tss01a.lua + mission_global.lua tss01a_init / loop_tss01a):
//! after tss01 the player stands at `mission_start_tss01a`; the mission starts at its marker or with
//! Julius's phone call (loop_tss01a: delay(10)). Troy (TS_W_M_Troy-01, party member, beretta) follows;
//! no gun -> "Buy a gun at Friendly Fire" (tss01a_gun_gps); then 6 Vice Kings (VK_X_M_Thug1-02, berettas)
//! in 3 pairs (waypoints tss01a_vk1/2/3_gps): "Kill the Vice Kings hanging out in Saint's Row"; all dead ->
//! notoriety 2: "Press <btn> to get into a car." + "Go to Forgive and Forget" until the notoriety is gone;
//! then "Drop Troy off at Freckle Bitch's" (sphere 2 m, Troy within 8 m) -> mission_end_success, $500 + 500
//! respect (mission_add 500, 500), unlock "tss01a" (Saints Row crib). Fails: Troy dismissed ("Troy was
//! abandoned."), Troy killed, the gun clerk killed, the player killed.
//! PSP: no notoriety system -> the Forgive and Forget stop is a drive-to waypoint (then
//! MSN_TSS01A_FORGIVE_DONE); "a gun" = any purchase in Friendly Fire (the PSP new game already owns the
//! pistol: shop12 START_OWNED); Troy cannot die (retail 4000 HP, undismissable), rides along in the
//! player's car (hidden) and shoots at the VKs (GUESSED rate); VKs shoot from 3-16 m (peds.rs ranged,
//! GUESSED), punch closer; the player beaten below 10 % = MISSION FAILED (retail: killed). No cutscenes
//! (the retail lua plays none). Data: tss01a.pak (text) + tss01a_<n>.pak looks (psp-pack tss01a).

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::peds::{KIND_ALLY, KIND_THUG, Peds};
use crate::world::World;

/// retail mission_add("tss01a", ..., 500 cash, 500 respect, ...) (not the compressed prologue)
pub const REWARD: (i32, i32) = (500, 500);
/// retail loop_tss01a: delay(10) before Julius calls and the mission starts
const CALL_AT: f32 = 10.0;
const TRIGGER_R: f32 = 1.6;
/// a VK pair starts shooting when the player comes this close (GUESSED; retail: their AI notices)
const NOTICE_R: f32 = 24.0;
/// Troy gets into the player's car within this distance (GUESSED), abandoned beyond ABANDON on foot
const RIDE_R: f32 = 12.0;
const ABANDON: f32 = 120.0;
const CATCH_UP: f32 = 35.0;
/// waypoints reached within (xz) m: Forgive and Forget (GUESSED), Freckle Bitch's (retail sphere 2 m + car)
const FNF_R: f32 = 9.0;
const FB_R: f32 = 5.0;
/// Troy's shots at the VKs (GUESSED): every TROY_RATE s, range, chance, damage (VK health 160)
const TROY_RATE: f32 = 1.5;
const TROY_RANGE: f32 = 15.0;
const TROY_HIT: f32 = 0.45;
const TROY_DMG: f32 = 45.0;
const LOSE_AT: f32 = 0.1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// marker at mission_start_tss01a (walk in, or Julius calls after 10 s)
    Ready,
    /// "Buy a gun at Friendly Fire"
    Gun,
    /// "Kill the Vice Kings hanging out in Saint's Row"
    Kill,
    /// all dead: "Press [T] to get into a car." then "Go to Forgive and Forget"
    Forgive,
    /// "Drop Troy off at Freckle Bitch's"
    DropOff,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    Win,
    Failed,
}

/// What the frame asks of the caller (console.rs): sounds, blood, the parked cars back, the end.
#[derive(Default)]
pub struct Frame {
    pub dmg: f32,
    pub shots: u32,
    pub cars_back: bool,
    pub end: Option<End>,
    /// s18 miss18: failure reason for the retail MISSION FAILED screen
    pub fail_line: String,
}

struct Actor {
    name: String,
    look: usize,
    troy: bool,
    group: u8,
    nav: String,
}

pub struct Tss01a {
    txt: String,
    navs: Vec<(String, Vec3, f32)>,
    actors: Vec<Actor>,
    strings: Vec<(String, String)>,
    pub phase: Phase,
    /// seconds in the phase / since tss01 was done
    pub t: f32,
    since: f32,
    /// the player left the start marker once (he is put on it after tss01)
    armed: bool,
    pub tries: u32,
    /// peds.list index of Troy, VK indices (spawned after the gun step)
    troy: Option<usize>,
    vks: [Option<usize>; 6],
    troy_in_car: bool,
    troy_cool: f32,
    purchases0: u32,
    was_inside: bool,
    /// objective line shown again when it changes (title, line, secs, gold)
    pub msg: Option<(String, String, f32, bool)>,
    car_said: bool,
    pub kills: u32,
    group: u8,
    /// QA: seconds of the whole run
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

impl Tss01a {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("tss01a.pak")?;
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
                Some("actor") if t.len() >= 6 => actors.push(Actor {
                    name: String::from(t[1]),
                    look: t[2].parse().unwrap_or(0),
                    troy: t[3] == "troy",
                    group: t[4].parse().unwrap_or(0),
                    nav: String::from(t[5]),
                }),
                _ => {}
            }
        }
        let m = Self {
            txt,
            navs,
            actors,
            strings,
            phase: Phase::Ready,
            t: 0.0,
            since: 0.0,
            armed: false,
            tries: 0,
            troy: None,
            vks: [None; 6],
            troy_in_car: false,
            troy_cool: 0.0,
            purchases0: 0,
            was_inside: false,
            msg: None,
            car_said: false,
            kills: 0,
            group: 1,
            run_t: 0.0,
        };
        if m.nav("mission_start_tss01a").is_none() || m.nav("tss01a_freckle_bitches").is_none() {
            log("tss01a: tss01a.pak has no mission_start_tss01a / tss01a_freckle_bitches - no tss01a");
            return None;
        }
        log(&format!("tss01a: ready, {} navs, {} actors, {} strings", m.navs.len(), m.actors.len(), m.strings.len()));
        Some(m)
    }

    fn nav(&self, name: &str) -> Option<(Vec3, f32)> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (n.1, n.2))
    }

    /// retail string (tags stripped by psp-pack), else the built-in copy of the retail text
    fn s(&self, key: &str) -> String {
        if let Some((_, v)) = self.strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            // '<btn action>' was stripped: the PSP enter-car button is Triangle
            return v.replace("Press  to", "Press [T] to");
        }
        String::from(match key {
            "MSN_TSS01A_DISPLAY_NAME" => "Back to Basics",
            "MSN_TSS01A_BUY_GUN" => "Buy a gun at Friendly Fire",
            "MSN_TSS01A_KILL_VKS" => "Kill the Vice Kings hanging out in Saint's Row",
            "MSN_TSS01A_GET_CAR" => "Press [T] to get into a car.",
            "MSN_TSS01A_GO_TO_FF" => "Go to Forgive and Forget",
            "MSN_TSS01A_FORGIVE_DONE" => "You've received free forgiveness, next time you'll have to pay",
            "MSN_TSS01A_DROP_OFF" => "Drop Troy off at Freckle Bitch's",
            "MSN_TSS02_ABANDON_TROY" => "Troy was abandoned.",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn objective(&mut self, key: &str) {
        let t = self.s(key);
        log(&format!("tss01a: objective {key} '{t}'"));
        self.say(&t, "", 7.0, false); // retail mission_help_table Duration 7.0
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.phase == Phase::Ready).then(|| self.nav("mission_start_tss01a").map(|n| n.0)).flatten()
    }

    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Ready | Phase::Done)
    }

    /// Living VK positions (target blips / kill markers).
    pub fn targets(&self, peds: &Peds, out: &mut [(f32, f32); 6]) -> usize {
        let mut n = 0;
        if self.phase != Phase::Kill {
            return 0;
        }
        for i in self.vks.iter().flatten() {
            if !peds.is_dead(*i) {
                if let Some(p) = peds.pos_of(*i) {
                    out[n] = (p.x, p.z);
                    n += 1;
                }
            }
        }
        n
    }

    /// VKs shown with the red kill marker (retail add_marker_npc INGAME_EFFECT_KILL).
    pub fn kill_markers<'a>(&'a self, peds: &'a Peds) -> impl Iterator<Item = Vec3> + 'a {
        self.vks.iter().flatten().filter(move |i| self.phase == Phase::Kill && !peds.is_dead(**i)).filter_map(move |i| peds.pos_of(*i))
    }

    fn blip(&self) -> Option<(f32, f32)> {
        let n = match self.phase {
            Phase::Ready => "mission_start_tss01a",
            Phase::Gun => "tss01a_gun_gps",
            Phase::Kill => match self.next_group() {
                1 => "tss01a_vk1_gps",
                2 => "tss01a_vk2_gps",
                _ => "tss01a_vk3_gps",
            },
            Phase::Forgive => "tss01a_fnf_gps",
            Phase::DropOff => "tss01a_freckle_bitches",
            Phase::Done => return None,
        };
        self.nav(n).map(|(p, _)| (p.x, p.z))
    }

    /// retail tss01a_vkdead: the first pair with a living member (waypoint tss01a_vk<n>_gps)
    fn next_group(&self) -> u8 {
        self.group
    }

    fn update_group(&mut self, peds: &Peds) {
        self.group = (1..=3).find(|&g| self.group_alive(peds, g)).unwrap_or(3);
    }

    fn group_alive(&self, peds: &Peds, g: u8) -> bool {
        self.actors.iter().zip(self.vks_by_actor()).any(|(a, i)| a.group == g && !a.troy && i.is_some_and(|i| !peds.is_dead(i)))
    }

    /// peds index per actor (Troy -> troy, VKs in actor order -> vks)
    fn vks_by_actor(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        let mut k = 0;
        self.actors.iter().map(move |a| {
            if a.troy {
                self.troy
            } else {
                let v = self.vks.get(k).copied().flatten();
                k += 1;
                v
            }
        })
    }

    /// Once per frame after tss01 is done (on foot AND in a car; not while the store menu / pause is open).
    /// `purchases` = shop12 Shops::purchases, `in_car` = the player drives.
    pub fn frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, purchases: u32, cars_out: bool, dt: f32) -> Frame {
        let mut out = Frame::default();
        self.since += dt;
        let inside = crate::interior::inside() || crate::interior::busy();
        match self.phase {
            Phase::Done => return out,
            Phase::Ready => {
                let Some(m) = self.marker() else { return out };
                if inside {
                    return out;
                }
                let d = flat(game.player, m);
                if d > 3.0 {
                    self.armed = true;
                }
                let walk_in = self.armed && !game.in_car && d < TRIGGER_R && (game.player.y - m.y).abs() < 2.0;
                let call = self.tries == 0 && self.since >= CALL_AT; // retail loop_tss01a: Julius calls
                if walk_in || call {
                    log(&format!("tss01a: start ({}), try {}", if walk_in { "marker" } else { "Julius calls after 10 s" }, self.tries + 1));
                    if self.start(world, peds, game, purchases) {
                        out.cars_back = cars_out;
                    }
                }
                return out;
            }
            _ => {}
        }
        self.run_t += dt;
        self.t += dt;
        // in a store (teleport interior: the city is unloaded): Troy + the VKs wait outside
        if inside {
            self.was_inside = true;
            if self.phase == Phase::Gun && purchases > self.purchases0 && crate::interior::current().is_some_and(|s| s.kind == 1) {
                log(&format!("tss01a: bought at Friendly Fire (purchases {} -> {purchases}), cash {}", self.purchases0, game.cash));
                self.purchases0 = purchases;
                self.phase = Phase::Kill;
                self.t = 0.0;
                self.spawn_vks(world, peds);
            }
            return out;
        }
        if self.was_inside {
            // out of the store: Troy waits next to the door (= the player now)
            self.was_inside = false;
            if let Some(ti) = self.troy {
                let side = crate::sr1::right(crate::sr1::forward(game.facing));
                peds.put(ti, world, game.player + side * 1.5, game.facing);
            }
            if self.phase == Phase::Kill && self.t < 60.0 {
                self.objective("MSN_TSS01A_KILL_VKS");
                crate::hud::set_mission_blip(self.blip());
            }
        }
        // Troy: rides in the player's car, else follows on foot
        if let Some(ti) = self.troy {
            if game.in_car && !self.troy_in_car && peds.pos_of(ti).is_some_and(|p| flat(p, game.player) < RIDE_R) {
                self.troy_in_car = true;
                peds.hidden = Some(ti);
                log("tss01a: Troy gets in the car");
            } else if !game.in_car && self.troy_in_car {
                self.troy_in_car = false;
                peds.hidden = None;
                peds.put(ti, world, crate::homie35::beside_car(0, game.player, game.facing), game.facing); // s35 homie35 (was in the middle of the car)
                log("tss01a: Troy gets out");
            }
            if self.troy_in_car {
                peds.put(ti, world, game.player, game.facing); // rides along (hidden, never run over)
            } else {
                // a retail party member that fell far behind on foot (stuck at a fence, the player ran off) catches up
                // behind the player (GUESSED 35 m; job 17502: Troy stuck 55 m back after the store)
                if peds.pos_of(ti).is_some_and(|p| flat(p, game.player) > CATCH_UP) {
                    let back = crate::sr1::forward(game.facing) * -3.0;
                    peds.put(ti, world, game.player + back, game.facing);
                    log(&format!("tss01a: Troy caught up (was > {CATCH_UP} m behind)"));
                }
                peds.follow_player(ti, world, game.player, dt);
                if peds.pos_of(ti).is_some_and(|p| flat(p, game.player) > ABANDON) {
                    let line = self.s("MSN_TSS02_ABANDON_TROY");
                    return self.end(peds, game, End::Failed, &line, out);
                }
            }
        }
        match self.phase {
            Phase::Gun => {
                // the purchase is caught while inside (above)
            }
            Phase::Kill => {
                // a pair joins when the player comes near (a VK hit early joins by itself: peds.rs hurt)
                for (k, i) in self.vks.iter().enumerate() {
                    let Some(i) = *i else { continue };
                    if peds.idle_thug(i) && peds.pos_of(i).is_some_and(|p| flat(p, game.player) < NOTICE_R) {
                        // the whole pair
                        let pair = k / 2 * 2;
                        for j in pair..(pair + 2).min(6) {
                            if let Some(v) = self.vks[j] {
                                peds.activate(v);
                            }
                        }
                        log(&format!("tss01a: VK pair {} attacks, free {} KiB, largest {} KiB", k / 2 + 1, free().0, free().1));
                    }
                }
                let shots0 = peds.shots;
                let dmg = if game.in_car { 0.0 } else { peds.fight(world, game.player, dt) };
                out.shots += peds.shots - shots0;
                // Troy shoots the nearest attacking VK
                self.troy_cool -= dt;
                if let (Some(ti), false, true) = (self.troy, self.troy_in_car, self.troy_cool <= 0.0) {
                    self.troy_cool = TROY_RATE;
                    if let Some(tp) = peds.pos_of(ti) {
                        let target = self.vks.iter().flatten().copied().filter(|&v| !peds.is_dead(v) && !peds.idle_thug(v)).filter_map(|v| peds.pos_of(v).map(|p| (v, flat(p, tp)))).filter(|(_, d)| *d < TROY_RANGE).min_by(|a, b| a.1.total_cmp(&b.1));
                        if let Some((v, _)) = target {
                            out.shots += 1;
                            let r = ((self.run_t * 7919.0) as u32 % 100) as f32 / 100.0;
                            if r < TROY_HIT && peds.hurt(v, TROY_DMG, tp) {
                                log(&format!("tss01a: Troy shot a VK (ped {v})"));
                            }
                        }
                    }
                }
                if dmg > 0.0 {
                    game.health = (game.health - dmg).max(0.0);
                    out.dmg = dmg;
                }
                let kills = self.vks.iter().flatten().filter(|&&v| peds.is_dead(v)).count() as u32;
                if kills != self.kills {
                    self.kills = kills;
                    log(&format!("tss01a: VK down ({kills}/6), health {:.2}, t {:.1}", game.health, self.t));
                    self.update_group(peds);
                    crate::hud::set_mission_blip(self.blip());
                }
                if game.health < LOSE_AT {
                    return self.end(peds, game, End::Failed, "You died.", out); // s21 story21: retail MISSION_FAILURE_DIED_TEXT (was no reason line)
                }
                if kills as usize >= self.vks.iter().flatten().count() {
                    // retail tss01a_vkdead: all dead -> notoriety 2, delay(1.1), Troy 'forgive' line, the drive
                    self.phase = Phase::Forgive;
                    self.t = 0.0;
                    self.car_said = false;
                    crate::hud::set_target_blips(&[]);
                    crate::hud::set_mission_blip(None);
                    log(&format!("tss01a: all VKs dead after {:.1} s, health {:.2}, free {} KiB, largest {} KiB", self.run_t, game.health, free().0, free().1));
                }
            }
            Phase::Forgive => {
                if self.t >= 1.1 && !self.car_said {
                    self.car_said = true;
                    if !game.in_car {
                        self.objective("MSN_TSS01A_GET_CAR"); // retail tss01a_drive_thread
                    }
                    self.t = if game.in_car { 1.1 } else { 1.2 };
                }
                // retail: in a car -> delay(7) -> "Go to Forgive and Forget"; PSP: at once in the car
                if self.car_said && game.in_car && self.blip_shown() == false {
                    self.objective("MSN_TSS01A_GO_TO_FF");
                    crate::hud::set_mission_blip(self.blip());
                    self.t = 100.0; // marks 'shown'
                }
                if self.t >= 100.0 && self.nav("tss01a_fnf_gps").is_some_and(|(p, _)| flat(game.player, p) < FNF_R) {
                    let t = self.s("MSN_TSS01A_FORGIVE_DONE");
                    log("tss01a: Forgive and Forget reached");
                    self.say(&t, "", 5.0, false);
                    self.phase = Phase::DropOff;
                    self.t = 0.0;
                    crate::hud::set_mission_blip(None);
                }
            }
            Phase::DropOff => {
                // retail: delay(6) -> Troy's Freckle Bitch's line + "Drop Troy off at Freckle Bitch's"
                if self.t >= 6.0 && self.t - dt < 6.0 {
                    self.objective("MSN_TSS01A_DROP_OFF");
                    crate::hud::set_mission_blip(self.blip());
                }
                if self.t >= 6.0 {
                    if let Some((fb, _)) = self.nav("tss01a_freckle_bitches") {
                        let troy_near = self.troy_in_car || self.troy.and_then(|t| peds.pos_of(t)).is_some_and(|p| flat(p, fb) < 8.0);
                        if flat(game.player, fb) < FB_R && troy_near {
                            log(&format!("tss01a: Troy dropped off at Freckle Bitch's after {:.1} s", self.run_t));
                            return self.end(peds, game, End::Win, "", out);
                        }
                    }
                }
            }
            _ => {}
        }
        if self.phase == Phase::Kill {
            let mut b = [(0.0f32, 0.0f32); 6];
            let n = self.targets(peds, &mut b);
            crate::hud::set_target_blips(&b[..n]);
        }
        out
    }

    fn blip_shown(&self) -> bool {
        self.t >= 100.0
    }

    /// Start: the mission looks (VK + Troy), Troy at his nav, "Buy a gun at Friendly Fire".
    fn start(&mut self, world: &World, peds: &mut Peds, game: &mut Game, purchases: u32) -> bool {
        self.tries += 1;
        let (f0, l0) = free();
        log(&format!("tss01a: start try {}, free {f0} KiB, largest {l0} KiB, ped looks {} (mission {})", self.tries, peds.looks(), peds.mission));
        crate::hud::set_mission_blip(None);
        let mut txt = self.txt.clone();
        txt.push_str("\nranged 1\n");
        if !peds.mission_begin(&txt) {
            log("tss01a: no tss01a looks (tss01a_<n>.pak) - abort, street looks back");
            peds.street_reload();
            self.tries -= 1;
            self.since = -1.0e9; // no more auto starts; the marker stays
            crate::hud::set_mission_blip(self.blip());
            return false;
        }
        let (f1, l1) = free();
        log(&format!("tss01a: looks loaded ({} looks), free {f1} KiB, largest {l1} KiB (street looks out: {} KiB more)", peds.looks(), f1 - f0));
        self.troy = None;
        self.vks = [None; 6];
        self.troy_in_car = false;
        self.kills = 0;
        self.run_t = 0.0;
        if let Some(a) = self.actors.iter().find(|a| a.troy) {
            // retail Troy stands at 'tss01a_troy' (on the church steps 2 m up): the PSP puts him next to the player
            let side = crate::sr1::right(crate::sr1::forward(game.facing));
            let at = game.player + side * 1.5;
            peds.mission_spawn(world, at, game.facing, a.look, KIND_ALLY);
            self.troy = Some(peds.list.len() - 1);
            log(&format!("tss01a: Troy ({}) joins at {at:?}", a.name));
        } else {
            log("tss01a: no Troy actor (tss01a.pak) - skipped");
        }
        game.health = 1.0;
        self.purchases0 = purchases;
        self.phase = Phase::Gun;
        self.t = 0.0;
        let (name, gun) = (self.s("MSN_TSS01A_DISPLAY_NAME"), self.s("MSN_TSS01A_BUY_GUN"));
        log(&format!("tss01a: objective MSN_TSS01A_BUY_GUN '{gun}'"));
        self.say(&name, &gun, 7.0, false);
        crate::hud::set_mission_blip(self.blip());
        crate::hud::set_static_pois(false);
        true
    }

    /// After the gun: the six VKs at their retail navs (pairs), standing / taunting until noticed.
    fn spawn_vks(&mut self, world: &World, peds: &mut Peds) {
        let mut k = 0;
        for a in self.actors.iter().filter(|a| !a.troy) {
            let Some((p, yaw)) = self.nav(&a.nav) else { continue };
            if k >= 6 {
                break;
            }
            // nav yaw = retail orient (engine space): ped convention forward = (sin, 0, cos)
            peds.mission_spawn(world, p, yaw, a.look, KIND_THUG);
            self.vks[k] = Some(peds.list.len() - 1);
            k += 1;
        }
        self.kills = 0;
        self.group = 1;
        log(&format!("tss01a: {k} VKs spawned (groups {:?}), free {} KiB, largest {} KiB", self.actors.iter().filter(|a| !a.troy).map(|a| a.group).collect::<Vec<_>>(), free().0, free().1));
    }

    /// Win / fail: actors + looks out (the street looks come back through Mission::street_release).
    fn end(&mut self, peds: &mut Peds, game: &mut Game, e: End, line: &str, mut out: Frame) -> Frame {
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        peds.mission_drop();
        self.troy = None;
        self.vks = [None; 6];
        self.troy_in_car = false;
        out.end = Some(e);
        out.fail_line = String::from(line); // s18 miss18
        let (f, l) = free();
        match e {
            End::Win => {
                self.phase = Phase::Done;
                game.cash += REWARD.0;
                crate::hud::set_mission_blip(None);
                log(&format!("tss01a: COMPLETE after {:.1} s, cash {}, free {f} KiB, largest {l} KiB", self.run_t, game.cash));
            }
            End::Failed => {
                self.phase = Phase::Ready;
                self.armed = false;
                game.health = 1.0;
                crate::hud::set_mission_blip(self.blip());
                self.say("MISSION FAILED!", line, 5.0, true);
                log(&format!("tss01a: FAILED ('{line}') try {}, free {f} KiB, largest {l} KiB", self.tries));
            }
        }
        out
    }

    /// QA: the nav positions the route needs
    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        self.nav(name).map(|n| n.0)
    }

    /// QA: living VKs (index, position)
    pub fn qa_vks(&self, peds: &Peds) -> Vec<Vec3> {
        self.vks.iter().flatten().filter(|&&v| !peds.is_dead(v)).filter_map(|&v| peds.pos_of(v)).collect()
    }

    pub fn troy_pos(&self, peds: &Peds) -> Option<Vec3> {
        self.troy.and_then(|t| peds.pos_of(t))
    }

    /// s35 homie35: HUD portraits
    pub fn party35(&self, peds: &Peds, p: &mut crate::homie35::Party) {
        if let Some(t) = self.troy {
            p.add(crate::homie35::TROY, peds.health35(t));
        }
    }

    pub fn troy_in_car(&self) -> bool {
        self.troy_in_car
    }
}

// ------------------------------------------------------------------------------------------------
// s17 miss17 QA (STILWATER_QA_TSS01A, after the default route won tss01): tss01a to the end with QA
// teleports: Friendly Fire door -> Triangle -> counter -> buy the T3K Urban (SMG tab) -> out of the door ->
// next to each living VK (6 m, facing it), fire -> next to a parked car, Triangle -> car put near Forgive and
// Forget -> near Freckle Bitch's -> complete. Shots ms0:/PSP/stilwater-qa-t1a_NN.bmp; every step logged.

use psp::sys::CtrlButtons;

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    /// shot to save after this frame's draw
    pub shot: Option<&'static core::ffi::CStr>,
    pub done: bool,
    /// the first try is LOST on purpose (stand near VK pair 1, no shooting, no QA health) -> MISSION FAILED,
    /// then the retry at the marker is won
    lost: bool,
}

fn qa_stick(game: &Game, to: Vec3) -> glam::Vec2 {
    let w = Vec3::new(to.x - game.player.x, 0.0, to.z - game.player.z);
    let l = w.length();
    if l < 1e-3 {
        return glam::Vec2::ZERO;
    }
    let w = w / l;
    let view = crate::sr1::forward(game.camera_yaw);
    glam::Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view))
}

fn face(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z) // sr1 facing: forward = (-sin, 0, -cos)
}

impl Qa {
    /// s18 miss18 (QA_TSS02): no lose try, tss01a is won at once
    pub fn skip_lose(&mut self) {
        self.lost = true;
    }

    fn next(&mut self, s: u8) {
        self.stage = s;
        self.timer = 0;
    }

    /// Pad + teleports for this frame; None = not driving (the default route goes on).
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, frame: u32, t: &Tss01a, peds: &Peds, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, shop_open: bool, game: &mut Game, world: &mut World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done || t.phase == Phase::Ready && self.stage == 0 {
            return None;
        }
        // the lose try ended: back to the marker for the retry (first 6 m off = armed, then onto it)
        if !self.lost && t.phase == Phase::Ready && self.stage != 20 {
            self.lost = true;
            log(&format!("t1a QA f{frame}: first try FAILED as planned (health {:.2}), retry at the marker", game.health));
            self.next(20);
        }
        let mut b = CtrlButtons::empty();
        let mut st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("t1a QA f{frame}: stage {} phase {:?} t {:.1} player {:?} in car {} inside {} health {:.2} cash {} troy {:?} (in car {}) vks {} free {f} KiB largest {l} KiB", self.stage, t.phase, t.t, game.player, game.in_car, crate::interior::inside(), game.health, game.cash, t.troy_pos(peds), t.troy_in_car, t.qa_vks(peds).len()));
        }
        // QA keeps the player alive (logged): the route tests the flow, the lose path is tss01a's own code
        if self.lost && game.health < 0.3 && t.running() {
            log(&format!("t1a QA f{frame}: health {:.2} -> 1.0 (QA)", game.health));
            game.health = 1.0;
        }
        let door = &crate::interior::DOORS[0]; // Saint's Row Gun (Friendly Fire)
        match self.stage {
            // tss01a started (Julius's call): shot of the start with Troy
            0 => {
                if tm == 20 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_01.bmp");
                }
                if tm > 40 && t.phase == Phase::Gun {
                    let o = Vec3::from_array(door.out);
                    let od = Vec3::new(door.out_dir[0], 0.0, door.out_dir[1]);
                    world.stream_height(o);
                    let at = crate::game::place(world, o + od * 2.5);
                    game.teleport(at, face(-od));
                    log(&format!("t1a QA f{frame}: at the Friendly Fire door {at:?}"));
                    self.next(1);
                }
            }
            // walk to the door spot, Triangle (Troy follows)
            1 => {
                let o = Vec3::from_array(door.out);
                if tm < 120 && flat(game.player, o) > 0.4 {
                    st = qa_stick(game, o) * 0.6;
                } else if tm % 20 == 0 && !crate::interior::inside() {
                    b = CtrlButtons::TRIANGLE;
                    if tm == 140 || tm == 120 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_02.bmp");
                    }
                }
                if crate::interior::inside() && !crate::interior::busy() {
                    log(&format!("t1a QA f{frame}: inside {:?}", crate::interior::current().map(|s| s.kind)));
                    self.next(2);
                } else if tm > 600 {
                    log(&format!("t1a QA f{frame}: FAIL not inside, prompt {:?}", crate::interior::prompt()));
                    self.done = true;
                }
            }
            // to the counter, Triangle = the store menu
            2 => {
                if let Some(s) = crate::interior::current() {
                    if tm == 5 {
                        let n = (s.door - s.counter).normalize_or(Vec3::Z);
                        let at = s.counter + Vec3::new(n.x, 0.0, n.z) * 0.9;
                        let y = world.player_ground(at.x, at.z, s.counter.y + 0.5).unwrap_or(game.player.y);
                        game.teleport(Vec3::new(at.x, y, at.z), face(s.counter - at));
                        log(&format!("t1a QA f{frame}: at the counter {at:?}"));
                    }
                    if tm > 30 && tm % 15 == 0 && !shop_open {
                        b = CtrlButtons::TRIANGLE;
                    }
                    if shop_open {
                        self.next(3);
                    } else if tm > 300 {
                        log(&format!("t1a QA f{frame}: FAIL no store menu"));
                        self.done = true;
                    }
                }
            }
            // menu: R, R (SMG tab), Cross (confirm), Cross (yes) ... Circle, Cross (leave)
            3 => {
                b = match tm {
                    // lose try: the bat ($10, MELEE tab); the won retry: the T3K Urban (R, R = SMG tab)
                    10 | 20 if self.lost => CtrlButtons::RTRIGGER,
                    30 => {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_03.bmp");
                        CtrlButtons::empty()
                    }
                    40 | 50 => CtrlButtons::CROSS,
                    60 => {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_04.bmp");
                        CtrlButtons::empty()
                    }
                    70 => CtrlButtons::CIRCLE,
                    80 => CtrlButtons::CROSS,
                    _ if tm > 90 && tm % 10 == 0 => {
                        if tm % 20 == 0 {
                            CtrlButtons::CIRCLE
                        } else {
                            CtrlButtons::CROSS
                        }
                    }
                    _ => CtrlButtons::empty(),
                };
                if tm > 85 && !shop_open {
                    log(&format!("t1a QA f{frame}: menu closed, phase {:?}, cash {}", t.phase, game.cash));
                    self.next(4);
                }
            }
            // out of the door (inside: door + inward*1, then 2.5 m out)
            4 => {
                if let Some(s) = crate::interior::current() {
                    let n = Vec3::new(door.inward[0], 0.0, door.inward[1]);
                    if tm == 3 {
                        let at = s.door + n * 1.0;
                        let y = world.player_ground(at.x, at.z, s.door.y + 0.5).unwrap_or(game.player.y);
                        game.teleport(Vec3::new(at.x, y, at.z), face(-n));
                    }
                    if tm > 6 {
                        st = qa_stick(game, s.door - n * 2.5) * 0.7;
                    }
                }
                if !crate::interior::inside() && !crate::interior::busy() && tm > 10 {
                    log(&format!("t1a QA f{frame}: back on the street {:?}, phase {:?}", game.player, t.phase));
                    self.next(5);
                } else if tm > 900 {
                    log(&format!("t1a QA f{frame}: FAIL still inside"));
                    self.done = true;
                }
            }
            // the lose try: 8 m from VK pair 1, arms down, until MISSION FAILED
            5 if !self.lost => {
                if tm == 30 {
                    if let Some(v) = t.qa_vks(peds).first().copied() {
                        world.stream_height(v);
                        let at = v + Vec3::new(8.0, 0.0, 0.0);
                        let y = world.player_ground(at.x, at.z, v.y + 0.5).unwrap_or(v.y);
                        game.teleport(Vec3::new(at.x, y, at.z), face(v - at));
                        game.health = game.health.min(0.16); // QA: a few hits end it before Troy shoots the pair
                        log(&format!("t1a QA f{frame}: LOSE try: standing 8 m from a VK at {v:?}, health set to {:.2} (QA)", game.health));
                    }
                }
                if tm % 600 == 300 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_13.bmp");
                }
                if tm > 9000 {
                    log(&format!("t1a QA f{frame}: FAIL the lose try did not fail (health {:.2})", game.health));
                    self.lost = true;
                }
            }
            20 => {
                if tm == 20 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_14.bmp");
                }
                if let Some(m) = t.qa_nav("mission_start_tss01a") {
                    if tm == 120 {
                        world.stream_height(m);
                        let at = crate::game::place(world, m + Vec3::new(6.0, 0.0, 0.0));
                        game.teleport(at, face(m - at));
                    }
                    if tm == 200 {
                        let at = crate::game::place(world, m);
                        game.teleport(at, game.facing);
                        log(&format!("t1a QA f{frame}: on the tss01a marker {at:?} for the retry"));
                    }
                }
                if t.phase == Phase::Gun {
                    log(&format!("t1a QA f{frame}: retry started (try {})", t.tries));
                    self.next(0);
                } else if tm > 900 {
                    log(&format!("t1a QA f{frame}: FAIL retry did not start"));
                    self.done = true;
                }
            }
            // the VKs: next to the nearest living one (4 m, facing it), fire
            5 => {
                if tm == 30 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_05.bmp");
                }
                if t.phase != Phase::Kill {
                    if t.phase == Phase::Forgive || t.phase == Phase::DropOff {
                        log(&format!("t1a QA f{frame}: VKs done ({} kills), phase {:?}", t.kills, t.phase));
                        self.next(6);
                    }
                } else {
                    let vks = t.qa_vks(peds);
                    if let Some(v) = vks.iter().copied().min_by(|a, c| flat(*a, game.player).total_cmp(&flat(*c, game.player))) {
                        if tm % 90 == 40 || flat(v, game.player) > 12.0 && tm % 30 == 0 {
                            // 4 m off, from another side each try (job 17502: a parked taxi took every bullet)
                            let (sn, cs) = ((tm / 90) as f32 * core::f32::consts::FRAC_PI_2 + 0.4).sin_cos();
                            let d = Vec3::new(cs, 0.0, sn);
                            world.stream_height(v);
                            let at = v + d * 4.0;
                            let y = world.player_ground(at.x, at.z, v.y + 0.5).unwrap_or(v.y);
                            game.teleport(Vec3::new(at.x, y, at.z), face(v - at));
                            log(&format!("t1a QA f{frame}: 4 m from a VK at {v:?} ({} left)", vks.len()));
                        }
                        // face it, fire in bursts
                        let d = v - game.player;
                        if Vec3::new(d.x, 0.0, d.z).length() > 0.5 {
                            game.facing = face(d);
                            game.camera_yaw = game.facing;
                        }
                        b = CtrlButtons::LTRIGGER; // aim (also: no getting into a car beside it)
                        if tm % 90 > 45 && tm % 4 < 2 {
                            b |= CtrlButtons::TRIANGLE;
                        }
                        if tm % 270 == 80 {
                            self.shot = Some(match (tm / 270) % 3 {
                                0 => c"ms0:/PSP/stilwater-qa-t1a_06.bmp",
                                1 => c"ms0:/PSP/stilwater-qa-t1a_07.bmp",
                                _ => c"ms0:/PSP/stilwater-qa-t1a_08.bmp",
                            });
                        }
                    }
                    if tm > 5400 {
                        log(&format!("t1a QA f{frame}: FAIL VKs still alive after 3 min"));
                        self.done = true;
                    }
                }
            }
            // a car: next to the nearest parked one, Triangle
            6 => {
                if tm == 40 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_09.bmp");
                }
                if driving.is_some() {
                    log(&format!("t1a QA f{frame}: in a car, Troy in it {}", t.troy_in_car));
                    self.next(7);
                } else if let Some(cs) = cars.as_deref_mut() {
                    if cs.near(game.player, 1.6).is_some() {
                        if tm % 4 == 0 {
                            b = CtrlButtons::TRIANGLE;
                        }
                    } else if tm % 40 == 0 {
                        if let Some(c) = cs.near(game.player, 120.0).and_then(|i| cs.car(i)).copied() {
                            let at = c.pos + Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin()) * 1.6;
                            let y = world.height_near(at.x, at.z, c.pos.y).unwrap_or(c.pos.y);
                            game.teleport(Vec3::new(at.x, y, at.z), c.yaw);
                            log(&format!("t1a QA f{frame}: next to a car at {:?}", c.pos));
                        } else if tm % 200 == 0 {
                            log(&format!("t1a QA f{frame}: no car within 120 m ({} cars)", cs.list.len()));
                        }
                    }
                } else if tm % 200 == 0 {
                    log(&format!("t1a QA f{frame}: no Cars (parked cars not open)"));
                }
                if tm > 3000 {
                    log(&format!("t1a QA f{frame}: FAIL no car"));
                    self.done = true;
                }
            }
            // the car (with Troy) to Forgive and Forget, then to Freckle Bitch's (QA teleports of the car)
            7 | 8 => {
                let target = if self.stage == 7 { t.qa_nav("tss01a_fnf_gps") } else { t.qa_nav("tss01a_freckle_bitches") };
                if let (Some(ci), Some(cs), Some(to)) = (driving, cars.as_deref_mut(), target) {
                    if tm == 60 {
                        world.stream_height(to);
                        let y = world.height_near(to.x + 2.0, to.z, to.y + 1.0).unwrap_or(to.y);
                        if let Some(c) = cs.list.get_mut(ci) {
                            c.pos = Vec3::new(to.x + 2.0, y, to.z);
                            c.speed = 0.0;
                            c.vel = Vec3::ZERO;
                        }
                        log(&format!("t1a QA f{frame}: car put near {to:?} (stage {}), y {y:.2}", self.stage));
                    }
                    if tm == 150 {
                        self.shot = Some(if self.stage == 7 { c"ms0:/PSP/stilwater-qa-t1a_10.bmp" } else { c"ms0:/PSP/stilwater-qa-t1a_11.bmp" });
                    }
                }
                if self.stage == 7 && t.phase == Phase::DropOff && tm > 160 {
                    self.next(8);
                } else if t.phase == Phase::Done {
                    log(&format!("t1a QA f{frame}: tss01a DONE, cash {}", game.cash));
                    self.next(9);
                } else if tm > 900 {
                    log(&format!("t1a QA f{frame}: FAIL stage {} phase {:?}", self.stage, t.phase));
                    self.done = true;
                }
            }
            // after the splash: a street shot (peds / traffic back)
            _ => {
                if tm == 200 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-t1a_12.bmp");
                }
                if tm > 210 {
                    self.done = true;
                    log(&format!("t1a QA f{frame}: route done"));
                }
            }
        }
        Some((b, st))
    }
}
