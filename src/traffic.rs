// SPDX-License-Identifier: Apache-2.0
//! s12 traf12: moving street traffic. A child module of cars.rs (`cars::traffic`), so the
//! traffic cars are ordinary `Car`s of the same list (same car_<n>.pak models, same drawing,
//! the player's car bumps into them, Triangle next to one hijacks it).
//!
//! `roads.pak` (psp-pack roads.rs) = the retail SR1 ambient traffic lane network from
//! sr_city.bbcity_xbox2 (desktop stilwater-traffic2 retail_net.rs): directed lanes (right-hand
//! traffic, lane centre lines incl. the turn curves through the junctions), a lane's
//! successors = the lanes that start where it ends.
//!
//! A traffic car follows its lane's polyline at a cruise speed (slower on curves), picks a
//! random successor at the lane end (= turns at junctions), and brakes for whatever is in
//! front of it along its heading (other cars, the player's car, the player on foot, peds).
//! Two cars waiting on each other for 4 s (junction deadlock) = the waiting one ignores the
//! other traffic cars for 2 s. Spawn: on a lane 40-92 m away and out of the camera's view;
//! despawn beyond 95 m (cars.rs DESPAWN) or at a dead end out of view.
//! GUESSED: speeds, accelerations, gaps, the deadlock rule (desktop uses junction yield).

use alloc::vec::Vec;
use glam::Vec3;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use super::{Car, Cars, Model, PAINT, fwd, right};
use crate::world::World; // s13 car13

/// How many traffic cars at most (tune: each costs ~0.05 ms CPU + its draw).
pub const MAX_TRAFFIC: usize = 6;
/// s30 slow30: lanes scanned per frame while none is near the player (was: all of them); STILWATER_SLOW30_OLD build = old.
const SCAN_EMPTY: usize = 300;
const SLOW30_OLD: bool = option_env!("STILWATER_SLOW30_OLD").is_some();
const SPAWN_MIN: f32 = 40.0;
const SPAWN_MAX: f32 = 92.0;
const CRUISE: f32 = 9.0;
const CRUISE_FREEWAY: f32 = 17.0;
const CURVE_SPEED: f32 = 5.5;
const ACCEL: f32 = 2.5;
const BRAKE: f32 = 9.0;

fn rd16(d: &[u8], a: usize) -> u16 {
    u16::from_le_bytes([d[a], d[a + 1]])
}
fn rd32(d: &[u8], a: usize) -> u32 {
    u32::from_le_bytes([d[a], d[a + 1], d[a + 2], d[a + 3]])
}

/// Three separate small blocks (lanes ~38 KiB, points ~150 KiB, links ~12 KiB): the in-game heap is
/// fragmented (largest free block ~320 KiB), one 200 KiB block would be hard to place.
pub struct Roads {
    lane_d: Vec<u8>,
    pt_d: Vec<u8>,
    succ_d: Vec<u8>,
    lanes: usize,
    points: usize,
    q: f32,
    origin: Vec3,
    /// lanes with an end within NEAR_R of the player (kept by a round-robin scan, SCAN_PER_FRAME
    /// lanes a frame) + a membership bit per lane: spawning never walks the whole network
    near: Vec<u16>,
    mark: Vec<u8>,
    scan_at: usize,
}

const NEAR_R: f32 = 150.0;
const SCAN_PER_FRAME: usize = 40;
const NEAR_MAX: usize = 400;

/// Read `len` bytes at `at` into a new Vec, only when the largest free block keeps `keep` spare.
unsafe fn read_part(fd: psp::sys::SceUid, at: usize, len: usize, keep: usize) -> Option<Vec<u8>> {
    use psp::sys::*;
    unsafe {
        if (sceKernelMaxFreeMemSize() as usize) < len + keep {
            return None;
        }
        let mut v = alloc::vec![0u8; len];
        sceIoLseek32(fd, at as i32, IoWhence::Set);
        let got = sceIoRead(fd, v.as_mut_ptr().cast(), len as u32);
        (got as usize == len).then_some(v)
    }
}

#[derive(Clone, Copy)]
struct Lane {
    p0: usize,
    np: usize,
    s0: usize,
    ns: usize,
    freeway: bool,
}

impl Roads {
    /// None when roads.pak is missing / bad or RAM is short (no traffic then, logged by the caller).
    pub fn open() -> Option<Self> {
        use psp::sys::*;
        unsafe {
            let fd = sceIoOpen(c"roads.pak".as_ptr().cast(), IoOpenFlags::RD_ONLY, 0);
            if fd.0 < 0 {
                return None;
            }
            let mut h = [0u8; 32];
            let ok = sceIoRead(fd, h.as_mut_ptr().cast(), 32) == 32 && &h[0..4] == b"SWR1";
            let (lanes, points, succ) = (rd32(&h, 4) as usize, rd32(&h, 8) as usize, rd32(&h, 12) as usize);
            let f = |a: usize| f32::from_bits(rd32(&h, a));
            let (q, origin) = (f(16), Vec3::new(f(20), f(24), f(28)));
            let keep = 192 * 1024; // leave the streaming its room
            let parts = if ok && lanes > 0 && points > 0 {
                let pt_at = 32 + lanes * 8;
                let succ_at = pt_at + points * 6;
                read_part(fd, 32, lanes * 8, keep).and_then(|l| read_part(fd, pt_at, points * 6, keep).and_then(|p| read_part(fd, succ_at, succ * 2, keep).map(|s| (l, p, s))))
            } else {
                None
            };
            sceIoClose(fd);
            let (lane_d, pt_d, succ_d) = parts?;
            Some(Self { lane_d, pt_d, succ_d, lanes, points, q, origin, near: Vec::with_capacity(NEAR_MAX), mark: alloc::vec![0u8; lanes / 8 + 1], scan_at: 0 })
        }
    }

    pub fn lanes(&self) -> usize {
        self.lanes
    }
    pub fn bytes(&self) -> usize {
        self.lane_d.len() + self.pt_d.len() + self.succ_d.len()
    }

    fn lane(&self, i: usize) -> Lane {
        let (a, d) = (i * 8, &self.lane_d);
        Lane { p0: rd16(d, a) as usize, np: d[a + 2] as usize, s0: rd16(d, a + 4) as usize, ns: (d[a + 3] & 0x7f) as usize, freeway: d[a + 3] & 0x80 != 0 }
    }

    fn point(&self, p: usize) -> Vec3 {
        let a = p.min(self.points - 1) * 6;
        let d = &self.pt_d;
        let c = |k: usize| rd16(d, a + k * 2) as i16 as f32 * self.q;
        self.origin + Vec3::new(c(0), c(1), c(2))
    }

    /// Round-robin update of the near-lane list (`count` lanes; all of them when the list is empty).
    fn scan(&mut self, player: Vec3, count: usize) {
        // s30 slow30: with no lane near the player (off-road, outskirts, water) this walked ALL lanes (4806) EVERY frame:
        // PPSSPP game 0.5 -> 5.8 ms off the map (~30-40 ms on a real PSP). Now SCAN_EMPTY a frame (whole net in ~16 frames).
        let count = if self.near.is_empty() && !SLOW30_OLD { SCAN_EMPTY.max(count).min(self.lanes) } else if self.near.is_empty() { self.lanes } else { count.min(self.lanes) };
        for _ in 0..count {
            let li = self.scan_at;
            self.scan_at = (self.scan_at + 1) % self.lanes;
            let l = self.lane(li);
            if l.np < 2 {
                continue;
            }
            let d2 = |p: Vec3| (p.x - player.x) * (p.x - player.x) + (p.z - player.z) * (p.z - player.z);
            let close = d2(self.point(l.p0)).min(d2(self.point(l.p0 + l.np - 1))) < NEAR_R * NEAR_R;
            let (byte, bit) = (li / 8, 1u8 << (li % 8));
            let was = self.mark[byte] & bit != 0;
            if close && !was && self.near.len() < NEAR_MAX {
                self.near.push(li as u16);
                self.mark[byte] |= bit;
            } else if !close && was {
                if let Some(k) = self.near.iter().position(|&x| x as usize == li) {
                    self.near.swap_remove(k);
                }
                self.mark[byte] &= !bit;
            }
        }
    }

    /// Is `p` within `r` (xz) of a lane line near the player? (parked cars must not stand on a lane)
    pub fn on_lane(&self, p: Vec3, r: f32) -> bool {
        for &li in &self.near {
            let l = self.lane(li as usize);
            let mut a = self.point(l.p0);
            for k in 1..l.np {
                let b = self.point(l.p0 + k);
                let (d, q) = (Vec3::new(b.x - a.x, 0.0, b.z - a.z), Vec3::new(p.x - a.x, 0.0, p.z - a.z));
                let t = (q.dot(d) / d.dot(d).max(1e-4)).clamp(0.0, 1.0);
                if (q - d * t).length() < r && (p.y - a.y).abs() < 4.0 {
                    return true;
                }
                a = b;
            }
        }
        false
    }

    /// s33 car33: the road surface (lane line - 1 m, the median lift city-wide) of the lane nearest to `p` within `r` m (xz)
    /// and `dy` m in height. `full`: when no near lane fits, search the whole network once (~a few ms) and keep the hit.
    pub fn surface(&mut self, p: Vec3, r: f32, dy: f32, full: bool) -> Option<f32> {
        let mut best: Option<(f32, f32)> = None;
        for &li in &self.near {
            self.lane_surface(li as usize, p, r, dy, &mut best);
        }
        if best.is_none() && full {
            for li in 0..self.lanes {
                self.lane_surface(li, p, r, dy, &mut best);
                if best.is_some() {
                    let (byte, bit) = (li / 8, 1u8 << (li % 8));
                    if self.mark[byte] & bit == 0 && self.near.len() < NEAR_MAX {
                        self.near.push(li as u16);
                        self.mark[byte] |= bit;
                    }
                    break;
                }
            }
        }
        best.map(|b| b.1)
    }

    fn lane_surface(&self, li: usize, p: Vec3, r: f32, dy: f32, best: &mut Option<(f32, f32)>) {
        let l = self.lane(li);
        if l.np < 2 {
            return;
        }
        let mut a = self.point(l.p0);
        for k in 1..l.np {
            let b = self.point(l.p0 + k);
            if a.x.min(b.x) <= p.x + r && a.x.max(b.x) >= p.x - r && a.z.min(b.z) <= p.z + r && a.z.max(b.z) >= p.z - r {
                let (d, q) = (Vec3::new(b.x - a.x, 0.0, b.z - a.z), Vec3::new(p.x - a.x, 0.0, p.z - a.z));
                let t = (q.dot(d) / d.dot(d).max(1e-4)).clamp(0.0, 1.0);
                let (dist, y) = ((q - d * t).length(), a.y + (b.y - a.y) * t - 1.0);
                if dist < r && (y - p.y).abs() < dy && best.is_none_or(|b| dist < b.0) {
                    *best = Some((dist, y));
                }
            }
            a = b;
        }
    }

    pub fn near_count(&self) -> usize {
        self.near.len()
    }

    fn succ(&self, l: &Lane, k: usize) -> usize {
        rd16(&self.succ_d, (l.s0 + k) * 2) as usize
    }
}

/// A traffic car's place on the road network.
#[derive(Clone, Copy)]
pub struct Drive {
    lane: u16,
    seg: u16,
    /// metres along the segment
    t: f32,
    /// seconds stuck behind another traffic car / ignoring traffic (deadlock breaker)
    wait: f32,
    ghost: f32,
    dead_end: bool,
    /// what it brakes for (QA log): 0 nothing, 1 traffic car, 2 parked / the player's car, 3 player, 4 ped
    why: u8,
    /// s13 car13: lane line height minus the ground the car stands on (QA log; retail lanes are ~1 m up)
    lift: f32,
}

/// s13 car13: the retail ambient lane points are ~1 m above the road surface (QA j12950: every
/// traffic car at y -3.0 on a street where the player stands at -4.0), so a car put at the lane
/// point floated. Stand it on the collision height map instead: the layer (street / freeway deck)
/// is picked with the lane height as reference (World::height_near), the four wheel contacts give
/// y, pitch and roll (as cars.rs settle). Ground samples more than DROP_MAX below or RISE_MAX above
/// the lane line are not this road (a deck above / a hole below): those wheels keep the lane height
/// minus the last good lift.
const DROP_MAX: f32 = 2.5;
const RISE_MAX: f32 = 0.6;
fn ground(m: &Model, world: &World, c: &mut Car, lane_y: f32, last_lift: f32) -> f32 {
    let (f, r) = (fwd(c.yaw), right(c.yaw));
    let (hl, hw) = (m.wheelbase * 0.5, m.half_width() * 0.8);
    let fall = lane_y - last_lift;
    let h = |p: Vec3| world.height_near(p.x, p.z, lane_y).filter(|h| *h > lane_y - DROP_MAX && *h < lane_y + RISE_MAX).unwrap_or(fall);
    let (front, back) = (h(c.pos + f * hl), h(c.pos - f * hl));
    let (rs, ls) = (h(c.pos + r * hw), h(c.pos - r * hw));
    c.pos.y = (front + back + rs + ls) * 0.25;
    c.pitch = (front - back).atan2(hl * 2.0);
    c.roll = (ls - rs).atan2(hw * 2.0);
    lane_y - c.pos.y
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

impl Cars {
    pub fn open_roads(&mut self) {
        if self.roads.is_none() {
            self.roads = Roads::open();
        }
    }

    pub fn traffic_count(&self) -> usize {
        self.list.iter().filter(|c| c.traffic.is_some()).count()
    }

    /// Traffic off (Options): the moving cars go at once.
    /// cars.rs parked-car spawn: not on a traffic lane.
    pub fn on_lane(&self, p: Vec3) -> bool {
        self.roads.as_ref().is_some_and(|r| self.traffic_on && r.on_lane(p, 2.4))
    }

    pub fn clear_traffic(&mut self) {
        self.list.retain(|c| c.traffic.is_none() || c.driven);
    }

    /// Spawn (out of view) and drive the traffic cars. `view` = the camera's forward (xz).
    pub fn traffic(&mut self, world: &World, player: Vec3, on_foot: bool, view: Vec3, peds: Option<&crate::peds::Peds>, dt: f32) {
        if self.roads.is_none() || self.models.is_empty() {
            return;
        }
        // s33 car33: also with traffic off (the car's safety net asks the lanes), 3x as fast in a car
        if let Some(r) = self.roads.as_mut() {
            r.scan(player, if on_foot { SCAN_PER_FRAME } else { SCAN_PER_FRAME * 3 });
        }
        if !self.traffic_on || self.qa_hold {
            // s14 hit14: qa_hold = the hit QA wants an empty street
            self.clear_traffic();
            return;
        }
        let dt = dt.min(0.1);
        // dead ends: gone once out of sight
        self.list.retain(|c| match c.traffic {
            Some(d) if d.dead_end => {
                let to = c.pos - player;
                to.length() < 30.0 && Vec3::new(to.x, 0.0, to.z).normalize_or_zero().dot(view) > 0.0
            }
            _ => true,
        });
        self.traffic_cool -= dt;
        if self.traffic_count() < MAX_TRAFFIC && self.traffic_cool <= 0.0 {
            self.traffic_cool = 0.3;
            self.spawn_traffic(world, player, view);
        }
        for i in 0..self.list.len() {
            if self.list[i].traffic.is_some() && !self.list[i].driven {
                self.step_traffic(i, world, player, on_foot, peds, dt);
            }
        }
    }

    fn spawn_traffic(&mut self, world: &World, player: Vec3, view: Vec3) {
        let (r0, r1, r2, r3) = (self.rand(), self.rand(), self.rand(), self.rand());
        let Some(roads) = self.roads.as_ref() else { return };
        let n = roads.near.len();
        if n == 0 {
            return;
        }
        let start = (r0 * n as f32) as usize % n;
        // a few lanes of the near list from a random start: one with a point in the ring, out of view
        let mut found = None;
        for k in 0..n.min(24) {
            let li = roads.near[(start + k * 7) % n] as usize;
            let l = roads.lane(li);
            if l.np < 2 || l.ns == 0 {
                continue;
            }
            let seg = ((r1 * (l.np - 1) as f32) as usize).min(l.np - 2);
            let p = roads.point(l.p0 + seg);
            let to = Vec3::new(p.x - player.x, 0.0, p.z - player.z);
            let dist = to.length();
            if dist < SPAWN_MIN || dist > SPAWN_MAX || (p.y - player.y).abs() > 25.0 {
                continue;
            }
            if to.normalize_or_zero().dot(view) > 0.25 && dist < 88.0 {
                continue; // in front of the camera
            }
            if self.list.iter().any(|c| c.pos.distance(p) < 10.0) {
                continue;
            }
            found = Some((li, seg, p, l));
            break;
        }
        let Some((li, seg, p, l)) = found else { return };
        let q = roads.point(l.p0 + seg + 1);
        let dir = q - p;
        let yaw = dir.x.atan2(dir.z);
        let model = (r2 * 7919.0) as usize % self.base_models(); // s18 act18: not the activity models
        let paint = PAINT[(r3 * 977.0) as usize % PAINT.len()];
        let speed = if l.freeway { CRUISE_FREEWAY } else { CRUISE } * 0.7;
        let mut drive = Drive { lane: li as u16, seg: seg as u16, t: 0.0, wait: 0.0, ghost: 0.0, dead_end: false, why: 0, lift: 1.0 };
        let mut car = Car::new(model, p, yaw, speed, paint); // s14 hit14 (Car got vel / spin / lean)
        drive.lift = ground(&self.models[model], world, &mut car, p.y, 1.0); // s13 car13
        car.traffic = Some(drive);
        self.list.push(car);
    }

    fn step_traffic(&mut self, i: usize, world: &World, player: Vec3, on_foot: bool, peds: Option<&crate::peds::Peds>, dt: f32) {
        let mut c = self.list[i];
        let Some(mut d) = c.traffic else { return };
        let r = self.rand();
        let Some(roads) = self.roads.as_ref() else { return };
        let mut l = roads.lane(d.lane as usize);
        if d.dead_end {
            c.speed = 0.0;
            self.list[i] = c;
            return;
        }
        // wanted speed: cruise, slower where the road bends (next segment or next lane)
        let cruise = if l.freeway { CRUISE_FREEWAY } else { CRUISE };
        let a = roads.point(l.p0 + d.seg as usize);
        let b = roads.point(l.p0 + d.seg as usize + 1);
        let seg_dir = (b - a).normalize_or_zero();
        let ahead = if (d.seg as usize) + 2 < l.np { Some(roads.point(l.p0 + d.seg as usize + 2)) } else { None };
        let bend = match ahead {
            Some(n) => 1.0 - seg_dir.dot((n - b).normalize_or_zero()),
            None => 0.0,
        };
        let mut want = if bend > 0.06 || l.np > 3 && (b - a).length() < 4.0 { cruise.min(CURVE_SPEED) } else { cruise };
        // brake for what is in front (along the heading): cars, the player, peds
        let m = &self.models[c.model];
        let (f, rt) = (fwd(c.yaw), right(c.yaw));
        let look = 5.0 + c.speed * 1.4;
        let mut blocked_by_traffic = false;
        let mut why = 0u8;
        // `width` = how far off our line its centre may be and still be in the way
        let mut gap_to = |p: Vec3, half: f32, width: f32, kind: u8| {
            let o = p - c.pos;
            if o.y.abs() > 3.0 {
                return;
            }
            let along = o.dot(f);
            let side = o.dot(rt).abs();
            if along <= 0.0 || along > look + m.half_len() + half || side > width {
                return;
            }
            let gap = along - m.half_len() - half - 1.5;
            let v = if gap < 0.3 { 0.0 } else { gap * 1.2 };
            if v < want {
                want = v;
                why = kind;
                if kind <= 2 && v < 0.5 {
                    blocked_by_traffic = true;
                }
            }
        };
        for (k, o) in self.list.iter().enumerate() {
            if k == i || (d.ghost > 0.0 && !o.driven) {
                continue;
            }
            let om = &self.models[o.model];
            let moving = o.traffic.is_some() || o.driven;
            // parked cars stand at the curb beside the lane: only in the way when nearly on our line
            let width = if moving { m.half_width() + om.half_width() + 0.3 } else { m.half_width() + 0.3 };
            gap_to(o.pos, om.half_len().min(om.half_width() * 2.5), width, if o.traffic.is_some() { 1 } else { 2 });
        }
        if on_foot {
            gap_to(player, 0.4, m.half_width() + 0.6, 3);
        }
        if let Some(pd) = peds {
            for p in pd.list.iter() {
                gap_to(p.pos, 0.4, m.half_width() + 0.4, 4);
            }
        }
        d.why = why;
        // deadlock breaker (two cars waiting on each other at a junction, a car left on the lane):
        // after 4 s the waiting car ignores the traffic + parked cars for 2 s (never the player)
        if blocked_by_traffic && c.speed < 0.3 {
            d.wait += dt;
            if d.wait > 4.0 {
                d.ghost = 2.0;
                d.wait = 0.0;
            }
        } else {
            d.wait = 0.0;
        }
        d.ghost = (d.ghost - dt).max(0.0);
        let dv = (want - c.speed).clamp(-BRAKE * dt, ACCEL * dt);
        c.speed = (c.speed + dv).max(0.0);
        // advance along the polyline, on to a random successor at the lane end
        d.t += c.speed * dt;
        let mut guard = 0;
        loop {
            let (a, b) = (roads.point(l.p0 + d.seg as usize), roads.point(l.p0 + d.seg as usize + 1));
            let len = (b - a).length();
            if d.t < len || guard > 8 {
                let p = a + (b - a) * (d.t / len.max(0.01)).min(1.0);
                let dir = b - a;
                c.pos = p;
                let target = dir.x.atan2(dir.z);
                c.yaw += wrap(target - c.yaw) * (1.0 - (-dt * 10.0).exp());
                // s13 car13: on the ground (wheels on the road), not on the lane line ~1 m up
                d.lift = ground(&self.models[c.model], world, &mut c, p.y, d.lift);
                break;
            }
            guard += 1;
            d.t -= len;
            if (d.seg as usize) + 2 < l.np {
                d.seg += 1;
            } else if l.ns > 0 {
                let k = ((r * l.ns as f32) as usize).min(l.ns - 1);
                let next = roads.succ(&l, k);
                d.lane = next as u16;
                d.seg = 0;
                l = roads.lane(next);
                if l.np < 2 {
                    d.dead_end = true;
                    break;
                }
            } else {
                d.dead_end = true;
                d.t = len;
                break;
            }
        }
        c.traffic = Some(d);
        self.list[i] = c;
    }
}

impl Cars {
    /// QA / log: (lanes, bytes, lanes near the player) of the loaded road network.
    pub fn roads_info(&self) -> Option<(usize, usize, usize)> {
        self.roads.as_ref().map(|r| (r.lanes(), r.bytes(), r.near_count()))
    }

    /// QA log: (pos, speed, lane, waiting) of the traffic cars.
    /// QA log: (pos, speed, lane, why it brakes (+10 = dead end))
    /// s13 car13: + lift = lane line height minus the car's ground height (m)
    pub fn traffic_state(&self) -> Vec<(Vec3, f32, u16, u8, f32)> {
        self.list.iter().filter_map(|c| c.traffic.map(|d| (c.pos, c.speed, d.lane, d.why + if d.dead_end { 10 } else { 0 }, (d.lift * 100.0).round() / 100.0))).collect()
    }
}
