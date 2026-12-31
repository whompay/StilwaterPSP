// SPDX-License-Identifier: Apache-2.0
//! s36 play36: in-game A/B of the pinned camera and the followers (QA builds with STILWATER_QA_PLAY36). Every part runs twice in one
//! play: the s35 rules (graphics::PLAY36_OLD), then the new ones. Shots stilwater-qa-p36_NN.bmp, 'play36 QA' log lines.
use crate::cars::Cars;
use crate::game::Game;
use crate::graphics::{PLAY36_OLD, Renderer};
use crate::peds::Peds;
use crate::world::World;
use core::sync::atomic::Ordering::Relaxed;
use glam::{Vec2, Vec3};
use psp::sys::CtrlButtons;

#[allow(unused_imports)]
use crate::float::FloatExt as _;

pub const ON: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_PLAY36").is_some();
const START: u32 = 150;
/// STILWATER_QA_PLAY36=2: only people against cars: runners and attackers, 8 rounds each, new then old
/// =3: aiming while the stick goes left / right / back / forward, old then new, 3 shots each
const STRAFE: bool = matches!(option_env!("STILWATER_QA_PLAY36"), Some(v) if v.as_bytes()[0] == b'3');
const PEOPLE: bool = matches!(option_env!("STILWATER_QA_PLAY36"), Some(v) if v.as_bytes()[0] == b'2');
/// (player, looking along x, z): aiming beside walls (from the s34 / s35 shots) and in the open
const SPOTS: [([f32; 3], [f32; 2]); 13] = [
    // a car behind the player: along, lengthwise, lengthwise walking, along walking, at a corner
    ([686.6, -4.0, 118.0], [-1.0, 0.0]),
    ([688.0, -4.0, 121.0], [0.0, 1.0]),
    ([688.0, -4.0, 121.0], [0.03, 1.0]),
    ([686.6, -4.0, 118.0], [-1.0, 0.03]),
    ([690.0, -4.0, 121.5], [0.7, 0.7]),
    ([854.298, -3.875, 94.217], [-1.0, 0.0]),
    ([854.298, -3.875, 94.217], [0.0, 1.0]),
    ([749.136, -2.0625, 90.007], [0.0, -1.0]),
    ([749.136, -2.0625, 90.007], [-0.38, -0.92]),
    ([749.136, -2.0625, 90.007], [-0.92, 0.38]),
    ([749.136, -2.0625, 90.007], [0.0, 1.0]),
    ([695.0, -4.0, 122.0], [0.0, 1.0]),
    ([749.136, -2.0625, 90.007], [-1.0, 0.0]),
];
const EACH: u32 = 110;
/// parked cars (x, z, yaw) on the flat place beside the spawn, and the player's way round them
const CARS: [[f32; 3]; 3] = [[688.0, 118.0, 0.0], [693.5, 124.0, 1.5708], [688.0, 128.0, 0.0]];
const WAY: [[f32; 2]; 9] = [[685.5, 112.0], [685.5, 123.0], [690.6, 121.0], [690.3, 131.0], [698.0, 129.0], [698.0, 121.0], [691.0, 113.0], [685.3, 114.0], [685.3, 119.0]];
/// laps: run, sprint, slow walk
const LAPS: usize = 3;

#[derive(Default)]
pub struct Qa {
    k: u32,
    t: u32,
    pub shot: Option<u32>,
    shots: u32,
    mode: u32,
    lap: usize,
    wp: usize,
    still: u32,
    /// frames, follower frames: in a car, in view, > 6 m away, changes of the clip; time used (us)
    n: u32,
    s: [u32; 4],
    us: i64,
    far: f32,
    last: [u8; 3],
    done: bool,
}

fn log(s: &str) {
    crate::frontend::log(s);
}

impl Qa {
    pub fn step(&mut self, frame: u32, world: &mut World, game: &mut Game, peds: Option<&mut Peds>, cars: Option<&mut Cars>, dt: f32) -> Option<(Vec2, CtrlButtons)> {
        if frame < START || self.done {
            return None;
        }
        if STRAFE {
            const STICK: [Vec2; 4] = [Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)];
            if self.k >= 8 {
                self.done = true;
                game.debug_cam = None;
                PLAY36_OLD.store(false, Relaxed);
                log("play36 QA: ALL DONE");
                return None;
            }
            PLAY36_OLD.store(self.k >= 4, Relaxed);
            game.debug_cam = Some((game.player + Vec3::new(3.2, 1.6, 2.2), game.player + Vec3::Y * 0.9));
            self.t += 1;
            let p = Vec3::new(692.0, -4.0, 121.0);
            if self.t == 1 {
                world.stream_height(p);
                while world.stream_fine(p, true) > 0 {}
                game.teleport(p, core::f32::consts::PI);
            }
            if matches!(self.t, 50 | 53 | 56 | 59) {
                self.shot = Some(self.shots);
                log(&alloc::format!("play36 QA strafe {} old {} dir {}: player {:?} state {} clip {} t {:.2} moving {:.1}", self.shots, self.k >= 4, self.k % 4, game.player, game.state, game.anim, game.anim_time, game.moving));
                self.shots += 1;
            }
            let st = if self.t < 30 { Vec2::ZERO } else { STICK[self.k as usize % 4] };
            if self.t == 75 {
                self.t = 0;
                self.k += 1;
            }
            return Some((st, CtrlButtons::LTRIGGER));
        }
        if PEOPLE {
            if let (Some(peds), Some(cars)) = (peds, cars) {
                self.people(world, game, peds, cars, dt);
            }
            return Some((Vec2::ZERO, CtrlButtons::empty()));
        }
        let i = self.k / 2;
        if let Some((p, d)) = SPOTS.get(i as usize) {
            // the camera: each spot old, then new
            let p = Vec3::from_array(*p);
            self.t += 1;
            let old = self.k % 2 == 0;
            PLAY36_OLD.store(old, Relaxed);
            if self.t == 1 && old {
                if self.k == 0 {
                    if let Some(cars) = cars {
                        for c in CARS {
                            cars.spawn_kept(world, 0, Vec3::new(c[0], -4.0, c[1]), c[2], [0.6, 0.1, 0.1]);
                        }
                    }
                }
                world.stream_height(p);
                while world.stream_fine(p, true) > 0 {}
                game.teleport(p, (-d[0]).atan2(-d[1]));
            }
            game.camera_yaw = (-d[0]).atan2(-d[1]);
            let end = if old { EACH } else { 12 };
            if self.t == end - 2 {
                self.shot = Some(self.shots);
                let (eye, at) = Renderer::camera(game, world);
                log(&alloc::format!("play36 QA cam {} spot {i} old {old} aiming {}: player {:?} eye {eye:?} ({:.2} m from the head) looking {:?}", self.shots, game.aiming, game.player, eye.distance(game.player + Vec3::Y * 1.45), (at - eye).normalize_or_zero()));
                self.shots += 1;
            }
            if self.t >= end {
                self.t = 0;
                self.k += 1;
            }
            return Some((Vec2::ZERO, if i == 2 || i == 3 { CtrlButtons::empty() } else { CtrlButtons::LTRIGGER }));
        }
        let (Some(peds), Some(cars)) = (peds, cars) else { return Some((Vec2::ZERO, CtrlButtons::empty())) };
        self.follow(frame, world, game, peds, cars, dt)
    }

    fn people(&mut self, world: &mut World, game: &mut Game, peds: &mut Peds, cars: &mut Cars, dt: f32) {
        const T: u32 = 110;
        self.t += 1;
        // the player stands behind the car (seen from the others), at another place every round
        let round = (self.k % 16) as usize;
        let c = CARS[round / 2 % 3];
        let (c, a) = (Vec3::new(c[0], -4.0, c[1]), 0.4 + round as f32 * 0.7854);
        let d = Vec3::new(a.sin(), 0.0, a.cos());
        let me = c + d * 3.6;
        let him = c - d * 5.0;
        if self.t == 1 {
            if self.k == 0 {
                for c in CARS {
                    cars.spawn_kept(world, 0, Vec3::new(c[0], -4.0, c[1]), c[2], [0.6, 0.1, 0.1]);
                }
            }
            PLAY36_OLD.store(self.k >= 16, Relaxed);
            world.stream_height(me);
            while world.stream_fine(me, true) > 0 {}
            game.teleport(me, d.x.atan2(d.z));
            peds.qa_ally(him);
            peds.list.clear();
            if round % 2 == 0 {
                peds.mission = false;
                peds.qa_place(world, him, d.x.atan2(d.z), 1);
                peds.qa_run_last();
            } else {
                peds.mission_spawn(world, him, 0.0, 1, crate::peds::KIND_THUG);
                peds.activate(0);
            }
        }
        if round % 2 == 1 {
            peds.fight(world, game.player, dt);
        }
        if self.t > 3 {
            if let Some((p, _)) = peds.qa_at(0) {
                let s = round % 2 * 2;
                self.s[s] += 1;
                self.s[s + 1] += peds.qa_in_car(p) as u32;
                if self.t == T {
                    self.far += (p.distance(game.player) < 1.8 && round % 2 == 1) as u32 as f32;
                }
            }
        }
        if self.t == 45 {
            self.shot = Some(self.shots);
            self.shots += 1;
        }
        if self.t >= T {
            self.t = 0;
            self.k += 1;
            if self.k % 16 == 0 {
                log(&alloc::format!("play36 QA people old {}: runners {} frames, in a car {}; attackers {} frames, in a car {}, at the player after {T} frames {} of 8", self.k > 16, self.s[0], self.s[1], self.s[2], self.s[3], self.far));
                (self.s, self.far) = ([0; 4], 0.0);
                if self.k == 32 {
                    self.done = true;
                    PLAY36_OLD.store(false, Relaxed);
                    log("play36 QA: ALL DONE");
                }
            }
        }
    }

    /// weapon slot for this part: a pistol, on the sprint lap the one of slot 4, on the slow lap of slot 2
    pub fn gun(&self) -> usize {
        [1, 4, 2][self.lap % 3]
    }

    fn follow(&mut self, frame: u32, world: &mut World, game: &mut Game, peds: &mut Peds, cars: &mut Cars, dt: f32) -> Option<(Vec2, CtrlButtons)> {
        let none = Some((Vec2::ZERO, CtrlButtons::empty()));
        self.t += 1;
        if self.t == 1 {
            PLAY36_OLD.store(self.mode == 1, Relaxed);
            let p = Vec3::new(WAY[0][0], -4.0, WAY[0][1]);
            world.stream_height(p);
            while world.stream_fine(p, true) > 0 {}
            game.teleport(p, core::f32::consts::PI);
            peds.qa_ally(p + Vec3::new(1.5, 0.0, -1.0));
            peds.qa_ally_more(p + Vec3::new(-1.5, 0.0, -1.0));
            peds.qa_ally_more(p + Vec3::new(0.0, 0.0, -1.8));
            (self.lap, self.wp, self.still, self.n, self.s, self.us, self.far) = (0, 1, 0, 0, [0; 4], 0, 0.0);
        }
        if self.t < 60 {
            return none;
        }
        let t0 = unsafe { psp::sys::sceKernelGetSystemTimeWide() };
        let side = crate::sr1::right(crate::sr1::forward(game.facing));
        for k in 0..3 {
            // as vk01.rs calls it
            let target = game.player + side * ([1.0f32, -1.0, 0.0][k] * 0.9) - crate::sr1::forward(game.facing) * if k == 2 { 1.2 } else { 0.0 };
            peds.follow_player(k, world, target, dt);
        }
        self.us += unsafe { psp::sys::sceKernelGetSystemTimeWide() } - t0;
        let (eye, at) = Renderer::camera(game, world);
        let f = (at - eye).normalize_or_zero();
        let r = Vec3::new(-f.z, 0.0, f.x).normalize_or_zero();
        self.n += 1;
        for k in 0..3 {
            let Some((p, role)) = peds.qa_at(k) else { continue };
            self.s[0] += peds.qa_in_car(p) as u32;
            let d = p + Vec3::Y - eye;
            let z = d.dot(f);
            self.s[1] += (z > 1.0 && d.dot(r).abs() < z * 1.0) as u32;
            let l = p.distance(game.player);
            self.s[2] += (l > 6.0) as u32;
            self.far = self.far.max(l);
            self.s[3] += (role != self.last[k]) as u32;
            self.last[k] = role;
        }
        if self.t % 45 == 0 && self.shots < 90 {
            self.shot = Some(self.shots);
            log(&alloc::format!("play36 QA shot {} f{frame} old {} lap {} wp {}: player {:?} followers {:?} {:?} {:?}", self.shots, self.mode == 1, self.lap, self.wp, game.player, peds.qa_at(0), peds.qa_at(1), peds.qa_at(2)));
            self.shots += 1;
        }
        // the pad
        let to = if self.lap < LAPS { WAY[self.wp] } else { *WAY.last().unwrap() };
        let w = Vec3::new(to[0] - game.player.x, 0.0, to[1] - game.player.z);
        self.still += 1;
        let limit = if self.lap == 2 { 600 } else { 260 };
        if w.length() < 0.7 || self.still > limit {
            if self.still > limit {
                log(&alloc::format!("play36 QA: PLAYER STUCK at {:?} to {to:?}", game.player));
            }
            self.still = 0;
            self.wp += 1;
            if self.wp >= if self.lap == 2 { 4 } else { WAY.len() } {
                let n = (self.n * 3).max(1) as f32;
                log(&alloc::format!(
                    "play36 QA followers old {} lap {}: {} frames, in a car {:.1} %, in view {:.1} %, > 6 m {:.1} %, worst {:.1} m, clip changes a second {:.2}, {:.1} us a frame for three",
                    self.mode == 1, self.lap, self.n, self.s[0] as f32 * 100.0 / n, self.s[1] as f32 * 100.0 / n, self.s[2] as f32 * 100.0 / n, self.far, self.s[3] as f32 / (n * dt.max(0.001)), self.us as f32 / self.n.max(1) as f32
                ));
                (self.n, self.s, self.us, self.far) = (0, [0; 4], 0, 0.0);
                self.wp = 0;
                self.lap += 1;
                if self.lap == LAPS {
                    self.t = 0;
                    self.mode += 1;
                    if self.mode == 2 {
                        self.done = true;
                        PLAY36_OLD.store(false, Relaxed);
                        log("play36 QA: ALL DONE");
                    }
                    return none;
                }
            }
        }
        let l = w.length().max(1e-3);
        let w = w / l * if self.lap == 2 { 0.45 } else { 1.0 };
        let view = crate::sr1::forward(game.camera_yaw);
        // a slow lap ends with a stop of 2 s at every corner
        let stop = self.lap == 2 && self.still < 60;
        Some((if stop { Vec2::ZERO } else { Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view)) }, if self.lap == 1 { CtrlButtons::CROSS } else { CtrlButtons::empty() }))
    }
}
