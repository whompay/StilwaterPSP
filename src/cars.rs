// SPDX-License-Identifier: Apache-2.0
//! s7: cars. `car_<n>.pak` (psp-pack cars.rs: retail street cars, reduced to ~2k triangles,
//! 64 px textures, handling numbers from vehicles.xtbl) parked at the curb next to the retail
//! sidewalk strips around the player (peds.rs `curb_spot`). Triangle next to one gets in.
//!
//! Driving is a small ARCADE model (not the desktop sr-vehicle raycast sim, too heavy for
//! one PSP frame): bicycle steering with the retail wheelbase / steering lock, throttle up to
//! the retail top speed, brake / reverse, handbrake = more turn and less grip, ground height
//! and pitch / roll from the collision height map, walls (a step > 0.7 m ahead) bounce, other
//! cars are two circles each. GUESSED: acceleration, braking, drag, bounce, everything feel.

use alloc::{string::String, vec::Vec};
use glam::{Mat4, Vec3, Vec4};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::world::{Block, Texture, World, bytes};

// s12 traf12: moving street traffic on the retail lane network (roads.pak); a child module so it
// can drive these `Car`s
#[path = "traffic.rs"]
pub mod traffic;

/// s35 drive35 (USER: 'veeery arcadey'): the player's car uses src/drive35.rs (gears, tyre slip, load transfer, handbrake slide, body
/// roll). Scripted story cars keep the model below. STILWATER_DRIVE35_OLD build = the old model for the player too.
pub const DRIVE35_OLD: bool = option_env!("STILWATER_DRIVE35_OLD").is_some();
const MAX_PARKED: usize = 5;
const SPAWN_MIN: f32 = 20.0;
const SPAWN_MAX: f32 = 60.0;
const DESPAWN: f32 = 95.0;
const DRAW_FAR: f32 = if crate::graphics::GFX_OLD { 90.0 } else { 75.0 }; // s16 gfx16: was 90 m (haze 48-150 m)
/// Paint colours (desktop entities.rs PAINT + a few more), RGB 0..1.
// s14 hit14: driving feel + impacts. Tunables (GUESSED; tune on the real PSP):
/// full-throttle acceleration from rest (m/s^2) of a 1400 kg car; heavier cars less (sqrt, x0.75..1.3)
const ACCEL: f32 = 7.5;
/// braking (m/s^2, x0.85..1.15 by weight), reverse acceleration, reverse top = top x REVERSE_TOP
const BRAKE: f32 = 16.0;
const REVERSE: f32 = 5.0;
const REVERSE_TOP: f32 = 0.3;
/// coasting: rolling resistance + air drag x speed (m/s^2); handbrake
const COAST: f32 = 1.2;
const DRAG: f32 = 0.05;
const HANDBRAKE: f32 = 6.0;
/// tyres kill sideways sliding (after a hit) at GRIP m/s^2 (GRIP_HB with the handbrake)
const GRIP: f32 = 14.0;
const GRIP_HB: f32 = 4.0;
/// spin from hits: decay (1/s) and cap (rad/s)
const SPIN_DAMP: f32 = 2.5;
const SPIN_MAX: f32 = 4.0;
/// car vs car: restitution and how much of the contact torque becomes spin
const CAR_E: f32 = 0.35;
const CAR_SPIN: f32 = 0.6;
/// a traffic car pushed less than this (m/s) keeps driving; more = a loose wreck (traffic off)
const CAR_WRECK_DV: f32 = 1.0;
/// car vs wall: restitution, tangential speed kept, spin
const WALL_E: f32 = 0.3;
const WALL_FRICTION: f32 = 0.85;
const WALL_SPIN: f32 = 0.6;
/// a knocked / shoved car slides to a stop at LOOSE_FRICTION m/s^2
const LOOSE_FRICTION: f32 = 6.0;
/// ped hit: car speed lost = closing x PED_MASS / car mass x PED_PUSH
const PED_MASS: f32 = 80.0;
/// s24 ramp24 (P2): STILWATER_RAMP24_OLD build = old settle (a car over a drop keeps its height = floats).
const RAMP24_OLD: bool = option_env!("STILWATER_RAMP24_OLD").is_some();
/// s33 car33 (USER real PSP: 'on the bridge a HUGE invisible collider', 'a big ass cube' in the tunnel): the cars drive
/// on the fine 0.25 m layered map (ground.pak, World::stream_fine_car) where it is loaded, the 2 m map (every post a
/// 2-4 m block, only the top surface under decks) only as fallback. STILWATER_CAR33_OLD build = old settle / wall.
const CAR33_OLD: bool = option_env!("STILWATER_CAR33_OLD").is_some();
/// s33 car33: where retail has open sea: 1 bit per 16 m cell wholly under the sea tiles of sr_alwaysload01 (s34 road34: from
/// retail's exact sea mesh = psp-pack seadump, tools sea8.py; the park hollow (-480,583) and the beach dip (-314,638) ARE water).
const SEA33: &[u8; 8432] = include_bytes!("sea33.bin");
pub fn sea_at(p: Vec3) -> bool {
    let (i, j) = (((p.x + 2304.0) / 16.0).floor(), ((p.z + 2368.0) / 16.0).floor());
    if !(0.0..248.0).contains(&i) || !(0.0..272.0).contains(&j) {
        return true; // off the map: only sea
    }
    let k = j as usize * 248 + i as usize;
    SEA33[k >> 3] & (1 << (k & 7)) != 0
}
/// highest step a wheel takes (kerbs, joints) per 0.25-0.5 m on the fine map
const CAR_STEP: f32 = 0.55;
const PED_PUSH: f32 = 1.6;
/// body lean: pitch per m/s^2 along, roll per m/s^2 sideways (rad), cap
const LEAN_PITCH: f32 = 0.010;
const LEAN_ROLL: f32 = 0.008;
const LEAN_MAX: f32 = 0.07;
/// camera shake per m/s of impact (0..1), fades at SHAKE_FADE per second
const SHAKE_PER: f32 = 1.0 / 16.0;
const SHAKE_FADE: f32 = 2.5;

const PAINT: [[f32; 3]; 7] = [[0.55, 0.08, 0.06], [0.08, 0.2, 0.5], [0.85, 0.85, 0.82], [0.1, 0.1, 0.1], [0.12, 0.35, 0.16], [0.5, 0.5, 0.52], [0.6, 0.45, 0.15]];

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(d, at))
}

struct Draw {
    first: u32,
    count: u32,
    tex: u16,
    flags: u16,
    rgba: u32,
    strips: crate::skin35::Strips, // s35 look35
}

pub struct Model {
    pub name: String,
    data: Vec<Block>,
    verts_off: u32,
    idx_off: u32,
    draws: Vec<Draw>,
    textures: Vec<Texture>,
    bmin: Vec3,
    bmax: Vec3,
    max_speed: f32,
    steer: f32,
    wheelbase: f32,
    mass: f32,
    /// s35 drive35: this car's numbers for the player's model
    h35: crate::drive35::Car35,
}

impl Model {
    fn open(file: &str, name: &str) -> Option<Self> {
        let local = alloc::ffi::CString::new(file).ok()?;
        let data = crate::player::read_file(&[local.as_c_str()])?;
        let d = bytes(&data);
        if d.len() < 96 || &d[0..4] != b"SWV1" {
            return None;
        }
        let (nd, nt) = (u32_at(d, 16) as usize, u32_at(d, 20) as usize);
        let (vo, io, dro, to) = (u32_at(d, 24), u32_at(d, 28), u32_at(d, 32) as usize, u32_at(d, 36) as usize);
        let v3 = |a: usize| Vec3::new(f32_at(d, a), f32_at(d, a + 4), f32_at(d, a + 8));
        let draws = (0..nd)
            .map(|i| {
                let a = dro + i * 16;
                Draw { first: u32_at(d, a), count: u32_at(d, a + 4), tex: u16_at(d, a + 8), flags: u16_at(d, a + 10), rgba: u32_at(d, a + 12), strips: Default::default() }
            })
            .collect();
        let textures = (0..nt)
            .map(|i| {
                let a = to + i * 32;
                Texture {
                    w16: u16_at(d, a),
                    h16: u16_at(d, a + 2),
                    lv8: d[a + 4],
                    alpha: d[a + 5] & 1 != 0,
                    bpp4: d[a + 5] & 2 != 0,
                    clut: u32_at(d, a + 8),
                    level_off: [0, 1, 2, 3, 4].map(|k| u32_at(d, a + 12 + k * 4)),
                }
            })
            .collect();
        let m = Self {
            name: String::from(name),
            bmin: v3(40),
            bmax: v3(52),
            mass: f32_at(d, 64),
            max_speed: f32_at(d, 68),
            steer: f32_at(d, 72).to_radians(),
            wheelbase: f32_at(d, 76).max(1.5),
            h35: crate::drive35::Car35::new(name, f32_at(d, 64), f32_at(d, 68), f32_at(d, 76), f32_at(d, 84)), // s35 drive35
            verts_off: vo,
            idx_off: io,
            draws,
            textures,
            data,
        };
        // s35 look35: triangle strips in place (skin35.rs), for every range that no other draw shares
        let mut m = m;
        let mut r: Vec<(u32, u32)> = m.draws.iter().map(|x| (x.first, x.first + x.count)).collect();
        r.sort_unstable();
        if r.windows(2).all(|w| w[0].1 <= w[1].0) {
            let d = unsafe { core::slice::from_raw_parts_mut(m.data.as_mut_ptr().cast::<u8>(), m.data.len() * 16) };
            for x in &mut m.draws {
                let (a, n) = ((m.idx_off + x.first * 2) as usize, x.count as usize);
                if a % 2 == 0 && a + n * 2 <= d.len() {
                    x.strips = crate::skin35::stripify(unsafe { core::slice::from_raw_parts_mut(d.as_mut_ptr().add(a).cast::<u16>(), n) });
                }
            }
        }
        unsafe { sceKernelDcacheWritebackAll() };
        Some(m)
    }

    fn ptr(&self, off: u32) -> *const u8 {
        unsafe { bytes(&self.data).as_ptr().add(off as usize) }
    }

    fn half_len(&self) -> f32 {
        (self.bmax.z - self.bmin.z) * 0.5
    }
    fn half_width(&self) -> f32 {
        (self.bmax.x - self.bmin.x) * 0.5
    }
}

#[derive(Clone, Copy)]
pub struct Car {
    model: usize,
    pub pos: Vec3,
    /// forward = (sin yaw, 0, cos yaw)
    pub yaw: f32,
    pub speed: f32,
    steer: f32,
    pitch: f32,
    roll: f32,
    paint: [f32; 3],
    pub driven: bool,
    /// s12 traf12: Some = a moving traffic car (cars/traffic.rs), None = parked / the player's
    pub traffic: Option<traffic::Drive>,
    /// s14 hit14: velocity on top of `speed` along the heading (sideways slide after a hit; a
    /// loose / parked car's whole velocity), spin (yaw rate from hits, rad/s), body lean (pitch, roll)
    pub vel: Vec3,
    pub spin: f32,
    lean: [f32; 2],
    /// s18 act18: never despawned by distance (the Chop Shop's wanted car)
    pub keep: bool,
    /// s18 miss18: tss02 cop car id (1 / 2; 0 = none): driven by tss02::cop_step, not slid by slide_loose
    pub chase: u8,
    /// s24 ramp24 (P2): metres driven with no ground within 1.2 m under any wheel (settle), and where the last
    /// settle had the car (xz)
    air: f32,
    air_p: Vec3,
    /// s33 car33: seconds in the water, and the last two good places on dry ground (>= 12 m apart; [0] = the older one)
    wet: f32,
    good: [(Vec3, f32); 2],
    /// s33 car33: last heading with the body clear of everything (unstick)
    yaw0: f32,
    /// s35 drive35: gearbox, tyres, body of the player's car (then `spin` = the whole turn rate, `steer` = tan of the wheel angle)
    pub st: crate::drive35::State,
}

impl Car {
    /// s14 hit14: a standing car
    pub fn new(model: usize, pos: Vec3, yaw: f32, speed: f32, paint: [f32; 3]) -> Self {
        Self { model, pos, yaw, speed, steer: 0.0, pitch: 0.0, roll: 0.0, paint, driven: false, traffic: None, vel: Vec3::ZERO, spin: 0.0, lean: [0.0; 2], keep: false, chase: 0 /* s18 miss18 */, air: 0.0, air_p: pos /* s24 ramp24 */, wet: 0.0, good: [(pos, yaw); 2], yaw0: yaw /* s33 car33 */, st: crate::drive35::State::NEW /* s35 drive35 */ }
    }
    /// s18 act18: model index (Cars::add_model)
    pub fn model(&self) -> usize {
        self.model
    }
    /// s14 hit14: velocity (heading speed + slide)
    pub fn velocity(&self) -> Vec3 {
        fwd(self.yaw) * self.speed + self.vel
    }
}

/// s14 hit14 QA state (STILWATER_QA_HIT)
#[derive(Default)]
pub struct QaHit {
    base: Option<(Vec3, f32)>,
    hit: Option<u32>,
    target: f32,
    other: Option<Vec3>,
    cam: Option<(Vec3, Vec3)>,
    /// microseconds in drive + hit_peds + slide_loose this frame
    pub us: i64,
    /// s35 drive35: microseconds of the last drive() call
    pub last: i64,
}

pub struct Cars {
    models: Vec<Model>,
    pub list: Vec<Car>,
    rng: u32,
    spawn_cool: f32,
    /// QA: why the last drive step stopped (0 = moved, 1 = wall, 2 = car) and the bumper ground
    pub last_block: (u8, f32),
    /// s33 car33 QA: frames a car was held on a lane's road surface over a map gap, cars put back out of the water
    pub net: (u32, u32),
    /// s12 traf12: the retail lane network (roads.pak; None = no traffic), Options 'Traffic'
    roads: Option<traffic::Roads>,
    pub traffic_on: bool,
    traffic_cool: f32,
    /// s14 hit14: camera shake 0..1 (console), the strongest impact this frame, QA
    pub shake: f32,
    impact: Option<(u8, f32, Vec3)>,
    pub qa: QaHit,
    pub qa_hold: bool,
    /// s16 crash16 QA_DRIVE: (frames against a wall, reverse frames left), impacts counted
    qa_drive: (u32, u32),
    pub qa_hits: u32,
    /// s18 act18: models added after cars.txt (Cars::add_model); random parked / traffic cars use only the others
    extra: usize,
}

/// s16 crash16: a car step produced a non-finite value (logged, at most 8 times): the step is undone.
fn crash_note(what: &str, i: usize, c: &Car) {
    static N: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if N.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 8 {
        crate::watchdog::crumb(&alloc::format!("crash16: NON-FINITE car state in {what} #{i}: pos {:?} vel {:?} yaw {} speed {} spin {} -> step undone", c.pos, c.vel, c.yaw, c.speed, c.spin));
    }
}

/// s16 crash16: normalize without 1/0 for a zero vector (glam normalize_or divides first: FPU trap on a real PSP).
fn nz(d: Vec3, or: Vec3) -> Vec3 {
    let l2 = d.length_squared();
    if l2 > 1e-8 { d / l2.sqrt() } else { or }
}

fn fwd(yaw: f32) -> Vec3 {
    Vec3::new(yaw.sin(), 0.0, yaw.cos())
}
/// The car's right side (engine x is the car's left: +X = left, desktop drive.rs).
fn right(yaw: f32) -> Vec3 {
    Vec3::new(-yaw.cos(), 0.0, yaw.sin())
}

impl Cars {
    pub fn open() -> Option<Self> {
        let txt = crate::video::read_all("cars.txt")?;
        let txt = core::str::from_utf8(&txt).ok()?;
        let models: Vec<Model> = txt
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let file = it.next()?;
                Model::open(file, it.next().unwrap_or(file))
            })
            .collect();
        (!models.is_empty()).then(|| Self { models, list: Vec::new(), rng: unsafe { sceKernelGetSystemTimeLow() } | 1, spawn_cool: 0.0, last_block: (0, 0.0), net: (0, 0), roads: traffic::Roads::open(), traffic_on: true, traffic_cool: 0.0, shake: 0.0, impact: None, qa: QaHit::default(), qa_hold: false, qa_drive: (0, 0), qa_hits: 0, extra: 0 }) // s16 crash16: qa_drive, qa_hits
    }

    pub fn models(&self) -> usize {
        self.models.len()
    }

    /// s18 miss18: the retail model name of car `i` (tss02: 'Get into a 4-door car.')
    pub fn model_name(&self, i: usize) -> Option<&str> {
        self.list.get(i).and_then(|c| self.models.get(c.model)).map(|m| m.name.as_str())
    }

    /// s18 act18: number of the cars.txt models (random spawns pick only these).
    pub fn base_models(&self) -> usize {
        (self.models.len() - self.extra).max(1)
    }

    /// s18 act18: load one more car model (SWV1 pak, e.g. act_car_0.pak) -> its index; None = not loaded (RAM).
    pub fn add_model(&mut self, file: &str, name: &str) -> Option<usize> {
        let m = Model::open(file, name)?;
        self.models.push(m);
        self.extra += 1;
        Some(self.models.len() - 1)
    }

    /// s18 act18: drop the cars of model `m` (the caller got the player out first) and the model if it is the
    /// last one added.
    pub fn drop_model(&mut self, m: usize) {
        self.list.retain(|c| c.model != m);
        if self.extra > 0 && m + 1 == self.models.len() {
            self.models.pop();
            self.extra -= 1;
        }
    }

    /// s18 act18: a standing car of `model` at `pos` (settled on the height map) that is never despawned -> list index.
    pub fn spawn_kept(&mut self, world: &World, model: usize, pos: Vec3, yaw: f32, paint: [f32; 3]) -> Option<usize> {
        let m = self.models.get(model)?;
        let mut c = Car::new(model, pos, yaw, 0.0, paint);
        c.keep = true;
        Self::settle(m, world, &mut c);
        self.list.push(c);
        Some(self.list.len() - 1)
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Two circles along the car (centre, radius) for car / car / player contacts.
    fn circles(&self, c: &Car) -> [(Vec3, f32); 2] {
        let m = &self.models[c.model];
        let r = m.half_width() + 0.05;
        let off = (m.half_len() - r).max(0.3);
        let f = fwd(c.yaw);
        [(c.pos + f * off, r), (c.pos - f * off, r)]
    }

    /// The nearest car whose body is within `reach` of `p` (to get in).
    pub fn near(&self, p: Vec3, reach: f32) -> Option<usize> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, c)| (c.pos.y - p.y).abs() < 2.0)
            .map(|(i, c)| (i, self.circles(c).iter().map(|(cc, r)| Vec3::new(cc.x - p.x, 0.0, cc.z - p.z).length() - r).fold(f32::MAX, f32::min)))
            .filter(|(_, d)| *d < reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    pub fn enter(&mut self, i: usize) {
        if let Some(c) = self.list.get_mut(i) {
            crate::watchdog::crumb(&alloc::format!("car: enter #{i} model {} at ({:.1},{:.1},{:.1}) traffic {}", c.model, c.pos.x, c.pos.y, c.pos.z, c.traffic.is_some())); // s16 crash16
            c.driven = true;
            c.wet = 0.0;
            c.good = [(c.pos, c.yaw); 2]; // s33 car33
            c.yaw0 = c.yaw;
            c.st = crate::drive35::State::NEW; // s35 drive35
            c.steer = 0.0;
            c.traffic = None; // s12 traf12: a hijacked traffic car is the player's now
        }
    }

    /// Get out: the parked car stays, returns where the player stands (driver side = left).
    pub fn exit(&mut self, i: usize, world: &World) -> Option<(Vec3, f32)> {
        let c = self.list.get_mut(i)?;
        crate::watchdog::crumb(&alloc::format!("car: exit #{i} at ({:.1},{:.1},{:.1}) speed {:.1}", c.pos.x, c.pos.y, c.pos.z, c.speed)); // s16 crash16
        c.driven = false;
        c.speed = 0.0;
        c.vel = Vec3::ZERO; // s14 hit14
        c.spin = 0.0;
        // s35 drive35: the body settles flat (it stayed in its braking dive for ever)
        c.pitch -= c.lean[0];
        c.roll -= c.lean[1];
        c.lean = [0.0; 2];
        c.st = crate::drive35::State::NEW;
        c.steer = 0.0;
        let m = &self.models[c.model];
        let side = -right(c.yaw);
        for k in [1.0f32, -1.0] {
            let p = c.pos + side * k * (m.half_width() + 0.7);
            // s33 car33: the fine map (in a tunnel / under a deck the 2 m map may know only the roof)
            let h = if CAR33_OLD { world.height_near(p.x, p.z, c.pos.y) } else { world.player_ground(p.x, p.z, c.pos.y) };
            if let Some(h) = h.filter(|h| (*h - c.pos.y).abs() < 1.0) {
                return Some((Vec3::new(p.x, h, p.z), c.yaw));
            }
        }
        Some((c.pos + Vec3::Y * 1.0, c.yaw))
    }

    /// s35 drive35: for the engine / tyre sounds of car `i`: rpm as a part of idle..highest, skid 0..1; for the camera: distance change (m).
    pub fn ride(&self, i: usize) -> Option<(f32, f32, f32)> {
        let c = self.list.get(i).filter(|c| !DRIVE35_OLD && c.driven)?;
        let h = &self.models.get(c.model)?.h35;
        let (lo, hi) = h.rpm_range();
        Some((((c.st.rpm - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0), c.st.skid, h.follow))
    }

    /// s35 drive35: chase camera of car `i` looking along `camera_yaw`: (may it stand further back, how much higher it must be). With a
    /// wall close behind, the camera is pulled in until it sat in the roof: then no extra distance, and up to look over the roof.
    pub fn cam_room(&self, i: usize, world: &World, camera_yaw: f32) -> (bool, f32) {
        let Some((c, m)) = self.list.get(i).and_then(|c| Some((c, self.models.get(c.model)?))) else { return (true, 0.0) };
        if CAM35_OFF.load(core::sync::atomic::Ordering::Relaxed) {
            return (true, 0.0);
        }
        let back = Vec3::new(camera_yaw.sin(), 0.0, camera_yaw.cos());
        let Some(k) = (1..=8).find(|&k| {
            let d = k as f32 * 0.75;
            world.camera_solid(c.pos + back * d + Vec3::Y * (1.45 + 0.34 * d))
        }) else { return (true, 0.0) };
        let room = (k - 1) as f32 * 0.75;
        let up = if room < m.half_len() + 1.4 { (m.bmax.y - m.bmin.y.min(0.0) + 1.1 - 1.45 - 0.34 * room).clamp(0.0, 2.2) } else { 0.0 };
        // a low ceiling: stay down
        (false, if up > 0.0 && (world.camera_solid(c.pos + Vec3::Y * (1.45 + up)) || world.camera_solid(c.pos + Vec3::Y * (1.85 + up))) { 0.0 } else { up })
    }

    pub fn car(&self, i: usize) -> Option<&Car> {
        self.list.get(i)
    }

    /// s36 play36: the cars within `r` m of `at` as boxes for the followers and the on-foot camera (not the player's own). Returns how many.
    pub fn blocks36(&self, at: Vec3, r: f32, out: &mut [crate::peds::Block]) -> usize {
        let mut n = 0;
        for c in &self.list {
            let (x, z) = (c.pos.x - at.x, c.pos.z - at.z);
            if c.driven || n == out.len() || x * x + z * z > r * r {
                continue;
            }
            let (m, f) = (&self.models[c.model], fwd(c.yaw));
            out[n] = crate::peds::Block { at: c.pos, f: (f.x, f.z), half: (m.half_len(), m.half_width()), moving: c.speed.abs() > 1.0 || c.vel.length_squared() > 1.0, top: c.pos.y + m.bmax.y - m.bmin.y.min(0.0) };
            n += 1;
        }
        n
    }

    /// Keep a walking player (radius 0.35) out of the cars.
    pub fn push_out(&self, p: Vec3) -> Vec3 {
        let mut p = p;
        for c in &self.list {
            if (c.pos.y - p.y).abs() > 1.6 {
                continue;
            }
            // s36 play36: a box. The two circles left a gap in the middle of a long car: the player walked into it and was stuck
            // between them (36000), and they stood out 0.4 m past the corners' sides
            const R: f32 = 0.35;
            let m = &self.models[c.model];
            let (hl, hw, f) = (m.half_len(), m.half_width(), fwd(c.yaw));
            let (dx, dz) = (p.x - c.pos.x, p.z - c.pos.z);
            let (a, s) = (dx * f.x + dz * f.z, dx * f.z - dz * f.x);
            if a.abs() >= hl + R || s.abs() >= hw + R {
                continue;
            }
            let (ca, cs) = (a.clamp(-hl, hl), s.clamp(-hw, hw));
            let (ea, es) = (a - ca, s - cs);
            let l2 = ea * ea + es * es;
            if l2 >= R * R {
                continue; // past a corner
            }
            let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
            let (na, ns) = if l2 > 1e-8 {
                let k = R / l2.sqrt();
                (ca + ea * k, cs + es * k)
            } else if hl - a.abs() < hw - s.abs() {
                (sign(a) * (hl + R), s)
            } else {
                (a, sign(s) * (hw + R))
            };
            p = Vec3::new(c.pos.x + f.x * na + f.z * ns, p.y, c.pos.z + f.z * na - f.x * ns);
        }
        p
    }

    /// Population: parked cars at the curb (peds.rs curb_spot on the sidewalk graph).
    pub fn update(&mut self, world: &World, player: Vec3, peds: Option<&crate::peds::Peds>, dt: f32) {
        self.list.retain(|c| c.driven || c.keep /* s18 act18 */ || c.pos.distance(player) < DESPAWN);
        self.shake = (self.shake - SHAKE_FADE * dt).max(0.0); // s14 hit14
        let t0 = unsafe { sceKernelGetSystemTimeWide() };
        self.slide_loose(world, dt);
        self.qa.us += unsafe { sceKernelGetSystemTimeWide() } - t0;
        self.spawn_cool -= dt;
        let parked = self.list.iter().filter(|c| !c.driven && c.traffic.is_none()).count();
        if parked < MAX_PARKED && self.spawn_cool <= 0.0 {
            self.spawn_cool = 0.5;
            let r = (self.rand(), self.rand(), self.rand());
            if let Some((pos, yaw)) = peds.and_then(|p| p.curb_spot(world, player, SPAWN_MIN, SPAWN_MAX, r)) {
                let model = (r.2 * 7919.0) as usize % self.base_models(); // s18 act18: not the activity models
                let paint = PAINT[(r.0 * 977.0) as usize % PAINT.len()];
                let c = Car::new(model, pos, yaw, 0.0, paint); // s14 hit14
                // not inside another car
                let clear = self.list.iter().all(|o| o.pos.distance(pos) > 6.0) && !self.on_lane(pos); // s12 traf12: not on a traffic lane
                if clear {
                    let mut c = c;
                    Self::settle(&self.models[model], world, &mut c);
                    self.list.push(c);
                }
            }
        }
    }

    /// Ground height and pitch / roll from the height map under the four corners.
    /// s24 ramp24 (P2, USER real PSP: "ended up on a big invisible collider and could drive up in the air"): a wheel
    /// whose ground is more than 1.2 m away counts as level with the car (so a wheel over a kerb drop / deck joint
    /// does not drag it down) - but with ALL four wheels over a drop (drove off a ramp side, a wall top, a roof, a
    /// deck edge) the car kept its height for ever = drove on an invisible plane and climbed anything within 1.2 m
    /// of it (python sim on the dist height map: 110 of 399 runs next to freeway decks floated >= 15 frames, 1 after).
    /// Now: after AIR_BRIDGE m with no wheel on ground (gaps in the deck layer up to ~8 m still bridged) it falls (AIR_FALL m per
    /// settle) to the highest ground below. STILWATER_RAMP24_OLD build = old.
    /// s33 car33: is the 2 m map in charge for a car here? (no fine tile, or the car's centre stands in something the
    /// fine map calls solid = teleported / pushed in: it must be able to drive out again)
    fn coarse_here(world: &World, p: Vec3) -> bool {
        CAR33_OLD || world.fine.as_ref().and_then(|f| f.pick(p.x, p.z, p.y, 0.8)).is_none_or(|h| h.is_none())
    }

    /// s33 car33: one 0.25-0.5 m step of a wheel path from `a` to `b` at ground height `feet`: Err = wall, Ok(None) =
    /// no ground known there (water / not streamed: no wall), Ok(Some(ground)).
    fn step(world: &World, coarse: bool, a: Vec3, b: Vec3, feet: f32) -> Result<Option<f32>, ()> {
        if !coarse {
            if let Some(h) = world.fine.as_ref().and_then(|f| f.pick(b.x, b.z, feet, CAR_STEP)) {
                return h.map(Some).ok_or(());
            }
        }
        if world.height_near(b.x, b.z, feet).is_none() {
            return Ok(None);
        }
        world.step_to((a.x, a.z), (b.x, b.z), feet, 0.7).map(Some).ok_or(())
    }

    /// s33 car33: how far (<= `dist`) the whole body can move along the unit vector `d`, and the first solid point.
    /// The centre line is walked from the car to the bumper carrying the ground height along (ramps, decks and
    /// tunnels keep their layer), the bumper's full width is tested over the way of this frame.
    fn sweep(m: &Model, world: &World, c: &Car, d: Vec3, dist: f32) -> (f32, Option<Vec3>) {
        let coarse = Self::coarse_here(world, c.pos);
        let perp = Vec3::new(-d.z, 0.0, d.x);
        let reach = Self::reach(m, c.yaw, d);
        let half = Self::reach(m, c.yaw, perp) - 0.15;
        let end = reach + dist;
        let (mut feet, mut s, mut a) = (c.pos.y, 0.0f32, c.pos);
        while s < end - 1e-3 {
            s = (s + if s < reach - 0.6 { 0.5 } else { 0.25 }).min(end);
            let b = c.pos + d * s;
            let mut hit = None;
            match Self::step(world, coarse, a, b, feet) {
                Err(()) => hit = Some(b),
                // a hole (deck joint) keeps the height, a slope is followed
                Ok(Some(h)) if h > feet - 0.6 => feet = h,
                _ => {}
            }
            if hit.is_none() && s >= reach - 0.3 {
                for k in [-0.45f32, 0.45, -0.9, 0.9] {
                    let o = perp * (k * half);
                    if Self::step(world, coarse, a + o, b + o, feet).is_err() {
                        hit = Some(b + o);
                        break;
                    }
                }
            }
            if hit.is_some() {
                return ((s - 0.25 - reach).clamp(0.0, dist), hit);
            }
            a = b;
        }
        (dist, None)
    }

    /// s33 car33: which way the solid at `hit` faces: 8 probes round it (free ones pull, solid ones push).
    fn hit_normal(world: &World, c: &Car, hit: Vec3, d: Vec3) -> Vec3 {
        const D8: [(f32, f32); 8] = [(1.0, 0.0), (0.707, 0.707), (0.0, 1.0), (-0.707, 0.707), (-1.0, 0.0), (-0.707, -0.707), (0.0, -1.0), (0.707, -0.707)];
        let coarse = Self::coarse_here(world, c.pos);
        let from = hit - d * 0.4;
        let mut n = Vec3::ZERO;
        for (x, z) in D8 {
            let o = Vec3::new(x, 0.0, z);
            n += if Self::step(world, coarse, from, hit + o * 0.6, c.pos.y).is_err() { -o } else { o };
        }
        let l = n.length();
        let n = if l > 0.5 { n / l } else { -d };
        if n.dot(d) > -0.1 { -d } else { n }
    }

    /// s33 car33: the body turned / was shoved into something: 8 points round it, pushed 0.1 m a frame away from the solid
    /// ones (the centre must stay free); solid in front AND behind: back to the last clear heading (else it is wedged).
    fn unstick(m: &Model, world: &World, c: &mut Car) {
        const P8: [(f32, f32); 8] = [(1.0, -1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0)];
        let (f, r) = (fwd(c.yaw), right(c.yaw));
        let coarse = Self::coarse_here(world, c.pos);
        let slope = (c.pitch - c.lean[0]).clamp(-0.6, 0.6).tan();
        let mut sum = Vec3::ZERO;
        let (mut n, mut front, mut back) = (0, false, false);
        for (x, y) in P8 {
            let al = x * m.half_len() * 0.92;
            let b = c.pos + f * al;
            if Self::step(world, coarse, b, b + r * (y * m.half_width() * 0.95), c.pos.y + slope * al).is_err() {
                n += 1;
                sum += f * x + r * y;
                front |= x > 0.0;
                back |= x < 0.0;
            }
        }
        if n == 0 {
            c.yaw0 = c.yaw;
            return;
        }
        let l = sum.length();
        if l > 0.3 {
            let p = c.pos - sum * (0.1 / l);
            if Self::step(world, coarse, c.pos, p, c.pos.y).is_ok() {
                c.pos = p;
            }
        }
        if front && back {
            c.yaw = c.yaw0;
        }
    }

    /// s33 car33: `settle` on the fine map. Each wheel looks for ground near the plane the car stood on last frame, so the
    /// car keeps its layer (deck / street below / tunnel); a wheel over a hole or in a wall keeps that plane. The ground
    /// (1/8 m steps in the map) is followed with KF = half a step a frame at 20 fps. All wheels in the air: as s24 ramp24.
    fn settle_fine(m: &Model, world: &World, c: &mut Car, dt: f32) {
        const AIR_BRIDGE: f32 = 4.0;
        const AIR_FALL: f32 = 0.6;
        // the centre under the ground (foot of a steep slope at speed): up on it, or the car stays wedged there for ever
        if let Some(g) = world.fine.as_ref().and_then(|fm| fm.pick(c.pos.x, c.pos.z, c.pos.y, 1.4)).flatten() {
            if g > c.pos.y + 0.3 {
                c.pos.y = g;
                c.pitch *= 0.5;
                c.roll *= 0.5;
            }
        }
        let (f, r) = (fwd(c.yaw), right(c.yaw));
        let (hl, hw) = (m.wheelbase * 0.5, m.half_width() * 0.8);
        let y0 = c.pos.y;
        let (tp, tr) = ((c.pitch - c.lean[0]).clamp(-0.8, 0.8).tan(), (c.roll - c.lean[1]).clamp(-0.8, 0.8).tan());
        let pts = [c.pos + f * hl, c.pos - f * hl, c.pos + r * hw, c.pos - r * hw];
        let plane = [y0 + tp * hl, y0 - tp * hl, y0 - tr * hw, y0 + tr * hw];
        let k = if dt > 0.0 { 1.0 - (-14.0 * dt).exp() } else { 1.0 };
        let moved = { let d = c.pos - c.air_p; (d.x * d.x + d.z * d.z).sqrt() };
        c.air_p = c.pos;
        let mut h = plane;
        let (mut on, mut below) = (0, f32::MIN);
        for i in 0..4 {
            let (p, y) = (pts[i], plane[i]);
            // (looked for from the car's own height too: nose down on a slope the plane points under the flat ground ahead)
            let from = y.max(y0);
            let g = match world.fine.as_ref().and_then(|fm| fm.smooth(p.x, p.z, from, 0.7)) {
                Some(g) => g,
                None => world.height_near(p.x, p.z, y),
            };
            let Some(g) = g else { continue };
            if g < y0 && g > below {
                below = g;
            }
            if g > y - 1.2 && g < from + 1.2 {
                h[i] = y + (g - y) * k;
                on += 1;
            }
        }
        if on == 0 {
            c.air = (c.air + moved.clamp(0.02, 5.0)).min(100.0);
            if c.air > AIR_BRIDGE && below > f32::MIN {
                c.pos.y = below.max(y0 - AIR_FALL);
                c.pitch = 0.0;
                c.roll = 0.0;
                return;
            }
        } else {
            c.air = 0.0;
        }
        c.pos.y = (h[0] + h[1] + h[2] + h[3]) * 0.25;
        c.pitch = (h[0] - h[1]).atan2(hl * 2.0);
        c.roll = (h[3] - h[2]).atan2(hw * 2.0);
    }

    fn settle(m: &Model, world: &World, c: &mut Car) {
        Self::settle_dt(m, world, c, 0.0);
    }

    fn settle_dt(m: &Model, world: &World, c: &mut Car, dt: f32) {
        if !Self::coarse_here(world, c.pos) {
            return Self::settle_fine(m, world, c, dt); // s33 car33
        }
        const AIR_BRIDGE: f32 = 8.0;
        const AIR_FALL: f32 = 0.6;
        let (f, r) = (fwd(c.yaw), right(c.yaw));
        let (hl, hw) = (m.wheelbase * 0.5, m.half_width() * 0.8);
        let y0 = c.pos.y;
        let pts = [c.pos + f * hl, c.pos - f * hl, c.pos + r * hw, c.pos - r * hw];
        let raw = pts.map(|p| world.height_near(p.x, p.z, y0));
        let moved = { let d = c.pos - c.air_p; (d.x * d.x + d.z * d.z).sqrt() };
        c.air_p = c.pos;
        if !RAMP24_OLD && raw.iter().all(|h| h.is_none_or(|h| (h - y0).abs() >= 1.2)) {
            c.air = (c.air + moved.clamp(0.02, 5.0)).min(100.0);
            let below = raw.iter().flatten().copied().filter(|h| *h < y0).fold(f32::MIN, f32::max);
            if c.air > AIR_BRIDGE && below > f32::MIN {
                c.pos.y = below.max(y0 - AIR_FALL);
                c.pitch = 0.0;
                c.roll = 0.0;
                return;
            }
        } else {
            c.air = 0.0;
        }
        let h = |k: usize| raw[k].filter(|h| (h - y0).abs() < 1.2).unwrap_or(y0);
        let (front, back) = (h(0), h(1));
        let (rs, ls) = (h(2), h(3));
        c.pos.y = (front + back + rs + ls) * 0.25;
        c.pitch = (front - back).atan2(hl * 2.0);
        c.roll = (ls - rs).atan2(hw * 2.0);
    }

    /// s9: a wall between the car centre and `b` (a step > 0.7 m up; World::step_to raw 2 m steps)
    fn wall(world: &World, from: Vec3, b: Vec3) -> bool {
        world.height_near(b.x, b.z, from.y).is_some() && world.step_to((from.x, from.z), (b.x, b.z), from.y, 0.7).is_none()
    }

    /// s14 hit14: the car body's reach (centre to the bumper / side) in direction `dir`.
    fn reach(m: &Model, yaw: f32, dir: Vec3) -> f32 {
        dir.dot(fwd(yaw)).abs() * m.half_len() + dir.dot(right(yaw)).abs() * m.half_width() + 0.15
    }

    fn mass(m: &Model) -> f32 {
        m.mass.clamp(600.0, 4000.0)
    }

    /// moment of inertia about the vertical (a box 2hl x 2hw)
    fn inertia(m: &Model) -> f32 {
        Self::mass(m) * (m.half_len() * m.half_len() + m.half_width() * m.half_width()) / 3.0
    }

    fn event(&mut self, kind: u8, strength: f32, at: Vec3) {
        // s16 crash16: breadcrumb for the real-PSP log (a crash right after names the hit)
        {
            static LAST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
            let now = unsafe { sceKernelGetSystemTimeLow() };
            if kind == 0 || kind == 3 || now.wrapping_sub(LAST.load(core::sync::atomic::Ordering::Relaxed)) > 500_000 {
                LAST.store(now, core::sync::atomic::Ordering::Relaxed);
                crate::watchdog::crumb(&alloc::format!("car hit: {} {:.1} m/s at ({:.1},{:.1},{:.1})", ["ped", "car", "wall", "run-over"][kind.min(3) as usize], strength, at.x, at.y, at.z));
            }
        }
        self.qa_hits += 1; // s16 crash16
        if self.impact.is_none_or(|e| strength > e.1) {
            self.impact = Some((kind, strength, at));
        }
        self.shake = self.shake.max((strength * SHAKE_PER).min(1.0));
    }

    /// s14 hit14: the strongest impact since the last call: (0 ped hit / 1 car / 2 wall / 3 ped run
    /// over, strength 0..1 (closing speed / 20 m/s), where). Sounds (console / radio14) poll this once a frame.
    pub fn take_impact(&mut self) -> Option<(u8, f32, Vec3)> {
        self.qa.us = 0; // once a frame, after the QA log
        self.impact.take().map(|(k, s, at)| (k, (s / 20.0).min(1.0), at))
    }

    /// s14 hit14: knocked / shoved cars (not driven, not traffic) slide and spin to a stop.
    fn slide_loose(&mut self, world: &World, dt: f32) {
        let dt = dt.min(0.1);
        for k in 0..self.list.len() {
            let mut c = self.list[k];
            if c.driven || c.chase != 0 /* s18 miss18 */ || c.traffic.is_some() || (c.vel.length_squared() < 1e-4 && c.spin == 0.0) {
                continue;
            }
            let m = &self.models[c.model];
            c.yaw += c.spin * dt;
            c.spin *= (-SPIN_DAMP * 1.5 * dt).exp();
            if c.spin.abs() < 0.03 {
                c.spin = 0.0;
            }
            let s = c.vel.length();
            let ns = (s - LOOSE_FRICTION * dt).max(0.0);
            c.vel = if ns > 0.05 { c.vel * (ns / s) } else { Vec3::ZERO };
            let step = c.vel * dt;
            if s > 0.05 {
                let dir = c.vel / s;
                let b = c.pos + dir * Self::reach(m, c.yaw, dir) + step;
                let mut stop = if CAR33_OLD { Self::wall(world, c.pos, b) } else { Self::sweep(m, world, &c, dir, s * dt).1.is_some() }; // s33 car33
                // no chain reactions: a loose car stops at the next car
                if !stop {
                    let mine = self.circles(&Car { pos: c.pos + step, ..c });
                    stop = self.list.iter().enumerate().any(|(j, o)| j != k && o.pos.distance(c.pos) < 10.0 && self.circles(o).iter().any(|(oc, or)| mine.iter().any(|(mc, mr)| Vec3::new(oc.x - mc.x, 0.0, oc.z - mc.z).length() < or + mr)));
                }
                if stop {
                    c.vel = c.vel * -0.2;
                } else {
                    c.pos += step;
                }
            }
            Self::settle(m, world, &mut c);
            if !Self::sane(&c) {
                crash_note("slide_loose", k, &c); // s16 crash16
                let mut old = self.list[k];
                old.vel = Vec3::ZERO;
                old.spin = 0.0;
                c = old;
            }
            self.list[k] = c;
        }
    }

    /// s16 crash16: every float of the car's state is finite.
    fn sane(c: &Car) -> bool {
        c.pos.is_finite() && c.vel.is_finite() && c.yaw.is_finite() && c.speed.is_finite() && c.spin.is_finite() && c.pitch.is_finite() && c.roll.is_finite() && c.steer.is_finite() && c.lean[0].is_finite() && c.lean[1].is_finite() && c.st.finite()
    }

    /// s14 hit14: traffic and loose cars against the peds (the player's car does it in `drive`).
    pub fn hit_peds(&mut self, peds: Option<&mut crate::peds::Peds>) {
        let t0 = unsafe { sceKernelGetSystemTimeWide() };
        self.hit_peds_inner(peds);
        self.qa.us += unsafe { sceKernelGetSystemTimeWide() } - t0;
    }

    fn hit_peds_inner(&mut self, peds: Option<&mut crate::peds::Peds>) {
        let Some(pd) = peds else { return };
        for k in 0..self.list.len() {
            let c = self.list[k];
            if c.driven {
                continue;
            }
            let v = c.velocity();
            if v.length() < crate::peds::HIT_MIN {
                continue;
            }
            let m = &self.models[c.model];
            if let Some((kind, s, at)) = pd.car_hit(c.pos, fwd(c.yaw), m.half_len(), m.half_width(), m.bmax.y - m.bmin.y, v) {
                if kind == 0 && c.traffic.is_some() {
                    self.list[k].speed *= 0.5; // the driver stamps on the brake
                }
                self.event(kind, s, at);
            }
        }
    }

    /// s33 car33 (USER: 'the car falls instantly through the bridge ... causes you to drive in water'):
    /// (1) no ground under any wheel (gap in the map, tile not there) but a retail traffic lane runs here at the car's
    ///     height: the lane IS the road (surface = lane - 1 m), the car stays on it instead of dropping into the bay.
    /// (2) under the water surface of the retail sea (sea_at) and on no road (the highway tunnels are as deep as the sea floor: the lanes tell them
    ///     apart): the engine is dead, after WET_S s the car is back at its last good place, standing. The desktop build has
    ///     no rule for cars in water, retail's is not known here: GUESSED.
    fn safety_net(&mut self, world: &World, c: &mut Car, y_was: f32, dt: f32) {
        const WET_S: f32 = 1.5;
        // a real drop of a few metres (kerb, dip, off a ramp) stays a drop: only a hole down to the sea / nothing at all counts
        let hole = c.air > 0.0
            && world
                .fine
                .as_ref()
                .and_then(|f| f.pick(c.pos.x, c.pos.z, y_was, 0.7))
                .unwrap_or_else(|| world.height_near(c.pos.x, c.pos.z, y_was))
                .is_none_or(|g| g < y_was - 4.0);
        if hole {
            if let Some(y) = self.roads.as_mut().and_then(|r| r.surface(Vec3::new(c.pos.x, y_was, c.pos.z), 3.5, 1.5, c.air < 1.0)) {
                c.pos.y = y_was + (y - y_was).clamp(-0.15, 0.15);
                c.air = 0.0;
                c.pitch = 0.0;
                c.roll = 0.0;
                self.net.0 += 1;
            }
        }
        let under = c.pos.y < world.water_y - 0.9 && sea_at(c.pos);
        if under {
            // near list first; just before it counts, the whole network once
            let road = self.roads.as_mut().is_some_and(|r| r.surface(c.pos, 14.0, 3.0, c.wet > WET_S - 0.3).is_some());
            c.wet = if road { 0.0 } else { c.wet + dt };
            if !road {
                let k = (-3.0 * dt).exp();
                c.speed *= k;
                c.vel *= k;
                c.spin *= k;
            }
            if c.wet > WET_S {
                let (p, yaw) = c.good[0];
                crate::watchdog::crumb(&alloc::format!("car33: car in the water at ({:.0},{:.1},{:.0}) -> back to ({:.0},{:.1},{:.0})", c.pos.x, c.pos.y, c.pos.z, p.x, p.y, p.z));
                *c = Car { pos: p, yaw, speed: 0.0, steer: 0.0, pitch: 0.0, roll: 0.0, vel: Vec3::ZERO, spin: 0.0, lean: [0.0; 2], air: 0.0, air_p: p, wet: 0.0, good: [(p, yaw); 2], yaw0: yaw, st: crate::drive35::State::NEW /* s35 drive35 */, ..*c };
                self.net.1 += 1;
            }
        } else {
            c.wet = 0.0;
        }
        // remember dry ground (a mission / QA teleport starts over)
        let d = c.pos.distance(c.good[1].0);
        if c.air == 0.0 && c.wet == 0.0 && c.pos.y > world.water_y + 0.5 {
            if d > 60.0 {
                c.good = [(c.pos, c.yaw); 2];
            } else if d > 12.0 {
                c.good = [c.good[1], (c.pos, c.yaw)];
            }
        }
    }

    /// One driving step for car `i`: steer -1..1 (+ = right), throttle / brake 0..1.
    /// s14 hit14: + sideways slide / spin from hits, wall bounce (reflect off the wall normal from
    /// two probes), car vs car impulses (masses from vehicles.xtbl, both cars react), peds thrown
    /// (peds.rs car_hit), body lean under accel / brake / cornering.
    pub fn drive(&mut self, i: usize, world: &World, steer_in: f32, throttle: f32, brake: f32, handbrake: bool, dt: f32, peds: Option<&mut crate::peds::Peds>) {
        let t0 = unsafe { sceKernelGetSystemTimeWide() };
        self.drive_inner(i, world, steer_in, throttle, brake, handbrake, dt, peds);
        let us = unsafe { sceKernelGetSystemTimeWide() } - t0;
        self.qa.us += us;
        self.qa.last = us; // s35 drive35
    }

    #[allow(clippy::too_many_arguments)]
    fn drive_inner(&mut self, i: usize, world: &World, steer_in: f32, throttle: f32, brake: f32, handbrake: bool, dt: f32, mut peds: Option<&mut crate::peds::Peds>) {
        let Some(mut c) = self.list.get(i).copied() else { return };
        let dt = dt.min(0.1);
        let m = &self.models[c.model];
        let top = m.max_speed;
        let mass = Self::mass(m);
        let heavy = (1400.0 / mass).sqrt();
        let accel = ACCEL * heavy.clamp(0.75, 1.3);
        let v0 = c.speed;
        let (throttle, brake) = if c.wet > 0.0 { (0.0, 0.0) } else { (throttle, brake) }; // s33 car33
        let new35 = !DRIVE35_OLD && c.driven; // s35 drive35
        let yaw_rate;
        let mut moved = Vec3::ZERO;
        if new35 {
            let (f0, l0) = (fwd(c.yaw), -right(c.yaw));
            let mut mo = crate::drive35::Motion { u: c.speed + c.vel.dot(f0), v: c.vel.dot(l0), r: c.spin, steer: c.steer };
            let inp = crate::drive35::Input { steer: steer_in, gas: throttle, brake, handbrake, slope: c.pitch - c.lean[0], ground: c.air < 4.0 };
            let d = m.h35.frame(&mut mo, &mut c.st, &inp, dt);
            c.yaw += d.yaw + c.st.push * dt;
            c.st.push *= (-SPIN_DAMP * dt).exp();
            if c.st.push.abs() < 1e-3 {
                c.st.push = 0.0;
            }
            c.speed = mo.u;
            c.vel = -right(c.yaw) * mo.v;
            c.spin = mo.r;
            c.steer = mo.steer;
            moved = f0 * d.fwd + l0 * d.left;
            yaw_rate = 0.0;
        } else {
        // throttle / brake / reverse
        if throttle > 0.0 {
            if c.speed < -0.5 {
                c.speed += BRAKE * heavy.clamp(0.85, 1.15) * dt; // braking out of reverse
            } else {
                // s35 drive35: the scripted cars stop at their retail top speed too (they crept 6-15 m/s past it)
                c.speed += accel * throttle * dt * (1.0 - (c.speed / top).clamp(0.0, 1.0)).max(if DRIVE35_OLD { 0.05 } else if c.speed < top { 0.05 } else { 0.0 });
            }
        }
        if brake > 0.0 {
            if c.speed > 0.5 {
                c.speed -= BRAKE * heavy.clamp(0.85, 1.15) * brake * dt;
            } else {
                c.speed = (c.speed - REVERSE * brake * dt).max(-top * REVERSE_TOP);
            }
        }
        if throttle == 0.0 && brake == 0.0 {
            c.speed -= c.speed.signum() * (COAST + c.speed.abs() * DRAG) * dt;
            if c.speed.abs() < 0.2 {
                c.speed = 0.0;
            }
        }
        if handbrake {
            c.speed -= c.speed.signum() * HANDBRAKE * dt;
        }
        // steering: less lock at speed, smooth
        let lock = m.steer * (1.0 - 0.55 * (c.speed.abs() / top).min(1.0)) * if handbrake { 1.35 } else { 1.0 };
        let want = steer_in.clamp(-1.0, 1.0) * lock;
        c.steer += (want - c.steer) * (1.0 - (-dt * 8.0).exp());
        // bicycle model: yaw rate = v / wheelbase * tan(steer); + yaw = left, so right steer turns -
        yaw_rate = -c.speed / m.wheelbase * c.steer.tan();
        c.yaw += (yaw_rate + c.spin) * dt;
        // s14 hit14: hit spin fades, tyres kill the sideways slide
        c.spin *= (-SPIN_DAMP * dt).exp();
        if c.spin.abs() < 1e-3 {
            c.spin = 0.0; // s16 crash16: no decay into denormals
        }
        let grip = if handbrake { GRIP_HB } else { GRIP };
        let sl = c.vel.length();
        c.vel = if sl > 1e-3 { c.vel * ((sl - grip * dt).max(0.0) / sl) } else { Vec3::ZERO };
        } // s35 drive35
        let (hl, hw) = (m.half_len(), m.half_width());
        let mut f = fwd(c.yaw);
        let mut v = f * c.speed + c.vel;
        let mut why = 0u8;
        let mut bump_h = -99.0f32; // s16 crash16: was f32::NAN
        let mut events: [Option<(u8, f32, Vec3)>; 3] = [None; 3];
        // walls ahead (in the direction of motion) bounce: reflect off the wall's normal
        // s35 drive35: the way of this frame (`v` = the speed at its end)
        let mut go_v = if new35 { moved / dt.max(1e-3) } else { v };
        // a turning car drifts a few cm sideways a frame; swept along that slant the body counted as up to 60 % wider and got wedged in
        // gaps it fits through: such a drift is swept along the car and added after (unstick keeps the sides out of things)
        let mut drift = Vec3::ZERO;
        if new35 {
            let al = moved.dot(f);
            let side = moved - f * al;
            if side.length_squared() < 0.2 * 0.2 && al * al > side.length_squared() * 2.0 {
                drift = side / al.abs().max(1e-4);
                go_v = f * (al / dt.max(1e-3));
            }
        }
        if go_v.length_squared() > 1e-4 {
            let dir = go_v / go_v.length();
            if !CAR33_OLD {
                // s33 car33: swept full-width bumper on the fine map; slides on along the wall with the rest of the frame
                let speed = go_v.length();
                // the height goes along the slope with the car (the ground filter alone lags on steep ramps at a low frame rate)
                let slope = (c.pitch - c.lean[0]).clamp(-0.8, 0.8).tan();
                let (go, hit) = Self::sweep(m, world, &c, dir, speed * dt);
                c.pos += dir * go + drift * go;
                c.pos.y += slope * dir.dot(f) * go;
                bump_h = 0.0;
                if let Some(at) = hit {
                    why = 1;
                    let n = Self::hit_normal(world, &c, at, dir);
                    let vn = v.dot(n);
                    if vn < 0.0 {
                        let vt = v - n * vn;
                        // glancing contacts keep their speed, square ones lose WALL_FRICTION
                        v = vt * (1.0 - (1.0 - WALL_FRICTION) * (-vn / speed * 2.0).min(1.0)) - n * (vn * WALL_E);
                        let turn = (at - c.pos).cross(n).y * -vn * WALL_SPIN * 3.0 / (hl * hl + hw * hw) * (speed / 8.0).min(1.0);
                        if new35 {
                            // s35 drive35: real tyres: at speed a glancing wall turned the car 30-60 deg off it (x 0.35). Slow: the tyres would
                            // eat the push at once and the car stayed wedged between things: it turns the body directly, as in the old model
                            let fast = ((speed - 4.0) * 0.25).clamp(0.0, 1.0);
                            c.spin += turn * 0.35 * fast;
                            c.st.push = (c.st.push + turn * (1.0 - fast)).clamp(-SPIN_MAX, SPIN_MAX);
                        } else {
                            c.spin += turn;
                        }
                        c.st.hit = c.st.hit.max(crate::drive35::hit_time(-vn) * 0.3); // s35 drive35
                        if -vn > 1.0 {
                            events[0] = Some((2, -vn, at));
                        }
                        let lt = vt.length();
                        if lt > 0.05 {
                            let (g2, _) = Self::sweep(m, world, &c, vt / lt, lt * (dt - go / speed).max(0.0));
                            c.pos += vt * (g2 / lt);
                            c.pos.y += slope * vt.dot(f) / lt * g2;
                        }
                    }
                }
                Self::unstick(m, world, &mut c);
            } else {
                let reach = Self::reach(m, c.yaw, dir);
                let bumper = c.pos + dir * reach + v * dt;
                bump_h = world.height_near(bumper.x, bumper.z, c.pos.y).map_or(-99.0, |h| h - c.pos.y); // s16 crash16: was unwrap_or(f32::NAN) - y (signaling NaN on the PSP)
                if Self::wall(world, c.pos, bumper) {
                    why = 1;
                    // which way the wall faces: probe both sides of the bumper
                    let perp = Vec3::new(-dir.z, 0.0, dir.x);
                    let k = hw.min(hl) * 0.9;
                    let (bl, br) = (Self::wall(world, c.pos, bumper + perp * k), Self::wall(world, c.pos, bumper - perp * k));
                    let n = if bl && !br {
                        (-dir - perp).normalize()
                    } else if br && !bl {
                        (-dir + perp).normalize()
                    } else {
                        -dir
                    };
                    let vn = v.dot(n);
                    if vn < 0.0 {
                        let vt = v - n * vn;
                        v = vt * WALL_FRICTION - n * (vn * WALL_E);
                        // torque of the push at the bumper: glancing hits turn the car along the wall
                        let arm = dir * reach;
                        c.spin += arm.cross(n).y * -vn * WALL_SPIN * 3.0 / (hl * hl + hw * hw);
                        events[0] = Some((2, -vn, bumper));
                    }
                    // move only if the bounced direction is free
                    let d2 = v.normalize_or_zero();
                    let b2 = c.pos + d2 * Self::reach(m, c.yaw, d2) + v * dt;
                    if v.length() > 0.05 && !Self::wall(world, c.pos, b2) {
                        c.pos += v * dt;
                    }
                } else {
                    c.pos += v * dt;
                }
            }
        }
        // other cars: impulse along the contact normal (both react), spin from the contact offset
        let (ma, ia) = (mass, Self::inertia(m));
        for k in 0..self.list.len() {
            if k == i {
                continue;
            }
            let mut o = self.list[k];
            if (o.pos.y - c.pos.y).abs() > 2.0 || Vec3::new(o.pos.x - c.pos.x, 0.0, o.pos.z - c.pos.z).length() > 12.0 {
                continue;
            }
            let mine = self.circles(&c);
            let mut deep: Option<(f32, Vec3, Vec3)> = None;
            for (oc, or) in self.circles(&o) {
                for (mc, mr) in mine {
                    let d = Vec3::new(mc.x - oc.x, 0.0, mc.z - oc.z);
                    let pen = or + mr - d.length();
                    if pen > 0.0 && deep.is_none_or(|b| pen > b.0) {
                        let n = nz(d, -f); // s16 crash16
                        deep = Some((pen, n, mc - n * mr));
                    }
                }
            }
            let Some((pen, n, cp)) = deep else { continue };
            why = 2;
            let om = &self.models[o.model];
            let (mb, ib) = (Self::mass(om), Self::inertia(om));
            let vb = o.velocity();
            let vrel = (v - vb).dot(n);
            let mut moves_other = o.traffic.is_none();
            if vrel < 0.0 {
                let j = -(1.0 + CAR_E) * vrel / (1.0 / ma + 1.0 / mb);
                let (ra, rb) = (cp - c.pos, cp - o.pos);
                v += n * (j / ma);
                c.st.hit = c.st.hit.max(crate::drive35::hit_time(j / ma)); // s35 drive35
                c.spin += ra.cross(n * j).y / ia * CAR_SPIN;
                if o.traffic.is_none() || j / mb > CAR_WRECK_DV {
                    // the other car is knocked loose (a traffic car stops being traffic)
                    o.vel = Vec3::new(vb.x, 0.0, vb.z) - n * (j / mb);
                    o.speed = 0.0;
                    o.spin = (o.spin - rb.cross(n * j).y / ib * CAR_SPIN).clamp(-SPIN_MAX, SPIN_MAX);
                    o.traffic = None;
                    moves_other = true;
                }
                events[1] = Some((1, -vrel, cp));
            }
            // separate (by mass; all on me if the other car stays on its lane)
            let share = if moves_other { mb / (ma + mb) } else { 1.0 };
            c.pos += n * (pen * share);
            o.pos -= n * (pen * (1.0 - share));
            self.list[k] = o;
        }
        c.spin = c.spin.clamp(-SPIN_MAX, SPIN_MAX);
        f = fwd(c.yaw);
        c.speed = v.dot(f);
        c.vel = Vec3::new(v.x - f.x * c.speed, 0.0, v.z - f.z * c.speed);
        self.last_block = (why, bump_h);
        let y_was = c.pos.y;
        Self::settle_dt(m, world, &mut c, dt); // s33 car33: + dt
        if !CAR33_OLD {
            self.safety_net(world, &mut c, y_was, dt); // s33 car33
        }
        let m = &self.models[c.model];
        // body lean: nose up under throttle, dives under braking, rolls out of turns
        let along = ((c.speed - v0) / dt.max(1e-3) * LEAN_PITCH).clamp(-LEAN_MAX, LEAN_MAX);
        let side = (c.speed * yaw_rate * LEAN_ROLL).clamp(-LEAN_MAX, LEAN_MAX);
        let k = (dt * 6.0).min(1.0);
        c.lean[0] += (along - c.lean[0]) * k;
        c.lean[1] += (side - c.lean[1]) * k;
        for l in &mut c.lean {
            if l.abs() < 1e-5 {
                *l = 0.0; // s16 crash16: no decay into denormals
            }
        }
        if new35 {
            c.lean = c.st.lean; // s35 drive35: sprung body
        }
        c.pitch += c.lean[0];
        c.roll += c.lean[1];
        // peds: thrown / dragged / run over (peds.rs car_hit); the car loses a little speed
        if let Some(pd) = peds.as_deref_mut() {
            if let Some((kind, s, at)) = pd.car_hit(c.pos, f, hl, hw, m.bmax.y - m.bmin.y, c.velocity()) {
                if kind == 0 {
                    let loss = s * PED_MASS / mass * PED_PUSH;
                    c.speed = if c.speed > 0.0 { (c.speed - loss).max(0.0) } else { (c.speed + loss).min(0.0) };
                } else {
                    c.pitch += 0.06; // a body under the wheels
                }
                events[2] = Some((kind, s, at));
            }
        }
        if !Self::sane(&c) {
            crash_note("drive", i, &c);
            let mut old = self.list[i];
            old.speed = 0.0;
            old.vel = Vec3::ZERO;
            old.spin = 0.0;
            old.lean = [0.0; 2];
            old.st = crate::drive35::State::NEW; // s35 drive35
            old.steer = 0.0;
            c = if Self::sane(&old) { old } else { Car { pos: Vec3::new(c.pos.x.clamp(-1e4, 1e4), c.pos.y.clamp(-1e3, 1e3), c.pos.z.clamp(-1e4, 1e4)), ..old } };
            if !Self::sane(&c) {
                c.pos = Vec3::ZERO;
                c.yaw = 0.0;
                c.pitch = 0.0;
                c.roll = 0.0;
                c.steer = 0.0;
            }
        }
        self.list[i] = c;
        for (kind, s, at) in events.into_iter().flatten() {
            self.event(kind, s, at);
        }
    }

    /// s16 crash16 QA (STILWATER_QA_DRIVE): autopilot for long drives through the street: aims at
    /// the nearest ped ahead (to hit it), else wanders (slow sine steer), backs off walls.
    /// Returns (steer -1..1, gas, brake, log line every 30 frames).
    pub fn qa_drive(&mut self, frame: u32, i: usize, peds: Option<&crate::peds::Peds>) -> (f32, f32, f32, Option<String>) {
        let Some(c) = self.list.get(i).copied() else { return (0.0, 0.0, 0.0, None) };
        let f = fwd(c.yaw);
        let st = &mut self.qa_drive;
        if c.speed.abs() < 1.0 {
            st.0 += 1; // s35 drive35: any standing frame (a car leaning on a pole touches it only every 2nd frame: it never backed off)
        } else if st.1 == 0 && c.speed > 3.0 {
            st.0 = 0;
        }
        if st.0 > 20 {
            st.0 = 0;
            st.1 = 45; // back off for 45 frames
        }
        let target = peds.and_then(|p| p.qa_target(c.pos, f, 35.0));
        let (steer, gas, brake, what) = if st.1 > 0 {
            st.1 -= 1;
            (if (frame / 300) % 2 == 0 { 1.0 } else { -1.0 }, 0.0, 1.0, "reverse")
        } else {
            let to = match target {
                Some(t) => Vec3::new(t.x - c.pos.x, 0.0, t.z - c.pos.z),
                None => {
                    let a = c.yaw + 0.6 * ((frame as f32) * 0.013).sin();
                    fwd(a) * 30.0
                }
            };
            let side = to.dot(right(c.yaw)) / to.length().max(0.1);
            let fast = c.speed > if target.is_some() { 16.0 } else { 13.0 };
            ((side * 3.0).clamp(-1.0, 1.0), if fast { 0.0 } else { 1.0 }, 0.0, if target.is_some() { "ped" } else { "wander" })
        };
        let line = (frame % 30 == 0).then(|| alloc::format!("drive QA f{frame}: car #{i} pos ({:.1},{:.1},{:.1}) speed {:.1} {what} target {:?} block {:?} hits so far {}", c.pos.x, c.pos.y, c.pos.z, c.speed, target, self.last_block, self.qa_hits));
        (steer, gas, brake, line)
    }

    /// s14 hit14 QA (STILWATER_QA_HIT, console frames 100..QA_HIT_END): the player's car is put on a
    /// street (the nearest traffic car's lane, hijacked at 100) and driven straight at a fixed speed
    /// into: 0 a ped at 5 m/s, 1 a ped at 12, 2 a ped at 20, 3 a parked car side-on at 12, 4 a wall
    /// (turned 50 deg off the street) at 12, 5 a ped walking across at 12. Returns log lines.
    pub fn qa_hit(&mut self, frame: u32, world: &World, mut peds: Option<&mut crate::peds::Peds>, driving: &mut Option<usize>, debug_cam: &mut Option<(Vec3, Vec3)>, perf: (i64, i64)) -> Option<String> {
        const TESTS: [(f32, u8); 6] = [(5.0, 0), (12.0, 0), (20.0, 0), (12.0, 1), (12.0, 2), (12.0, 3)];
        self.qa_hold = true;
        if frame == 100 {
            let p = self.list.iter().position(|c| c.traffic.is_some()).or_else(|| self.list.iter().position(|c| !c.driven));
            let Some(ci) = p else { return Some(String::from("hit QA: no car to drive")) };
            self.enter(ci);
            *driving = Some(ci);
            let c = self.list[ci];
            self.qa.base = Some((c.pos, c.yaw));
            return Some(alloc::format!("hit QA: driving car {ci} {} mass {} at {:?} yaw {:.2}", self.models[c.model].name, self.models[c.model].mass, c.pos, c.yaw));
        }
        let (Some(ci), Some((base, byaw))) = (*driving, self.qa.base) else { return None };
        let rel = frame.checked_sub(120)?;
        let (test, t) = ((rel / 160) as usize, rel % 160);
        let &(speed, what) = TESTS.get(test)?;
        let m = &self.models[self.list[ci].model];
        let hl = m.half_len();
        let yaw = if what == 2 { byaw + 0.5 } else { byaw };
        let f = fwd(byaw);
        let mid = base + f * (hl + 8.0);
        let rt = right(byaw);
        let mut out = None;
        if t == 0 {
            // reset: the car back at the start, no debris, the target in place
            self.list.retain(|c| c.driven || c.pos.distance(base) > 40.0);
            *driving = self.list.iter().position(|c| c.driven);
            let Some(ci) = *driving else { return None };
            let mut c = self.list[ci];
            c.pos = base;
            c.yaw = yaw;
            c.speed = 0.0;
            c.vel = Vec3::ZERO;
            c.spin = 0.0;
            Self::settle(&self.models[c.model], world, &mut c);
            self.list[ci] = c;
            self.qa.hit = None;
            self.qa.target = speed;
            self.qa.other = None;
            // a camera beside the street, inside its clear width (not in a building), higher when narrow
            let y0 = base.y;
            let clear = |dir: Vec3| (1..=24).take_while(|k| world.height_near(mid.x + dir.x * *k as f32 * 0.5, mid.z + dir.z * *k as f32 * 0.5, y0).is_some_and(|h| (h - y0).abs() < 0.6)).count() as f32 * 0.5;
            let (cr, cl) = (clear(rt), clear(-rt));
            let (side, room) = if cr >= cl { (rt, cr) } else { (-rt, cl) };
            let far = if speed > 15.0 { 4.0 } else { 2.0 };
            let eye = mid + side * (room * 0.8).max(1.0) - f * (6.0 + far) + Vec3::Y * if room < 5.0 { 7.0 } else { 4.0 };
            self.qa.cam = Some((eye, mid + f * far + Vec3::Y * 0.6));
            if let Some(pd) = peds.as_deref_mut() {
                pd.qa_clear_hits();
                if what == 0 && pd.looks() > 0 {
                    pd.qa_place(world, mid, byaw + core::f32::consts::PI, test);
                }
                if what == 3 && pd.looks() > 0 {
                    pd.qa_place(world, mid + rt * 2.5, byaw + core::f32::consts::FRAC_PI_2, test);
                }
            }
            if what == 1 {
                let at = mid + f * 1.0;
                let mut o = Car::new((self.list[ci].model + 1) % self.models.len(), at, byaw + core::f32::consts::FRAC_PI_2, 0.0, PAINT[1]);
                o.pos.y = world.height_near(at.x, at.z, base.y).unwrap_or(base.y);
                Self::settle(&self.models[o.model], world, &mut o);
                self.qa.other = Some(o.pos);
                self.list.push(o);
            }
            out = Some(alloc::format!("hit QA t{test} f{frame}: START {} m/s into {}", speed, ["a ped", "a parked car side-on", "a wall (29 deg)", "a ped walking across"][what as usize]));
        }
        let ci = (*driving)?;
        let mut c = self.list[ci];
        // a side view of the impact zone (the wall run: behind the car)
        *debug_cam = if what == 2 { Some((c.pos - fwd(c.yaw) * 9.0 + Vec3::Y * 4.0, c.pos + fwd(c.yaw) * 4.0)) } else { self.qa.cam };
        if what == 3 && t == 30 {
            if let Some(pd) = peds.as_deref_mut() {
                pd.qa_run_last();
            }
        }
        if t < 30 {
            c.speed = 0.0;
            self.list[ci] = c;
        } else {
            if self.qa.hit.is_none() {
                if self.impact.is_some() {
                    self.qa.hit = Some(frame);
                } else {
                    c.speed = speed; // cruise control until the impact
                    c.vel = Vec3::ZERO;
                    self.list[ci] = c;
                }
            }
            if t < 150 {
                let other = self.list.iter().enumerate().filter(|(k, o)| *k != ci && o.pos.distance(mid) < 25.0).map(|(_, o)| (o.pos, o.vel, (o.yaw * 100.0).round() / 100.0, (o.spin * 100.0).round() / 100.0)).next();
                let fl = peds.as_deref().map(|pd| pd.qa_fly(world)).unwrap_or_default();
                let line = alloc::format!("hit QA t{test} f{frame} dt+{}: car pos {:?} speed {:.2} slide {:?} yaw {:.2} spin {:.2} block {:?} impact {:?} shake {:.2} | other car {:?} | thrown peds (i, pos, vel, phase, role, roll, peak, age, above ground) {:?} | frame {} us cars {} us",
                    self.qa.hit.map_or(-1, |h| (frame - h) as i64), c.pos, c.speed, c.vel, c.yaw, c.spin, self.last_block, self.impact, self.shake, other, fl, perf.0, self.qa.us);
                out = Some(match out { Some(o) => o + "\n" + &line, None => line });
            }
        }
        out
    }

    /// s14 hit14 QA: the shot to take this frame (impact frame + every 2nd frame for 26 frames, a 'before' at +28)
    pub fn qa_shot(&self, frame: u32) -> Option<String> {
        let rel = frame.checked_sub(120)?;
        let (test, t) = (rel / 160, rel % 160);
        if test >= 6 {
            return None;
        }
        let k = match self.qa.hit {
            Some(h) if frame >= h && (frame - h) % 2 == 0 && frame - h <= 26 => (frame - h) / 2 + 1,
            _ if t == 28 => 0,
            _ => return None,
        };
        Some(alloc::format!("ms0:/PSP/stilwater-qa-hit{test}{k:02}.bmp\0"))
    }

    /// Draw the cars in view. Returns the triangles drawn.
    pub unsafe fn draw(&self, planes: &[Vec4; 5], eye: Vec3) -> u32 {
        let mut tris = 0;
        unsafe {
            // s12 tex12: car UVs are plain floats; the city leaves its last batch's 16-bit UV
            // scale set (the player draw resets it, but the player is hidden while driving)
            sceGuTexScale(1.0, 1.0);
            sceGuTexOffset(0.0, 0.0);
            sceGuEnable(GuState::Lighting);
            sceGuEnable(GuState::Light0);
            for c in &self.list {
                let m = &self.models[c.model];
                if c.pos.distance_squared(eye) > crate::graphics::drive_car_far(DRAW_FAR) * crate::graphics::drive_car_far(DRAW_FAR) || // s18 perf18: no sqrt // s21 gfx21 G1: driving LOD
                    !planes.iter().all(|pl| pl.truncate().dot(c.pos + Vec3::Y) + pl.w > -3.0) {
                    continue;
                }
                let model = Mat4::from_translation(c.pos + Vec3::Y * (-m.bmin.y))
                    * Mat4::from_rotation_y(c.yaw)
                    * Mat4::from_rotation_x(-c.pitch)
                    * Mat4::from_rotation_z(c.roll);
                // s35 look35: shadow on the street, shine on paint and glass (fades out to 45 m)
                let d = c.pos.distance(eye);
                let shine = crate::graphics::CAR35 && d < 40.0;
                if crate::graphics::CAR35 && d < 50.0 {
                    crate::graphics::car_shadow(&model, m.bmin, m.bmax, ((50.0 - d) / 15.0).min(1.0));
                    sceGuEnable(GuState::Lighting);
                }
                if shine {
                    let sun = crate::graphics::SUN.normalize();
                    sceGuLight(0, LightType::Directional, LightComponent::DIFFUSE | LightComponent::SPECULAR, &ScePspFVector3 { x: sun.x, y: sun.y, z: sun.z });
                    let k = ((40.0 - d) / 12.0).clamp(0.0, 1.0);
                    let v = |x: f32| (x * k) as u32;
                    sceGuLightColor(0, LightComponent::SPECULAR, 0xff00_0000 | v(190.0) << 16 | v(215.0) << 8 | v(230.0));
                    sceGuLightMode(LightMode::SeparateSpecularColor);
                    sceGuSpecular(14.0);
                } else {
                    sceGuLight(0, LightType::Directional, LightComponent::DIFFUSE, &{ let s = crate::graphics::SUN.normalize(); ScePspFVector3 { x: s.x, y: s.y, z: s.z } });
                    sceGuLightMode(LightMode::SingleColor);
                }
                sceGuSetMatrix(MatrixMode::Model, &crate::graphics::matrix(model));
                let paint = {
                    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
                    0xff00_0000 | b(c.paint[2]) << 16 | b(c.paint[1]) << 8 | b(c.paint[0])
                };
                for d in &m.draws {
                    let colour = if d.flags & 1 != 0 { paint } else { d.rgba | 0xff00_0000 };
                    sceGuColor(colour);
                    if shine {
                        // s35 look35: paint and glass shine, the rest (tyres, trim, undersides) hardly
                        sceGuMaterial(LightComponent::SPECULAR, if d.flags & 3 != 0 { 0xffb0_b0b0 } else { 0xff18_1818 });
                    }
                    if (d.tex as usize) < m.textures.len() {
                        sceGuEnable(GuState::Texture2D);
                        crate::graphics::bind(&m.textures[d.tex as usize], |o| m.ptr(o));
                    } else {
                        sceGuDisable(GuState::Texture2D);
                    }
                    if d.flags & 4 != 0 {
                        sceGuEnable(GuState::AlphaTest);
                    } else {
                        sceGuDisable(GuState::AlphaTest);
                    }
                    crate::skin35::draw(
                        &d.strips, // s35 look35
                        VertexType::TEXTURE_32BITF | VertexType::NORMAL_8BIT | VertexType::VERTEX_32BITF | VertexType::INDEX_16BIT | VertexType::TRANSFORM_3D,
                        d.count,
                        m.ptr(m.idx_off + d.first * 2).cast(),
                        m.ptr(m.verts_off).cast(),
                    );
                    tris += d.count / 3;
                }
            }
            sceGuLightMode(LightMode::SingleColor); // s35 look35
            sceGuEnable(GuState::Texture2D);
            sceGuDisable(GuState::AlphaTest);
            sceGuColor(0xffff_ffff);
            sceGuDisable(GuState::Light0);
            sceGuDisable(GuState::Lighting);
        }
        tris
    }
}

/// s33 car33 QA (STILWATER_QA_CAR33 + QA_DRIVE): the driven car follows the retail lanes over the DRAWBRIDGE both ways and through
/// the highway underpass (the USER's 'huge invisible collider' and 'cube'): route points = road surface (lane - 1 m).
pub const QA33_START: u32 = 400;
/// (cruise speed, route)
/// STILWATER_QA_CAR33=net: only these passes (safety net on maps WITHOUT the bridge deck: bridge fast both ways + slow, then off a quay)
const QA33_NET: bool = matches!(option_env!("STILWATER_QA_CAR33"), Some(v) if v.len() == 3);
const QA33_ORDER: &[usize] = if QA33_NET { &[10, 11, 1, 5] } else { &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 10, 11] };
const QA33: [(f32, &[(f32, f32, f32)]); 13] = [
    (7.0, QA33_A1), (99.0, QA33_A1), (7.0, QA33_A2), (99.0, QA33_A2), (7.0, QA33_B1), (99.0, QA33_B1), (7.0, QA33_B2), (99.0, QA33_B2),
    (14.0, &[(231.6, -4.0, -69.8), (225.2, -5.8, -79.3), (212.1, -11.3, -99.1), (203.6, -13.2, -111.8), (170.9, -13.2, -161.1), (154.2, -13.2, -185.5), (141.6, -13.2, -202.6), (96.2, -13.2, -259.4), (88.8, -12.7, -268.6), (80.2, -10.8, -278.8), (69.2, -5.7, -292.9), (61.3, -4.0, -302.8)]),
    (14.0, &[(56.8, -4.0, -299.0), (64.7, -5.7, -289.1), (75.7, -10.8, -275.0), (84.3, -12.7, -264.8), (91.7, -13.2, -255.6), (136.6, -13.2, -198.6), (149.0, -13.2, -181.9), (165.9, -13.2, -157.5), (198.6, -13.2, -108.2), (207.1, -11.3, -95.5), (220.2, -5.8, -75.7), (226.9, -4.0, -66.1)]),
    // off the quay into the bay: must come back to the quay; the 2nd one is a DRY hollow in retail: must NOT be put back
    (99.0, &[(1091.0, -1.8, 972.1), (1051.0, -9.0, 1012.1), (1011.0, -9.0, 1052.1)]),
    (14.0, &[(-480.4, -4.0, 643.9), (-480.4, -9.0, 564.0), (-480.4, -9.0, 484.0)]),
    // top deck of the 4-level docks interchange (most fine-tile RAM of the city)
    (12.0, &[(253.6, 41.2, 1164.4), (263.5, 43.0, 1149.9), (268.6, 44.0, 1141.8), (276.2, 45.2, 1128.0), (282.8, 46.1, 1113.7), (288.5, 46.4, 1099.1), (293.6, 46.2, 1084.1)]),
];
// the drawbridge: lanes 4452-4471-4464, 4451-4472-4463 (north -> south), 4461-4473-4455, 4462-4474-4456 (south -> north)
const QA33_A1: &[(f32, f32, f32)] = &[(47.1, 22.2, -558.1), (64.6, 22.2, -597.3), (131.9, 22.3, -750.1), (149.2, 22.3, -789.1)];
const QA33_A2: &[(f32, f32, f32)] = &[(42.1, 22.2, -560.4), (59.5, 22.2, -599.6), (126.9, 22.3, -752.2), (144.1, 22.3, -791.4)];
const QA33_B1: &[(f32, f32, f32)] = &[(122.1, 22.3, -801.1), (104.8, 22.3, -762.0), (37.4, 22.2, -609.3), (20.0, 22.2, -570.1)];
const QA33_B2: &[(f32, f32, f32)] = &[(127.1, 22.3, -798.9), (109.9, 22.3, -759.8), (42.4, 22.2, -607.1), (25.0, 22.2, -567.9)];

impl Cars {
    /// -> (steer, gas, brake, log line, shot number). Route state in statics: (route, point, frames in this route, stops)
    pub fn qa_route33(&mut self, world: &World, i: usize, frame: u32) -> (f32, f32, f32, Option<String>, Option<u32>) {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static R: AtomicU32 = AtomicU32::new(0);
        static K: AtomicU32 = AtomicU32::new(0);
        static T: AtomicU32 = AtomicU32::new(0);
        static STOPS: AtomicU32 = AtomicU32::new(0);
        static SHOT: AtomicU32 = AtomicU32::new(0);
        self.qa_hold = true; // no traffic in the way
        let (r, mut k, t) = (R.load(Relaxed) as usize, K.load(Relaxed) as usize, T.fetch_add(1, Relaxed));
        let (Some(&(cruise, route)), Some(c)) = (QA33_ORDER.get(r).map(|&q| &QA33[q]), self.list.get_mut(i)) else { return (0.0, 0.0, 1.0, None, None) };
        let v = |p: (f32, f32, f32)| Vec3::new(p.0, p.1, p.2);
        if t < 300 {
            // stand at the start while the city streams in
            let d = v(route[1]) - v(route[0]);
            c.pos = v(route[0]);
            c.yaw = d.x.atan2(d.z);
            c.yaw0 = c.yaw;
            c.speed = 0.0;
            c.vel = Vec3::ZERO;
            c.spin = 0.0;
            K.store(1, Relaxed);
            return (0.0, 0.0, 1.0, (t == 299).then(|| alloc::format!("car33 r{r} f{frame}: START at {:?} fine {:?}", c.pos, world.fine_stats())), None);
        }
        while k < route.len() && { let d = v(route[k]) - c.pos; Vec3::new(d.x, 0.0, d.z).length() < 6.0 } {
            k += 1;
        }
        K.store(k as u32, Relaxed);
        let why = self.last_block.0;
        if why == 1 {
            STOPS.fetch_add(1, Relaxed);
        }
        static BACK: AtomicU32 = AtomicU32::new(0);
        // put back out of the water: keep still 200 frames (shot), then the next pass
        if self.net.1 > BACK.load(Relaxed) {
            K.store(route.len() as u32, Relaxed);
            BACK.store(self.net.1, Relaxed);
            return (0.0, 0.0, 0.0, Some(alloc::format!("car33 r{r} f{frame}: RESCUED out of the water, now at {:?} yaw {:.2} speed {:.1}, net {:?}", c.pos, c.yaw, c.speed, self.net)), Some(SHOT.fetch_add(1, Relaxed)));
        }
        if k >= route.len() || t > if route.len() == 3 { 2400 } else if QA33_NET { 4000 } else { 9000 } {
            let line = alloc::format!("car33 r{r} f{frame}: {} point {k}/{} after {} frames at {:?}, frames against a wall {}, net {:?}", if k >= route.len() { "ARRIVED" } else { "STUCK" }, route.len(), t - 300, c.pos, STOPS.swap(0, Relaxed), self.net);
            R.store(r as u32 + 1, Relaxed);
            T.store(0, Relaxed);
            return (0.0, 0.0, 1.0, Some(line), Some(SHOT.fetch_add(1, Relaxed)));
        }
        // aim at the lane 10 m ahead (segments are up to 160 m long)
        let (a, b) = (v(route[k - 1]), v(route[k]));
        let ab = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        let on = (Vec3::new(c.pos.x - a.x, 0.0, c.pos.z - a.z).dot(ab) / ab.length() + 10.0).clamp(0.0, ab.length());
        let to = if ab.length() - on < 1.0 { b - c.pos } else { a + ab * (on / ab.length()) - c.pos };
        let flat = Vec3::new(to.x, 0.0, to.z);
        let side = flat.dot(right(c.yaw)) / flat.length().max(0.1);
        let gas = if c.speed > cruise { 0.0 } else { 1.0 };
        let line = (t % 10 == 0).then(|| {
            let fine = world.fine.as_ref().and_then(|f| f.pick(c.pos.x, c.pos.z, c.pos.y, 0.8));
            alloc::format!("car33 r{r} f{frame}: k {k} at ({:.1},{:.2},{:.1}) speed {:.1} pitch {:.2} block {why} air {:.1} net {:?} fine {:?} 2m {:?} tiles {:?}", c.pos.x, c.pos.y, c.pos.z, c.speed, c.pitch, c.air, self.net, fine, world.height_near(c.pos.x, c.pos.z, c.pos.y), world.fine_stats())
        });
        let shot = (t % if route.len() == 3 { 60 } else if cruise < 10.0 { 400 } else { 130 } == 0).then(|| SHOT.fetch_add(1, Relaxed));
        // the hollow: back out again after a while down there
        if route.len() == 3 && t > 1500 {
            return (0.0, 0.0, 1.0, line, shot);
        }
        ((side * 3.0).clamp(-1.0, 1.0), gas, 0.0, line, shot)
    }
}

/// s35 drive35 QA: chase camera without the 'wall behind' rule
pub static CAM35_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

impl Cars {
    /// s35 drive35 QA (STILWATER_QA_CAM35 with QA_DRIVE, from frame 400): the car stands with its tail 0.4 m from the nearest wall at 6 street
    /// spots; one shot with the 'wall behind' camera rule, one without.
    pub fn qa_cam35(&mut self, world: &World, i: usize, frame: u32, eye: (Vec3, f32)) -> (Option<String>, Option<u32>) {
        const AT: [(f32, f32); 6] = [(713.0, 15.0), (631.0, 85.0), (455.0, 71.0), (175.0, 78.0), (28.0, -103.0), (688.7, 111.7)];
        self.qa_hold = true;
        unsafe { sceKernelDelayThread(30_000) };
        let (k, t) = ((frame - 400) as usize / 200, (frame - 400) % 200);
        let base = self.base_models();
        let Some(&(x, z)) = AT.get(k) else { return (None, None) };
        CAM35_OFF.store(t >= 140, core::sync::atomic::Ordering::Relaxed);
        let mut out = None;
        if t <= 60 {
            let Some(c) = self.list.get_mut(i) else { return (None, None) };
            c.model = k % base.max(1);
            c.pos = Vec3::new(x, world.height_near(x, z, -3.9).unwrap_or(-4.0), z);
            c.vel = Vec3::ZERO;
            c.speed = 0.0;
            c.spin = 0.0;
            if t == 60 {
                let p = c.pos + Vec3::Y * 1.5;
                let mut best = (30.0f32, 0.0f32);
                for a in 0..32 {
                    let yaw = a as f32 * core::f32::consts::TAU / 32.0;
                    let hit = (1..=50).map(|s| s as f32 * 0.5).find(|&s| world.camera_solid(p + fwd(yaw) * s));
                    if let Some(s) = hit.filter(|s| *s < best.0) {
                        best = (s, yaw);
                    }
                }
                let m = &self.models[c.model];
                c.pos += fwd(best.1) * (best.0 - m.half_len() - 0.4);
                c.yaw = best.1 + core::f32::consts::PI;
                c.yaw0 = c.yaw;
                Self::settle(m, world, c);
                out = Some(alloc::format!("cam35 spot {k}: {} {:.1} m long {:.1} high, wall {:.1} m from ({x},{z}), car at {:?}", m.name, m.half_len() * 2.0, m.bmax.y - m.bmin.y, best.0, c.pos));
            }
        } else if t == 130 || t == 190 {
            let (up, room) = (self.cam_room(i, world, eye.1), eye.0);
            out = Some(alloc::format!("cam35 spot {k} t {t}: rule {up:?} focus {room:?}"));
            return (out, Some(k as u32 * 2 + (t == 190) as u32));
        }
        (out, None)
    }
}

/// s35 drive35 QA: runs on the open lot at (-728,-4,1640): (start x, z, yaw, start speed). Steering by the clock.
const DEMO35: [(f32, f32, f32, f32); 4] = [(-785.0, 1645.0, 1.571, 0.0), (-770.0, 1625.0, 1.571, 14.0), (-770.0, 1625.0, 1.571, 14.0), (-785.0, 1645.0, 1.571, 14.0)];
const DEMO35_SLOW: bool = matches!(option_env!("STILWATER_QA_DRIVE35"), Some(v) if v.len() == 4);

impl Cars {
    /// -> (steer, gas, brake, handbrake, log line, shot)
    pub fn qa_demo35(&mut self, world: &World, i: usize, frame: u32) -> (f32, f32, f32, bool, Option<String>, Option<u32>) {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static RUN: AtomicU32 = AtomicU32::new(0);
        static MS: AtomicU32 = AtomicU32::new(0); // ms (game time) in this run
        static LAST: AtomicU32 = AtomicU32::new(0);
        static SHOTS: AtomicU32 = AtomicU32::new(0);
        self.qa_hold = true;
        let r = RUN.load(Relaxed) as usize;
        let us = self.qa.last;
        let block = self.last_block.0;
        let base = self.base_models();
        let (Some(&(x, z, yaw, v0)), Some(c)) = (DEMO35.get(r % DEMO35.len()).filter(|_| r < DEMO35.len() * base.min(3)), self.list.get_mut(i)) else { return (0.0, 0.0, 1.0, false, None, None) };
        if DEMO35_SLOW {
            unsafe { sceKernelDelayThread(if frame % 23 == 0 { 350_000 } else { 25_000 + (frame * 7919) % 30_000 }) };
        }
        let now = unsafe { sceKernelGetSystemTimeLow() };
        let real = now.wrapping_sub(LAST.swap(now, Relaxed)) / 1000;
        let ms = MS.fetch_add(real.min(67), Relaxed);
        let wait = if r == 0 { 6000 } else { 1200 };
        if ms < wait {
            if ms < wait - 900 {
                c.model = r / DEMO35.len();
                c.pos = Vec3::new(x, world.height_near(x, z, -3.0).unwrap_or(-4.0), z);
                c.yaw = yaw;
                c.yaw0 = yaw;
                c.speed = 0.0;
                c.vel = Vec3::ZERO;
                c.spin = 0.0;
                c.st = crate::drive35::State::NEW;
                c.steer = 0.0;
            } else if ms > wait - 120 {
                c.speed = v0;
            }
            return (0.0, 0.0, 0.0, false, None, None);
        }
        let t = (ms - wait) as f32 / 1000.0;
        let (steer, gas, brake, hb) = match r % DEMO35.len() {
            0 => (0.0, if t < 5.0 { 1.0 } else { 0.0 }, if t >= 5.0 && t < 8.0 { 1.0 } else { 0.0 }, false),
            1 => (if t > 0.3 && t < 1.7 { 1.0 } else { 0.0 }, 0.6, 0.0, false),
            2 => (if t > 0.3 && t < 1.0 { 1.0 } else { 0.0 }, if t > 1.0 { 1.0 } else { 0.0 }, 0.0, t > 0.3 && t < 1.0),
            _ => ((t * 2.4).sin(), 0.6, 0.0, false),
        };
        if t > if r % DEMO35.len() == 0 { 8.5 } else { 4.0 } {
            RUN.store(r as u32 + 1, Relaxed);
            MS.store(0, Relaxed);
        }
        let left = c.vel.x * c.yaw.cos() - c.vel.z * c.yaw.sin();
        let line = alloc::format!("demo35 r{r} t {t:.2} dt {real}: at ({:.1},{:.2},{:.1}) yaw {:.0} speed {:.1} side {left:.2} turn {:.0} deg/s wheel {:.2} gear {} rpm {:.0} pitch {:.1} roll {:.1} skid {:.2} air {:.1} block {block} cars {us} us", c.pos.x, c.pos.y, c.pos.z, (c.yaw - yaw).to_degrees(), c.speed, c.spin.to_degrees(), c.steer, c.st.gear, c.st.rpm, c.lean[0].to_degrees(), c.lean[1].to_degrees(), c.st.skid, c.air);
        // shots: the first car, every 0.25 s of the corner and the handbrake turn, 1 s of the others
        let every = if r % 4 == 1 || r % 4 == 2 { 250 } else { 1000 };
        let shot = (r < 4 && (ms - wait) / every != (ms - wait).saturating_sub(real.min(67)) / every).then(|| SHOTS.fetch_add(1, Relaxed)).filter(|n| *n < 90);
        (steer, gas, brake, hb, Some(line), shot)
    }
}
