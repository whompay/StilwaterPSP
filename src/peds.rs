// SPDX-License-Identifier: Apache-2.0
//! s7: pedestrians. `ped_<n>.pak` (psp-pack peds.rs) = retail NPC looks (character.xtbl
//! PD_X_* walkers, lowest LOD, 64 px textures) with the PML1 / PFL1 walk / stand / run /
//! cower-run clips; looks of one set borrow the clips of the set's first pak (`peds.txt`).
//!
//! Up to MAX peds live around the player: they spawn 25-45 m away on the RETAIL SIDEWALK
//! GRAPH (sidewalk.bin, psp-pack sidewalk.rs: a random non-road-crossing strip, as the
//! retail spawner), walk its strips node to node (no U-turns), stop and stand now and then
//! (without sidewalk.bin: free wandering, turning at walls / drops), flee from gunfire, get shot (ray vs body) or punched, fall
//! (gml1_fl_bk, held on its last frame) and fade out after a while. GUESSED: counts,
//! speeds, odds, health (desktop peds.rs / ped_life.rs have the retail tables; this is a
//! small PSP version of the same behaviour).

use alloc::{string::String, vec::Vec};
use glam::{Mat4, Vec3, Vec4};

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::player::Player;
use crate::world::World;

const MAX: usize = 8;
const SPAWN_MIN: f32 = 25.0;
const SPAWN_MAX: f32 = 45.0;
const DESPAWN: f32 = 65.0;
const DRAW_FAR: f32 = 55.0;
const WALK_SPEED: f32 = 1.3;
const RUN_SPEED: f32 = 4.6;
const STEP_UP: f32 = 0.45;
const STEP_DOWN: f32 = 0.8;
const RADIUS: f32 = 0.3;
const HEALTH: f32 = 100.0;
const BODY_SECONDS: f32 = 20.0;

/// The retail sidewalk graph (psp-pack sidewalk.rs, desktop ped_spawn/sidewalk.rs).
struct Edge {
    a: u32,
    b: u32,
    lane: bool,
    quad: [[f32; 2]; 4],
    len: f32,
}

pub struct Sidewalk {
    nodes: Vec<Vec3>,
    /// edges at each node: links[link_at[n]..link_at[n + 1]] (one flat table: thousands of
    /// tiny Vecs cost the PSP allocator ~1.5 MB and made later loads fail)
    link_at: Vec<u32>,
    links: Vec<u32>,
    edges: Vec<Edge>,
}

impl Sidewalk {
    fn open() -> Option<Self> {
        let d = crate::video::read_all("sidewalk.bin")?;
        if d.len() < 12 || &d[0..4] != b"SWS1" {
            return None;
        }
        let u = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
        let f = |o: usize| f32::from_bits(u(o));
        let (n, e) = (u(4) as usize, u(8) as usize);
        if d.len() < 12 + n * 12 + e * 44 {
            return None;
        }
        let nodes: Vec<Vec3> = (0..n).map(|i| Vec3::new(f(12 + i * 12), f(16 + i * 12), f(20 + i * 12))).collect();
        let eo = 12 + n * 12;
        let edges = (0..e)
            .filter_map(|i| {
                let o = eo + i * 44;
                let (a, b) = (u(o), u(o + 4));
                if a as usize >= n || b as usize >= n {
                    return None;
                }
                let mut quad = [[0.0; 2]; 4];
                for (k, q) in quad.iter_mut().enumerate() {
                    *q = [f(o + 12 + k * 8), f(o + 16 + k * 8)];
                }
                let (pa, pb) = (nodes[a as usize], nodes[b as usize]);
                Some(Edge { a, b, lane: u(o + 8) & 1 != 0, quad, len: Vec3::new(pb.x - pa.x, 0.0, pb.z - pa.z).length().max(0.1) })
            })
            .collect::<Vec<_>>();
        let mut link_at = alloc::vec![0u32; n + 1];
        for ed in &edges {
            link_at[ed.a as usize + 1] += 1;
            link_at[ed.b as usize + 1] += 1;
        }
        for i in 0..n {
            link_at[i + 1] += link_at[i];
        }
        let mut fill = link_at.clone();
        let mut links = alloc::vec![0u32; link_at[n] as usize];
        for (i, ed) in edges.iter().enumerate() {
            for nd in [ed.a, ed.b] {
                links[fill[nd as usize] as usize] = i as u32;
                fill[nd as usize] += 1;
            }
        }
        Some(Self { nodes, link_at, links, edges })
    }

    /// desktop strip_point: `t` along A->B, `s` across the strip, graph height.
    fn point(&self, e: usize, t: f32, s: f32) -> Vec3 {
        let ed = &self.edges[e];
        let q = &ed.quad;
        let lerp = |a: [f32; 2], b: [f32; 2], k: f32| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
        let p = lerp(lerp(q[0], q[1], t), lerp(q[3], q[2], t), s);
        let (ya, yb) = (self.nodes[ed.a as usize].y, self.nodes[ed.b as usize].y);
        Vec3::new(p[0], ya + (yb - ya) * t, p[1])
    }

    /// Nearest edge to `p` within `r` (xz): (edge, t).
    fn nearest(&self, p: Vec3, r: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32, f32)> = None;
        for (i, ed) in self.edges.iter().enumerate() {
            let (a, b) = (self.nodes[ed.a as usize], self.nodes[ed.b as usize]);
            if (a.x - p.x).abs() > r + ed.len || (a.z - p.z).abs() > r + ed.len || (a.y - p.y).abs() > 4.0 {
                continue;
            }
            let ab = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
            let t = (Vec3::new(p.x - a.x, 0.0, p.z - a.z).dot(ab) / ab.length_squared().max(1e-4)).clamp(0.0, 1.0);
            let c = a + ab * t;
            let d = Vec3::new(c.x - p.x, 0.0, c.z - p.z).length();
            if d < r && best.is_none_or(|b| d < b.2) {
                best = Some((i, t, d));
            }
        }
        best.map(|b| (b.0, b.1))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Idle,
    Walk,
    Run,
    Flee,
    Dead,
    // s8 mission fighters / spectators (mission.txt roles)
    Punch1,
    Punch2,
    Flinch,
    Stance,
    Cheer,
    /// s14 hit14: knocked down by a car, alive (flies / lies / gets up; drawn with the dead clip)
    Down,
}
const ROLES: [&str; 10] = ["idle", "walk", "run", "flee", "dead", "punch1", "punch2", "flinch", "stance", "cheer"];

/// s8 mission actors (tss01). GUESSED tuning (desktop actors.rs play16/17 values where they exist).
pub const KIND_STREET: u8 = 0;
pub const KIND_THUG: u8 = 1;
pub const KIND_SPEC: u8 = 2;
/// s17 miss17: tss01a Troy (party member): follows the player, never hurt / hit / shot.
pub const KIND_ALLY: u8 = 3;
/// s17 miss17: tss01a VKs (ranged = Peds::ranged): shoot from FIRE_MIN..FIRE_MAX m, GUESSED tuning.
const FIRE_MIN: f32 = 3.0;
const FIRE_MAX: f32 = 16.0;
const FIRE_HIT: f32 = 0.45;
pub const FIRE_DAMAGE: f32 = 0.05; // job 17504: 0.03 took 0.12 health in 25 s from a pair = harmless
/// Thug health: the player's punch does 34 -> 5 punches (GUESSED).
const THUG_HEALTH: f32 = 160.0;
/// desktop actors.rs MELEE_ENGAGE / MELEE_REACH.
const ENGAGE: f32 = 1.0;
const REACH: f32 = 1.7;
/// desktop MELEE_HIT_CHANCE (GUESSED there too).
const HIT_CHANCE: f32 = 0.6;
/// Player health (0..1) a landed thug punch takes (GUESSED: ~13 landed punches to the 25% line).
pub const PUNCH_DAMAGE: f32 = 0.06;

// s14 hit14: car impacts. A ped hit by a car is thrown (impulse from the car's velocity at the
// contact face, forward + up, scaled by the closing speed), flies ballistic with gravity, tumbles
// (the whole body spun about the hips while the retail fall clip gml1_fl_bk plays), bounces and
// slides with ground friction on World::height_near, then lies (dead) or gets up (the fall clip
// played backwards) and runs off. A ped pinned in front of a car that keeps going is dragged along;
// a ped lying in the road is bumped when driven over. Cheap fake, no ragdoll. GUESSED tuning:
/// below this closing speed (m/s) a moving car only pushes a ped aside
pub const HIT_MIN: f32 = 2.0;
/// damage = (closing - HIT_SAFE) x HIT_DAMAGE + 1: street ped (100) dies from ~9 m/s, thug (160) ~13 m/s
const HIT_SAFE: f32 = 3.0;
const HIT_DAMAGE: f32 = 16.0;
/// throw: along the contact normal = closing x THROW, + the car's sideways velocity x CARRY
const THROW: f32 = 1.15;
const CARRY: f32 = 0.5;
/// up speed (m/s) = UP_BASE + closing x UP_K
const UP_BASE: f32 = 0.8;
const UP_K: f32 = 0.2;
/// front hits from OVER_SPEED: scooped over the bonnet and roof (keeps OVER_CARRY of the car's
/// velocity, up = closing x OVER_UP); the car drives on under the body
const OVER_SPEED: f32 = 13.0;
const OVER_CARRY: f32 = 0.55;
const OVER_UP: f32 = 0.36;
/// tumble rate (rad/s) = (closing - TUMBLE_FROM / 2) x TUMBLE_K from TUMBLE_FROM m/s
const TUMBLE_FROM: f32 = 6.0;
const TUMBLE_K: f32 = 0.9;
const GRAVITY: f32 = 9.8;
/// landing faster than BOUNCE_MIN (m/s down) bounces: BOUNCE of the vertical, BOUNCE_KEEP of the horizontal speed
const BOUNCE_MIN: f32 = 3.0;
const BOUNCE: f32 = 0.3;
const BOUNCE_KEEP: f32 = 0.65;
/// sliding / rolling along the ground (m/s^2)
const SLIDE_FRICTION: f32 = 7.0;
/// lying still before getting up (s), the get-up (fall clip backwards, s)
const DOWN_REST: f32 = 1.6;
const GETUP: f32 = 1.0;
/// the tumble pivot (hips, m above the feet)
const HIP: f32 = 0.9;
/// ground higher than this above a flying body = a wall (it bounces back off it)
const FLY_WALL: f32 = 0.9;
/// running over a lying body: car faster than this (m/s) bumps it
const RUN_OVER: f32 = 4.0;
/// a body pinned in front of the car is dragged along for at most this long (s) after the hit
const DRAG_MAX: f32 = 0.6;

/// s14 hit14: a ped's flight after a car hit.
#[derive(Clone, Copy)]
pub struct Fly {
    pub vel: Vec3,
    pub roll: f32,
    rate: f32,
    /// 0 none, 1 flying / sliding, 2 lying, 3 getting up
    pub phase: u8,
    clock: f32,
    /// seconds before it can be hit again (meanwhile a car pushing it drags it)
    cool: f32,
    /// scooped over the bonnet (not dragged by the car passing under)
    over: bool,
    /// QA: seconds since the hit, highest point above the launch height
    pub age: f32,
    pub peak: f32,
    y0: f32,
}

impl Fly {
    pub const NONE: Fly = Fly { vel: Vec3::ZERO, roll: 0.0, rate: 0.0, phase: 0, clock: 0.0, cool: 0.0, over: false, age: 0.0, peak: 0.0, y0: 0.0 };
}

struct Look {
    body: Player,
    /// index of the look whose pak holds the clips (None = own)
    donor: Option<usize>,
    clips: [Option<usize>; 10],
    /// s36 play36: m/s the clip itself walks (0 = no root motion), so that the feet keep up with the body
    pace: [f32; 10],
}

#[derive(Clone, Copy)]
pub struct Ped {
    look: usize,
    pub pos: Vec3,
    yaw: f32,
    role: Role,
    t: f32,
    timer: f32,
    health: f32,
    /// sidewalk route: edge (u32::MAX = off the graph), t along A->B, walking A->B, lane 0..1
    edge: u32,
    et: f32,
    fwd: bool,
    side: f32,
    /// s8: KIND_STREET / KIND_THUG / KIND_SPEC
    pub kind: u8,
    /// s8 thugs: attacking (their wave started)
    pub active: bool,
    /// s8 thugs: seconds to the next punch; a punch's damage is still to land
    cool: f32,
    strike: bool,
    /// s14 hit14: thrown by a car
    pub fly: Fly,
}

pub struct Peds {
    looks: Vec<Look>,
    /// s8: the tss01 actors are in `list` and the mission looks in `looks` (street peds dropped)
    pub mission: bool,
    /// s8: impact time of punch1 / punch2 (mission.txt `punch`)
    impact: [f32; 2],
    walk: Option<Sidewalk>,
    pub list: Vec<Ped>,
    rng: u32,
    spawn_cool: f32,
    pub kills: u32,
    /// s17 miss17: active thugs shoot (tss01a VKs carry berettas), shots fired so far (sound / flash)
    pub ranged: bool,
    pub shots: u32,
    /// s17 miss17: this list index is not drawn (Troy riding in the player's car)
    pub hidden: Option<usize>,
    /// s18 miss18: a second hidden rider (tss02: Troy AND Julius in the player's car)
    pub hidden2: Option<usize>,
    /// s21 story21: a third hidden rider (vk01: three girls in the player's car)
    pub hidden3: Option<usize>,
    /// s33 walk33: where the player walked: ring of the last TRAIL spots, TRAIL_STEP m apart (followers that are
    /// stuck walk it), how many were pushed, the player and the camera (eye, forward) now.
    trail: [Vec3; TRAIL],
    trail_n: u32,
    lead: Vec3,
    cam: (Vec3, Vec3),
    /// s36 play36: the player's velocity (smoothed) and the way he last went; the cars near him (followers walk round them)
    lead_v: Vec3,
    lead_f: Vec3,
    lead_was: Vec3,
    blocks: [Block; BLOCKS],
    blocks_n: usize,
}

/// s36 play36: STILWATER_PLAY36_STRIDE build = street people and enemies play their walk / run clip at speed / clip speed. OFF: built and
/// run (36007, 36008), but nobody has looked at the feet yet. (Followers: always, against WALK_SPEED / RUN_SPEED.)
const STRIDE36: bool = option_env!("STILWATER_PLAY36_STRIDE").is_some();

fn old36() -> bool {
    crate::graphics::PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed)
}

const BLOCKS: usize = 10;
/// s36 play36: body radius of a follower against car boxes, and how far outside of that the way round a corner goes
const BLOCK_R: f32 = 0.32;
const BLOCK_GAP: f32 = 0.13;

/// s36 play36: a car as a box on the ground for the followers.
#[derive(Clone, Copy)]
pub struct Block {
    pub at: Vec3,
    /// forward (x, z), unit
    pub f: (f32, f32),
    /// half length, half width
    pub half: (f32, f32),
    pub moving: bool,
    /// height of the roof (y)
    pub top: f32,
}

impl Block {
    pub const NONE: Block = Block { at: Vec3::ZERO, f: (0.0, 1.0), half: (0.0, 0.0), moving: false, top: 0.0 };

    /// (along, across) of `p`
    fn local(&self, p: Vec3) -> (f32, f32) {
        let (x, z) = (p.x - self.at.x, p.z - self.at.z);
        (x * self.f.0 + z * self.f.1, x * self.f.1 - z * self.f.0)
    }

    fn world(&self, l: (f32, f32), y: f32) -> Vec3 {
        Vec3::new(self.at.x + self.f.0 * l.0 + self.f.1 * l.1, y, self.at.z + self.f.1 * l.0 - self.f.0 * l.1)
    }

    /// How far `p` is outside of the box on the ground (m, < 0 = inside; heights ignored).
    pub fn beside(&self, p: Vec3) -> f32 {
        let l = self.local(p);
        (l.0.abs() - self.half.0).max(l.1.abs() - self.half.1)
    }

    fn inside(&self, p: Vec3, grow: f32) -> bool {
        let l = self.local(p);
        (p.y - self.at.y).abs() < 1.6 && l.0.abs() < self.half.0 + grow && l.1.abs() < self.half.1 + grow
    }

    /// Does a -> b (local) cross the box grown by the body radius? Where it enters, 0..1.
    fn crosses(&self, a: (f32, f32), b: (f32, f32)) -> Option<f32> {
        let g = BLOCK_R - 0.02;
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, q, h) in [(a.0, b.0, self.half.0 + g), (a.1, b.1, self.half.1 + g)] {
            let d = q - p;
            if d.abs() < 1e-5 {
                if p.abs() >= h {
                    return None;
                }
                continue;
            }
            let (u, v) = ((-h - p) / d, (h - p) / d);
            t0 = t0.max(u.min(v));
            t1 = t1.min(u.max(v));
        }
        (t0 < t1).then_some(t0)
    }

    /// Out of the box by the shortest way (a moving car: to its side).
    fn out(&self, p: Vec3) -> Vec3 {
        let l = self.local(p);
        let (h, w) = (self.half.0 + BLOCK_R, self.half.1 + BLOCK_R);
        let side = |v: f32, h: f32| if v < 0.0 { -h } else { h };
        self.world(if !self.moving && h - l.0.abs() < w - l.1.abs() { (side(l.0, h), l.1) } else { (l.0, side(l.1, w)) }, p.y)
    }
}

/// s33 walk33: see Peds::trail (32 m of path).
const TRAIL: usize = 40;
const TRAIL_STEP: f32 = 0.8;

fn forward(yaw: f32) -> Vec3 {
    Vec3::new(yaw.sin(), 0.0, yaw.cos())
}

impl Peds {
    /// s33 walk33: remember the player's path (every frame, also in missions).
    fn trail_push(&mut self, player: Vec3, view_yaw: f32) {
        let f = crate::sr1::forward(view_yaw);
        self.lead = player;
        self.cam = (player - f * 4.6, f);
        if self.trail_n > 0 {
            let d = player - self.trail[(self.trail_n as usize - 1) % TRAIL];
            let l2 = d.length_squared();
            if l2 < TRAIL_STEP * TRAIL_STEP {
                return;
            }
            if l2 > 64.0 {
                self.trail_n = 0; // teleport
            }
        }
        self.trail[self.trail_n as usize % TRAIL] = player;
        self.trail_n += 1;
    }

    /// s36 play36: how the player moves and the cars near him, every frame before the followers move (`dt` = the real frame time).
    pub fn set_lead(&mut self, player: Vec3, cars: Option<&crate::cars::Cars>, dt: f32) {
        if dt > 1e-3 {
            let v = Vec3::new(player.x - self.lead_was.x, 0.0, player.z - self.lead_was.z) / dt;
            self.lead_was = player;
            if v.length_squared() < 2500.0 {
                self.lead_v += (v - self.lead_v) * (dt * 7.0).min(1.0);
            } else {
                // a teleport is no speed
                self.lead_v = Vec3::ZERO;
                self.lead_f = self.cam.1;
            }
            let l = self.lead_v.length();
            if l > 0.6 {
                self.lead_f = self.lead_v / l;
            }
        }
        self.blocks_n = cars.map_or(0, |c| c.blocks36(self.lead, 14.0, &mut self.blocks));
    }

    /// s36 play36: where to walk from `p` to get to `goal` round the cars: `goal`, or a corner of the first car in the way (the
    /// one with the shortest way on; corners that lie in another car are out).
    fn way_round(&self, p: Vec3, goal: Vec3) -> Vec3 {
        let bl = &self.blocks[..self.blocks_n];
        let Some((k, _)) = bl.iter().enumerate().filter(|(_, b)| (b.at.y - p.y).abs() < 1.6).filter_map(|(k, b)| b.crosses(b.local(p), b.local(goal)).map(|t| (k, t))).min_by(|a, b| a.1.total_cmp(&b.1)) else { return goal };
        let b = &bl[k];
        let (a, g) = (b.local(p), b.local(goal));
        let (h, w) = (b.half.0 + BLOCK_R + BLOCK_GAP, b.half.1 + BLOCK_R + BLOCK_GAP);
        let c = [(h, w), (h, -w), (-h, -w), (-h, w)];
        let d = |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0) * (p.0 - q.0) + (p.1 - q.1) * (p.1 - q.1)).sqrt();
        let free = c.map(|c| {
            let q = b.world(c, p.y);
            !bl.iter().enumerate().any(|(j, o)| j != k && o.inside(q, BLOCK_R - 0.02))
        });
        let (mut best, mut bd) = (goal, f32::MAX);
        for i in 0..4 {
            if !free[i] || b.crosses(a, c[i]).is_some() {
                continue;
            }
            let on = if b.crosses(c[i], g).is_none() {
                d(c[i], g)
            } else {
                [(i + 1) % 4, (i + 3) % 4].into_iter().filter(|&j| free[j]).map(|j| d(c[i], c[j]) + d(c[j], g)).fold(1e6, f32::min)
            };
            let v = d(a, c[i]) + on;
            if v < bd {
                (best, bd) = (b.world(c[i], goal.y), v);
            }
        }
        best
    }

    /// s36 play36: the first car a body at `p` stands in.
    fn in_block(&self, p: Vec3, grow: f32) -> Option<&Block> {
        self.blocks[..self.blocks_n].iter().find(|b| b.inside(p, grow))
    }

    /// s33 walk33: the trail spots, oldest first.
    fn trail_at(&self, k: usize) -> Vec3 {
        let len = (self.trail_n as usize).min(TRAIL);
        self.trail[(self.trail_n as usize - len + k) % TRAIL]
    }

    /// s33 walk33: trail spot a follower at `p` goes to next: the one after the nearest (height counts twice); None =
    /// no trail within 5 m.
    fn trail_next(&self, p: Vec3) -> Option<Vec3> {
        let len = (self.trail_n as usize).min(TRAIL);
        let (mut best, mut bd) = (0, f32::MAX);
        for k in 0..len {
            let d = self.trail_at(k) - p;
            let v = d.x * d.x + d.z * d.z + 4.0 * d.y * d.y;
            // the newest spot within 1.2 m wins (loops are cut short), else the nearest
            if v <= bd.max(1.44) {
                (best, bd) = (k, v);
            }
        }
        if bd > 25.0 {
            return None;
        }
        Some(if bd > 1.44 { self.trail_at(best) } else if best + 1 < len { self.trail_at(best + 1) } else { self.lead })
    }

    /// s33 walk33: last resort: the newest trail spot at least 5 m behind the player that is behind the camera.
    fn trail_unseen(&self) -> Option<Vec3> {
        let len = (self.trail_n as usize).min(TRAIL);
        (0..len).rev().map(|k| self.trail_at(k)).find(|t| {
            let d = *t - self.cam.0;
            let l = *t - self.lead;
            d.dot(self.cam.1) < -0.8 && l.x * l.x + l.z * l.z > 25.0
        })
    }

    /// Street looks of peds.txt (none = empty).
    fn street_looks() -> Vec<Look> {
        let Some(txt) = crate::video::read_all("peds.txt") else { return Vec::new() };
        let Ok(txt) = core::str::from_utf8(&txt) else { return Vec::new() };
        let lines: Vec<&str> = txt.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect();
        Self::load_looks(&lines)
    }

    /// Looks of `lines` (peds.txt format: file clips=<donor> ... role=clip).
    fn load_looks(lines: &[&str]) -> Vec<Look> {
        let files: Vec<&str> = lines.iter().map(|l| l.split_whitespace().next().unwrap_or("")).collect();
        let mut looks = Vec::new();
        for l in lines {
            let mut it = l.split_whitespace();
            let file = it.next().unwrap_or("");
            let Some(body) = Player::open_file(file) else {
                // s17 miss17: was silent (USER real PSP s16: no street peds after tss01)
                crate::frontend::log(&alloc::format!("peds: look {file} NOT loaded, free {} KiB, largest {} KiB", unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
                continue;
            };
            let mut donor_file = file;
            let mut names: [Option<&str>; 10] = [None; 10];
            for tok in it {
                if let Some(f) = tok.strip_prefix("clips=") {
                    donor_file = f;
                } else if let Some((k, v)) = tok.split_once('=') {
                    if let Some(r) = ROLES.iter().position(|r| *r == k) {
                        names[r] = Some(v);
                    }
                }
            }
            let donor = (donor_file != file).then(|| files.iter().position(|f| *f == donor_file)).flatten();
            looks.push((body, donor, names));
        }
        // clip indices (in the donor pak) per role; donors are loaded before the borrowers
        let mut out: Vec<Look> = Vec::new();
        for (body, donor, names) in looks {
            let clips = names.map(|n| {
                let n = n?;
                match donor {
                    Some(d) => out.get(d).and_then(|l: &Look| l.body.find(n)),
                    None => body.find(n),
                }
            });
            let src = donor.and_then(|d| out.get(d)).map_or(&body, |l: &Look| &l.body);
            let pace = clips.map(|c| {
                let Some(c) = c.and_then(|c| src.clips.get(c)) else { return 0.0 };
                match (c.motion.first(), c.motion.last()) {
                    (Some(a), Some(b)) if c.duration > 0.1 => Vec3::new(b.1.x - a.1.x, 0.0, b.1.z - a.1.z).length() / c.duration,
                    _ => 0.0,
                }
            });
            out.push(Look { body, donor, clips, pace });
        }
        out
    }

    /// Street peds (peds.txt). With `always`, an empty set (no street looks) is still returned
    /// so the mission actors have a home.
    pub fn open_with(always: bool) -> Option<Self> {
        let out = Self::street_looks();
        if out.is_empty() && !always {
            return None;
        }
        let walk = Sidewalk::open();
        Some(Self { looks: out, mission: false, impact: [0.1, 0.13], walk, list: Vec::new(), rng: unsafe { psp::sys::sceKernelGetSystemTimeLow() } | 1, spawn_cool: 0.0, kills: 0, ranged: false, shots: 0, hidden: None, hidden2: None /* s18 miss18 */, hidden3: None /* s21 story21 */, trail: [Vec3::ZERO; TRAIL], trail_n: 0, lead_v: Vec3::ZERO, lead_f: Vec3::Z, lead_was: Vec3::ZERO, blocks: [Block::NONE; BLOCKS], blocks_n: 0 /* s36 play36 */, lead: Vec3::ZERO, cam: (Vec3::ZERO, Vec3::Z) })
    }

    pub fn open() -> Option<Self> {
        Self::open_with(false)
    }

    /// s8: drop the street peds and their looks (RAM), load the mission looks of mission.txt
    /// (`look ...` lines) and its punch impact times. False = no mission looks.
    pub fn mission_begin(&mut self, txt: &str) -> bool {
        self.list.clear();
        self.looks.clear();
        self.looks.shrink_to_fit();
        let lines: Vec<&str> = txt.lines().filter_map(|l| l.strip_prefix("look ")).collect();
        self.looks = Self::load_looks(&lines);
        for l in txt.lines() {
            let mut it = l.split_whitespace();
            if it.next() != Some("punch") {
                continue;
            }
            let k = match it.next() {
                Some("punch1") => 0,
                Some("punch2") => 1,
                _ => continue,
            };
            if let Some(v) = it.next().and_then(|v| v.parse::<f32>().ok()) {
                self.impact[k] = v;
            }
        }
        self.mission = !self.looks.is_empty();
        self.ranged = txt.lines().any(|l| l.trim() == "ranged 1"); // s17 miss17
        self.hidden = None;
        self.hidden2 = None; // s18 miss18
        self.hidden3 = None; // s21 story21
        self.mission
    }

    /// s8: a mission actor (look index of mission.txt) standing at `pos` facing `yaw` (ped convention).
    pub fn mission_spawn(&mut self, world: &World, pos: Vec3, yaw: f32, look: usize, kind: u8) {
        if self.looks.is_empty() {
            return;
        }
        let h = world.height_near(pos.x, pos.z, pos.y).filter(|h| (h - pos.y).abs() < 1.5).unwrap_or(pos.y);
        let look = look % self.looks.len();
        let t = self.rand() * 2.0;
        let health = if kind == KIND_THUG { THUG_HEALTH } else { HEALTH };
        self.list.push(Ped { look, pos: Vec3::new(pos.x, h, pos.z), yaw, role: Role::Cheer, t, timer: 0.0, health, edge: u32::MAX, et: 0.0, fwd: true, side: 0.5, kind, active: false, cool: 0.8, strike: false, fly: Fly::NONE });
    }

    /// s8: mission over: drop the actors and mission looks, reload the street looks.
    pub fn mission_end(&mut self) {
        self.mission_drop();
        self.street_reload();
    }

    /// s11 miss11: drop the actors and mission looks, NO street looks yet (they come back with
    /// `street_reload` once the player is away from the church: retries / the church don't fragment RAM).
    pub fn mission_drop(&mut self) {
        self.ranged = false; // s17 miss17
        self.hidden = None;
        self.hidden2 = None; // s18 miss18
        self.hidden3 = None; // s21 story21
        self.list.clear();
        self.looks.clear();
        self.looks.shrink_to_fit();
        self.mission = false;
    }

    /// s11 miss11: street looks back (after `mission_drop` / a parked mission).
    pub fn street_reload(&mut self) {
        self.ranged = false; // s17 miss17
        self.hidden = None;
        self.hidden2 = None; // s18 miss18
        self.hidden3 = None; // s21 story21
        self.list.clear();
        self.looks.clear();
        self.looks.shrink_to_fit();
        self.mission = false;
        self.looks = Self::street_looks();
    }

    /// s11 miss11: are the mission looks loaded (a failed try keeps them for the retry)?
    pub fn mission_loaded(&self) -> bool {
        self.mission && !self.looks.is_empty()
    }

    /// s11 miss11: the thugs' ground in the fight: the fine 0.25 m map near the player (gravestones,
    /// graveyard walls: QA job 11101 had a thug standing 1 m up on a 2 m-map stone ledge), else the 2 m map.
    fn fight_ground(world: &World, from: Vec3, x: f32, z: f32) -> Option<f32> {
        world.player_step((from.x, from.z), (x, z), from.y, STEP_UP)
    }

    /// s8: thugs `i` start attacking (retail attack("tss01_thugN", "#PLAYER#")).
    pub fn activate(&mut self, i: usize) {
        if let Some(p) = self.list.get_mut(i) {
            if p.kind == KIND_THUG && p.role != Role::Dead && !p.active {
                p.active = true;
                p.role = Role::Stance;
                p.cool = 0.5;
            }
        }
    }

    pub fn is_dead(&self, i: usize) -> bool {
        self.list.get(i).is_none_or(|p| p.role == Role::Dead)
    }

    /// s8: active living thugs (enemy blips, kill markers).
    pub fn enemies(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.list.iter().filter(|p| p.kind == KIND_THUG && p.active && p.role != Role::Dead).map(|p| p.pos)
    }

    /// s8: nearest living thug within `r` of `at` (melee soft lock).
    pub fn nearest_enemy(&self, at: Vec3, r: f32) -> Option<Vec3> {
        self.list
            .iter()
            .filter(|p| p.kind == KIND_THUG && p.role != Role::Dead && (p.pos.y - at.y).abs() < 1.5)
            .map(|p| p.pos)
            .filter(|p| Vec3::new(p.x - at.x, 0.0, p.z - at.z).length() < r)
            .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))
    }

    /// s8: the mission actors' frame. Thugs that attack run in, keep apart, punch (retail GML1
    /// melee clips, damage at the clip's impact frame), flinch when hit; spectators and the
    /// thugs still waiting for their wave stand round the ring taunting, facing the player.
    /// Returns the player damage (0..1) of the punches that landed this frame.
    pub fn fight(&mut self, world: &World, player: Vec3, dt: f32) -> f32 {
        let mut damage = 0.0;
        for i in 0..self.list.len() {
            let r = (self.rand(), self.rand());
            let mut p = self.list[i];
            p.t += match p.role {
                Role::Run => dt * self.stride(p.look, p.role, RUN_SPEED), // s36 play36
                Role::Walk => dt * self.stride(p.look, p.role, WALK_SPEED),
                _ => dt,
            };
            if p.fly.phase != 0 {
                Self::fly_step(world, &mut p, dt); // s14 hit14
                self.list[i] = p;
                continue;
            }
            if p.kind == KIND_STREET || p.kind == KIND_ALLY || p.role == Role::Dead {
                p.timer -= dt; // s17 miss17: KIND_ALLY runs in follow()
                self.list[i] = p;
                continue;
            }
            let to = Vec3::new(player.x - p.pos.x, 0.0, player.z - p.pos.z);
            let dist = to.length();
            let face = to.x.atan2(to.z);
            if !(p.kind == KIND_THUG && p.active) {
                // round the ring: taunt facing the fight (turn slowly)
                let mut d = (face - p.yaw) % core::f32::consts::TAU;
                if d > core::f32::consts::PI {
                    d -= core::f32::consts::TAU;
                } else if d < -core::f32::consts::PI {
                    d += core::f32::consts::TAU;
                }
                p.yaw += d * (dt * 2.0).min(1.0);
                if p.role != Role::Cheer {
                    p.role = Role::Cheer;
                    p.t = r.0 * 2.0;
                }
                self.list[i] = p;
                continue;
            }
            match p.role {
                Role::Punch1 | Role::Punch2 => {
                    let k = if p.role == Role::Punch1 { 0 } else { 1 };
                    if p.strike && p.t >= self.impact[k] {
                        p.strike = false;
                        if dist < REACH && (player.y - p.pos.y).abs() < 1.5 && r.1 < HIT_CHANCE {
                            damage += PUNCH_DAMAGE;
                        }
                    }
                    if p.t >= self.clip_len(p.look, p.role) {
                        p.role = Role::Stance;
                        p.t = 0.0;
                        p.cool = 1.1 + 0.9 * r.0;
                    }
                }
                Role::Flinch => {
                    if p.t >= self.clip_len(p.look, Role::Flinch) {
                        p.role = Role::Stance;
                        p.t = 0.0;
                        p.cool = 0.4 + 0.6 * r.0;
                    }
                }
                _ => {
                    p.yaw = face;
                    p.cool -= dt;
                    // s15 freeze15: a thug 1.2+ m above / below the player within 3 m can neither punch
                    // nor be punched (both need < 1.5 m height gap) and stops walking at ENGAGE: the fight
                    // never ended (cine15 QA 14501: thug on the church steps 2 m up, 250 s). After 2.5 s it
                    // is put on the player's level, 1 m away (et = that timer for thugs; unused off the graph).
                    if (player.y - p.pos.y).abs() >= 1.2 && dist < 3.0 {
                        p.et += dt;
                    } else {
                        p.et = 0.0;
                    }
                    if p.et > 2.5 {
                        p.et = 0.0;
                        let back = if dist > 1e-3 { -to / dist } else { forward(p.yaw) };
                        for k in 0..8 {
                            let (sn, cs) = (k as f32 * core::f32::consts::FRAC_PI_4).sin_cos();
                            let d = Vec3::new(back.x * cs - back.z * sn, 0.0, back.x * sn + back.z * cs);
                            let c = player + d;
                            if let Some(h) = world.player_ground(c.x, c.z, player.y).filter(|h| (*h - player.y).abs() < 0.5) {
                                p.pos = Vec3::new(c.x, h, c.z);
                                p.timer = 0.0;
                                break;
                            }
                        }
                    }
                    // s17 miss17: tss01a VKs shoot from FIRE_MIN..FIRE_MAX m (stand, face, fire every 1.2-2.2 s)
                    if self.ranged && (FIRE_MIN..FIRE_MAX).contains(&dist) && (player.y - p.pos.y).abs() < 3.0 {
                        if p.role != Role::Stance {
                            p.role = Role::Stance;
                            p.t = 0.0;
                        }
                        if p.cool <= 0.0 {
                            p.cool = 1.2 + r.0;
                            self.shots += 1;
                            if r.1 < FIRE_HIT * (1.0 - dist / (FIRE_MAX * 1.6)) {
                                damage += FIRE_DAMAGE;
                            }
                        }
                        self.list[i] = p;
                        continue;
                    }
                    let mut want = Vec3::ZERO;
                    let mut speed = 0.0;
                    let mut rounding = false;
                    if dist > ENGAGE {
                        want = to / dist.max(1e-3);
                        if p.timer <= 0.6 && self.blocks_n > 0 && !old36() {
                            // s36 play36: round the parked cars (they walked through them)
                            let way = self.way_round(p.pos, player);
                            if way != player {
                                let d = Vec3::new(way.x - p.pos.x, 0.0, way.z - p.pos.z);
                                if d.length_squared() > 1e-4 {
                                    want = d / d.length();
                                    rounding = true;
                                }
                            }
                        }
                        speed = if dist > 4.0 { RUN_SPEED } else { WALK_SPEED };
                    }
                    // keep apart from the other attacker
                    for o in self.list.iter().enumerate().filter(|(j, o)| *j != i && o.kind == KIND_THUG && o.active && o.role != Role::Dead).map(|(_, o)| o.pos) {
                        let d = Vec3::new(p.pos.x - o.x, 0.0, p.pos.z - o.z);
                        if d.length() < 0.9 && d.length() > 1e-3 {
                            want += d.normalize() * 0.8;
                            speed = f32::max(speed, WALK_SPEED);
                        }
                    }
                    // s16 crash16: was want.normalize_or_zero(): 1/0 every frame a thug stands at ENGAGE (want = 0) =
                    // FPU div-by-zero trap on a real PSP (the fight 'freezes' since s10); PPSSPP ignores it
                    let want = if want.length_squared() > 1e-8 { want / want.length() } else { Vec3::ZERO };
                    if speed > 0.0 && want != Vec3::ZERO {
                        // step, else slide along one axis; stuck for 0.6 s (a ledge / fence in the
                        // 2 m height map, QA job 8203: thug3 never left its nav) = walk through
                        let step = want * speed * dt;
                        // s15 freeze15: 'stuck' = no PROGRESS towards the player for 0.6 s (was: no move at all).
                        // A thug sliding along a wall/fence (the x- or z-only step still 'moves' it a few mm a
                        // frame) never counted as stuck and stayed there for good (QA 14005: thug3 at the
                        // graveyard wall 15 m from the player, fight never ended). p.side = distance to the
                        // player at the last progress (unused for thugs: they are off the sidewalk graph).
                        let stuck = p.timer > 0.6;
                        let mut moved = false;
                        if !stuck && !crate::game::WALK33_OLD {
                            // s33 walk33: the player's sliding (a real body), the walk-through below stays
                            if let Some((x, z)) = world.slide(p.pos, step, STEP_UP) {
                                if let Some(h) = Self::fight_ground(world, p.pos, x, z) {
                                    p.pos = Vec3::new(x, h, z);
                                    moved = true;
                                }
                            }
                        } else if !stuck {
                            for d in [step, Vec3::new(step.x, 0.0, 0.0), Vec3::new(0.0, 0.0, step.z)] {
                                let next = p.pos + d;
                                if let Some(h) = Self::fight_ground(world, p.pos, next.x, next.z) {
                                    p.pos = Vec3::new(next.x, h, next.z);
                                    moved = true;
                                    break;
                                }
                            }
                        }
                        if !moved && stuck {
                            let next = p.pos + step;
                            // s11: never climb onto a stone / wall top (> 0.45 m up) when walking through
                            let h = world.player_ground(next.x, next.z, p.pos.y).filter(|h| *h - p.pos.y < STEP_UP && p.pos.y - *h < 1.2).unwrap_or(p.pos.y);
                            p.pos = Vec3::new(next.x, h, next.z);
                        }
                        if dist > p.side + 1.0 {
                            p.side = dist; // the player moved away: new start
                            p.timer = 0.0;
                        } else if p.timer > 0.6 {
                            // walking through: 1.5 s straight at the player (QA 14006: resetting at every 0.25 m
                            // made it crawl at ~0.3 m/s along the fence), then normal steps again
                            p.side = p.side.min(dist);
                            p.timer += dt;
                            if p.timer > 2.1 {
                                p.timer = 0.0;
                            }
                        } else if dist < p.side - 0.25 {
                            p.side = dist; // progress
                            p.timer = 0.0;
                        } else {
                            p.timer += if rounding && moved { dt * 0.25 } else { dt };
                        }
                        let role = if speed > WALK_SPEED { Role::Run } else { Role::Walk };
                        if p.role != role {
                            p.role = role;
                            p.t = 0.0;
                        }
                    } else if p.role != Role::Stance {
                        p.role = Role::Stance;
                        p.t = 0.0;
                    }
                    if p.cool <= 0.0 && dist < REACH && (player.y - p.pos.y).abs() < 1.5 {
                        p.role = if r.1 < 0.5 { Role::Punch1 } else { Role::Punch2 };
                        p.t = 0.0;
                        p.strike = true;
                    }
                }
            }
            // s36 play36: out of a car (not while walking through because he was stuck)
            if p.timer <= 0.6 && !old36() {
                if let Some(q) = self.in_block(p.pos, BLOCK_R).map(|b| b.out(p.pos)) {
                    if let Some(h) = Self::fight_ground(world, p.pos, q.x, q.z) {
                        p.pos = Vec3::new(q.x, h, q.z);
                    }
                }
            }
            // keep off the player's body
            if dist < 0.7 && dist > 1e-3 {
                let push = -to / dist * (0.7 - dist);
                if let Some(h) = Self::fight_ground(world, p.pos, p.pos.x + push.x, p.pos.z + push.z) {
                    p.pos = Vec3::new(p.pos.x + push.x, h, p.pos.z + push.z);
                }
            }
            self.list[i] = p;
        }
        damage
    }

    /// s17 miss17: party member `i` (KIND_ALLY, tss01a Troy) follows the player on foot: walks when
    /// more than FOLLOW m away, runs past 6 m, stands (idle) facing the player otherwise.
    /// s33 walk33 (USER: invisible colliders "also affect the homies following you"): slides along walls like the
    /// player; no progress for 0.5 s or on another level = walks the player's own trail (always walkable: the player
    /// did it; a blocked step on it is forced, at the trail's height); > 14 m behind for 3 s and nobody can see it =
    /// put on the trail behind the camera. `player` may be a nav (tss02 walk-in): then only slide + the old walk-through.
    /// p.et = seconds left on the trail, p.cool = seconds far behind, p.side / p.timer = progress.
    /// FPU-safe (s16 crash16): no normalize of a zero vector.
    /// s36 play36 (followers stayed behind the camera and walked through parked cars): each one has a place beside the player where
    /// the camera sees him (SPOTS, along the way the player goes; a wall there = the other side, else behind) and keeps his
    /// speed; round cars by their corners (way_round), out of a car that comes over him. Stuck for 3 s = through the car.
    /// p.edge = which place (low bits) + how long it stays chosen (ms), p.strike = going through a car.
    pub fn follow_player(&mut self, i: usize, world: &World, player: Vec3, dt: f32) {
        if crate::game::WALK33_OLD {
            return self.follow_player_s32(i, world, player, dt);
        }
        if crate::graphics::PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed) {
            return self.follow_player_s35(i, world, player, dt);
        }
        /// (to the right, behind) of the player, m
        const SPOTS: [(f32, f32); 3] = [(-1.6, 0.1), (1.7, 0.3), (-1.5, 1.9)];
        let Some(mut p) = self.list.get(i).copied() else { return };
        if p.kind != KIND_ALLY {
            return;
        }
        let led = self.trail_n > 0 && player.distance_squared(self.lead) < 9.0;
        let boss = if led { self.lead } else { player };
        let to = Vec3::new(boss.x - p.pos.x, 0.0, boss.z - p.pos.z);
        let dist = to.length();
        let lead_v = if led { self.lead_v } else { Vec3::ZERO };
        let pace = lead_v.length();
        let level = led && (boss.y - p.pos.y).abs() > 1.2;
        // far behind and unseen: catch up (s33)
        p.cool = if dist > 14.0 { p.cool + dt } else { 0.0 };
        if led && p.cool > 3.0 && ((p.pos - self.cam.0).dot(self.cam.1) < -0.8 || dist > 30.0) {
            if let Some(t) = self.trail_unseen() {
                p.pos = t;
                p.cool = 0.0;
                p.timer = 0.0;
                p.et = 2.0;
                self.list[i] = p;
                return;
            }
        }
        // his place (not needed while he stands and the player does too)
        let rest = pace < 0.5 && !level && p.role == Role::Idle && dist <= 3.4;
        let mut goal = boss;
        if led && !rest {
            let slot = self.list[..i].iter().filter(|q| q.kind == KIND_ALLY).count().min(2);
            let (f, r) = (self.lead_f, crate::sr1::right(self.lead_f));
            let (side, back) = SPOTS[slot];
            let place = |k: u32| match k {
                0 => boss + r * side - f * back,
                1 => boss - r * side - f * (back + 0.9),
                _ => boss - f * (1.7 + 0.8 * slot as f32) + r * side * 0.3,
            };
            let ok = |k: u32| {
                let q = place(k);
                let m = (boss + q) * 0.5;
                k > 1 || (world.player_free((boss.x, boss.z), (m.x, m.z), boss.y, STEP_UP) && world.player_free((m.x, m.z), (q.x, q.z), boss.y, STEP_UP))
            };
            let (mut k, mut hold) = if p.edge == u32::MAX { (2, 0) } else { (p.edge & 3, p.edge >> 2) };
            let old = hold;
            hold = hold.saturating_sub((dt * 1000.0) as u32);
            // (a wall in the way: looked at every 0.15 s)
            if hold == 0 || (hold / 150 != old / 150 && !ok(k)) {
                k = (0..3).find(|&k| ok(k)).unwrap_or(2);
                hold = 900;
            }
            p.edge = k | hold << 2;
            goal = place(k);
            if let Some(b) = self.in_block(goal, BLOCK_R) {
                goal = b.out(goal);
            }
        }
        if p.strike && self.in_block(p.pos, BLOCK_R).is_none() {
            p.strike = false;
        }
        let gv = Vec3::new(goal.x - p.pos.x, 0.0, goal.z - p.pos.z);
        let gl = gv.length();
        let stand = rest || pace < 0.5 && !level && (gl < 0.35 || (p.timer > 0.8 && dist <= 2.6));
        let mut step = Vec3::ZERO;
        let mut speed = 0.0;
        let mut rounding = false;
        if stand {
            p.timer = 0.0;
            p.et = 0.0;
        } else {
            p.et -= dt;
            if led && (level || p.timer > 0.6) && p.et <= 0.0 {
                p.et = 6.0;
            }
            let on_trail = if led && p.et > 0.0 { self.trail_next(p.pos) } else { None };
            let aim = on_trail.unwrap_or(goal);
            let way = if p.strike { aim } else { self.way_round(p.pos, aim) };
            rounding = way != aim;
            let dv = Vec3::new(way.x - p.pos.x, 0.0, way.z - p.pos.z);
            let dl = dv.length();
            let top = if dist > 11.0 { RUN_SPEED * 2.3 } else if dist > 7.5 { RUN_SPEED * 1.6 } else { RUN_SPEED };
            let v = if on_trail.is_some() || rounding || pace < 0.5 {
                // to a point: no slower than a walk, on the trail / round a car at least as fast as the player
                let s = if gl > 2.5 || on_trail.is_some() || rounding { top.min((pace + 1.5).max(if gl > 2.5 { RUN_SPEED } else { WALK_SPEED * 1.2 }).max(if dist > 7.5 { top } else { 0.0 })) } else { WALK_SPEED * 1.2 };
                if dl > 1e-3 { dv * (s.min(dl / dt.max(1e-3)) / dl) } else { Vec3::ZERO }
            } else {
                // beside a moving player: his speed + closing in on the place
                let c = dv * 1.3;
                let cl = c.length();
                let cap = (top * 0.7).max(1.6);
                lead_v + if cl > cap { c * (cap / cl) } else { c }
            };
            speed = v.length().min(RUN_SPEED * 2.3);
            if speed > 0.25 {
                step = v * (speed * dt / v.length());
            } else {
                speed = 0.0;
            }
            let was = p.pos;
            if speed > 0.0 {
                let at = world.slide(p.pos, step, STEP_UP).and_then(|(x, z)| Self::fight_ground(world, p.pos, x, z).map(|h| Vec3::new(x, h, z)));
                // on the trail a sideways slide or a wrong level is no way on (s33)
                let good = at.filter(|n| on_trail.is_none() || ((*n - p.pos).dot(step) > 0.5 * step.length_squared() && (n.y - aim.y).abs() < 1.0));
                if let Some(n) = good {
                    p.pos = n;
                } else if on_trail.is_some() {
                    p.pos += (aim - p.pos) * if dl > 1e-3 { (speed * dt / dl).min(1.0) } else { 1.0 };
                } else if p.timer > 1.0 {
                    // no trail here: the s17 walk-through
                    let next = p.pos + step;
                    let h = world.player_ground(next.x, next.z, p.pos.y).filter(|h| (*h - p.pos.y).abs() < 1.2).unwrap_or(p.pos.y);
                    p.pos = Vec3::new(next.x, h, next.z);
                }
            }
            // progress: nearer to the place, or keeping up with a player on the move
            let went = (p.pos - was).dot(step) > 0.5 * step.length_squared();
            if gl < p.side - 0.25 || gl > p.side + 1.0 || gl < 1.0 || (went && !rounding && pace > 1.0) {
                p.side = gl;
                p.timer = 0.0;
            } else {
                p.timer += if rounding && went { dt * 0.3 } else { dt };
                if p.timer > 3.0 && self.in_block(p.pos, BLOCK_R + 0.3).is_some() {
                    p.strike = true;
                }
                if p.timer > 4.0 {
                    p.timer = 0.0;
                }
            }
        }
        // out of cars, off the player, off the other followers
        let mut push = Vec3::ZERO;
        if let Some(b) = self.in_block(p.pos, BLOCK_R).filter(|_| !p.strike) {
            push = b.out(p.pos) - p.pos;
        } else {
            let mut off = |q: Vec3, r: f32| {
                let d = Vec3::new(p.pos.x - q.x, 0.0, p.pos.z - q.z);
                let l2 = d.length_squared();
                if l2 < r * r && (p.pos.y - q.y).abs() < 1.5 {
                    let l = l2.sqrt();
                    push += if l > 1e-3 { d * ((r - l) / l) } else { Vec3::new(r, 0.0, 0.0) } * 0.5;
                }
            };
            if led {
                off(self.lead, 0.65);
            }
            for (j, q) in self.list.iter().enumerate() {
                if j != i && q.kind == KIND_ALLY && self.hidden != Some(j) && self.hidden2 != Some(j) && self.hidden3 != Some(j) {
                    off(q.pos, 0.6);
                }
            }
        }
        if push != Vec3::ZERO {
            if let Some(h) = Self::fight_ground(world, p.pos, p.pos.x + push.x, p.pos.z + push.z) {
                p.pos = Vec3::new(p.pos.x + push.x, h, p.pos.z + push.z);
            }
        }
        // the body: clip speed = real speed, so the feet do not slide
        let role = if speed == 0.0 { Role::Idle } else if speed > 2.7 || (p.role == Role::Run && speed > 2.0) { Role::Run } else { Role::Walk };
        if p.role != role {
            p.role = role;
            p.t = 0.0;
        }
        p.t += dt * match role {
            Role::Run | Role::Walk => self.stride(p.look, role, speed),
            _ => 1.0,
        };
        if speed == 0.0 {
            if dist > 1e-3 {
                p.yaw = to.x.atan2(to.z);
            }
        } else {
            // turns within ~0.15 s
            let want = step.x.atan2(step.z);
            p.yaw += crate::sr1::wrap(want - p.yaw) * (dt * 10.0).min(1.0);
        }
        self.list[i] = p;
    }

    /// The rules of s33 / s35 (QA A/B).
    fn follow_player_s35(&mut self, i: usize, world: &World, player: Vec3, dt: f32) {
        const FOLLOW: f32 = 2.2;
        let Some(mut p) = self.list.get(i).copied() else { return };
        if p.kind != KIND_ALLY {
            return;
        }
        p.t += dt;
        let to = Vec3::new(player.x - p.pos.x, 0.0, player.z - p.pos.z);
        let dist = to.length();
        let led = self.trail_n > 0 && player.distance_squared(self.lead) < 9.0;
        // same spot on another level (stairs, deck above): the trail leads there
        let level = led && (player.y - p.pos.y).abs() > 1.2;
        // s35 homie35: a follower that stands stays until 3.2 m, one that runs runs up to 3 m (with one limit each he changed
        // between stand / walk / run several times a second beside a walking player, every change restarts the clip)
        let stand = p.role == Role::Idle && dist <= 3.2 && p.et <= 0.0;
        if (dist <= FOLLOW || stand) && !level {
            if dist > 1e-3 {
                p.yaw = to.x.atan2(to.z);
            }
            if p.role != Role::Idle {
                p.role = Role::Idle;
                p.t = 0.0;
            }
            p.timer = 0.0;
            p.et = 0.0;
            p.cool = 0.0;
            self.list[i] = p;
            return;
        }
        // far behind and unseen: catch up
        p.cool = if dist > 14.0 { p.cool + dt } else { 0.0 };
        if led && p.cool > 3.0 {
            let d = p.pos - self.cam.0;
            if d.dot(self.cam.1) < -0.8 || dist > 30.0 {
                if let Some(t) = self.trail_unseen() {
                    p.pos = t;
                    p.cool = 0.0;
                    p.timer = 0.0;
                    p.et = 2.0;
                    self.list[i] = p;
                    return;
                }
            }
        }
        // progress towards the player
        if dist < p.side - 0.25 || dist > p.side + 1.0 {
            p.side = dist;
            p.timer = 0.0;
        } else {
            p.timer += dt;
        }
        p.et -= dt;
        if led && (level || p.timer > 0.5) && p.et <= 0.0 {
            p.et = 6.0;
        }
        // far behind: up to the player's sprint (10.6 m/s)
        let speed = if dist > 11.0 { RUN_SPEED * 2.3 } else if dist > 7.5 { RUN_SPEED * 1.6 } else if dist > 4.5 || (dist > 3.0 && p.role == Role::Run) /* s35 homie35 */ { RUN_SPEED } else { WALK_SPEED * 1.2 };
        let on_trail = if led && p.et > 0.0 { self.trail_next(p.pos) } else { None };
        let goal = on_trail.unwrap_or(player);
        let dv = Vec3::new(goal.x - p.pos.x, 0.0, goal.z - p.pos.z);
        let gd = dv.length();
        let dir = if gd > 1e-3 { dv / gd } else { Vec3::ZERO };
        let step = dir * (speed * dt).min(gd);
        let at = world.slide(p.pos, step, STEP_UP).and_then(|(x, z)| Self::fight_ground(world, p.pos, x, z).map(|h| Vec3::new(x, h, z)));
        // on the trail a sideways slide or a wrong level is no way on
        let good = at.filter(|n| on_trail.is_none() || ((*n - p.pos).dot(step) > 0.5 * step.length_squared() && (n.y - goal.y).abs() < 1.0));
        if let Some(n) = good {
            p.pos = n;
        } else if on_trail.is_some() {
            let k = if gd > 1e-3 { (speed * dt / gd).min(1.0) } else { 1.0 };
            p.pos = p.pos + (goal - p.pos) * k;
        } else if p.timer > 1.0 {
            // no trail here: the s17 walk-through
            let next = p.pos + step;
            let h = world.player_ground(next.x, next.z, p.pos.y).filter(|h| (*h - p.pos.y).abs() < 1.2).unwrap_or(p.pos.y);
            p.pos = Vec3::new(next.x, h, next.z);
            if p.timer > 2.5 {
                p.timer = 0.0;
            }
        }
        if gd > 1e-3 {
            p.yaw = dir.x.atan2(dir.z);
        }
        let role = if speed > WALK_SPEED * 1.5 { Role::Run } else { Role::Walk };
        if p.role != role {
            p.role = role;
            p.t = 0.0;
        }
        self.list[i] = p;
    }

    /// s32 rules (STILWATER_WALK33_OLD builds). s17 miss17: party member `i` (KIND_ALLY, tss01a Troy) follows the player on foot: walks when
    /// more than FOLLOW m away, runs past 6 m, stands (idle) facing the player otherwise. Stuck for 1 s
    /// (wall / fence in the height map) = steps straight through like the fight walk-through.
    /// FPU-safe (s16 crash16): no normalize of a zero vector.
    fn follow_player_s32(&mut self, i: usize, world: &World, player: Vec3, dt: f32) {
        const FOLLOW: f32 = 2.2;
        let Some(mut p) = self.list.get(i).copied() else { return };
        if p.kind != KIND_ALLY {
            return;
        }
        p.t += dt;
        let to = Vec3::new(player.x - p.pos.x, 0.0, player.z - p.pos.z);
        let dist = to.length();
        if dist > FOLLOW && dist > 1e-3 {
            let dir = to / dist;
            let speed = if dist > 6.0 { RUN_SPEED } else { WALK_SPEED * 1.2 };
            let step = dir * speed * dt;
            let mut moved = false;
            for d in [step, Vec3::new(step.x, 0.0, 0.0), Vec3::new(0.0, 0.0, step.z)] {
                let next = p.pos + d;
                if let Some(h) = Self::fight_ground(world, p.pos, next.x, next.z) {
                    p.pos = Vec3::new(next.x, h, next.z);
                    moved = true;
                    break;
                }
            }
            if dist < p.side - 0.25 || dist > p.side + 1.0 {
                p.side = dist;
                p.timer = 0.0;
            } else {
                p.timer += dt;
            }
            if (!moved || p.timer > 1.0) && p.timer > 1.0 {
                let next = p.pos + step;
                let h = world.player_ground(next.x, next.z, p.pos.y).filter(|h| (*h - p.pos.y).abs() < 1.2).unwrap_or(p.pos.y);
                p.pos = Vec3::new(next.x, h, next.z);
                if p.timer > 2.5 {
                    p.timer = 0.0;
                }
            }
            p.yaw = dir.x.atan2(dir.z);
            let role = if speed > WALK_SPEED * 1.5 { Role::Run } else { Role::Walk };
            if p.role != role {
                p.role = role;
                p.t = 0.0;
            }
        } else {
            if dist > 1e-3 {
                p.yaw = to.x.atan2(to.z);
            }
            if p.role != Role::Idle {
                p.role = Role::Idle;
                p.t = 0.0;
            }
            p.timer = 0.0;
        }
        self.list[i] = p;
    }

    /// s33 walk33 QA: only a follower (index 0) beside `at`, no street peds.
    pub fn qa_ally(&mut self, at: Vec3) {
        self.mission = true;
        self.list.clear();
        self.trail_n = 0;
        self.list.push(Ped { look: 0, pos: at, yaw: 0.0, role: Role::Idle, t: 0.0, timer: 0.0, health: HEALTH, edge: u32::MAX, et: 0.0, fwd: true, side: 0.5, kind: KIND_ALLY, active: false, cool: 0.0, strike: false, fly: Fly::NONE });
    }

    /// s36 play36 QA: another follower
    pub fn qa_ally_more(&mut self, at: Vec3) {
        if let Some(mut p) = self.list.first().copied() {
            p.pos = at;
            p.look = self.list.len() % self.looks.len();
            self.list.push(p);
        }
    }

    /// s36 play36 QA: (position, clip) of actor `i`; is a body at `p` in a car?
    pub fn qa_at(&self, i: usize) -> Option<(Vec3, u8)> {
        self.list.get(i).map(|p| (p.pos, p.role as u8))
    }
    pub fn qa_in_car(&self, p: Vec3) -> bool {
        self.in_block(p, 0.1).is_some()
    }

    /// s17 miss17: put actor `i` at `pos` (Troy out of the car / after a store), on the ground near `pos.y`.
    pub fn put(&mut self, i: usize, world: &World, pos: Vec3, yaw: f32) {
        if let Some(p) = self.list.get_mut(i) {
            let h = world.player_ground(pos.x, pos.z, pos.y).filter(|h| (*h - pos.y).abs() < 1.5);
            p.pos = match h {
                Some(h) => Vec3::new(pos.x, h, pos.z),
                // s33 walk33: inside a wall / no floor there: the nearest floor, else the player's own spot
                None if !crate::game::WALK33_OLD => world.unstick(pos, 1.0).unwrap_or(if self.trail_n > 0 && self.lead.distance_squared(pos) < 100.0 { self.lead } else { pos }),
                None => pos,
            };
            p.yaw = yaw;
            p.timer = 0.0;
            p.fly = Fly::NONE;
        }
    }

    /// s17 miss17: actor `i`'s position (None = no such actor).
    pub fn pos_of(&self, i: usize) -> Option<Vec3> {
        self.list.get(i).map(|p| p.pos)
    }

    /// s35 homie35: health of actor `i`, 0..1 (KIND_ALLY can't be hurt: always 1).
    pub fn health35(&self, i: usize) -> f32 {
        self.list.get(i).map_or(0.0, |p| (p.health / HEALTH).clamp(0.0, 1.0))
    }

    /// s17 miss17: living, not yet attacking thug `i`?
    pub fn idle_thug(&self, i: usize) -> bool {
        self.list.get(i).is_some_and(|p| p.kind == KIND_THUG && !p.active && p.role != Role::Dead)
    }

    pub fn looks(&self) -> usize {
        self.looks.len()
    }

    /// s7 cars: a parking spot at the curb beside a sidewalk strip 'rmin'..'rmax' from 'player':
    /// the strip side whose outside is road (ground a little lower, flat for 2 m), the car
    /// along the strip. 'r' = three random numbers 0..1.
    pub fn curb_spot(&self, world: &World, player: Vec3, rmin: f32, rmax: f32, r: (f32, f32, f32)) -> Option<(Vec3, f32)> {
        let w = self.walk.as_ref()?;
        let n = w.edges.len();
        let start = (r.0 * n as f32) as usize % n.max(1);
        for k in 0..n {
            let e = (start + k * 7) % n;
            let ed = &w.edges[e];
            if ed.lane || ed.len < 8.0 {
                continue;
            }
            let mid = w.point(e, 0.5, 0.5);
            let dist = Vec3::new(mid.x - player.x, 0.0, mid.z - player.z).length();
            if !(rmin..rmax).contains(&dist) || (mid.y - player.y).abs() > 6.0 {
                continue;
            }
            let along = {
                let (a, b) = (w.nodes[ed.a as usize], w.nodes[ed.b as usize]);
                Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or(Vec3::Z)
            };
            for (s0, s1) in [(0.0f32, -1.0f32), (1.0, 1.0)] {
                let edge_pt = w.point(e, 0.5, s0);
                let out = Vec3::new(edge_pt.x - mid.x, 0.0, edge_pt.z - mid.z).normalize_or(Vec3::X * s1);
                let p = edge_pt + out * 1.4;
                let q = edge_pt + out * 2.6;
                let (Some(hp), Some(hq)) = (world.height_near(p.x, p.z, mid.y), world.height_near(q.x, q.z, mid.y)) else { continue };
                // road: up to 35 cm below the sidewalk, flat across the car
                if hp > mid.y + 0.05 || hp < mid.y - 0.45 || (hp - hq).abs() > 0.2 {
                    continue;
                }
                // flat along the car too
                let ok = [-2.2f32, 2.2].iter().all(|t| world.height_near(p.x + along.x * t, p.z + along.z * t, hp).is_some_and(|h| (h - hp).abs() < 0.3));
                if !ok {
                    continue;
                }
                let mut yaw = along.x.atan2(along.z);
                if r.1 < 0.5 {
                    yaw += core::f32::consts::PI;
                }
                return Some((Vec3::new(p.x, hp, p.z), yaw));
            }
        }
        None
    }

    /// QA: (peds on a sidewalk edge, living peds, nearest walking ped on the graph to `p`).
    pub fn qa_stats(&self, p: Vec3) -> (usize, usize, Option<(Vec3, f32)>) {
        let alive: Vec<&Ped> = self.list.iter().filter(|q| q.role != Role::Dead).collect();
        let on = alive.iter().filter(|q| q.edge != u32::MAX).count();
        let near = alive
            .iter()
            .filter(|q| q.edge != u32::MAX && q.role == Role::Walk)
            .min_by(|a, b| a.pos.distance(p).total_cmp(&b.pos.distance(p)))
            .map(|q| (q.pos, q.yaw));
        (on, alive.len(), near)
    }

    /// Sidewalk graph size (edges), 0 = not loaded (peds wander freely).
    pub fn sidewalk_edges(&self) -> usize {
        self.walk.as_ref().map_or(0, |w| w.edges.len())
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// s36 play36: how fast the walk / run clip of `role` has to play at `speed` m/s (they fled at 4.6 on a clip made for 3.2 = sliding feet).
    fn stride(&self, look: usize, role: Role, speed: f32) -> f32 {
        let pace = if STRIDE36 { self.looks.get(look).map_or(0.0, |l| l.pace[role as usize % 10]) } else if role == Role::Walk { WALK_SPEED } else { RUN_SPEED };
        if pace < 0.3 || old36() { 1.0 } else { (speed / pace).clamp(0.5, 1.9) }
    }

    fn clip_len(&self, look: usize, role: Role) -> f32 {
        let role = if role == Role::Down { Role::Dead } else { role }; // s14 hit14
        let l = &self.looks[look];
        let Some(c) = l.clips[role as usize] else { return 1.0 };
        let b = match l.donor {
            Some(d) => &self.looks[d].body,
            None => &l.body,
        };
        b.clips.get(c).map_or(1.0, |c| c.duration.max(0.05))
    }

    /// Ground under (x, z) reachable from height `y` (a step up / down, not a wall or a drop).
    fn ground(world: &World, x: f32, z: f32, y: f32) -> Option<f32> {
        world.height_near(x, z, y).filter(|h| *h <= y + STEP_UP && *h >= y - STEP_DOWN)
    }

    fn spawn(&mut self, world: &World, player: Vec3, view_yaw: f32) {
        if self.looks.is_empty() || self.mission {
            return;
        }
        if self.walk.is_some() {
            self.spawn_sidewalk(player, view_yaw);
            return;
        }
        for _ in 0..6 {
            // prefer the sides / behind the camera (no pop-in in plain view)
            let a = view_yaw + core::f32::consts::PI + (self.rand() - 0.5) * 3.6;
            let d = SPAWN_MIN + self.rand() * (SPAWN_MAX - SPAWN_MIN);
            let (x, z) = (player.x + a.sin() * d, player.z + a.cos() * d);
            let Some(h) = world.height_near(x, z, player.y) else { continue };
            if (h - player.y).abs() > 2.5 {
                continue; // roof / pit, not the street level
            }
            // room to walk: the ground continues 1.5 m around
            if [0.0f32, 1.57, 3.14, 4.71].iter().any(|r| Self::ground(world, x + r.sin() * 1.5, z + r.cos() * 1.5, h).is_none()) {
                continue;
            }
            let look = (self.rand() * self.looks.len() as f32) as usize % self.looks.len();
            let yaw = self.rand() * core::f32::consts::TAU;
            let t = self.rand() * 2.0;
            let timer = 4.0 + self.rand() * 8.0;
            self.list.push(Ped { look, pos: Vec3::new(x, h, z), yaw, role: Role::Walk, t, timer, health: HEALTH, edge: u32::MAX, et: 0.0, fwd: true, side: 0.5, kind: KIND_STREET, active: false, cool: 0.0, strike: false, fly: Fly::NONE });
            return;
        }
    }

    fn spawn_sidewalk(&mut self, player: Vec3, view_yaw: f32) {
        let Some(w) = self.walk.as_ref() else { return };
        let cam = Vec3::new(-view_yaw.sin(), 0.0, -view_yaw.cos()); // camera forward (sr1::forward)
        let mut cands = [(0u32, 0.0f32); 100];
        let mut nc = 0usize;
        for (i, ed) in w.edges.iter().enumerate() {
            if ed.lane {
                continue;
            }
            let m = w.point(i, 0.5, 0.5);
            let d = Vec3::new(m.x - player.x, 0.0, m.z - player.z);
            let dist = d.length();
            if !(SPAWN_MIN..SPAWN_MAX).contains(&dist) || (m.y - player.y).abs() > 6.0 {
                continue;
            }
            // out of plain view preferred: weight 1 behind / beside, 0.25 straight ahead
            let ahead = d.normalize_or(cam).dot(cam) > 0.6;
            cands[nc] = (i as u32, if ahead { 0.25 } else { 1.0 });
            nc += 1;
            if nc >= 100 {
                break; // retail keeps up to 100 candidate edges
            }
        }
        let cands = &cands[..nc];
        let total: f32 = cands.iter().map(|c| c.1).sum();
        if total <= 0.0 {
            return;
        }
        let mut roll = self.rand() * total;
        let mut pick = cands[0].0;
        for c in cands {
            roll -= c.1;
            if roll <= 0.0 {
                pick = c.0;
                break;
            }
        }
        let (t, fwd, side) = (self.rand(), self.rand() < 0.5, 0.2 + self.rand() * 0.6);
        let look = (self.rand() * self.looks.len() as f32) as usize % self.looks.len();
        let timer = 6.0 + self.rand() * 10.0;
        let anim_t = self.rand() * 2.0;
        let w = self.walk.as_ref().unwrap();
        let pos = w.point(pick as usize, t, if fwd { side } else { 1.0 - side });
        let ed = &w.edges[pick as usize];
        let (a, b) = (w.nodes[ed.a as usize], w.nodes[ed.b as usize]);
        let dir = if fwd { b - a } else { a - b };
        let yaw = dir.x.atan2(dir.z);
        self.list.push(Ped { look, pos, yaw, role: Role::Walk, t: anim_t, timer, health: HEALTH, edge: pick, et: t, fwd, side, kind: KIND_STREET, active: false, cool: 0.0, strike: false, fly: Fly::NONE });
    }

    /// Walk ped `p` along its sidewalk edge; at a node take another edge (no U-turn unless a
    /// dead end). Off the graph: head for the nearest edge and join it.
    fn follow(&mut self, world: &World, p: &mut Ped, speed: f32, dt: f32, r: f32) {
        let Some(w) = self.walk.as_ref() else { return };
        if p.edge == u32::MAX {
            let Some((e, t)) = w.nearest(p.pos, 40.0) else {
                p.role = Role::Idle;
                p.timer = 3.0;
                return;
            };
            let target = w.point(e, t, 0.5);
            let d = Vec3::new(target.x - p.pos.x, 0.0, target.z - p.pos.z);
            if d.length() < 0.6 {
                p.edge = e as u32;
                p.et = t;
                p.side = 0.5;
                return;
            }
            p.yaw = d.x.atan2(d.z);
            let next = p.pos + d.normalize() * (speed * dt).min(d.length());
            if let Some(h) = Self::ground(world, next.x, next.z, p.pos.y) {
                p.pos = Vec3::new(next.x, h, next.z);
            } else {
                // blocked (wall, fence): give up on that spot, stand, try again later
                p.edge = u32::MAX;
                p.role = Role::Idle;
                p.timer = 2.0;
            }
            return;
        }
        let mut e = p.edge as usize;
        let mut left = speed * dt;
        for _ in 0..4 {
            let len = w.edges[e].len;
            let end = if p.fwd { 1.0 } else { 0.0 };
            let room = (end - p.et).abs() * len;
            if left <= room {
                p.et += if p.fwd { left / len } else { -left / len };
                break;
            }
            left -= room;
            p.et = end;
            let node = if p.fwd { w.edges[e].b } else { w.edges[e].a };
            let links = &w.links[w.link_at[node as usize] as usize..w.link_at[node as usize + 1] as usize];
            let n_other = links.iter().filter(|x| **x as usize != e).count();
            let next = if n_other == 0 {
                e as u32
            } else {
                let k = ((r * n_other as f32) as usize).min(n_other - 1);
                links.iter().copied().filter(|x| *x as usize != e).nth(k).unwrap_or(e as u32)
            };
            e = next as usize;
            p.fwd = w.edges[e].a == node;
            p.et = if p.fwd { 0.0 } else { 1.0 };
        }
        p.edge = e as u32;
        let target = w.point(e, p.et, if p.fwd { p.side } else { 1.0 - p.side });
        let d = Vec3::new(target.x - p.pos.x, 0.0, target.z - p.pos.z);
        if d.length() > 0.01 {
            p.yaw = d.x.atan2(d.z);
        }
        // stand on the real ground when it is close to the graph height (curbs, slopes)
        let y = world.height_near(target.x, target.z, target.y).filter(|h| (h - target.y).abs() < 0.6).unwrap_or(target.y);
        p.pos = Vec3::new(target.x, y, target.z);
    }

    /// Everyone within `radius` of `at` runs away from it (gunfire, explosions).
    pub fn scare(&mut self, at: Vec3, radius: f32) {
        for i in 0..self.list.len() {
            let p = self.list[i];
            if p.role == Role::Dead || p.kind != KIND_STREET || p.fly.phase != 0 || p.pos.distance(at) > radius {
                continue;
            }
            // s16 crash16: the hit / shot ped itself stands AT `at`: normalize_or(ZERO) = 1/0 = a CPU
            // exception on a real PSP (FPU div-by-zero trap; PPSSPP ignores it) = the s98 car-hit crash
            let d = Vec3::new(p.pos.x - at.x, 0.0, p.pos.z - at.z);
            let away = if d.length_squared() > 1e-6 { d / d.length() } else { forward(p.yaw) };
            let jitter = (self.rand() - 0.5) * 0.8;
            let q = &mut self.list[i];
            q.yaw = away.x.atan2(away.z) + jitter;
            if q.role != Role::Flee {
                q.t = 0.0;
            }
            q.role = Role::Flee;
            q.edge = u32::MAX;
            q.timer = 6.0 + (i as f32 * 1.7) % 4.0;
        }
    }

    /// Damage ped `i` (from direction `dir`); returns true if this killed it.
    pub fn hurt(&mut self, i: usize, damage: f32, from: Vec3) -> bool {
        let Some(p) = self.list.get_mut(i) else { return false };
        if p.role == Role::Dead {
            return false;
        }
        if p.kind == KIND_SPEC || p.kind == KIND_ALLY {
            return false; // s8: the spectators are not part of the fight (s17: nor Troy)
        }
        p.health -= damage;
        if p.health <= 0.0 {
            // fall away from the shooter: gml1_fl_bk falls backwards, so face the shooter
            let to = Vec3::new(from.x - p.pos.x, 0.0, from.z - p.pos.z).normalize_or(Vec3::Z);
            if p.fly.phase == 0 {
                p.yaw = to.x.atan2(to.z); // s14 hit14: a thrown / lying body keeps its facing
            }
            // s14 hit14: already down (lying / getting up): stays lying (last frame of the fall)
            let down = p.fly.phase >= 2;
            if down {
                p.fly.phase = 2;
            }
            p.role = Role::Dead;
            p.t = if down { 30.0 } else { 0.0 };
            p.timer = BODY_SECONDS;
            self.kills += 1;
            return true;
        }
        if p.kind == KIND_THUG {
            // s8: retail GML1 'flinch melee front'; a thug hit before its wave joins in
            let to = Vec3::new(from.x - p.pos.x, 0.0, from.z - p.pos.z).normalize_or(Vec3::Z);
            p.yaw = to.x.atan2(to.z);
            p.role = Role::Flinch;
            p.t = 0.0;
            p.strike = false;
            p.active = true;
            return false;
        }
        let at = p.pos;
        self.scare(at, 1.0);
        false
    }

    /// First living ped the ray `from + dir * t` (t < `max_t`) passes within its body
    /// (vertical capsule 0.1..1.75 m, radius 0.35): (index, t, hit point).
    pub fn ray(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<(usize, f32, Vec3)> {
        let mut best: Option<(usize, f32, Vec3)> = None;
        for (i, p) in self.list.iter().enumerate() {
            if p.role == Role::Dead || p.kind == KIND_SPEC || p.kind == KIND_ALLY {
                continue;
            }
            // closest approach in the horizontal plane, then the height at that point
            let d2 = Vec3::new(dir.x, 0.0, dir.z);
            let l2 = d2.length_squared();
            let rel = Vec3::new(p.pos.x - from.x, 0.0, p.pos.z - from.z);
            let t = if l2 > 1e-6 { rel.dot(d2) / l2 } else { 0.0 };
            if t < 0.0 || t > max_t || best.is_some_and(|b| t >= b.1) {
                continue;
            }
            let at = from + dir * t;
            let flat = Vec3::new(at.x - p.pos.x, 0.0, at.z - p.pos.z).length();
            let y = at.y - p.pos.y;
            if flat < 0.35 && (0.1..1.75).contains(&y) {
                best = Some((i, t, at));
            }
        }
        best
    }

    /// Living peds within `range` in front of `at` (yaw `facing`, +-60 deg): punches, bat.
    pub fn in_front(&self, at: Vec3, facing: f32, range: f32) -> Vec<usize> {
        let f = forward(facing);
        self.list
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let d = Vec3::new(p.pos.x - at.x, 0.0, p.pos.z - at.z);
                p.role != Role::Dead && p.kind != KIND_SPEC && p.kind != KIND_ALLY && (p.pos.y - at.y).abs() < 1.2 && d.length() < range && d.normalize_or(f).dot(f) > 0.5
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// QA: a standing ped at `pos` facing `yaw` (forward = (sin, 0, cos)).
    pub fn qa_place(&mut self, world: &World, pos: Vec3, yaw: f32, look: usize) {
        let h = world.height_near(pos.x, pos.z, pos.y).unwrap_or(pos.y);
        let look = look % self.looks.len();
        self.list.push(Ped { look, pos: Vec3::new(pos.x, h, pos.z), yaw, role: Role::Idle, t: 0.0, timer: 30.0, health: HEALTH, edge: u32::MAX, et: 0.0, fwd: true, side: 0.5, kind: KIND_STREET, active: false, cool: 0.0, strike: false, fly: Fly::NONE });
        if self.list.len() > MAX + 2 {
            self.list.remove(0);
        }
    }

    /// s14 hit14: one step of a thrown ped (see Fly): ballistic + tumble, bounce / slide on the
    /// height map, walls bounce it back; then lying, getting up (alive) and running off.
    fn fly_step(world: &World, p: &mut Ped, dt: f32) {
        let f = &mut p.fly;
        f.cool = (f.cool - dt).max(0.0);
        f.age += dt;
        match f.phase {
            1 => {
                let dt = dt.min(0.05);
                f.vel.y -= GRAVITY * dt;
                let mut next = p.pos + f.vel * dt;
                let top = p.pos.y.max(next.y);
                // a wall (ground far above the body) at the new spot: bounce back off it
                if world.height_near(next.x, next.z, top + 0.5).is_some_and(|g| g > top + FLY_WALL) {
                    f.vel.x *= -0.3;
                    f.vel.z *= -0.3;
                    next.x = p.pos.x;
                    next.z = p.pos.z;
                }
                let ground = world.height_near(next.x, next.z, top + 0.5).filter(|g| *g <= top + FLY_WALL).unwrap_or(p.pos.y.min(next.y));
                f.roll += f.rate * dt;
                if next.y <= ground + 0.01 {
                    next.y = ground;
                    if f.vel.y < -BOUNCE_MIN {
                        f.vel.y = -f.vel.y * BOUNCE;
                        f.vel.x *= BOUNCE_KEEP;
                        f.vel.z *= BOUNCE_KEEP;
                        f.rate *= 0.6;
                    } else {
                        f.vel.y = 0.0;
                        let h = (f.vel.x * f.vel.x + f.vel.z * f.vel.z).sqrt();
                        let nh = (h - SLIDE_FRICTION * dt).max(0.0);
                        let k = if h > 1e-4 { nh / h } else { 0.0 };
                        f.vel.x *= k;
                        f.vel.z *= k;
                        // on the ground the tumble stops on the back (the fall clip's last pose)
                        f.rate *= (-dt * 8.0).exp();
                        let target = (f.roll / core::f32::consts::TAU).round() * core::f32::consts::TAU;
                        f.roll += (target - f.roll) * (dt * 10.0).min(1.0);
                        if nh < 0.15 && (target - f.roll).abs() < 0.06 {
                            f.roll = 0.0;
                            f.rate = 0.0;
                            f.vel = Vec3::ZERO;
                            f.phase = 2;
                            f.clock = DOWN_REST;
                        }
                    }
                }
                f.peak = f.peak.max(next.y - f.y0);
                // s16 crash16: a non-finite flight never reaches the pose / GE: the body lies where it was
                if !(next.is_finite() && f.vel.is_finite() && f.roll.is_finite() && f.rate.is_finite()) {
                    static N: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
                    if N.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 8 {
                        crate::watchdog::crumb(&alloc::format!("crash16: NON-FINITE ped flight: pos {:?} next {:?} vel {:?} roll {} rate {} -> lies down", p.pos, next, f.vel, f.roll, f.rate));
                    }
                    f.vel = Vec3::ZERO;
                    f.roll = 0.0;
                    f.rate = 0.0;
                    f.phase = 2;
                    f.clock = DOWN_REST;
                    next = p.pos;
                }
                p.pos = next;
            }
            2 => {
                if p.role != Role::Dead {
                    f.clock -= dt;
                    if f.clock <= 0.0 {
                        f.phase = 3;
                        f.clock = GETUP;
                    }
                }
            }
            3 => {
                f.clock -= dt;
                if f.clock <= 0.0 {
                    f.phase = 0;
                    p.role = Role::Flee;
                    p.t = 0.0;
                    p.timer = 5.0;
                    p.edge = u32::MAX;
                }
            }
            _ => f.phase = 0,
        }
    }

    /// s14 hit14: a car body against the peds. `pos` = the car's centre on the ground, `f` its
    /// forward (xz unit), `hl` / `hw` half length / width, `top` roof height, `vel` its velocity.
    /// Pushes peds out of the body, throws the ones it hits (Fly), drags the ones pinned in front,
    /// bumps the ones lying under it. Returns the strongest event: (0 hit / 3 run over, closing
    /// speed m/s, where).
    pub fn car_hit(&mut self, pos: Vec3, f: Vec3, hl: f32, hw: f32, top: f32, vel: Vec3) -> Option<(u8, f32, Vec3)> {
        let vel = Vec3::new(vel.x, 0.0, vel.z);
        let speed = vel.length();
        if speed < 0.3 {
            return None;
        }
        let r = Vec3::new(-f.z, 0.0, f.x);
        let mut best: Option<(u8, f32, Vec3)> = None;
        for i in 0..self.list.len() {
            let p = self.list[i];
            if p.kind == KIND_SPEC || p.kind == KIND_ALLY || self.hidden == Some(i) || self.hidden2 == Some(i) /* s18 miss18 */ || self.hidden3 == Some(i) /* s21 story21 */ {
                continue; // s17 miss17: Troy is never run over
            }
            let d = p.pos - pos;
            if d.y < -1.0 || d.y > top {
                continue;
            }
            let (along, side) = (d.x * f.x + d.z * f.z, d.x * r.x + d.z * r.z);
            let (ea, es) = (along.abs() - hl, side.abs() - hw);
            if ea > RADIUS || es > RADIUS {
                continue;
            }
            // contact face: the one it is least deep behind
            let n = if ea > es { f * along.signum() } else { r * side.signum() };
            let pen = RADIUS - ea.max(es);
            // lying: dead / down, or thrown and already sliding on the ground (not pushed along: run over)
            let lying = p.role == Role::Dead && p.fly.phase != 1 || p.fly.phase >= 2 || p.fly.phase == 1 && p.fly.vel.y == 0.0 && p.fly.age > 0.3;
            if lying {
                // under the wheels: a bump, at most every 0.5 s
                if speed > RUN_OVER && p.fly.cool <= 0.0 && d.y < 0.5 {
                    let killed = p.role != Role::Dead && self.hurt(i, 1000.0, pos);
                    let up = 1.2 + speed * 0.08;
                    let q = &mut self.list[i];
                    q.fly.phase = 1;
                    q.fly.vel = vel * 0.35 + Vec3::Y * up;
                    q.fly.rate = 4.0;
                    q.fly.cool = 0.5;
                    q.fly.over = true;
                    q.fly.y0 = q.pos.y;
                    q.pos.y += 0.05;
                    if killed {
                        q.t = 30.0; // stays in the lying pose
                    }
                    if best.is_none_or(|b| speed > b.1) {
                        best = Some((3, speed, q.pos));
                    }
                }
                continue;
            }
            let pv = if p.fly.phase == 1 { p.fly.vel } else { Vec3::ZERO };
            let close = (vel - pv).dot(n);
            if p.fly.phase == 1 {
                // in the air already: carried / pinned in front = dragged along; over the bonnet = let it pass
                if p.fly.over || d.y > 0.5 || p.fly.age > DRAG_MAX {
                    continue;
                }
                let q = &mut self.list[i];
                q.pos += n * pen;
                if close > 0.0 {
                    q.fly.vel += n * (close * 1.05);
                    q.fly.vel.y = q.fly.vel.y.max(0.3);
                }
                continue;
            }
            if close < HIT_MIN {
                // a slow car: pushed aside (no fall)
                let q = &mut self.list[i];
                q.pos += n * pen;
                continue;
            }
            // a hit: throw it
            let front = ea > es && along > 0.0;
            let tang = vel - n * vel.dot(n);
            let over = front && close > OVER_SPEED;
            let v = if over { vel * OVER_CARRY + Vec3::Y * (close * OVER_UP) } else { n * (close * THROW) + tang * CARRY + Vec3::Y * (UP_BASE + close * UP_K) };
            let spin = if self.rand() < 0.5 { 1.0 } else { -1.0 };
            let rate = if close > TUMBLE_FROM { (close - TUMBLE_FROM * 0.5) * TUMBLE_K * spin } else { 0.0 };
            let at = p.pos;
            if p.kind == KIND_STREET {
                self.scare(at, 12.0); // the others run
            }
            let killed = self.hurt(i, (close - HIT_SAFE).max(0.0) * HIT_DAMAGE + 1.0, at - n * 3.0);
            let q = &mut self.list[i];
            if !killed && q.role != Role::Dead {
                q.role = Role::Down;
                q.t = 0.0;
                q.strike = false;
                if q.kind == KIND_THUG {
                    q.active = true;
                }
            }
            // facing the car: the fall clip falls backwards, away from it
            q.yaw = (-n.x).atan2(-n.z);
            q.edge = u32::MAX;
            q.fly = Fly { vel: v, roll: 0.0, rate, phase: 1, clock: 0.0, cool: 0.4, over, age: 0.0, peak: 0.0, y0: q.pos.y };
            q.pos += n * pen + Vec3::Y * 0.05;
            if best.is_none_or(|b| close > b.1) {
                best = Some((0, close, at));
            }
        }
        best
    }

    /// s14 hit14 QA: the thrown / lying peds: (index, pos, vel, phase, role, roll, peak, age, height above the ground)
    pub fn qa_fly(&self, world: &World) -> Vec<(usize, Vec3, Vec3, u8, u8, f32, f32, f32, f32)> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, p)| p.fly.phase != 0)
            .map(|(i, p)| {
                let g = world.height_near(p.pos.x, p.pos.z, p.pos.y + 0.5).unwrap_or(p.pos.y + 99.0); // s16 crash16: was f32::NAN (signaling NaN on the PSP)
                let r = |v: f32| (v * 100.0).round() / 100.0;
                (i, p.pos, p.fly.vel, p.fly.phase, p.role as u8, r(p.fly.roll), r(p.fly.peak), r(p.fly.age), r(p.pos.y - g))
            })
            .collect()
    }

    /// s16 crash16 QA (STILWATER_QA_DRIVE): the nearest standing / walking ped ahead of a car at
    /// `from` facing `f` (within `range` m and 60 deg), for the driving autopilot to aim at.
    pub fn qa_target(&self, from: Vec3, f: Vec3, range: f32) -> Option<Vec3> {
        self.list
            .iter()
            .filter(|p| p.role != Role::Dead && p.fly.phase == 0 && p.kind != KIND_SPEC)
            .filter_map(|p| {
                let d = Vec3::new(p.pos.x - from.x, 0.0, p.pos.z - from.z);
                let l = d.length();
                (l > 2.0 && l < range && d.dot(f) > 0.5 * l).then_some((l, p.pos))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }

    /// s14 hit14 QA: the last placed ped runs off the way it faces
    pub fn qa_run_last(&mut self) {
        if let Some(p) = self.list.last_mut() {
            p.role = Role::Run;
            p.t = 0.0;
            p.timer = 30.0;
            p.edge = u32::MAX;
        }
    }

    /// s14 hit14 QA: drop the thrown / dead peds (between the QA runs)
    pub fn qa_clear_hits(&mut self) {
        self.list.retain(|p| p.fly.phase == 0 && p.role != Role::Dead);
    }

    pub fn update(&mut self, world: &World, player: Vec3, view_yaw: f32, dt: f32) {
        self.trail_push(player, view_yaw); // s33 walk33
        if self.mission {
            return; // s8: the mission actors run in fight()
        }
        // population
        self.list.retain(|p| p.pos.distance(player) < DESPAWN && !(p.role == Role::Dead && p.timer <= 0.0));
        self.spawn_cool -= dt;
        if self.list.len() < MAX && self.spawn_cool <= 0.0 {
            self.spawn(world, player, view_yaw);
            self.spawn_cool = 0.4;
        }
        for i in 0..self.list.len() {
            let r = (self.rand(), self.rand());
            let mut p = self.list[i];
            p.timer -= dt;
            let speed = match p.role {
                Role::Walk => WALK_SPEED,
                Role::Run => RUN_SPEED * 0.8,
                Role::Flee => RUN_SPEED,
                _ => 0.0,
            };
            p.t += if STRIDE36 && speed > 0.0 { dt * self.stride(p.look, p.role, speed) } else { dt }; // s36 play36
            if p.fly.phase != 0 {
                Self::fly_step(world, &mut p, dt); // s14 hit14: off the sidewalk graph until back on its feet
                self.list[i] = p;
                continue;
            }
            if p.role == Role::Dead {
                self.list[i] = p;
                continue;
            }
            // state changes
            if p.timer <= 0.0 {
                p.t = 0.0;
                match p.role {
                    Role::Walk if r.0 < 0.3 => {
                        p.role = Role::Idle;
                        p.timer = 2.0 + r.1 * 4.0;
                    }
                    Role::Flee => {
                        p.role = Role::Walk;
                        p.timer = 5.0 + r.1 * 8.0;
                    }
                    _ => {
                        p.role = Role::Walk;
                        if p.edge == u32::MAX && self.walk.is_none() {
                            p.yaw += (r.1 - 0.5) * 2.0;
                        }
                        p.timer = 5.0 + r.1 * 8.0;
                    }
                }
            }
            let on_graph = self.walk.is_some() && p.role == Role::Walk;
            if speed > 0.0 && on_graph {
                self.follow(world, &mut p, speed, dt, r.1);
            } else if speed > 0.0 {
                let mut f = forward(p.yaw);
                if self.blocks_n > 0 && !old36() {
                    // s36 play36: running people go round a standing car, not through it
                    let ahead = p.pos + f * 5.0;
                    let way = self.way_round(p.pos, ahead);
                    let d = Vec3::new(way.x - p.pos.x, 0.0, way.z - p.pos.z);
                    if way != ahead && d.length_squared() > 1e-4 && !self.in_block(p.pos, BLOCK_R).is_some_and(|b| b.moving) {
                        f = d / d.length();
                        p.yaw = f.x.atan2(f.z);
                    }
                }
                let probe = p.pos + f * (RADIUS + 0.7);
                let next = p.pos + f * speed * dt;
                match (Self::ground(world, probe.x, probe.z, p.pos.y), Self::ground(world, next.x, next.z, p.pos.y)) {
                    (Some(_), Some(h)) => {
                        p.pos = Vec3::new(next.x, h, next.z);
                    }
                    _ => {
                        // wall or drop ahead: turn away (90..270 deg)
                        p.yaw += core::f32::consts::FRAC_PI_2 + r.0 * core::f32::consts::PI;
                    }
                }
                // keep off the player
                let d = Vec3::new(p.pos.x - player.x, 0.0, p.pos.z - player.z);
                if d.length() < 0.7 && (p.pos.y - player.y).abs() < 1.5 {
                    let push = if d.length_squared() > 1e-8 { d / d.length() } else { forward(p.yaw) } * (0.7 - d.length()); // s16 crash16: no normalize_or(ZERO)
                    if let Some(h) = Self::ground(world, p.pos.x + push.x, p.pos.z + push.z, p.pos.y) {
                        p.pos = Vec3::new(p.pos.x + push.x, h, p.pos.z + push.z);
                    }
                }
            }
            self.list[i] = p;
        }
    }

    /// Draw the peds in view (GE-skinned like the player). Returns the triangles drawn.
    pub unsafe fn draw(&mut self, planes: &[Vec4; 5], eye: Vec3) -> u32 {
        let mut tris = 0;
        let draw_far = crate::graphics::drive_ped_far(DRAW_FAR); // s21 gfx21 G1
        for i in 0..self.list.len() {
            let p = self.list[i];
            if self.hidden == Some(i) || self.hidden2 == Some(i) /* s18 miss18 */ || self.hidden3 == Some(i) /* s21 story21 */ {
                continue; // s17 miss17: Troy in the player's car
            }
            if p.pos.distance_squared(eye) > draw_far * draw_far || // s18 perf18: no sqrt // s21 gfx21 G1: driving LOD
                !planes.iter().all(|pl| pl.truncate().dot(p.pos + Vec3::Y) + pl.w > -1.2) || crate::graphics::body_cut(planes, p.pos, eye) /* s36 play36 */ {
                continue;
            }
            // s14 hit14: knocked down = the dead (fall) clip; getting up = it backwards
            let role = if p.role == Role::Down { Role::Dead } else { p.role };
            let len = self.clip_len(p.look, role);
            // one-shot fall: hold the last frame; loops wrap
            let one_shot = matches!(role, Role::Dead | Role::Punch1 | Role::Punch2 | Role::Flinch);
            let t = if p.fly.phase == 3 { (len - 0.001) * (p.fly.clock / GETUP).clamp(0.0, 1.0) } else if one_shot { p.t.min(len - 0.001) } else { p.t % len };
            let (lo, hi) = self.looks.split_at_mut(p.look);
            let look = &mut hi[0];
            let donor = look.donor.and_then(|d| lo.get(d)).map(|l| &l.body);
            let clip = look.clips[role as usize].or(look.clips[Role::Walk as usize]);
            if let Some(c) = clip {
                let t0 = unsafe { psp::sys::sceKernelGetSystemTimeWide() }; // s16 act16: pose time in the perf16 log
                look.body.pose_clip(donor, c, t);
                crate::perf16::add_peds_us((unsafe { psp::sys::sceKernelGetSystemTimeWide() } - t0) as u64);
            }
            let mut model = Mat4::from_translation(p.pos) * Mat4::from_rotation_y(p.yaw); // rig faces +Z; forward(yaw) = (sin, 0, cos)
            if p.fly.roll != 0.0 {
                // s14 hit14: tumbling head over heels about the hips
                model = model * Mat4::from_translation(Vec3::Y * HIP) * Mat4::from_rotation_x(p.fly.roll) * Mat4::from_translation(Vec3::Y * -HIP);
            }
            unsafe { crate::graphics::actor_shadow(&look.body, model, eye) }; // s31 cs31
            tris += unsafe { crate::graphics::draw_skinned(&look.body, model) };
        }
        tris
    }
}
