// SPDX-License-Identifier: Apache-2.0
//! s33 walk33: in-game check of the on-foot rules (QA builds with STILWATER_QA_WALK33): walk33.pak (written by
//! _engine_scratch/psp/s33/walk33/sim/gen.c) = yard legs with the offline sim's result + wander chains with a follower,
//! run at full speed without drawing; then live routes: drawbridge both ways + the highway underpass, with a follower.
use crate::game::{Game, Input, STEP};
use crate::peds::Peds;
use crate::world::World;
use alloc::vec::Vec;
use glam::{Vec2, Vec3};

#[allow(unused_imports)]
use crate::float::FloatExt as _;

pub const ON: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_WALK33").is_some();
/// only the church route
const CHURCH: bool = option_env!("STILWATER_QA_WALK33_CHURCH").is_some();
const START: u32 = if CHURCH { 700 } else { 120 };
const ROUTES: [(&str, &[[f32; 3]]); 8] = [
    ("interchange", &[[272.0, 45.5, 1124.1], [274.9, 45.8, 1117.7], [277.8, 46.0, 1111.2]]),
    ("bridge S", &[[25.0, 22.2, -567.9], [42.4, 22.2, -607.1], [109.9, 22.3, -759.8], [127.1, 22.3, -798.9]]),
    ("bridge N", &[[149.2, 22.3, -789.1], [131.9, 22.3, -750.1], [64.6, 22.2, -597.3]]),
    ("tunnel back", &[[96.2, -13.2, -259.4], [141.6, -13.2, -202.6], [154.2, -13.2, -185.5], [203.6, -13.2, -111.8], [231.6, -4.0, -69.8]]),
    ("tunnel", &[[231.6, -4.0, -69.8], [212.1, -11.3, -99.1], [203.6, -13.2, -111.8], [170.9, -13.2, -161.1], [154.2, -13.2, -185.5], [141.6, -13.2, -202.6], [96.2, -13.2, -259.4], [80.2, -10.8, -278.8], [61.3, -4.0, -302.8]]),
    ("church in + out", &[[728.5, -3.9, 66.0], [734.5, -2.0, 69.0], [735.8, -2.0, 71.5], [734.6, -2.0, 76.5], [735.8, -2.0, 78.6], [741.0, -2.0, 78.3], [752.0, -2.1, 81.5], [741.0, -2.0, 78.3], [735.8, -2.0, 78.6], [734.6, -2.0, 76.5], [735.8, -2.0, 71.5], [734.5, -2.0, 69.0], [728.5, -3.9, 66.0]]),
    ("quay", &[[1091.0, -1.8, 972.1], [1051.0, -9.0, 1012.1], [1011.0, -9.0, 1052.1]]),
    ("beach", &[[-316.9, -5.5, 641.0], [-299.0, -11.0, 617.0]]),
];

#[derive(Default)]
pub struct Qa {
    data: Vec<u8>,
    tried: bool,
    k: usize,
    // legs: PSP stops short of the sim, further than the sim, falls, truth stops
    short: u32,
    far: u32,
    fell: u32,
    sum: [f32; 3],
    // chains: steps, steps the follower is > 8 m away, worst distance, ends > 6 m away
    fol: [u32; 3],
    worst: f32,
    route: usize,
    wp: usize,
    t: u32,
    still: u32,
    best: f32,
    fmax: f32,
    ram: usize,
    was: Vec3,
    home: Option<Vec3>,
    pub shot: Option<u32>,
    shots: u32,
}

fn log(s: &str) {
    crate::frontend::log(s);
}

fn toward(game: &Game, to: Vec3) -> Vec2 {
    let w = Vec3::new(to.x - game.player.x, 0.0, to.z - game.player.z);
    let l = w.length();
    if l < 0.05 {
        return Vec2::ZERO;
    }
    let w = w / l;
    let view = crate::sr1::forward(game.camera_yaw);
    Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view))
}

impl Qa {
    fn f(&self, at: usize) -> f32 {
        f32::from_le_bytes([self.data[at], self.data[at + 1], self.data[at + 2], self.data[at + 3]])
    }

    fn start(world: &mut World, game: &mut Game, at: Vec3, yaw: f32) {
        while world.stream_fine(at, true) > 0 {}
        let y = world.player_ground(at.x, at.z, at.y + 0.3).unwrap_or(at.y);
        game.teleport(Vec3::new(at.x, y, at.z), yaw);
    }

    /// One frame: the pad (stick, sprint) of the live routes.
    pub fn step(&mut self, frame: u32, world: &mut World, game: &mut Game, peds: Option<&mut Peds>) -> Option<(Vec2, bool)> {
        if frame < START {
            return None;
        }
        let peds = peds?;
        if !self.tried {
            self.tried = true;
            self.data = crate::video::read_all("walk33.pak").unwrap_or_default();
            log(&alloc::format!("walk33 QA: OLD rules {}, {} B of legs", crate::game::WALK33_OLD, self.data.len()));
            peds.qa_ally(game.player);
            if CHURCH {
                self.data.clear();
                self.route = 2; // bridge N, tunnel, church, into the sea
            }
        }
        let n = |o: usize| self.data.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let (legs, chains) = (n(4), n(8));
        let t0 = unsafe { psp::sys::sceKernelGetSystemTimeWide() };
        while self.k < legs + chains && unsafe { psp::sys::sceKernelGetSystemTimeWide() } - t0 < 50_000 {
            if self.k < legs { self.leg(world, game) } else { self.chain(world, game, peds, legs) }
            self.k += 1;
            if self.k == legs {
                log(&alloc::format!("walk33 QA legs: {legs}, truth {:.0} m, offline sim {:.0} m, PSP {:.0} m, PSP short of the sim by > 0.6 m {}, further {}, fell {}", self.sum[0], self.sum[1], self.sum[2], self.short, self.far, self.fell));
            }
            if self.k == legs + chains {
                log(&alloc::format!("walk33 QA followers: {chains} chains, {} steps, follower > 8 m away {} steps, chain ends > 6 m away {}, worst {:.1} m", self.fol[0], self.fol[1], self.fol[2], self.worst));
            }
        }
        if self.k < legs + chains {
            // the city streams at one place while the legs jump about
            game.teleport(*self.home.get_or_insert(world.spawn), 0.0);
            return Some((Vec2::ZERO, false));
        }
        self.live(frame, world, game, peds)
    }

    fn leg(&mut self, world: &mut World, game: &mut Game) {
        let o = 16 + self.k * 28;
        let v: [f32; 7] = core::array::from_fn(|i| self.f(o + i * 4));
        let at = Vec3::new(v[0], v[1], v[2]);
        Self::start(world, game, at, (-v[3]).atan2(-v[4]));
        let prog = |g: &Game| (g.player.x - at.x) * v[3] + (g.player.z - at.z) * v[4];
        // the controller accelerates and brakes: 0.5 s more than the sim's constant 4.5 m/s
        for _ in 0..150 {
            world.stream_fine(game.player, true);
            game.camera_yaw = (-v[3]).atan2(-v[4]);
            game.update(world, Input { stick: Vec2::new(0.0, -1.0), ..Input::default() });
            if prog(game) >= v[5] {
                break;
            }
        }
        let p = prog(game).min(v[5]);
        self.sum[0] += v[5];
        self.sum[1] += v[6].min(v[5]);
        self.sum[2] += p;
        if p < v[6].min(v[5]) - 0.6 {
            self.short += 1;
            if self.short <= 25 {
                log(&alloc::format!("walk33 QA leg {}: short {p:.2} of sim {:.2} truth {:.2}: from ({:.2} {:.2} {:.2}) dir {:.2} {:.2} at {:?}", self.k, v[6], v[5], v[0], v[1], v[2], v[3], v[4], game.player));
            }
        } else if p > v[6] + 0.6 {
            self.far += 1;
        }
        if game.player.y < at.y - 6.0 || Vec2::new(game.player.x - at.x, game.player.z - at.z).length() > 20.0 {
            self.fell += 1;
        }
    }

    fn chain(&mut self, world: &mut World, game: &mut Game, peds: &mut Peds, legs: usize) {
        let o = 16 + legs * 28 + (self.k - legs) * 180;
        let p: [Vec3; 15] = core::array::from_fn(|i| Vec3::new(self.f(o + i * 12), self.f(o + i * 12 + 4), self.f(o + i * 12 + 8)));
        Self::start(world, game, p[0], 0.0);
        peds.qa_ally(game.player);
        let mut d = 0.0;
        for q in &p[1..] {
            for _ in 0..150 {
                world.stream_fine(game.player, true);
                let stick = toward(game, *q);
                if Vec2::new(q.x - game.player.x, q.z - game.player.z).length() < 0.5 {
                    break;
                }
                game.update(world, Input { stick, ..Input::default() });
                d = self.follower(world, game, peds);
                self.fol[0] += 1;
                self.fol[1] += (d > 8.0) as u32;
                self.worst = self.worst.max(d);
            }
        }
        for _ in 0..180 {
            game.update(world, Input::default());
            d = self.follower(world, game, peds);
        }
        if d > 6.0 {
            self.fol[2] += 1;
            log(&alloc::format!("walk33 QA chain {}: follower {d:.1} m away at {:?}, player {:?}", self.k - legs, peds.pos_of(0), game.player));
        }
    }

    /// Follower frame; returns its distance (3D).
    fn follower(&self, world: &World, game: &Game, peds: &mut Peds) -> f32 {
        peds.update(world, game.player, game.camera_yaw, STEP);
        peds.follow_player(0, world, game.player, STEP);
        peds.pos_of(0).map_or(0.0, |p| p.distance(game.player))
    }

    fn live(&mut self, frame: u32, world: &mut World, game: &mut Game, peds: &mut Peds) -> Option<(Vec2, bool)> {
        let Some((name, pts)) = ROUTES.get(self.route) else { return Some((Vec2::ZERO, false)) };
        if self.wp == 0 {
            let (a, b) = (Vec3::from(pts[0]), Vec3::from(pts[1]));
            world.stream_height(a);
            Self::start(world, game, a, (a.x - b.x).atan2(a.z - b.z));
            peds.qa_ally(game.player);
            (self.wp, self.t, self.still, self.best, self.fmax) = (1, 0, 0, f32::MAX, 0.0);
            log(&alloc::format!("walk33 QA route {name}: start {:?}", game.player));
        }
        self.t += 1;
        // `follow_player` with the real frame time ~ 1/60 here (PPSSPP); update() itself runs from the main loop
        peds.follow_player(0, world, game.player, STEP);
        let fd = peds.pos_of(0).map_or(0.0, |p| p.distance(game.player));
        self.fmax = self.fmax.max(fd);
        self.ram = self.ram.max(world.fine_stats().0);
        // back to the spawn (out of the sea)
        let (was, jump) = (self.was, self.t > 1 && self.was.distance_squared(game.player) > 900.0);
        self.was = game.player;
        if jump {
            log(&alloc::format!("walk33 QA route {name}: RESPAWNED from ({:.1} {:.2} {:.1}) to {:?}, on a road below the sea {}", was.x, was.y, was.z, game.player, crate::game::below_road(was.x, was.z)));
            self.route += 1;
            self.wp = 0;
            if self.route == ROUTES.len() {
                log("walk33 QA: ALL ROUTES DONE");
            }
            return Some((Vec2::ZERO, false));
        }
        let to = Vec3::from(pts[self.wp]);
        let left = Vec2::new(to.x - game.player.x, to.z - game.player.z).length();
        if left < self.best - 0.1 {
            self.best = left;
            self.still = 0;
        } else {
            self.still += 1;
        }
        if self.t % if CHURCH { 40 } else { 180 } == 0 {
            log(&alloc::format!("walk33 QA route {name} f{frame} t{}: player ({:.1} {:.2} {:.1}) -> wp {} {left:.1} m, follower {fd:.1} m y {:.2}, eye {:?}, fine {:?}", self.t, game.player.x, game.player.y, game.player.z, self.wp, peds.pos_of(0).map_or(0.0, |p| p.y), crate::graphics::Renderer::camera(game, world).0, world.fine_stats()));
        }
        if self.t % if CHURCH { 300 } else { 900 } == 200 && self.shots < 40 {
            self.shot = Some(self.shots);
            self.shots += 1;
        }
        let stuck = self.still > 300;
        if left < 1.0 || stuck {
            self.wp += 1;
            self.best = f32::MAX;
            self.still = 0;
            if stuck || self.wp >= pts.len() {
                log(&alloc::format!("walk33 QA route {name}: {} at ({:.1} {:.2} {:.1}), follower {fd:.1} m, worst {:.1} m, fine tiles max {} KiB, free {} KiB", if stuck { "BLOCKED" } else { "PASSED" }, game.player.x, game.player.y, game.player.z, self.fmax, self.ram / 1024, unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024));
                self.ram = 0;
                self.route += 1;
                self.wp = 0;
                if self.route == ROUTES.len() {
                    log("walk33 QA: ALL ROUTES DONE");
                }
            }
        }
        Some((toward(game, to), (2..5).contains(&self.route)))
    }
}
