// SPDX-License-Identifier: Apache-2.0
//! s8: the first mission, tss01 "Canonized", SCALED DOWN for the PSP (user request).
//!
//! Retail flow (research/interiors/lua/tss01.lua, desktop mission/tss01.rs):
//! mission marker at `mission_start_tss01` -> walk in -> cutscene tss01_scene01 -> the player
//! is at `tss01_player_church_start`, objective "Defend yourself." (MSN_TSS01_DEFEND_SELF),
//! 0.7 s later thug1 attacks; thug1 down -> thug2 + thug3; all down -> tss01_scene03 ->
//! MISSION COMPLETE! + $200, player at `mission_start_tss01a`. Beaten below 25 % health
//! (retail on_damage 0.25) -> tss01_scene02 -> success anyway. More than 35 m from the church
//! start -> MISSION FAILED! "You ran away." (MSN_3SS01_FAIL).
//! PSP: 3 thugs (retail 5: waves 1 / 2+3, the 4+5 wave is dropped) and 4 spectators
//! (retail 8 + Troy / Dex / Gat / Julius), all retail TS_X_M_Thug1-01 / Thug2-01 at the
//! lowest LOD (mission_*.pak, psp-pack mission.rs). Data: mission.txt.
//! GUESSED: trigger radius, marker look, the "get back" warning text (retail tss01_warning
//! has no string in US_Strings.txt), fight tuning (peds.rs).

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::fxcard::ParticleCard;
use crate::game::Game;
use crate::graphics::Renderer;
use crate::peds::{KIND_SPEC, KIND_THUG, Peds};
use crate::world::World;

const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// Walk this close to the marker to start (GUESSED).
const TRIGGER_R: f32 = 1.6;
/// retail tss01_enter_church_trigger: fail beyond 35 m of the church start, nag beyond 20 m.
const LEASH_FAIL: f32 = 35.0;
const LEASH_WARN: f32 = 20.0;
/// retail on_damage("tss01_lose", "#PLAYER#", 0.25)
const LOSE_AT: f32 = 0.25;
/// retail mission registration cash_reward is 200, BUT tss01.lua l.411 calls mission_change_reward(1000, 0) right
/// before tss01_scene03 -> the player gets $1,000 (matches the retail splash). s17 comp17: was 200.
pub const REWARD: i32 = 1000;
/// retail delay(0.7) before thug1 attacks
const FIRST_WAVE: f32 = 0.7;
/// s11 miss11: retail saintsrow.cts `saintsrow_prologue_start` <-685.670349 -3.99999 53.274483> [-1.303051]
/// in ENGINE space (x mirrored, yaw = -orient), used when mission.txt predates the s11 nav line.
const PROLOGUE_START: (f32, f32, f32, f32) = (685.670_35, -3.999_99, 53.274_483, 1.303_051);
/// s11 miss11: retail saintsrow_main(): fade_in(1) + tutorial + delay(5) -> mission_help_table("tss01_go_church");
/// saintsrow_church_reminder: delay(120), then nag "tss01_repeat_church" every 120 + n * 60 s (n = 2..9).
const GO_CHURCH_AT: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// marker waiting
    Ready,
    Fight,
    /// completed (no marker; retail goes on with tss01a)
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Win,
    /// beaten below 25 %: retail plays tss01_scene02 and the mission succeeds anyway
    Beaten,
    /// ran away
    Failed,
}

struct Actor {
    name: String,
    look: usize,
    kind: u8,
    wave: u8,
    nav: String,
}

pub struct Mission {
    txt: String,
    navs: Vec<(String, Vec3, f32)>,
    actors: Vec<Actor>,
    pub state: State,
    wave: u8,
    pub t: f32,
    /// on-screen message: (title, line 2, seconds left, gold title)
    msg: Option<(String, String, f32, bool)>,
    warned: bool,
    /// fight frames (QA screenshots)
    pub frames: u32,
    pub kills: u32,
    /// s11: seconds since the new game started (retail church help / reminder timeline), next nag, nag count
    intro: (f32, f32, u32),
    /// s35 map35: map_notice: what the player knows of (None = first frame), seconds since something new opened, texts shown
    told: Option<u8>,
    told_t: f32,
    pub notices: u8,
    /// s11: fight frames left with blackbox trace lines (real-PSP freeze at 'wave 1 attacks')
    pub trace: u32,
    /// s11: missions started / failed (retry RAM check)
    pub tries: u32,
    /// s11: street peds + parked cars stay away until the player is STREET_BACK m from the church
    /// start (a failed try keeps the mission looks for the retry; QA job 11101: 2 fail/retry cycles
    /// of street looks <-> mission looks + cars fragmented RAM to a 236 KiB largest block -> OOM)
    pub street_hold: bool,
    /// s17 comp17: (cash, respect) paid on success; per mission data (retail mission_change_reward overrides it)
    pub reward: (i32, i32),
    /// s17 miss17: release the street peds + parked cars at once (after a WIN the mission looks are out;
    /// USER real PSP s16: no peds / traffic anywhere after tss01) + retry timer / count while they are missing
    release_now: bool,
    street_retry: (f32, u32),
    /// s17 miss17: the next story mission, tss01a "Back to Basics" (tss01a.pak; None = not on the Memory Stick)
    pub next: Option<crate::tss01a::Tss01a>,
    next_blip: bool,
    /// s18 miss18: the story mission after tss01a, tss02 "Reclamation" (tss02.pak; None = not on the Memory Stick)
    pub next2: Option<crate::tss02::Tss02>,
    /// s21 story21: the first Vice Kings mission vk01 "Aisha's Favor" after tss02 (vk01.pak; None = not on the Memory Stick)
    pub next3: Option<crate::vk01::Vk01>,
    /// s21 story21: vk02 after vk01 (vk02.pak; None = not on the Memory Stick)
    pub next4: Option<crate::vk02::Vk02>,
    /// s28 lc28: the first Los Carnales mission lc01 'Crack Down' after tss02 (lc01.pak; None = not on the Memory Stick)
    pub next5: Option<crate::lc01::Lc01>,
}

/// s11 miss11: distance from the church (centre of church.rs HIDE) at which the street peds / parked
/// cars come back after the mission: past church.rs FREE_R (100 m), so church.pak is freed first.
pub const STREET_BACK: f32 = 105.0;

fn log(s: &str) {
    crate::frontend::log(s);
}

impl Mission {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("mission.txt")?;
        let txt = String::from(core::str::from_utf8(&raw).ok()?);
        let mut navs = Vec::new();
        let mut actors = Vec::new();
        for l in txt.lines() {
            let t: Vec<&str> = l.split_whitespace().collect();
            match t.first().copied() {
                Some("nav") if t.len() >= 6 => {
                    let f = |i: usize| t[i].parse::<f32>().unwrap_or(0.0);
                    navs.push((String::from(t[1]), Vec3::new(f(2), f(3), f(4)), f(5)));
                }
                Some("actor") if t.len() >= 6 => actors.push(Actor {
                    name: String::from(t[1]),
                    look: t[2].parse().unwrap_or(0),
                    kind: if t[3] == "thug" { KIND_THUG } else { KIND_SPEC },
                    wave: t[4].parse().unwrap_or(0),
                    nav: String::from(t[5]),
                }),
                _ => {}
            }
        }
        let mut m = Self { txt, navs, actors, state: State::Ready, wave: 0, t: 0.0, msg: None, warned: false, frames: 0, kills: 0, intro: (0.0, 120.0, 1), trace: 0, tries: 0, street_hold: false, reward: (REWARD, 0), release_now: false, street_retry: (0.0, 0), told: None, told_t: 0.0, notices: 0 /* s35 map35 */, next: crate::tss01a::Tss01a::open(), next_blip: false, next2: crate::tss02::Tss02::open() /* s18 miss18 */, next3: crate::vk01::Vk01::open() /* s21 story21 */, next4: crate::vk02::Vk02::open() /* s21 story21 */, next5: crate::lc01::Lc01::open() /* s28 lc28 */ };
        if m.nav("saintsrow_prologue_start").is_none() {
            let (x, y, z, yaw) = PROLOGUE_START;
            m.navs.push((String::from("saintsrow_prologue_start"), Vec3::new(x, y, z), yaw));
            log("mission: mission.txt has no saintsrow_prologue_start: retail value built in");
        }
        if m.nav("mission_start_tss01").is_none() {
            log("mission: mission.txt has no mission_start_tss01");
            return None;
        }
        m.sync_saved(); // s18 save18 (s35 map35: its own function)
        // retail objective while the marker waits: "Go meet the Saints" (MSN_TSS01_GO_CHURCH)
        crate::hud::set_mission_blip(m.marker().map(|p| (p.x, p.z)));
        log(&format!("mission: tss01 ready, {} navs, {} actors, marker {:?}", m.navs.len(), m.actors.len(), m.marker()));
        Some(m)
    }

    /// s18 save18: a loaded game: missions already done are skipped (street peds / cars normal). s35 map35: also qa35.
    pub fn sync_saved(&mut self) {
        if crate::save::done("tss01") {
            self.state = State::Done;
            if crate::save::done("tss01a") {
                if let Some(n) = self.next.as_mut() {
                    n.phase = crate::tss01a::Phase::Done;
                }
            }
            if crate::save::done("tss02") {
                if let Some(n) = self.next2.as_mut() {
                    n.phase = crate::tss02::Phase::Done;
                }
            }
            if crate::save::done("vk01") {
                if let Some(n) = self.next3.as_mut() {
                    n.phase = crate::vk01::Phase::Done; // s21 story21
                }
            }
            if crate::save::done("vk02") {
                if let Some(n) = self.next4.as_mut() {
                    n.phase = crate::vk02::Phase::Done; // s21 story21
                }
            }
            if crate::save::done("lc01") {
                if let Some(n) = self.next5.as_mut() {
                    n.phase = crate::lc01::Phase::Done; // s28 lc28
                }
            }
            log(&format!("mission: loaded game: tss01 done, tss01a done {}, tss02 done {}", crate::save::done("tss01a"), crate::save::done("tss02")));
        }
    }

    /// s35 map35: retail story rules behind the map (mission_global.lua). Story starts: story_starts() below.
    /// Activities: `tss02_activity_cell` = Julius' phone call 6 s after tss01a unlocks every activity in one go
    /// (tss02a_success repeats the list). Here they open with tss01a done, the text comes 6 s later (map_notice).
    pub fn activities_open(&self) -> bool {
        self.tss02_open()
    }

    /// s35 map35: the player is told about new things on the map where retail tells him, by phone: Julius 6 s after tss01a
    /// (then the help text MSN_MAP_MESSAGE), Dex 10 s after tss02 (lc01_main), Gat 15 s after tss02 (vk01_main). The PSP has
    /// no phone: the end of the call as text on the objective line (cut short: it stays clear of the radar). No call in retail for tss01a / tss02's own start / vk02
    /// (tss02's call needs respect + the stronghold, not on the PSP) -> no text. Waits while something runs (`busy`).
    pub fn map_notice(&mut self, dt: f32, busy: bool) {
        const CALLS: [(f32, &str, &str); 3] = [
            (6.0, "Julius: Now we gotta lock our rep down.", "Press START to find Activities on the map."),
            (10.0, "Dex: Whenever you're ready hit me up at the church.", ""),
            (15.0, "Gat: Find me at the church...", "You're gonna love what I got planned..."),
        ];
        let lc = self.lc01_open() && self.next5.as_ref().is_some_and(|n| n.marker().is_some());
        let vk = self.vk01_open() && self.next3.as_ref().is_some_and(|n| n.marker().is_some());
        let now = self.activities_open() as u8 | (lc as u8) << 1 | (vk as u8) << 2;
        // first frame: what a new / loaded game starts with is not news
        let told = *self.told.get_or_insert(now);
        let new = now & !told;
        if new == 0 {
            self.told_t = 0.0;
            return;
        }
        if busy || self.street_hold {
            return;
        }
        self.told_t += dt;
        if self.msg.is_some() {
            return;
        }
        if let Some(i) = (0..3).find(|&i| new & (1 << i) != 0 && self.told_t >= CALLS[i].0) {
            self.told = Some(told | 1 << i);
            self.notices += 1;
            self.say(CALLS[i].1, CALLS[i].2, 7.0, false);
            log(&format!("map35: notice {i}: {}", CALLS[i].1));
        }
    }

    fn nav(&self, name: &str) -> Option<(Vec3, f32)> {
        self.navs.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (n.1, n.2))
    }

    /// s11 miss11: the new-game start (retail saintsrow_main teleports the player to
    /// `saintsrow_prologue_start` after tss_intro): position and facing (sr1 convention,
    /// forward = (-sin, 0, -cos); nav yaw + PI, = facing the tss01 marker 44 m ENE).
    pub fn spawn(&self) -> Option<(Vec3, f32)> {
        self.nav("saintsrow_prologue_start").map(|(p, yaw)| {
            let mut f = yaw + core::f32::consts::PI;
            if f > core::f32::consts::PI {
                f -= core::f32::consts::TAU;
            }
            (p, f)
        })
    }

    /// s11 miss11: retail post-intro help (saintsrow.lua saintsrow_main / saintsrow_church_reminder):
    /// "Go meet the Saints" once, then "The Saints need your help!" nags while tss01 is not done
    /// and no mission runs. Call every frame with the game time step.
    pub fn intro_tick(&mut self, dt: f32) {
        if self.state == State::Done {
            return;
        }
        let before = self.intro.0;
        self.intro.0 += dt;
        if before < GO_CHURCH_AT && self.intro.0 >= GO_CHURCH_AT && self.state == State::Ready {
            self.say("Go meet the Saints", "", 7.0, false); // MSN_TSS01_GO_CHURCH
            log("mission: help tss01_go_church");
        }
        if self.state == State::Ready && self.intro.2 <= 9 && self.intro.0 >= GO_CHURCH_AT + self.intro.1 && self.msg.is_none() {
            self.say("The Saints need your help!", "", 7.0, false); // MSN_TSS01_GO_CHURCH_REPEAT
            self.intro.2 += 1;
            self.intro.1 = self.intro.0 - GO_CHURCH_AT + 120.0 + self.intro.2 as f32 * 60.0;
            log(&format!("mission: help tss01_repeat_church ({})", self.intro.2));
        }
    }

    pub fn marker(&self) -> Option<Vec3> {
        (self.state == State::Ready).then(|| self.nav("mission_start_tss01").map(|n| n.0)).flatten()
    }

    pub fn fighting(&self) -> bool {
        self.state == State::Fight
    }

    fn say(&mut self, title: &str, line: &str, secs: f32, gold: bool) {
        self.msg = Some((String::from(title), String::from(line), secs, gold));
    }

    /// Ready: is the player (on foot) inside the marker?
    pub fn triggered(&self, game: &Game) -> bool {
        let Some(m) = self.marker() else { return false };
        !game.in_car && Vec3::new(game.player.x - m.x, 0.0, game.player.z - m.z).length() < TRIGGER_R && (game.player.y - m.y).abs() < 2.0
    }

    fn cutscene(renderer: &mut Renderer, name: &str) -> bool {
        crate::watchdog::stage(crate::watchdog::S_CUTSCENE); // s15 freeze15
        let ok = crate::cutscene::play(renderer, name);
        crate::watchdog::stage(crate::watchdog::S_LOAD); // s15 freeze15
        log(&format!("mission: cutscene {name} played {ok}, free {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024));
        ok
    }

    /// Start: scene01, the actors, the player at the church start. The caller dropped the
    /// parked cars before (RAM for the cutscene); the street peds are dropped here.
    pub fn start(&mut self, renderer: &mut Renderer, world: &World, peds: &mut Peds, game: &mut Game) -> bool {
        let free = || unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024;
        self.tries += 1;
        log(&format!("mission: tss01 start (try {}), free {} KiB, largest {} KiB", self.tries, free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
        crate::hud::set_mission_blip(None);
        crate::hud::set_static_pois(false);
        let parked = peds.mission_loaded(); // s11: retry after a failed try: the mission looks are still in
        if !parked {
            peds.mission_begin(""); // street peds + their looks out (RAM for the cutscene)
            log(&format!("mission: street peds dropped, free {} KiB, largest {} KiB", free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
        } else {
            peds.list.clear();
            log(&format!("mission: retry with the mission looks still loaded, free {} KiB, largest {} KiB", free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
        }
        self.street_hold = true;
        let played = Self::cutscene(renderer, "tss01_scene01");
        if !parked && !peds.mission_begin(&self.txt) {
            log("mission: no mission looks (mission_*.pak) - abort");
            peds.mission_end();
            self.street_hold = false;
            crate::hud::set_mission_blip(self.marker().map(|p| (p.x, p.z)));
            crate::hud::set_static_pois(true);
            return false;
        }
        log(&format!("mission: mission looks loaded, free {} KiB (largest {} KiB)", free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
        let (start, _) = self.nav("tss01_player_church_start").unwrap_or((game.player, 0.0));
        let start = crate::game::place(world, start);
        for a in &self.actors {
            let Some((p, _)) = self.nav(&a.nav) else { continue };
            let to = start - p;
            peds.mission_spawn(world, p, to.x.atan2(to.z), a.look, a.kind);
        }
        // face thug1 (wave 1)
        let first = self.actors.iter().find(|a| a.wave == 1).and_then(|a| self.nav(&a.nav)).map_or(start + Vec3::Z, |n| n.0);
        let d = first - start;
        game.teleport(start, (-d.x).atan2(-d.z));
        game.health = 1.0;
        self.state = State::Fight;
        self.wave = 0;
        self.t = 0.0;
        self.frames = 0;
        self.kills = 0;
        self.warned = false;
        if played {
            self.say("Defend yourself.", "", 6.0, false);
        } else {
            // no video on the Memory Stick: the retail scene title as a stand-in
            self.say("Rallying Cry", "Defend yourself.", 6.0, false);
        }
        log(&format!("mission: fight, {} actors, player {:?}, free {} KiB", peds.list.len(), game.player, free()));
        true
    }

    fn activate_wave(&mut self, peds: &mut Peds, wave: u8) {
        self.wave = wave;
        for (i, a) in self.actors.iter().enumerate() {
            if a.wave == wave {
                peds.activate(i);
                log(&format!("mission: wave {wave}: {} attacks (ped {i} of {}), free {} KiB, largest {} KiB", a.name, peds.list.len(), unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s11: blackbox trace of the next frames (real PSP froze right after 'wave 1: tss01_thug1 attacks')
        self.trace = if wave == 1 { 20 } else { 6 }; // each traced frame = 5 Memory Stick log writes (real PSP: ~10-30 ms each)
    }

    /// One fight frame: the actors, waves, the player's damage, the outcome.
    /// Returns (player damage this frame, outcome when the fight ended).
    pub fn fight(&mut self, world: &World, peds: &mut Peds, game: &mut Game, dt: f32) -> (f32, Option<Outcome>) {
        self.t += dt;
        self.frames += 1;
        if self.wave == 0 && self.t >= FIRST_WAVE {
            self.activate_wave(peds, 1);
        }
        crate::watchdog::stage_d(crate::watchdog::S_FIGHT_PEDS, self.frames); // s15 freeze15
        let dmg = peds.fight(world, game.player, dt);
        crate::watchdog::stage(crate::watchdog::S_FIGHT); // s15 freeze15
        if dmg > 0.0 {
            game.health = (game.health - dmg).max(0.05); // the player cannot die of it (scene02)
        }
        let dead = |w: u8| self.actors.iter().enumerate().filter(|(_, a)| a.kind == KIND_THUG && a.wave == w).all(|(i, _)| peds.is_dead(i));
        let kills = self.actors.iter().enumerate().filter(|(i, a)| a.kind == KIND_THUG && peds.is_dead(*i)).count() as u32;
        if kills != self.kills {
            log(&format!("mission: thug down ({kills}), health {:.2}, t {:.1}", game.health, self.t));
            self.kills = kills;
        }
        // retail on_death chain: wave 1 dead -> wave 2 -> (both dead) wave 3 (a thug hit early joins in by itself)
        if self.wave == 1 && dead(1) {
            self.activate_wave(peds, 2);
        } else if self.wave == 2 && dead(2) && self.actors.iter().any(|a| a.wave == 3) {
            self.activate_wave(peds, 3);
        }
        let blips: Vec<(f32, f32)> = peds.enemies().map(|p| (p.x, p.z)).collect();
        crate::hud::set_target_blips(&blips);
        let out = if self.wave >= 1 && self.actors.iter().enumerate().all(|(i, a)| a.kind != KIND_THUG || peds.is_dead(i)) {
            Some(Outcome::Win)
        } else if game.health < LOSE_AT {
            Some(Outcome::Beaten)
        } else {
            let start = self.nav("tss01_player_church_start").map_or(game.player, |n| n.0);
            let away = Vec3::new(game.player.x - start.x, 0.0, game.player.z - start.z).length();
            if away > LEASH_WARN && !self.warned {
                self.warned = true;
                self.say("Return to the graveyard.", "", 4.0, false); // s11: retail MSN_TSS01_WARNING
            } else if away < LEASH_WARN {
                self.warned = false;
            }
            (away > LEASH_FAIL || game.in_car).then_some(Outcome::Failed)
        };
        (dmg, out)
    }

    /// End of the fight: the retail cutscene, reward, back to the street peds.
    /// The caller reopens the parked cars afterwards.
    pub fn finish(&mut self, renderer: &mut Renderer, world: &World, peds: &mut Peds, game: &mut Game, out: Outcome) {
        crate::hud::set_target_blips(&[]);
        let free = || unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024;
        log(&format!("mission: {out:?} after {:.1} s, kills {}, health {:.2}, free {} KiB", self.t, self.kills, game.health, free()));
        crate::hud::set_static_pois(true);
        // the closing cutscene first (the mission looks are smaller than the street looks)
        let scene = match out {
            Outcome::Win => Some("tss01_scene03"),
            Outcome::Beaten => Some("tss01_scene02"),
            Outcome::Failed => None,
        };
        // s11: no street looks / cars near the church (see street_hold); a failed try keeps the mission looks
        // s15 cine15: actors out BEFORE the closing cutscene (it brings its own actors, cs/<scene>_l*.pak; with the
        // mission looks resident there was too little RAM and scene02/03 fell back to the video)
        if out == Outcome::Failed {
            peds.list.clear();
        } else {
            peds.mission_drop();
        }
        log(&format!("mission: actors out before the closing cutscene, free {} KiB, largest {} KiB", free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024)); // s15 cine15
        let played = scene.is_some_and(|sc| Self::cutscene(renderer, sc));
        self.street_hold = true;
        self.release_now = out != Outcome::Failed; // s17 miss17: a win frees the mission looks: street peds + cars back now
        log(&format!("mission: actors out, free {} KiB, largest {} KiB", free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
        if out == Outcome::Failed {
            self.state = State::Ready;
            self.wave = 0;
            self.trace = 0;
            game.health = 1.0;
            log(&format!("mission: failed (try {}), free {} KiB, largest {} KiB", self.tries, free(), unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
            crate::hud::set_mission_blip(self.marker().map(|p| (p.x, p.z)));
            self.say("MISSION FAILED!", "You ran away.", 5.0, true);
            self.fail_screen(renderer, "tss01", "You ran away."); // s18 miss18: retail MISSION FAILED screen
            return;
        }
        if let Some((p, yaw)) = self.nav("mission_start_tss01a") {
            // retail teleport("#PLAYER#", "mission_start_tss01a"): the nav's own orientation (s11; was
            // 'away from the church start', which faced the church wall)
            let p = crate::game::place(world, p);
            let mut f = yaw + core::f32::consts::PI;
            if f > core::f32::consts::PI {
                f -= core::f32::consts::TAU;
            }
            game.teleport(p, f);
        }
        game.health = 1.0;
        game.cash += self.reward.0; // s17 comp17: per-mission reward (tss01 = $1,000, mission_change_reward)
        self.state = State::Done;
        crate::hud::set_mission_blip(None);
        let _ = played;
        // s17 comp17: retail MISSION COMPLETED splash + UNLOCKED screens (tss01_success: unlockable_unlock("00_city"),
        // ("tss01")); the old text only if the splash can't show (no comp.pak / RAM)
        let done = crate::comp::Done { mission: "tss01", cash: self.reward.0, respect: self.reward.1, unlocks: &["00_city", "tss01"] };
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks); // s18 save18: progress + autosave
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", &format!("Canonized  ${}", self.reward.0), 6.0, true);
        }
        log(&format!("mission: complete, cash {}, free {} KiB", game.cash, free()));
    }

    /// The 3D marker (a Saints-purple glow column, GUESSED look of the retail mission start effect)
    /// and the red kill markers over the attacking thugs (retail INGAME_EFFECT_KILL).
    pub fn cards(&self, time: f32, peds: Option<&Peds>, out: &mut Vec<ParticleCard>) {
        if let Some(m) = self.marker() {
            let pulse = 0.75 + 0.25 * (time * 3.0).sin();
            let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
            out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
            out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
        }
        // s17 miss17: the tss01a start marker + the VKs' kill markers
        if let Some(n) = self.next.as_ref().filter(|_| self.state == State::Done) {
            if let Some(m) = n.marker() {
                let pulse = 0.75 + 0.25 * (time * 3.0).sin();
                let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            }
            if let Some(pd) = peds {
                for p in n.kill_markers(pd) {
                    out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                }
            }
        }
        // s18 miss18: the tss02 start marker + the lieutenants' kill markers
        if let Some(n) = self.next2.as_ref().filter(|_| self.tss02_open()) {
            if let Some(m) = n.marker() {
                let pulse = 0.75 + 0.25 * (time * 3.0).sin();
                let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            }
            if let Some(pd) = peds {
                for p in n.kill_markers(pd) {
                    out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                }
            }
        }
        // s21 story21: the vk01 start marker, the pimp's kill marker, the door / key / drop-off markers
        if let Some(n) = self.next3.as_ref().filter(|_| self.vk01_open()) {
            if let Some(m) = n.marker().filter(|_| !self.story_running()) /* s28 lc28 */ {
                let pulse = 0.75 + 0.25 * (time * 3.0).sin();
                let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            }
            n.cards(time, out);
            if let Some(pd) = peds {
                for p in n.kill_markers(pd) {
                    out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                }
                if n.running() {
                    for p in pd.enemies() {
                        out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                    }
                }
            }
        }
        // s21 story21: the vk02 start marker, garage / studio markers, the van's kill marker
        if let Some(n) = self.next4.as_ref().filter(|_| self.vk02_open()) {
            if let Some(m) = n.marker().filter(|_| !self.story_running()) /* s28 lc28 */ {
                let pulse = 0.75 + 0.25 * (time * 3.0).sin();
                let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            }
            n.cards(time, out);
        }
        // s28 lc28: the lc01 start marker, the lab equipment kill columns, the Carnales' kill markers
        if let Some(n) = self.next5.as_ref().filter(|_| self.lc01_open()) {
            if let Some(m) = n.marker().filter(|_| !self.story_running()) {
                let pulse = 0.75 + 0.25 * (time * 3.0).sin();
                let c = [0.55 * pulse, 0.2 * pulse, 0.95 * pulse, 1.0];
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 2.6, size: 0.9, colour: c, additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.05, axis: Vec3::Y * 1.6, size: 0.35, colour: [0.9, 0.7, 1.0, 1.0], additive: true, ..ParticleCard::default() });
                out.push(ParticleCard { pos: m + Vec3::Y * 0.3, size: 1.6, colour: [0.5 * pulse, 0.15 * pulse, 0.8 * pulse, 1.0], additive: true, ..ParticleCard::default() });
            }
            n.cards(time, peds, out);
        }
        if self.state == State::Fight {
            if let Some(pd) = peds {
                for p in pd.enemies() {
                    out.push(ParticleCard { pos: p + Vec3::Y * 2.0, size: 0.12, colour: [1.0, 0.15, 0.1, 1.0], additive: true, ..ParticleCard::default() });
                }
            }
        }
    }

    /// Message text (objective, MISSION COMPLETE!, ...).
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

    /// s11 miss11: street peds + cars back? Held after the mission until the player is STREET_BACK m from
    /// the church start (s17 miss17: at once after a win); then the street looks are (re)loaded and the caller
    /// reopens the parked cars when this returns true (only while `cars_missing`); retried while missing.
    pub fn street_release(&mut self, game: &Game, peds: &mut Peds, cars_missing: bool, dt: f32) -> bool {
        if self.state == State::Fight {
            return false;
        }
        let free = || unsafe { (psp::sys::sceKernelTotalFreeMemSize() / 1024, psp::sys::sceKernelMaxFreeMemSize() / 1024) };
        if self.street_hold {
            let h = crate::church::HIDE;
            let c = Vec3::new((h[0] + h[2]) * 0.5, 0.0, (h[1] + h[3]) * 0.5);
            let far = Vec3::new(game.player.x - c.x, 0.0, game.player.z - c.z).length() >= STREET_BACK;
            // s17 miss17: after a win (release_now) at once, after a failed try (mission looks kept for the retry) STREET_BACK m away
            if !far && !self.release_now {
                return false;
            }
            if peds.mission {
                peds.mission_drop(); // a parked failed try: its looks go first (RAM)
            }
            log(&format!("mission: street release ({}), free {} KiB, largest {} KiB", if far { "away from the church" } else { "mission won" }, free().0, free().1));
            self.street_hold = false;
            self.release_now = false;
            self.street_retry = (0.0, 0);
        }
        // s17 miss17: (re)load while the street looks / the parked cars are missing (RAM short or fragmented: load_looks
        // skips a look that does not fit, Cars::open = None without models): every 3 s, every 10 s after 5 tries; logged.
        if peds.mission {
            return false; // a mission's actors own the ped list (tss01a)
        }
        let need_peds = peds.looks() == 0;
        if !need_peds && !cars_missing {
            self.street_retry = (0.0, 0);
            return false;
        }
        self.street_retry.0 -= dt;
        if self.street_retry.0 > 0.0 {
            return false;
        }
        self.street_retry.1 += 1;
        self.street_retry.0 = if self.street_retry.1 < 5 { 3.0 } else { 10.0 };
        if need_peds {
            peds.street_reload();
        }
        let (f, l) = free();
        log(&format!(
            "mission: street load try {}: ped looks {}{}, free {f} KiB, largest {l} KiB",
            self.street_retry.1,
            peds.looks(),
            if cars_missing { ", parked cars reopen next" } else { "" }
        ));
        cars_missing
    }

    /// s17 miss17: tss01a's frame (after tss01 is done; on foot and in a car). None = no tss01a / tss01 not done.
    /// `cars_missing`: the parked cars are out (the caller reopens them when Frame::cars_back).
    pub fn tss01a_frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, purchases: u32, cars_missing: bool, dt: f32) -> Option<crate::tss01a::Frame> {
        if self.state != State::Done {
            return None;
        }
        let n = self.next.as_mut()?;
        if !self.next_blip {
            self.next_blip = true;
            crate::hud::set_mission_blip(n.marker().map(|p| (p.x, p.z))); // retail radar_genstarta at mission_start_tss01a
        }
        // the street looks first come back after tss01 (street_release); tss01a then swaps them for its own
        if self.street_hold && n.phase == crate::tss01a::Phase::Ready {
            return None;
        }
        let f = n.frame(world, peds, game, purchases, cars_missing, dt);
        if let Some(m) = n.msg.take() {
            self.msg = Some(m);
        }
        Some(f)
    }

    /// s17 miss17: tss01a won: comp17's retail MISSION COMPLETED + UNLOCKED (Saints Row crib) screens, else the text.
    pub fn tss01a_complete(&mut self, renderer: &mut Renderer) {
        let (cash, respect) = crate::tss01a::REWARD;
        let done = crate::comp::Done { mission: "tss01a", cash, respect, unlocks: &["tss01a"] };
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks); // s18 save18: progress + autosave
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", &format!("Back to Basics  ${cash}"), 6.0, true);
        }
        log(&format!("mission: tss01a complete screen shown, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }

    /// s18 miss18: tss02 is open: tss01 done and tss01a done (or tss01a.pak missing).
    pub fn tss02_open(&self) -> bool {
        self.state == State::Done && self.next.as_ref().is_none_or(|n| n.phase == crate::tss01a::Phase::Done)
    }

    /// s18 miss18: tss02's frame (after tss01a; on foot and in a car). None = no tss02 / not open yet.
    #[allow(clippy::too_many_arguments)]
    pub fn tss02_frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_missing: bool, dt: f32) -> Option<crate::tss02::Frame> {
        if !self.tss02_open() {
            return None;
        }
        // the street looks first come back after tss01a (street_release); tss02 then swaps them for its own
        if self.street_hold {
            return None;
        }
        let n = self.next2.as_mut()?;
        let f = n.frame(world, peds, game, cars, driving, cars_missing, dt);
        if let Some(m) = n.msg.take() {
            self.msg = Some(m);
        }
        Some(f)
    }

    /// s18 miss18: tss02 won: retail tss02_drop_off plays tss_main_story_intro (real time if cs/ has it and RAM
    /// allows, else cutscene.rs falls back / skips, logged), then comp17's MISSION COMPLETED (no cash / respect,
    /// no unlockables: tss02a_success only unlocks activities).
    pub fn tss02_complete(&mut self, renderer: &mut Renderer) {
        self.msg = None; // s19 story19: the drop-off objective does not linger after the splash
        let played = Self::cutscene(renderer, "tss_main_story_intro");
        log(&format!("mission: tss02 closing cutscene tss_main_story_intro played {played}"));
        let (cash, respect) = crate::tss02::REWARD;
        let done = crate::comp::Done { mission: "tss02", cash, respect, unlocks: &[] };
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", "Reclamation", 6.0, true);
        }
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks); // s18 save18: progress + autosave
        log(&format!("mission: tss02 complete screen shown, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }

    /// s21 story21: vk01 is open: tss02 done (or tss02.pak missing) after tss01a.
    pub fn vk01_open(&self) -> bool {
        self.tss02_open() && self.next2.as_ref().is_none_or(|n| n.phase == crate::tss02::Phase::Done)
    }

    /// s21 story21: vk01's frame (after tss02; on foot and in a car). None = no vk01 / not open yet.
    #[allow(clippy::too_many_arguments)]
    pub fn vk01_frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_missing: bool, dt: f32) -> Option<crate::vk01::Frame> {
        if !self.vk01_open() || self.street_hold {
            return None;
        }
        // s28 lc28: one story mission at a time (lc01 runs -> no vk01 start)
        let lc = self.next5.as_ref().is_some_and(|t| t.running());
        if lc && !self.next3.as_ref().is_some_and(|t| t.running()) {
            return None;
        }
        let n = self.next3.as_mut()?;
        let f = n.frame(world, peds, game, cars, driving, cars_missing, dt);
        if let Some(m) = n.msg.take() {
            self.msg = Some(m);
        }
        Some(f)
    }

    /// s21 story21: vk01 won: comp17's retail MISSION COMPLETED (AISHA'S FAVOR, Vice Kings banner; retail cash 0 /
    /// props 0, no unlockables) + progress / autosave.
    pub fn vk01_complete(&mut self, renderer: &mut Renderer) {
        self.msg = None;
        let (cash, respect) = crate::vk01::REWARD;
        let done = crate::comp::Done { mission: "vk01", cash, respect, unlocks: &[] };
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", "Aisha's Favor", 6.0, true);
        }
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks);
        log(&format!("mission: vk01 complete screen shown, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }

    /// s21 story21: vk02 is open: vk01 done (or vk01.pak missing) after tss02.
    pub fn vk02_open(&self) -> bool {
        self.vk01_open() && self.next3.as_ref().is_none_or(|n| n.phase == crate::vk01::Phase::Done)
    }

    /// s21 story21: vk02's frame (after vk01). None = no vk02 / not open yet.
    #[allow(clippy::too_many_arguments)]
    pub fn vk02_frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars: Option<&mut crate::cars::Cars>, driving: Option<usize>, cars_missing: bool, dt: f32) -> Option<crate::vk02::Frame> {
        if !self.vk02_open() || self.street_hold {
            return None;
        }
        // s28 lc28: one story mission at a time (lc01 runs -> no vk02 start)
        let lc = self.next5.as_ref().is_some_and(|t| t.running());
        if lc && !self.next4.as_ref().is_some_and(|t| t.running()) {
            return None;
        }
        let n = self.next4.as_mut()?;
        let f = n.frame(world, peds, game, cars, driving, cars_missing, dt);
        if let Some(m) = n.msg.take() {
            self.msg = Some(m);
        }
        Some(f)
    }

    /// s21 story21: vk02 won: comp17's retail MISSION COMPLETED (retail cash 0 / respect 0, no unlockables:
    /// vk02_success only unlocks the projects_sh_loft stronghold) + progress / autosave.
    pub fn vk02_complete(&mut self, renderer: &mut Renderer) {
        self.msg = None;
        let (cash, respect) = crate::vk02::REWARD;
        let done = crate::comp::Done { mission: "vk02", cash, respect, unlocks: &[] };
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", "Vice Kings", 6.0, true);
        }
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks);
        log(&format!("mission: vk02 complete screen shown, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }

    /// s28 lc28: lc01 is open: tss02 done (retail: the three gang storylines open together after tss02).
    pub fn lc01_open(&self) -> bool {
        self.vk01_open()
    }

    /// s28 lc28: lc01's frame (after tss02; on foot and in a car). None = no lc01 / not open yet / another story
    /// mission runs (one story mission at a time, retail).
    pub fn lc01_frame(&mut self, world: &World, peds: &mut Peds, game: &mut Game, cars_missing: bool, dt: f32) -> Option<crate::lc01::Frame> {
        if !self.lc01_open() || self.street_hold {
            return None;
        }
        let other = self.next3.as_ref().is_some_and(|t| t.running()) || self.next4.as_ref().is_some_and(|t| t.running());
        let n = self.next5.as_mut()?;
        if other && !n.running() {
            return None;
        }
        let f = n.frame(world, peds, game, cars_missing, dt);
        if let Some(m) = n.msg.take() {
            self.msg = Some(m);
        }
        Some(f)
    }

    /// s28 lc28: lc01 won: comp17's retail MISSION COMPLETED (CRACK DOWN, Los Carnales banner; retail cash 0 /
    /// respect 0, no unlockables: lc01_success hands lc_barrio03 + lc_factory01 to the Saints) + progress / autosave.
    pub fn lc01_complete(&mut self, renderer: &mut Renderer) {
        self.msg = None;
        let (cash, respect) = crate::lc01::REWARD;
        let done = crate::comp::Done { mission: "lc01", cash, respect, unlocks: &[] };
        if !crate::comp::show(renderer, &done) {
            self.say("MISSION COMPLETE!", "Crack Down", 6.0, true);
        }
        crate::save::mission_done(done.mission, done.cash, done.respect, done.unlocks);
        log(&format!("mission: lc01 complete screen shown, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }

    /// s28 lc28: the player's bullet / fists / a blast against lc01's lab equipment (true = a still took it).
    pub fn lc01_hit_ray(&mut self, eye: Vec3, dir: Vec3, t: f32, dmg: f32) -> bool {
        self.next5.as_mut().is_some_and(|n| n.hit_ray(eye, dir, t, dmg))
    }
    pub fn lc01_hit_melee(&mut self, at: Vec3, fwd: Vec3, range: f32, dmg: f32) -> bool {
        self.next5.as_mut().is_some_and(|n| n.hit_melee(at, fwd, range, dmg))
    }
    pub fn lc01_hit_blast(&mut self, at: Vec3) {
        if let Some(n) = self.next5.as_mut() {
            n.hit_blast(at);
        }
    }

    /// s27 map27: every mission start the story state makes available now (retail: prerequisites done, not done
    /// itself, no mission running), at the mission's own marker (= the purple glow). Several at once are fine.
    pub fn story_starts(&self, out: &mut [(&'static str, f32, f32); 8]) -> usize {
        let mut n = 0;
        let mut add = |name: &'static str, m: Option<Vec3>| {
            if let Some(p) = m {
                if n < out.len() {
                    out[n] = (name, p.x, p.z);
                    n += 1;
                }
            }
        };
        add("tss01", self.marker());
        if self.state == State::Done {
            add("tss01a", self.next.as_ref().and_then(|t| t.marker()));
        }
        if self.tss02_open() {
            add("tss02", self.next2.as_ref().and_then(|t| t.marker()));
        }
        if self.vk01_open() {
            add("vk01", self.next3.as_ref().and_then(|t| t.marker()));
        }
        if self.vk02_open() {
            add("vk02", self.next4.as_ref().and_then(|t| t.marker()));
        }
        if self.lc01_open() {
            add("lc01", self.next5.as_ref().and_then(|t| t.marker())); // s28 lc28
        }
        n
    }

    /// s35 homie35: who follows the player now (HUD portraits); nobody while no mission runs.
    pub fn party35(&self, peds: Option<&Peds>) -> crate::homie35::Party {
        let mut p = crate::homie35::Party::default();
        let Some(pd) = peds else { return p };
        if let Some(t) = self.next.as_ref().filter(|t| t.running()) {
            t.party35(pd, &mut p);
        }
        if let Some(t) = self.next2.as_ref().filter(|t| t.running()) {
            t.party35(pd, &mut p);
        }
        if let Some(t) = self.next3.as_ref().filter(|t| t.running()) {
            t.party35(pd, &mut p);
        }
        if let Some(t) = self.next4.as_ref().filter(|t| t.running()) {
            t.party35(pd, &mut p);
        }
        p.max = p.max.max(p.n);
        p
    }

    /// s35 homie35: someone the recruit button would take is in range?
    pub fn recruits35(&self, peds: Option<&Peds>, game: &Game) -> bool {
        peds.is_some_and(|pd| self.next3.as_ref().is_some_and(|t| t.recruits35(pd, game)))
    }

    /// s27 map27: a story mission runs (its waypoint / targets own the map; starts hidden).
    pub fn story_running(&self) -> bool {
        self.fighting() || self.next.as_ref().is_some_and(|t| t.running()) || self.next2.as_ref().is_some_and(|t| t.running()) || self.next3.as_ref().is_some_and(|t| t.running()) || self.next4.as_ref().is_some_and(|t| t.running()) || self.next5.as_ref().is_some_and(|t| t.running()) /* s28 lc28 */
    }

    /// s18 miss18: the retail MISSION FAILED screen (comp.rs 'SG Failure'); shown = the old gold text is dropped.
    pub fn fail_screen(&mut self, renderer: &mut Renderer, mission: &str, reason: &str) {
        if crate::comp::show_failed(renderer, mission, reason) {
            self.msg = None;
        }
    }

    /// QA: the church start (ring centre).
    pub fn qa_centre(&self) -> Option<Vec3> {
        self.nav("tss01_player_church_start").map(|n| n.0)
    }

    /// QA: the marker position (route) and a spot `back` m in front of it on the way in.
    pub fn qa_approach(&self, back: f32) -> Option<(Vec3, Vec3)> {
        let m = self.nav("mission_start_tss01")?.0;
        let church = self.nav("tss01_player_church_start").map_or(m + Vec3::Z, |n| n.0);
        let d = Vec3::new(church.x - m.x, 0.0, church.z - m.z).normalize_or(Vec3::Z);
        Some((m, m + d * back))
    }
}

#[allow(dead_code)]
fn _qa() -> bool {
    QA
}
