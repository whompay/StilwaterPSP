// SPDX-License-Identifier: Apache-2.0
//! s18 act18: the first activities on the PSP, SCALED DOWN (USER: playable > complete; one level each).
//!
//! Retail (research/interiors/xtbl vk_hitman01.xtbl + vk_hitman01.cts, lc_chop01.xtbl + lc_chop01.cts, US_Strings):
//! * Hitman 'Projects Hitman' (vk_hitman01, start navpoint `vk_hitman01_$activate`, radar map_start_hitman):
//!   8 targets on a hit list, one per level; LVL 1 = 'Dick' (PD_B_M_Bouncer-01 variant hitmanvar, knife, $100 +
//!   700 respect) at one of the `vk_hitman01_$n_L1_mark_*` navpoints; each kill pays the target's cash.
//! * Chop Shop 'Docks and Warehouses Chop Shop' (lc_chop01, start `lc_chop01_start`, drop-off
//!   `lc_chop01_delivery`, radar map_start_chopshop): a list of wanted cars; LVL 1 = 'Reaper' (sp_hearse01,
//!   $1500 + 700 respect); retail wanted cars drive in the city traffic and are shown on the map.
//! PSP: walk into the start marker (no intro cutscene: hitman_sunnyvale / chopshop_seaport skipped, RAM);
//! Hitman: the target's mark is blipped; within SWAP_R m the street looks are swapped for the target look
//! (Peds::mission_begin like tss01a) and Dick stands at his mark, fights back when the player comes near or hurts
//! him (KIND_THUG melee punches; retail knife: GUESSED), killed -> back to the start = paid. Chop Shop: the wanted
//! car stands PARKED at a retail parking.cts spot ~170 m from the shop (psp-pack picks it; GUESSED, retail: in
//! traffic), its own model (act_car_0.pak, loaded for the activity only, Cars::add_model); drive it into the
//! drop-off, stop -> the player gets out, the car is taken, paid. No timers, no notoriety, no witnesses.
//! Fail: beaten below LOSE_AT -> 'FAILED', the marker comes back. Only LVL 1; replays pay cash, respect only
//! the first time (retail UNL_FINAL_ACT_LEVEL_COMPLETE rule). Data: activity.pak (text) + act_0.pak + act_car_0.pak.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::fxcard::ParticleCard;
use crate::game::Game;
use crate::graphics::Renderer;
use crate::peds::{KIND_THUG, Peds};
use crate::world::World;

const TRIGGER_R: f32 = 1.6;
/// the target look is loaded / Dick stands at his mark when the player comes this close (street looks swapped)
const SWAP_R: f32 = 110.0;
/// Dick notices the player (GUESSED; retail: his AI)
const NOTICE_R: f32 = 12.0;
/// the target look goes (street looks back) once the player is this far from the body
const LEAVE_R: f32 = 60.0;
/// the wanted car is put at its spot when the player comes this close (city streamed there)
const CAR_SPAWN_R: f32 = 120.0;
/// drop-off: car centre within, speed below
const DELIVER_R: f32 = 4.5;
const DELIVER_SPEED: f32 = 2.5;
const LOSE_AT: f32 = 0.1;
/// hud_sheet_03 cells (sr-ui MAP_ICONS): map_start_hitman / map_start_chopshop
const ICON_HITMAN: (u16, u16) = (101, 245);
const ICON_CHOP: (u16, u16) = (101, 5);
/// paint of the hearse (black, GUESSED)
const HEARSE_PAINT: [f32; 3] = [0.06, 0.06, 0.07];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Idle,
    /// hit list given, go to the target's mark
    HitGo,
    /// Dick at his mark
    HitKill,
    /// 'Return to receive your payment.'
    HitReturn,
    /// find + steal the wanted car
    ChopFind,
    /// in the wanted car: to the drop-off
    ChopDeliver,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Hitman,
    Chop,
}

/// What the frame asks of the console: damage taken (blood / sound), the player left the car, the end.
#[derive(Default)]
pub struct Frame {
    pub dmg: f32,
    pub left_car: bool,
    pub won: Option<Kind>,
    /// failed (beaten): the console shows the failure screen (Activities::fail_screen)
    pub failed: Option<Kind>,
}

pub struct Activities {
    navs: Vec<(String, Vec3, f32)>,
    strings: Vec<(String, String)>,
    /// look + punch lines for Peds::mission_begin
    look_txt: String,
    hit: Option<(String, i32, i32)>,
    chop: Option<(String, String, i32, i32, String)>,
    pub state: State,
    pub t: f32,
    armed: [bool; 2],
    /// s35 map35: the story opened the activities (Mission::activities_open). Closed = no icon, no marker, no start.
    open: bool,
    /// s35 map35: a story mission runs (no start markers)
    held: bool,
    mark: Vec3,
    target: Option<usize>,
    looks_in: bool,
    car_model: Option<usize>,
    car_placed: bool,
    said_wrong: bool,
    /// levels done (0/1) and respect earned (save18 may store these)
    pub hit_done: u8,
    pub chop_done: u8,
    pub respect: i32,
    pub runs: u32,
    /// pending splash (kind, cash, respect)
    win: Option<(Kind, i32, i32)>,
    lost: Option<Kind>,
    /// message (title, line, seconds left, gold)
    pub msg: Option<(String, String, f32, bool)>,
    rng: u32,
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

impl Activities {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("activity.pak")?;
        let txt = core::str::from_utf8(&raw).ok()?;
        let mut a = Self {
            navs: Vec::new(),
            strings: Vec::new(),
            look_txt: String::new(),
            hit: None,
            chop: None,
            state: State::Idle,
            t: 0.0,
            armed: [true; 2],
            open: false, // s35 map35
            held: false,
            mark: Vec3::ZERO,
            target: None,
            looks_in: false,
            car_model: None,
            car_placed: false,
            said_wrong: false,
            hit_done: 0,
            chop_done: 0,
            respect: 0,
            runs: 0,
            win: None,
            lost: None,
            msg: None,
            rng: unsafe { psp::sys::sceKernelGetSystemTimeLow() } | 1,
        };
        for l in txt.lines() {
            if let Some(kv) = l.strip_prefix("string ") {
                if let Some((k, v)) = kv.split_once('=') {
                    a.strings.push((String::from(k), String::from(v)));
                }
                continue;
            }
            if l.starts_with("look ") || l.starts_with("punch ") {
                a.look_txt.push_str(l);
                a.look_txt.push('\n');
                continue;
            }
            let t: Vec<&str> = l.split_whitespace().collect();
            let num = |i: usize| t.get(i).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
            match t.first().copied() {
                Some("nav") if t.len() >= 6 => {
                    let f = |i: usize| t[i].parse::<f32>().unwrap_or(0.0);
                    a.navs.push((String::from(t[1]), Vec3::new(f(2), f(3), f(4)), f(5)));
                }
                // hit <lvl> <name> <char> <weapon> <cash> <respect>
                Some("hit") if t.len() >= 7 && a.hit.is_none() => a.hit = Some((t[2].replace('_', " "), num(5), num(6))),
                // chop <lvl> <type> <name> <cash> <respect> <pak>
                Some("chop") if t.len() >= 7 && a.chop.is_none() => a.chop = Some((String::from(t[2]), t[3].replace('_', " "), num(4), num(5), String::from(t[6]))),
                _ => {}
            }
        }
        let hit_ok = a.hit.is_some() && a.nav("vk_hitman01_$activate").is_some() && a.marks().next().is_some() && a.look_txt.contains("look ");
        let chop_ok = a.chop.is_some() && a.nav("lc_chop01_start").is_some() && a.nav("lc_chop01_delivery").is_some() && a.nav("chop_spot").is_some();
        if !hit_ok {
            a.hit = None;
        }
        if !chop_ok {
            a.chop = None;
        }
        log(&format!("act18: activity.pak: {} navs, {} strings, hitman {:?} ({} marks), chop {:?}", a.navs.len(), a.strings.len(), a.hit, a.marks().count(), a.chop));
        if a.hit.is_none() && a.chop.is_none() {
            return None;
        }
        a.icons();
        Some(a)
    }

    fn nav(&self, name: &str) -> Option<Vec3> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| n.1)
    }

    /// s19 play19: the Hitman start marker = retail vk_hitman01_$warp-nav (the street spot retail warps the
    /// player to after the intro); retail vk_hitman01_$activate stands under a 14 m overhang where the PSP height
    /// map has the roof on top (QA 19503: the player fell through -> bay -> spawn). Fallback: $activate.
    fn hit_start(&self) -> Option<Vec3> {
        self.nav("vk_hitman01_$warp-nav").or_else(|| self.nav("vk_hitman01_$activate"))
    }

    fn nav_yaw(&self, name: &str) -> Option<(Vec3, f32)> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (n.1, n.2))
    }

    fn marks(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.navs.iter().filter(|n| n.0.contains("_L1_mark_")).map(|n| n.1)
    }

    /// retail string (tags stripped by psp-pack), else the built-in copy of the retail text
    fn s(&self, key: &str) -> String {
        if let Some((_, v)) = self.strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            return v.clone();
        }
        String::from(match key {
            "ACT_HITMAN_VK" => "Projects Hitman",
            "ACT_HITMAN_LIST" => "Eliminate the people on the hit list.",
            "ACT_HITMAN_START_MSG" => "Take out the targets.",
            "ACT_HITMAN_KILL_MSG" => "Target killed successfully.",
            "HITMAN_SUCCESS" => "You killed %s.",
            "ACT_HITMAN_COMPLETE_MSG" => "Return to receive your payment.",
            "ACT_CHOP_LC_CHOP01" => "Docks and Warehouses Chop Shop",
            "ACT_CHOP_LIST" => "Bring cars from the list back to the chop shop.",
            "ACT_CHOP_SHOP_APPROACH_CAR_MSG" => "Catch that car and steal it.",
            "ACT_CHOP_SHOP_DELIVER_CAR_MSG" => "Deliver the car to the chop shop.",
            "ACT_CHOP_NOT_WANTED" => "The shop doesn't want that vehicle.",
            "ACTIVITY_SUCCESS_SUB_TEXT" => "Completed",
            "CHOP_SHOP_SUCCESS_SUB_TEXT" => "Vehicle Delivered",
            "ACTIVITY_FAILURE_SUB_TEXT" => "FAILED",
            "ACTIVITY_CANCEL_SUB_TEXT" => "Activity Canceled",
            _ => "",
        })
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Radar / pause-map start icons (hidden while one runs).
    fn icons(&self) {
        let mut v: Vec<(f32, f32, u16, u16)> = Vec::new();
        if self.state == State::Idle {
            if let Some(p) = self.start_of(Kind::Hitman) /* s35 map35: None while closed */ {
                v.push((p.x, p.z, ICON_HITMAN.0, ICON_HITMAN.1));
            }
            if let Some(p) = self.start_of(Kind::Chop) {
                v.push((p.x, p.z, ICON_CHOP.0, ICON_CHOP.1));
            }
        }
        crate::hud::set_activity_pois(&v);
    }

    pub fn running(&self) -> bool {
        self.state != State::Idle
    }

    /// s35 map35: console.rs, every frame: `open` = the story opened the activities, `story` = a story mission runs.
    /// The ONE gate: start_of() gives the radar / pause-map icon, the marker in the world and the start itself.
    pub fn gate(&mut self, open: bool, story: bool) {
        self.held = story;
        if open != self.open {
            self.open = open;
            self.armed = [false; 2]; // opened under the player's feet: he steps off first
            self.icons();
            log(&format!("map35: activities {}", if open { "OPEN (Hitman, Chop Shop)" } else { "closed" }));
        }
    }

    /// The start marker of an activity; None = not in the pak or (idle) not opened by the story yet (s35 map35).
    fn start_of(&self, k: Kind) -> Option<Vec3> {
        if !self.open && self.state == State::Idle {
            return None;
        }
        match k {
            Kind::Hitman => self.hit.as_ref().and(self.hit_start()),
            Kind::Chop => self.chop.as_ref().and(self.nav("lc_chop01_start")),
        }
    }

    /// Start markers (idle), the target's kill marker, the drop-off / wanted car markers.
    pub fn cards(&self, time: f32, peds: Option<&Peds>, cars: Option<&crate::cars::Cars>, out: &mut Vec<ParticleCard>) {
        let pulse = 0.75 + 0.25 * (time * 3.0).sin();
        let column = |out: &mut Vec<ParticleCard>, m: Vec3, c: [f32; 3]| {
            out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: [c[0] * pulse, c[1] * pulse, c[2] * pulse, 1.0], additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [c[0] * 0.8 * pulse, c[1] * 0.8 * pulse, c[2] * 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
        };
        match self.state {
            State::Idle if self.held => {} // s35 map35: a story mission runs
            State::Idle => {
                // retail activity start: yellow-orange (GUESSED colour)
                for k in [Kind::Hitman, Kind::Chop] {
                    if let Some(m) = self.start_of(k) {
                        column(out, m, [1.0, 0.6, 0.1]);
                    }
                }
            }
            State::HitKill => {
                if let (Some(pd), Some(i)) = (peds, self.target) {
                    if !pd.is_dead(i) {
                        if let Some(p) = pd.pos_of(i) {
                            out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                        }
                    }
                }
            }
            State::HitReturn => {
                if let Some(m) = self.start_of(Kind::Hitman) {
                    column(out, m, [0.3, 0.8, 1.0]);
                }
            }
            State::ChopFind => {
                if let (Some(cs), Some(m)) = (cars, self.car_model) {
                    if let Some(c) = cs.list.iter().find(|c| c.model() == m) {
                        out.push(ParticleCard { pos: c.pos + Vec3::Y * 2.4, size: 0.18, colour: [0.3 * pulse, 0.8 * pulse, 1.0 * pulse, 1.0], additive: true, ..ParticleCard::default() });
                    }
                }
            }
            State::ChopDeliver => {
                if let Some(m) = self.nav("lc_chop01_delivery") {
                    column(out, m, [0.3, 0.8, 1.0]);
                }
            }
            _ => {}
        }
    }

    /// Message text (objectives, kill / delivered lines, FAILED).
    pub fn overlay(&mut self, dt: f32, quads: &mut Vec<crate::sr_ui::UiQuad>, font: Option<&crate::sr_ui::FontAtlas>) {
        let Some((title, line, left, gold)) = self.msg.as_mut() else { return };
        *left -= dt;
        if *left <= 0.0 {
            self.msg = None;
            return;
        }
        let Some(f) = font else { return };
        let a = left.min(0.5) * 2.0;
        if *gold {
            crate::sr_ui::text(quads, f, title, 240.0, 96.0, 26.0, [1.0, 0.82, 0.25, a], crate::sr_ui::Align::Center);
            crate::sr_ui::text(quads, f, line, 240.0, 128.0, 15.0, [1.0, 1.0, 1.0, a], crate::sr_ui::Align::Center);
        } else {
            crate::sr_ui::text(quads, f, title, 240.0, 206.0, 15.0, [1.0, 1.0, 1.0, a], crate::sr_ui::Align::Center);
            crate::sr_ui::text(quads, f, line, 240.0, 224.0, 13.0, [0.85, 0.85, 0.85, a], crate::sr_ui::Align::Center);
        }
    }

    /// Once per frame (on foot and in a car, not in a store / menu). `story_busy` = a story mission runs (no
    /// start then). `driving` = the player's car index.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, world: &World, peds: Option<&mut Peds>, mut cars: Option<&mut crate::cars::Cars>, game: &mut Game, story_busy: bool, driving: Option<usize>, dt: f32) -> Frame { // s19 fix: mut cars
        let mut out = Frame::default();
        if crate::interior::inside() || crate::interior::busy() {
            return out;
        }
        self.t += dt;
        match self.state {
            State::Idle => {
                for (n, k) in [Kind::Hitman, Kind::Chop].into_iter().enumerate() {
                    let Some(m) = self.start_of(k) else { continue };
                    let d = flat(game.player, m);
                    if d > 3.0 {
                        self.armed[n] = true;
                    }
                    if self.armed[n] && !story_busy && !game.in_car && d < TRIGGER_R && (game.player.y - m.y).abs() < 2.0 {
                        self.armed[n] = false;
                        match k {
                            Kind::Hitman => self.start_hit(peds.as_deref()),
                            Kind::Chop => self.start_chop(cars.as_deref_mut()),
                        }
                        break;
                    }
                }
            }
            State::HitGo => {
                let Some(pd) = peds else { return out };
                if flat(game.player, self.mark) < SWAP_R && self.t > 1.0 {
                    if pd.mission {
                        return out; // someone else's actors (should not happen: story missions are held)
                    }
                    let (f0, l0) = free();
                    if !pd.mission_begin(&self.look_txt) {
                        log(&format!("act18: hitman: target look act_0.pak NOT loaded (free {f0} KiB, largest {l0} KiB) - street looks back, retry in 5 s"));
                        pd.street_reload();
                        self.t = -4.0;
                        return out;
                    }
                    self.looks_in = true;
                    let (f1, l1) = free();
                    // retail target stands at his mark facing a random way (GUESSED)
                    let yaw = self.rand() * core::f32::consts::TAU;
                    pd.mission_spawn(world, self.mark, yaw, 0, KIND_THUG);
                    self.target = Some(pd.list.len() - 1);
                    self.state = State::HitKill;
                    self.t = 0.0;
                    let start = self.s("ACT_HITMAN_START_MSG");
                    self.say(&start, "", 6.0, false);
                    crate::hud::set_objective_blip(None);
                    log(&format!("act18: hitman: street looks swapped for the target look at {:.0} m, Dick at {:?}; free {f0} -> {f1} KiB, largest {l0} -> {l1} KiB", flat(game.player, self.mark), self.mark));
                }
            }
            State::HitKill => {
                let Some(pd) = peds else { return out };
                let Some(ti) = self.target else { return out };
                if pd.idle_thug(ti) && pd.pos_of(ti).is_some_and(|p| flat(p, game.player) < NOTICE_R) {
                    pd.activate(ti);
                    log(&format!("act18: hitman: Dick attacks (player {:.1} m), free {} KiB, largest {} KiB", flat(game.player, self.mark), free().0, free().1));
                }
                let dmg = pd.fight(world, game.player, dt);
                if dmg > 0.0 && !game.in_car {
                    game.health = (game.health - dmg).max(0.0);
                    out.dmg = dmg;
                }
                if let Some(p) = pd.pos_of(ti).filter(|_| !pd.is_dead(ti)) {
                    crate::hud::set_target_blips(&[(p.x, p.z)]);
                }
                if pd.is_dead(ti) {
                    crate::hud::set_target_blips(&[]);
                    let name = self.hit.as_ref().map_or(String::new(), |h| h.0.clone());
                    let (a, b) = (self.s("ACT_HITMAN_KILL_MSG"), self.s("HITMAN_SUCCESS").replace("%s", &name));
                    self.say(&a, &b, 5.0, false);
                    self.state = State::HitReturn;
                    self.t = 0.0;
                    log(&format!("act18: hitman: {name} killed, health {:.2}, free {} KiB, largest {} KiB", game.health, free().0, free().1));
                } else if game.health < LOSE_AT {
                    self.fail(Some(pd), game, "");
                    out.failed = self.lost;
                }
            }
            State::HitReturn => {
                if let Some(pd) = peds {
                    if self.looks_in {
                        pd.fight(world, game.player, dt); // the body (thrown / falling) settles
                        if flat(game.player, self.mark) > LEAVE_R {
                            self.street_back(pd);
                        }
                    }
                }
                if self.t > 5.0 && self.t - dt <= 5.0 {
                    let l = self.s("ACT_HITMAN_COMPLETE_MSG");
                    self.say(&l, "", 6.0, false);
                    crate::hud::set_objective_blip(self.start_of(Kind::Hitman).map(|p| (p.x, p.z)));
                }
                if let Some(m) = self.start_of(Kind::Hitman) {
                    if self.t > 1.0 && flat(game.player, m) < 3.0 && (game.player.y - m.y).abs() < 2.5 {
                        let (cash, resp) = self.hit.as_ref().map_or((0, 0), |h| (h.1, h.2));
                        let resp = if self.hit_done == 0 { resp } else { 0 };
                        self.hit_done = 1;
                        self.finish(Kind::Hitman, cash, resp, game);
                        out.won = Some(Kind::Hitman);
                    }
                }
            }
            State::ChopFind | State::ChopDeliver => {
                let Some(cs) = cars else {
                    self.cancel(game, "act18: chop: the parked cars went (Cars None) - canceled");
                    return out;
                };
                let Some(m) = self.car_model.filter(|m| *m < cs.models()) else {
                    self.cancel(game, "act18: chop: the wanted car model is gone (cars reopened) - canceled");
                    return out;
                };
                if game.health < LOSE_AT {
                    self.chop_drop(cs, driving, game, world, &mut out);
                    self.fail(peds, game, "");
                    out.failed = self.lost;
                    return out;
                }
                let Some((spot, spot_yaw)) = self.nav_yaw("chop_spot") else { return out };
                if !self.car_placed && flat(game.player, spot) < CAR_SPAWN_R {
                    self.car_placed = cs.spawn_kept(world, m, spot, spot_yaw, HEARSE_PAINT).is_some();
                    log(&format!("act18: chop: wanted car placed at {spot:?} ({}), free {} KiB, largest {} KiB", self.car_placed, free().0, free().1));
                }
                let mine = driving.and_then(|ci| cs.car(ci)).filter(|c| c.model() == m).copied();
                match (self.state, mine) {
                    (State::ChopFind, Some(_)) => {
                        self.state = State::ChopDeliver;
                        self.t = 0.0;
                        let l = self.s("ACT_CHOP_SHOP_DELIVER_CAR_MSG");
                        self.say(&l, "", 6.0, false);
                        crate::hud::set_objective_blip(self.nav("lc_chop01_delivery").map(|p| (p.x, p.z)));
                        log("act18: chop: in the wanted car");
                    }
                    (State::ChopDeliver, None) => {
                        self.state = State::ChopFind;
                        self.t = 0.0;
                        let l = self.s("ACT_CHOP_SHOP_APPROACH_CAR_MSG");
                        self.say(&l, "", 5.0, false);
                        log("act18: chop: out of the wanted car");
                    }
                    _ => {}
                }
                let del = self.nav("lc_chop01_delivery").unwrap_or(spot);
                match self.state {
                    State::ChopFind => {
                        // blip on the wanted car (retail 'The cars needed are indicated.'), else its spot
                        let at = cs.list.iter().find(|c| c.model() == m).map_or(spot, |c| c.pos);
                        crate::hud::set_objective_blip(Some((at.x, at.z)));
                        // another car driven into the shop
                        let other = driving.and_then(|ci| cs.car(ci)).filter(|c| c.model() != m).map(|c| c.pos);
                        if other.is_some_and(|p| flat(p, del) < DELIVER_R + 2.0) {
                            if !self.said_wrong {
                                self.said_wrong = true;
                                let l = self.s("ACT_CHOP_NOT_WANTED");
                                self.say(&l, "", 4.0, false);
                            }
                        } else {
                            self.said_wrong = false;
                        }
                    }
                    State::ChopDeliver => {
                        if let Some(c) = mine {
                            if flat(c.pos, del) < DELIVER_R && c.speed.abs() < DELIVER_SPEED {
                                log(&format!("act18: chop: delivered at {:?} (speed {:.1}), {:.0} s", c.pos, c.speed, self.t));
                                self.chop_drop(cs, driving, game, world, &mut out);
                                let (cash, resp) = self.chop.as_ref().map_or((0, 0), |c| (c.2, c.3));
                                let resp = if self.chop_done == 0 { resp } else { 0 };
                                self.chop_done = 1;
                                self.finish(Kind::Chop, cash, resp, game);
                                out.won = Some(Kind::Chop);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    fn start_hit(&mut self, peds: Option<&Peds>) {
        let Some((name, cash, _)) = self.hit.clone() else { return };
        if peds.is_none() {
            log("act18: hitman: no peds (Peds None) - not started");
            return;
        }
        let n = self.marks().count().max(1);
        let k = (self.rand() * n as f32) as usize % n;
        let m = self.marks().nth(k).unwrap_or(Vec3::ZERO); // s19 fix: borrow ends before the assignment
        self.mark = m;
        self.state = State::HitGo;
        self.t = 0.0;
        self.runs += 1;
        self.target = None;
        let (title, line) = (self.s("ACT_HITMAN_VK"), self.s("ACT_HITMAN_LIST"));
        self.say(&title, &line, 7.0, false);
        crate::hud::set_objective_blip(Some((self.mark.x, self.mark.z)));
        crate::hud::set_static_pois(false);
        self.icons();
        log(&format!("act18: hitman START run {}: LVL 1 target {name} (${cash}) at L1 mark {k} {:?}, free {} KiB, largest {} KiB", self.runs, self.mark, free().0, free().1));
    }

    fn start_chop(&mut self, cars: Option<&mut crate::cars::Cars>) {
        let Some((ty, name, cash, _, pak)) = self.chop.clone() else { return };
        let Some(cs) = cars else {
            log("act18: chop: no parked cars (Cars None) - not started");
            return;
        };
        let (f0, l0) = free();
        let Some(m) = cs.add_model(&pak, &ty) else {
            log(&format!("act18: chop: {pak} NOT loaded (free {f0} KiB, largest {l0} KiB) - not started"));
            let c = self.s("ACTIVITY_CANCEL_SUB_TEXT");
            self.say(&c, "", 4.0, true);
            return;
        };
        let (f1, l1) = free();
        self.car_model = Some(m);
        self.car_placed = false;
        self.said_wrong = false;
        self.state = State::ChopFind;
        self.t = 0.0;
        self.runs += 1;
        let (title, line) = (self.s("ACT_CHOP_LC_CHOP01"), self.s("ACT_CHOP_SHOP_APPROACH_CAR_MSG"));
        self.say(&title, &line, 7.0, false);
        crate::hud::set_objective_blip(self.nav("chop_spot").map(|p| (p.x, p.z)));
        crate::hud::set_static_pois(false);
        self.icons();
        log(&format!("act18: chop START run {}: LVL 1 wanted {name} ({ty}, ${cash}) model {m}; car pak free {f0} -> {f1} KiB, largest {l0} -> {l1} KiB", self.runs));
    }

    /// The wanted car out (the player first gets out of it).
    fn chop_drop(&mut self, cs: &mut crate::cars::Cars, driving: Option<usize>, game: &mut Game, world: &World, out: &mut Frame) {
        let Some(m) = self.car_model.take() else { return };
        if let Some(ci) = driving.filter(|&ci| cs.car(ci).is_some_and(|c| c.model() == m)) {
            if let Some((at, yaw)) = cs.exit(ci, world) {
                game.player = at;
                game.facing = yaw + core::f32::consts::PI;
            }
            game.in_car = false;
            out.left_car = true;
        }
        cs.drop_model(m);
        self.car_placed = false;
        log(&format!("act18: chop: wanted car + model dropped, free {} KiB, largest {} KiB", free().0, free().1));
    }

    fn street_back(&mut self, pd: &mut Peds) {
        if self.looks_in {
            self.looks_in = false;
            self.target = None;
            pd.mission_drop();
            pd.street_reload();
            log(&format!("act18: hitman: target look out, street looks back ({}), free {} KiB, largest {} KiB", pd.looks(), free().0, free().1));
        }
    }

    fn finish(&mut self, k: Kind, cash: i32, resp: i32, game: &mut Game) {
        game.cash += cash;
        self.respect += resp;
        self.win = Some((k, cash, resp));
        self.msg = None; // s19 play19: the objective line does not stay up after the splash (19504 shot act_11)
        self.state = State::Idle;
        self.armed = [false; 2];
        crate::hud::set_objective_blip(None);
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        self.icons();
        log(&format!("act18: {k:?} LVL 1 COMPLETE run {}: +${cash} (cash {}), +{resp} respect (total {}), free {} KiB, largest {} KiB", self.runs, game.cash, self.respect, free().0, free().1));
        crate::save::activity_done(if k == Kind::Hitman { "hitman" } else { "chop" }, self.hit_done, self.chop_done, self.respect); // s21 story21: saved + autosave
    }

    /// Hitman: the street looks come back after the splash (the body stays until then)
    pub fn after_win(&mut self, peds: Option<&mut Peds>) {
        if let Some(pd) = peds {
            self.street_back(pd);
        }
    }

    fn fail(&mut self, peds: Option<&mut Peds>, game: &mut Game, line: &str) {
        if let Some(pd) = peds {
            self.street_back(pd);
        }
        game.health = 1.0;
        self.lost = Some(if matches!(self.state, State::ChopFind | State::ChopDeliver) { Kind::Chop } else { Kind::Hitman });
        let _ = line;
        log(&format!("act18: {:?} FAILED (beaten), free {} KiB, largest {} KiB", self.state, free().0, free().1));
        self.state = State::Idle;
        self.armed = [false; 2];
        crate::hud::set_objective_blip(None);
        crate::hud::set_target_blips(&[]);
        crate::hud::set_static_pois(true);
        self.icons();
    }

    fn cancel(&mut self, game: &mut Game, why: &str) {
        let _ = game;
        log(why);
        self.car_model = None;
        self.car_placed = false;
        let c = self.s("ACTIVITY_CANCEL_SUB_TEXT");
        self.say(&c, "", 4.0, true);
        self.state = State::Idle;
        crate::hud::set_objective_blip(None);
        crate::hud::set_static_pois(true);
        self.icons();
    }

    /// The pending win splash: comp17's retail screen titled with the activity name + 'Completed' /
    /// 'Vehicle Delivered' (no unlock at LVL 1), else gold text.
    pub fn complete(&mut self, renderer: &mut Renderer) {
        let Some((k, cash, resp)) = self.win.take() else { return };
        let (id, name, title) = match k {
            Kind::Hitman => ("vk_hitman01", self.s("ACT_HITMAN_VK"), self.s("ACTIVITY_SUCCESS_SUB_TEXT")),
            Kind::Chop => ("lc_chop01", self.s("ACT_CHOP_LC_CHOP01"), self.s("CHOP_SHOP_SUCCESS_SUB_TEXT")),
        };
        let done = crate::comp::Done { mission: id, cash, respect: resp, unlocks: &[] };
        if !crate::comp::show_titled(renderer, &done, &name, &title) {
            let line = format!("{title}  ${cash}");
            self.say(&name, &line, 6.0, true);
        }
    }

    /// The pending failure: miss18's retail failure screen titled with the activity name + 'FAILED', else gold text.
    pub fn fail_screen(&mut self, renderer: &mut Renderer) {
        let Some(k) = self.lost.take() else { return };
        let (id, name) = match k {
            Kind::Hitman => ("vk_hitman01", self.s("ACT_HITMAN_VK")),
            Kind::Chop => ("lc_chop01", self.s("ACT_CHOP_LC_CHOP01")),
        };
        let f = self.s("ACTIVITY_FAILURE_SUB_TEXT");
        if !crate::comp::show_failed_titled(renderer, id, &name, &f, "You died.") /* s21 story21: retail MISSION_FAILURE_DIED_TEXT */ {
            self.say(&f, &name, 5.0, true);
        }
    }

    pub fn progress(&self) -> (u8, u8, i32) {
        (self.hit_done, self.chop_done, self.respect)
    }

    pub fn set_progress(&mut self, hit: u8, chop: u8, respect: i32) {
        self.hit_done = hit;
        self.chop_done = chop;
        self.respect = respect;
    }

    // ---- QA helpers
    /// s35 map35: end the running activity without a result
    pub fn qa_stop(&mut self, game: &mut Game) {
        self.cancel(game, "map35 QA: activity stopped");
        self.armed = [false; 2];
        self.msg = None;
    }
    pub fn qa_nav(&self, name: &str) -> Option<Vec3> {
        if name == "mark" {
            return Some(self.mark);
        }
        if name == "hit_start" {
            return self.hit_start(); // s19 play19
        }
        self.nav(name)
    }
    pub fn qa_target(&self, peds: &Peds) -> Option<Vec3> {
        self.target.filter(|&i| !peds.is_dead(i)).and_then(|i| peds.pos_of(i))
    }
    pub fn qa_car_model(&self) -> Option<usize> {
        self.car_model
    }
}

// ------------------------------------------------------------------------------------------------
// s18 act18 QA (STILWATER_QA_ACT): Hitman LVL 1 then Chop Shop LVL 1 to the end with QA teleports (+ a restream
// by the console after each): hitman start -> walk in -> 9 m from Dick's mark -> aim + fire until dead -> back to
// the start -> splash -> chop start -> walk in -> next to the wanted car at its parking spot -> Triangle -> the car
// put 12 m before the drop-off facing it -> gas, brake -> delivered -> splash. Shots ms0:/PSP/stilwater-qa-act_NN.bmp.

use psp::sys::CtrlButtons;

pub const QA_START: u32 = 200;

#[derive(Default)]
pub struct Qa {
    stage: u8,
    timer: u32,
    pub shot: Option<&'static core::ffi::CStr>,
    /// teleport (pos, facing) the console does + restreams round it this frame
    pub teleport: Option<(Vec3, f32)>,
    pub done: bool,
    placed_at: Option<u32>,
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
    fn next(&mut self, s: u8) {
        self.stage = s;
        self.timer = 0;
    }

    /// Pad for this frame; None = not driving (frames before QA_START / after done).
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, frame: u32, a: &Activities, peds: Option<&Peds>, mut cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, game: &mut Game, world: &World) -> Option<(CtrlButtons, glam::Vec2)> {
        if self.done || frame < QA_START {
            return None;
        }
        let mut b = CtrlButtons::empty();
        let mut st = glam::Vec2::ZERO;
        self.timer += 1;
        let tm = self.timer;
        if frame % 60 == 0 {
            let (f, l) = free();
            log(&format!("act QA f{frame}: stage {} state {:?} t {:.1} player {:?} in car {} health {:.2} cash {} peds {} (looks {}, mission {}) cars {} free {f} KiB largest {l} KiB", self.stage, a.state, a.t, game.player, game.in_car, game.health, game.cash, peds.map_or(0, |p| p.list.len()), peds.map_or(0, |p| p.looks()), peds.is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len())));
        }
        if a.running() && game.health < 0.3 {
            log(&format!("act QA f{frame}: health {:.2} -> 1.0 (QA)", game.health));
            game.health = 1.0;
        }
        // s19 play19: no game::place() here: the far target's height tiles are not loaded before the teleport, so
        // place() picked the first loaded spot up to 118 m away (19504: 54 m off Dick's mark); the console's restream
        // after the teleport puts the player on the ground (navs carry their street height).
        let tp = |at: Vec3, to: Vec3| -> (Vec3, f32) {
            let _ = world;
            (at, face(to - at))
        };
        match self.stage {
            // Hitman start
            0 => {
                if let Some(s) = a.qa_nav("hit_start") {
                    self.teleport = Some(tp(s + Vec3::new(3.5, 0.0, 0.0), s));
                    log(&format!("act QA f{frame}: to the Hitman start {s:?}"));
                    self.next(1);
                } else {
                    log("act QA: FAIL no hitman start nav");
                    self.done = true;
                }
            }
            1 => {
                let s = a.qa_nav("hit_start").unwrap_or(game.player);
                if tm > 40 && a.state == State::Idle {
                    st = qa_stick(game, s) * 0.6;
                }
                if a.state == State::HitGo {
                    if tm % 1000 == 0 || self.placed_at.is_none() {
                        self.placed_at = Some(tm);
                        log(&format!("act QA f{frame}: Hitman started, mark {:?}", a.qa_nav("mark")));
                    }
                    if tm == self.placed_at.unwrap_or(0) + 40 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-act_01.bmp");
                    }
                    if tm > self.placed_at.unwrap_or(0) + 60 {
                        self.placed_at = None;
                        let m = a.qa_nav("mark").unwrap_or(game.player);
                        self.teleport = Some(tp(m + Vec3::new(0.0, 0.0, 9.0), m));
                        self.next(2);
                    }
                }
                if tm > 900 {
                    log(&format!("act QA f{frame}: FAIL hitman did not start"));
                    self.done = true;
                }
            }
            // Dick at his mark
            2 => {
                if a.state == State::HitKill && tm == 70 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_02.bmp");
                }
                if a.state == State::HitKill && tm > 80 {
                    self.next(3);
                }
                if tm > 900 {
                    log(&format!("act QA f{frame}: FAIL Dick did not appear (state {:?})", a.state));
                    self.done = true;
                }
            }
            // aim + fire
            3 => {
                if a.state != State::HitKill {
                    log(&format!("act QA f{frame}: target done, state {:?}", a.state));
                    self.next(4);
                } else if let Some(v) = peds.and_then(|p| a.qa_target(p)) {
                    if tm % 120 == 60 && flat(v, game.player) > 10.0 {
                        world_note(v);
                        self.teleport = Some(tp(v + Vec3::new(5.0, 0.0, 0.0), v));
                    }
                    let d = v - game.player;
                    if Vec3::new(d.x, 0.0, d.z).length() > 0.5 {
                        game.facing = face(d);
                        game.camera_yaw = game.facing;
                    }
                    b = CtrlButtons::LTRIGGER;
                    if tm > 20 && tm % 30 > 10 && tm % 4 < 2 {
                        b |= CtrlButtons::TRIANGLE;
                    }
                    if tm == 14 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-act_03.bmp");
                    }
                }
                if tm > 3600 {
                    log(&format!("act QA f{frame}: FAIL Dick alive after 60 s"));
                    self.done = true;
                }
            }
            // killed: shot, back to the start
            4 => {
                if tm == 25 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_04.bmp");
                }
                let s = a.qa_nav("hit_start").unwrap_or(game.player);
                if tm == 330 {
                    self.teleport = Some(tp(s + Vec3::new(4.0, 0.0, 0.0), s));
                }
                if tm == 380 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_05.bmp");
                }
                if tm > 390 && a.state == State::HitReturn {
                    st = qa_stick(game, s) * 0.6;
                }
                if a.hit_done == 1 && a.state == State::Idle {
                    log(&format!("act QA f{frame}: Hitman LVL 1 done, cash {}", game.cash));
                    self.next(5);
                }
                if tm > 1500 {
                    log(&format!("act QA f{frame}: FAIL no payment at the start (state {:?})", a.state));
                    self.done = true;
                }
            }
            // after the splash; to the chop shop
            5 => {
                if tm == 40 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_06.bmp");
                }
                let s = a.qa_nav("lc_chop01_start").unwrap_or(game.player);
                if tm == 60 {
                    self.teleport = Some(tp(s + Vec3::new(3.5, 0.0, 0.0), s));
                    log(&format!("act QA f{frame}: to the Chop Shop start {s:?}"));
                }
                if tm > 100 && a.state == State::Idle {
                    st = qa_stick(game, s) * 0.6;
                }
                if a.state == State::ChopFind {
                    log(&format!("act QA f{frame}: Chop Shop started"));
                    self.next(6);
                }
                if tm > 1000 {
                    log(&format!("act QA f{frame}: FAIL chop did not start"));
                    self.done = true;
                }
            }
            // to the wanted car, get in
            6 => {
                if tm == 40 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_07.bmp");
                }
                let spot = a.qa_nav("chop_spot").unwrap_or(game.player);
                if tm == 80 {
                    self.teleport = Some(tp(spot + Vec3::new(6.0, 0.0, 6.0), spot));
                }
                let m = a.qa_car_model();
                let car = cars.as_ref().and_then(|cs| cs.list.iter().enumerate().find(|(_, c)| Some(c.model()) == m).map(|(i, c)| (i, *c)));
                if let (true, Some((_, c))) = (tm > 120, car) {
                    if self.placed_at.is_none() {
                        self.placed_at = Some(tm);
                        log(&format!("act QA f{frame}: the wanted car stands at {:?} yaw {:.2}", c.pos, c.yaw));
                    }
                    let p0 = self.placed_at.unwrap_or(tm);
                    if tm == p0 + 30 {
                        self.shot = Some(c"ms0:/PSP/stilwater-qa-act_08.bmp");
                    }
                    if tm == p0 + 40 {
                        let side = Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin());
                        self.teleport = Some(tp(c.pos + side * 1.9, c.pos));
                    }
                    if tm > p0 + 50 && tm % 6 == 0 {
                        b = CtrlButtons::TRIANGLE;
                    }
                }
                if driving.is_some() && a.state == State::ChopDeliver {
                    log(&format!("act QA f{frame}: in the wanted car"));
                    self.placed_at = None;
                    self.next(7);
                }
                if tm > 1500 {
                    log(&format!("act QA f{frame}: FAIL not in the wanted car (state {:?})", a.state));
                    self.done = true;
                }
            }
            // the drive in: car put 12 m before the drop-off, gas then brake
            7 => {
                let del = a.qa_nav("lc_chop01_delivery").unwrap_or(game.player);
                if tm == 30 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_09.bmp");
                }
                if let (Some(ci), Some(cs)) = (driving, cars.as_deref_mut()) {
                    if tm == 60 {
                        let s = a.qa_nav("lc_chop01_start").unwrap_or(del);
                        // approach along start -> delivery (the shop's yard), from 12 m out
                        let dir = Vec3::new(del.x - s.x, 0.0, del.z - s.z);
                        let dir = if dir.length() > 0.5 { dir / dir.length() } else { Vec3::Z };
                        let from = crate::game::place(world, del - dir * 12.0);
                        if let Some(c) = cs.list.get_mut(ci) {
                            c.pos = from;
                            c.yaw = dir.x.atan2(dir.z);
                            c.speed = 0.0;
                            c.vel = Vec3::ZERO;
                        }
                        self.teleport = Some((from, dir.x.atan2(dir.z) + core::f32::consts::PI));
                        log(&format!("act QA f{frame}: the car put at {from:?}, 12 m before the drop-off {del:?}"));
                    }
                    if tm > 90 {
                        let c = cs.list[ci];
                        let d = flat(c.pos, del);
                        if d > 5.0 && c.speed < 6.0 {
                            b = CtrlButtons::CROSS;
                        } else if c.speed > 0.3 {
                            b = CtrlButtons::SQUARE;
                        }
                        if tm % 20 == 0 {
                            log(&format!("act QA f{frame}: drive in: {d:.1} m to go, speed {:.1}", c.speed));
                        }
                        if tm == 110 {
                            self.shot = Some(c"ms0:/PSP/stilwater-qa-act_10.bmp");
                        }
                    }
                }
                if a.chop_done == 1 && a.state == State::Idle {
                    log(&format!("act QA f{frame}: Chop Shop LVL 1 done, cash {}, respect {}", game.cash, a.respect));
                    self.next(8);
                }
                if tm > 1500 {
                    log(&format!("act QA f{frame}: FAIL not delivered (state {:?})", a.state));
                    self.done = true;
                }
            }
            _ => {
                if tm == 40 {
                    self.shot = Some(c"ms0:/PSP/stilwater-qa-act_11.bmp");
                }
                if tm > 60 {
                    let (f, l) = free();
                    log(&format!("act QA f{frame}: ROUTE DONE: hitman {} chop {} respect {} cash {}, free {f} KiB largest {l} KiB", a.hit_done, a.chop_done, a.respect, game.cash));
                    self.done = true;
                }
            }
        }
        Some((b, st))
    }
}

fn world_note(v: Vec3) {
    let _ = v;
}
