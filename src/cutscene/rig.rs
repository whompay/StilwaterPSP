// SPDX-License-Identifier: Apache-2.0
//! s31 cs31: cutscene light rig + mood: `cs/<name>_r.txt` (tools/cs_rig/cs_rig.py = the retail `_lightsets.xtbl`
//! character lights, the lights switched on per shot by the scene Lua, the character ambient; mood by eye).
//! Per actor and frame the lights that reach it are reduced to 3 GE directional lights (strongest first, the rest
//! goes into the ambient); a soft camera-side studio key fills in where retail has no light near the actor, and a
//! rim from behind separates dark clothes from the background. No per-frame allocations.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

use crate::float::FloatExt as _;
use crate::graphics::{ActorLights, CsMood};

struct Light {
    pos: Vec3,
    col: Vec3,
    start: f32,
    end: f32,
    /// actors (bit = index in the scene pak) this light leaves out
    skip: u32,
}

pub struct Rig {
    pub mood: CsMood,
    amb: Vec3,
    key: Vec3,
    kmin: f32,
    rim: Vec3,
    /// brightest an actor gets (ambient + lights, 1 = the texture as authored): pale skin burnt out without it
    cap: f32,
    lights: Vec<Light>,
    shots: Vec<Vec<u8>>,
}

fn lum(c: Vec3) -> f32 {
    c.x * 0.3 + c.y * 0.59 + c.z * 0.11
}

/// Insert a light by strength; what does not fit in the 3 slots goes into the ambient.
fn add(out: &mut ActorLights, lums: &mut [f32; 3], mut dir: Vec3, mut col: Vec3) {
    let mut l = lum(col);
    for k in 0..3 {
        if l > lums[k] {
            core::mem::swap(&mut l, &mut lums[k]);
            core::mem::swap(&mut dir, &mut out.dir[k]);
            core::mem::swap(&mut col, &mut out.col[k]);
        }
    }
    out.amb += col * 0.3;
}

impl Rig {
    /// Parse the text; None on anything odd (the scene then plays with the old single light).
    pub fn parse(txt: &str) -> Option<Rig> {
        let mut lines = txt.lines();
        if lines.next()?.trim() != "SWCR 1" {
            return None;
        }
        let mut rig: Option<Rig> = None;
        for l in lines {
            let mut w = l.split_whitespace();
            let Some(kind) = w.next() else { continue };
            let mut v = [0.0f32; 20];
            let mut n = 0;
            if kind == "shot" {
                let r = rig.as_mut()?;
                let i: usize = w.next()?.parse().ok()?;
                if i != r.shots.len() || i > 512 {
                    return None;
                }
                let nl = r.lights.len();
                r.shots.push(w.filter_map(|x| x.parse::<u8>().ok()).filter(|&x| (x as usize) < nl).collect());
                continue;
            }
            let mut skip = 0u32;
            for (k, x) in w.enumerate() {
                if kind == "light" && k == 8 {
                    skip = x.parse().ok()?;
                    break;
                }
                let f: f32 = x.parse().ok()?;
                if !f.is_finite() || n >= v.len() {
                    return None;
                }
                v[n] = f;
                n += 1;
            }
            let c = |i: usize| Vec3::new(v[i], v[i + 1], v[i + 2]);
            match kind {
                "mood" if n == 18 => {
                    rig = Some(Rig { mood: CsMood { tint: c(0), fog: c(3) / 255.0, near: v[6], far: v[7].max(v[6] + 5.0), sky: c(8) }, amb: c(11), key: c(14), kmin: v[17], rim: Vec3::ZERO, cap: 2.0, lights: Vec::new(), shots: Vec::new() });
                }
                "rim" if n == 3 => rig.as_mut()?.rim = c(0),
                "cap" if n == 1 => rig.as_mut()?.cap = v[0].max(0.2),
                "light" if n == 8 => {
                    let r = rig.as_mut()?;
                    if r.lights.len() >= 64 {
                        return None;
                    }
                    r.lights.push(Light { pos: c(0), col: c(3), start: v[6], end: v[7].max(v[6] + 0.01), skip });
                }
                _ => return None,
            }
        }
        rig.filter(|r| !r.shots.is_empty())
    }

    pub fn load(name: &str) -> Option<Rig> {
        let f = super::File::open(&format!("cs/{name}_r.txt"))?;
        let size = f.size();
        if !(16..=32 * 1024).contains(&size) {
            return None;
        }
        let mut b = alloc::vec![0u8; size];
        if !f.read_at(0, &mut b) {
            return None;
        }
        let r = String::from_utf8(b).ok().and_then(|t| Rig::parse(&t));
        match &r {
            Some(r) => crate::frontend::log(&format!("rtcs {name}: rig {} lights, {} shots (s31 cs31)", r.lights.len(), r.shots.len())),
            None => crate::frontend::log(&format!("rtcs {name}: cs/{name}_r.txt invalid - old lighting")),
        }
        r
    }

    /// The GE lights of actor `i` (its chest / head at `at`) in shot `shot`, camera at `eye` looking along `fwd`.
    pub fn actor(&self, shot: usize, i: usize, player: bool, at: Vec3, eye: Vec3, fwd: Vec3) -> ActorLights {
        let mut out = ActorLights { amb: self.amb, dir: [Vec3::Y; 3], col: [Vec3::ZERO; 3], n: 0, near: (at - eye).length_squared() < 100.0 };
        let mut lums = [0.0f32; 3];
        if let Some(sh) = self.shots.get(shot.min(self.shots.len() - 1)) {
            for &li in sh {
                let l = &self.lights[li as usize];
                if i < 32 && l.skip >> i & 1 != 0 {
                    continue;
                }
                let d = l.pos - at;
                let dist = d.length();
                if dist >= l.end {
                    continue;
                }
                // retail / 3ds Max far attenuation: flat to the start, linear to the end
                let a = if dist <= l.start { 1.0 } else { 1.0 - (dist - l.start) / (l.end - l.start) };
                add(&mut out, &mut lums, d / dist.max(0.05), l.col * a);
            }
        }
        let back = (eye - at).normalize_or_zero();
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        // studio key from the camera's upper left where the scene's own lights leave the actor dark
        // (lights behind the actor do not help the side the camera sees)
        let have = (0..3).map(|k| lums[k] * ((out.dir[k].dot(back) + 0.25) / 1.25).max(0.0)).sum::<f32>();
        if have < self.kmin {
            add(&mut out, &mut lums, (back * 0.62 - right * 0.62 + Vec3::Y * 0.48).normalize_or_zero(), self.key * (self.kmin - have));
        }
        // rim from behind, upper right
        if lum(self.rim) > 0.01 {
            add(&mut out, &mut lums, (right * 0.55 - back * 0.65 + Vec3::Y * 0.52).normalize_or_zero(), self.rim);
        }
        let total = lum(out.amb) + lums[0] + 0.5 * (lums[1] + lums[2]);
        let cap = if player { self.cap * 0.88 } else { self.cap };
        if total > cap {
            let k = cap / total;
            out.amb *= k;
            for c in out.col.iter_mut() {
                *c *= k;
            }
        }
        out.n = lums.iter().filter(|&&l| l > 0.03).count() as u8;
        out
    }
}
