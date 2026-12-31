// SPDX-License-Identifier: Apache-2.0
//! On-foot play in the real city: the desktop Stilwater SR1 movement controller
//! (real gml1 clip lengths + root-motion speeds from player.pak), grounded on the
//! retail collision height map.

use crate::player::Player;
use crate::world::World;
use crate::{input, player_move, sr1};
use alloc::string::String;
use glam::{Vec2, Vec3};
use input::{StickConfig, shape_stick};
use player_move::{CapsuleHit, GroundHit, Ledge, Probe, Tuning, WaterInfo};
use sr1::{ClipLib, MotionTrack, Sr1Input, Sr1Move, forward, right};

#[allow(unused_imports)]
use crate::float::FloatExt as _;

pub const STEP: f32 = 1.0 / 60.0;
/// Highest ledge the player walks up without climbing (curbs, steps).
const STEP_UP: f32 = 0.55;
const RADIUS: f32 = 0.35;
/// s10: probe radius on the fine 0.25 m map (World::fine_at).
const RADIUS_FINE: f32 = 0.25;
/// s33 walk33: QA A/B build with the s32 on-foot rules.
pub const WALK33_OLD: bool = option_env!("STILWATER_WALK33_OLD").is_some();
/// s33 walk33: the only walkable places more than 2 m below the water that are NOT the sea (checked on every cell of
/// ground.pak, s33/walk33/sim/poly.py: all 210k cells reached from the retail lanes + the rail tunnel are inside, no sea
/// floor is): the T-shaped highway underpass (x, z outline) and the two cuts west of it (x0, z0, x1, z1), ramps included.
const UNDERPASS: [(f32, f32); 16] = [(53.0, -271.2), (79.5, -293.5), (98.8, -270.5), (108.0, -264.5), (164.0, -193.8), (203.0, -133.8), (213.8, -112.0), (224.2, -88.8), (203.8, -72.5), (169.0, -109.0), (131.2, -166.0), (104.5, -144.0), (90.5, -162.0), (117.5, -183.8), (75.8, -239.5), (71.5, -249.5)];
const CUTS: [(f32, f32, f32, f32); 2] = [(-358.0, 170.0, -308.0, 292.0), (-226.5, 150.0, -203.0, 284.0)];
/// lower than this under water_y nothing is a road (their lowest floor is -13.3)
const SEA_FLOOR: f32 = 8.5;

/// s33 walk33: is (x, z) one of the roads below the water level (else water_y - 2 = in the sea)?
pub fn below_road(x: f32, z: f32) -> bool {
    if CUTS.iter().any(|c| x >= c.0 && x <= c.2 && z >= c.1 && z <= c.3) {
        return true;
    }
    let mut inside = false;
    let mut b = UNDERPASS[UNDERPASS.len() - 1];
    for a in UNDERPASS {
        if (a.1 > z) != (b.1 > z) && x < (b.0 - a.0) * (z - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        b = a;
    }
    inside
}
/// Manual camera turn speed (rad/s) and how long it holds before auto-follow resumes.
const CAM_TURN: f32 = 2.4;
const CAM_HOLD: f32 = 1.5;

#[derive(Clone, Copy, Default)]
pub struct Input {
    pub stick: Vec2,
    pub sprint: bool,
    pub jump: bool,
    pub center_camera: bool,
    /// -1..1, camera orbit (D-pad left/right)
    pub camera_turn: f32,
    pub reset: bool,
    /// A melee move owns the body: no locomotion (its clip + root motion move it).
    pub hold: bool,
}

pub struct Game {
    pub player: Vec3,
    pub facing: f32,
    /// Weapon aim: the body faces this yaw (the camera) instead of the run direction.
    pub aim_yaw: Option<f32>,
    /// Over-the-shoulder camera (holding L with a gun).
    pub aiming: bool,
    /// QA only: fixed camera (eye, target).
    pub debug_cam: Option<(Vec3, Vec3)>,
    /// s7: driving a car (cars.rs): chase camera, no on-foot controller, player hidden
    pub in_car: bool,
    /// s35 drive35: the chase camera stands this much further back than 7 m (car length, pull under gas, - while braking)
    pub car_back: f32,
    /// s35 drive35: .. and this much higher (a wall close behind the car: look over the roof, not out of it)
    pub car_up: f32,
    /// s36 play36: on foot: the cars round the player (the camera looks over them, not out of them)
    pub cars36: [crate::peds::Block; 5],
    pub cars36_n: usize,
    /// s8: health 0..1 (mission thugs' punches; the HUD health bar shows it)
    pub health: f32,
    /// s8: cash (mission rewards; the HUD cash readout)
    pub cash: i32,
    pub stamina: f32,
    pub moving: f32,
    pub camera_yaw: f32,
    pub time: f32,
    pub anim: String,
    pub anim_time: f32,
    pub anim_looping: bool,
    pub state: String,
    spawn: Vec3,
    /// s11 miss11: facing at the spawn (retail saintsrow_prologue_start faces the tss01 marker)
    spawn_facing: f32,
    clips: ClipLib,
    movement: Sr1Move,
    vertical: f32,
    pub grounded: bool,
    manual_cam: f32,
}

fn clip_lib(player: Option<&Player>) -> ClipLib {
    let mut clips = ClipLib::new("gml1");
    match player {
        Some(p) => {
            for c in &p.clips {
                clips.tracks.insert(c.name.clone(), MotionTrack { duration: c.duration, keys: c.motion.clone() });
            }
        }
        None => {
            // no player.pak: the controller only needs the take-off clips to jump
            for (name, duration) in [(sr1::clip::JUMP_STAND, 0.18), (sr1::clip::JUMP_RUN, 0.15)] {
                clips.tracks.insert(clips.name(name), MotionTrack::linear(duration, 0.0));
            }
        }
    }
    clips
}

fn controller(at: Vec3, facing: f32, clips: &ClipLib) -> Sr1Move {
    let mut m = Sr1Move::new(at, facing, clip_lib(None));
    m.clips.tracks = clips.tracks.clone();
    m.apply_clip_speeds();
    m
}

/// Find standing room near `at`: the nearest height-map sample with ground.
pub fn place(world: &World, at: Vec3) -> Vec3 {
    // s21 story21: first ground within NEAR_Y of `at.y` (fine map / street-or-deck layer picked for that height)
    // up to 40 m away: navs + saved positions carry a real y, and the 2 m map's top surface put teleports next
    // to the church ON its roof (y 16.4). Nothing near that height -> the old nearest-sample search below.
    const NEAR_Y: f32 = 2.5;
    if at.y.is_finite() && at.y.abs() < 1000.0 {
        for r in 0..21 {
            let r = r as f32 * 2.0;
            for k in 0..16 {
                let a = k as f32 * core::f32::consts::TAU / 16.0;
                let (x, z) = (at.x + a.cos() * r, at.z + a.sin() * r);
                if let Some(h) = world.player_ground(x, z, at.y + 1.0) {
                    if h > world.water_y + 0.5 && (h - at.y).abs() <= NEAR_Y {
                        return Vec3::new(x, h, z);
                    }
                }
                if r == 0.0 {
                    break;
                }
            }
        }
    }
    for r in 0..60 {
        let r = r as f32 * 2.0;
        for k in 0..16 {
            let a = k as f32 * core::f32::consts::TAU / 16.0;
            let (x, z) = (at.x + a.cos() * r, at.z + a.sin() * r);
            if let Some(h) = world.height(x, z) {
                if h > world.water_y + 0.5 && h < 30.0 {
                    return Vec3::new(x, h, z);
                }
            }
            if r == 0.0 {
                break;
            }
        }
    }
    at
}

struct Ground<'a>(&'a World);

impl Probe for Ground<'_> {
    fn ground(&self, at: Vec3, distance: f32) -> Option<GroundHit> {
        let h = self.0.player_ground(at.x, at.z, at.y)?; // s10: fine map near the player
        (h <= at.y + 0.05 && at.y - h <= distance).then_some(GroundHit { point: Vec3::new(at.x, h, at.z), normal: Vec3::Y })
    }
    fn cast_capsule(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Option<CapsuleHit> {
        None
    }
    fn water(&self, _: Vec3) -> Option<WaterInfo> {
        None
    }
    fn ledge(&self, _: Vec3, _: Vec3, _: &Tuning) -> Option<Ledge> {
        None
    }
}

impl Game {
    pub fn new(world: &World, player: Option<&Player>) -> Self {
        let spawn = place(world, world.spawn);
        let clips = clip_lib(player);
        // face away from the church, towards the street
        let facing = core::f32::consts::PI;
        Self {
            player: spawn,
            facing,
            aim_yaw: None,
            aiming: false,
            debug_cam: None,
            in_car: false,
            car_back: 0.0, // s35 drive35
            car_up: 0.0,
            cars36: [crate::peds::Block::NONE; 5],
            cars36_n: 0,
            health: 1.0,
            cash: 0,
            stamina: 1.0,
            moving: 0.0,
            camera_yaw: facing,
            time: 0.0,
            anim: String::from("gml1_bs_sd"),
            anim_time: 0.0,
            anim_looping: true,
            state: String::new(),
            spawn,
            spawn_facing: facing,
            movement: controller(spawn, facing, &clips),
            clips,
            vertical: 0.0,
            grounded: true,
            manual_cam: 0.0,
        }
    }

    /// s8: put the player at `at` facing `facing` (sr1 convention: forward = (-sin, 0, -cos)),
    /// camera behind (mission teleports: church start, mission_start_tss01a).
    pub fn teleport(&mut self, at: Vec3, facing: f32) {
        self.player = at;
        self.facing = facing;
        self.movement = controller(at, facing, &self.clips);
        self.vertical = 0.0;
        self.camera_yaw = facing;
        self.manual_cam = 0.0;
    }

    /// s11 miss11: the start / 'back to start' spot (retail new game: saintsrow_prologue_start),
    /// the player is put there now.
    pub fn set_spawn(&mut self, at: Vec3, facing: f32) {
        self.spawn = at;
        self.spawn_facing = facing;
        self.teleport(at, facing);
    }

    pub fn focus(&self) -> Vec3 {
        if self.in_car && (self.car_back != 0.0 || self.car_up != 0.0) {
            return self.player - forward(self.camera_yaw) * self.car_back + Vec3::Y * self.car_up; // s35 drive35
        }
        self.player
    }

    /// Can the player stand at `p` (x/z) coming from `from` with feet height `feet`?
    /// s9: World::step_to (raw 2 m steps up to RAMP are slopes; the smoothed surface has
    /// seams that used to be invisible walls).
    fn open(world: &World, from: Vec3, p: Vec3, feet: f32) -> bool {
        // s10: the fine map is accurate to its 0.25 m cells (a blocked cell reaches up to 0.25 m past
        // the real surface), so its probes sit closer: contact ~0.33-0.44 m from walls / stones in
        // the sim (RADIUS 0.35 there gave 0.48-0.52: USER "colliders go out too far" at fences)
        let r = if world.fine_at(p.x, p.z) { RADIUS_FINE } else { RADIUS };
        [Vec2::ZERO, Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y].iter().all(|o| {
            let q = Vec2::new(p.x, p.z) + *o * r;
            world.player_free((from.x, from.z), (q.x, q.y), feet, STEP_UP) // s10: fine map
        })
    }

    /// Move by `delta` (root motion of a melee clip), sliding along walls.
    pub fn shove(&mut self, world: &World, delta: Vec3) {
        let feet = self.player.y;
        if !WALK33_OLD {
            if let Some((x, z)) = world.slide(self.player, delta, STEP_UP) {
                self.player.x = x;
                self.player.z = z;
            }
            return;
        }
        for d in [Vec3::X * delta.x, Vec3::Z * delta.z] {
            if Self::open(world, self.player, self.player + d, feet) {
                self.player += d;
            }
        }
    }

    pub fn update(&mut self, world: &World, input: Input) {
        if input.reset {
            self.player = self.spawn;
            self.facing = self.spawn_facing;
            self.movement = controller(self.spawn, self.spawn_facing, &self.clips);
            self.vertical = 0.0;
            self.camera_yaw = self.spawn_facing;
            self.manual_cam = 0.0;
            return;
        }
        self.time += STEP;

        // camera: D-pad orbits, L snaps behind, otherwise it drifts behind the run
        if input.camera_turn != 0.0 {
            self.camera_yaw = sr1::wrap(self.camera_yaw - input.camera_turn * CAM_TURN * STEP);
            self.manual_cam = CAM_HOLD;
        }
        self.manual_cam = (self.manual_cam - STEP).max(0.0);
        if input.center_camera {
            self.camera_yaw = self.facing;
        }

        let view = forward(self.camera_yaw);
        let input = if input.hold {
            // melee: the controller idles at the body's position and facing
            self.movement.reset(self.player, self.facing);
            Input { stick: Vec2::ZERO, sprint: false, jump: false, ..input }
        } else {
            input
        };
        let output = self.movement.update(
            Sr1Input {
                stick: shape_stick(right(view) * input.stick.x - view * input.stick.y, StickConfig::default()),
                sprint: input.sprint,
                jump: input.jump,
                // s36 play36: aiming = the retail strafe clips (in player.pak since s5, never used: he slid sideways and backwards on
                // the forward run)
                aim: self.aim_yaw.filter(|_| !crate::graphics::PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed)),
                ..Sr1Input::default()
            },
            self.player,
            self.vertical,
            self.grounded,
            &Ground(world),
            STEP,
        );
        self.facing = self.aim_yaw.unwrap_or(output.facing);
        self.stamina = output.stamina;
        self.anim.clone_from(&output.animation.name);
        self.anim_time = output.animation.time;
        self.anim_looping = output.animation.looping;
        // s16 act16: rewrite in place (was a new String every step)
        self.state.clear();
        let _ = core::fmt::Write::write_fmt(&mut self.state, format_args!("{:?}", output.state));

        // horizontal: slide along walls (s32: one axis at a time)
        let d = output.velocity * STEP;
        if !WALK33_OLD && self.vertical <= 0.0 && self.grounded {
            // s33 walk33: put on a spot without floor: step to the nearest one
            if let Some(p) = world.unstick(self.player, STEP_UP) {
                self.player = p;
            }
        }
        let feet = self.player.y;
        let mut next = self.player;
        if WALK33_OLD {
            for delta in [Vec3::X * d.x, Vec3::Z * d.z] {
                if Self::open(world, next, next + delta, feet) {
                    next += delta;
                }
            }
        } else if let Some((x, z)) = world.slide(self.player, d, STEP_UP) {
            next.x = x;
            next.z = z;
        }
        self.moving = Vec2::new(next.x - self.player.x, next.z - self.player.z).length() / STEP;

        // vertical: gravity, land on the height map, follow curbs/stairs down
        self.vertical = output.jump_velocity.unwrap_or(self.vertical - 18.0 * STEP);
        let mut ground = world.player_step((self.player.x, self.player.z), (next.x, next.z), feet, STEP_UP); // s10
        if !WALK33_OLD && ground.is_none() {
            // s33 walk33: no room at this height: under a low ceiling (jump) = stop rising, fall back to the floor there;
            // no floor at all = hold the player, never through the ground
            self.vertical = self.vertical.min(0.0);
            ground = world.floor_below(next.x, next.z, feet, STEP_UP);
            if ground.is_none() {
                self.vertical = 0.0;
            }
        }
        next.y = feet + self.vertical * STEP;
        self.grounded = false;
        if let Some(h) = ground {
            let snap = if self.vertical <= 0.0 { 0.35 } else { 0.0 };
            if next.y <= h + snap && self.vertical <= 0.0 {
                next.y = h;
                self.vertical = 0.0;
                self.grounded = true;
            }
        } else if !WALK33_OLD {
            self.grounded = true; // held
        }
        if next.y < world.water_y - 2.0 && (WALK33_OLD || next.y < world.water_y - SEA_FLOOR || (crate::cars::sea_at(next) && !below_road(next.x, next.z))) { // s33 coord33: + sea_at (ground below the sea level that is dry in retail)
            next = self.spawn; // fell into the bay
            self.vertical = 0.0;
            self.facing = self.spawn_facing;
            self.movement = controller(self.spawn, self.spawn_facing, &self.clips);
        }
        self.player = next;

        if self.manual_cam <= 0.0 && self.moving > 0.5 && input.stick.y < 0.5 {
            let turn = sr1::wrap(self.facing - self.camera_yaw);
            self.camera_yaw = sr1::wrap(self.camera_yaw + turn * (1.6 * STEP).min(1.0));
        }
    }
}
