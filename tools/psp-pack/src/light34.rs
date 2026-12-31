// SPDX-License-Identifier: Apache-2.0
//! s34 light34 (USER: "sexify it a bit without sacrificing performance too much"): `psp-pack <packs> relight <in dir>[;<in dir 2>..] <out dir>`
//! recolours the vertices of the FINISHED paks (stilwater props walls church interiors). Same geometry, vertex counts, offsets and
//! file sizes; only the 5650 vertex colours and one header flag change, so it costs nothing on the PSP and can always run last.
//!
//! The old bake is one grey value l = 0.50 + 0.18 sky + 0.42 sun (main.rs light()). New colour = (A + B * l') * occlusion, per channel:
//! l' = l without its sun part where the sun is blocked, A / B so that a wall in the shade gets SHADE (cool) and flat ground in the sun gets
//! SUNLIT (warm). Hues = retail time_of_day.xtbl Midday1 (Level_Ambient 103/113/129, Tod_Light 200/173/157), strengths by eye. The ramp is
//! linear, so cutscenes undo it in the GE (graphics.rs L34_*: emissive + ambient) and keep their look.
//! Colours go up to 2.0: stored halved, the header flag FLAG makes the PSP draw them in the GE's 2x texture mode.
//! Occlusion = rays over a 1 m height field of the city's own `_al` layer (sun shadow of buildings and decks, open sky, tree crowns).
//! Interiors, the church inside and the highway tunnel keep their old light (halved for the 2x mode).
use sr_formats::vpp::PackSet;

/// Written to header +56 (SWP1) / +28 (SWW1): colours are half of the wanted value.
pub const FLAG: u32 = 0x3433_4c31;
const SHADE_L: f32 = 0.59;
/// Same sun as main.rs light() and graphics.rs SUN.
const SUN: [f32; 3] = [0.45, 0.78, 0.43];

/// x0, z0, x1, z1: church steps (tss01_scene01..03) and the tss_intro alley (cameras of all QA shots, s31 / s32 logs).
const CUTSCENES: [[f32; 4]; 2] = [[728.0, 84.0, 748.0, 107.0], [500.0, 250.0, 600.0, 335.0]];

fn env3(n: &str, d: [f32; 3]) -> [f32; 3] {
    let v: Vec<f32> = std::env::var(n).map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
    v.try_into().unwrap_or(d)
}
fn env1(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
}

struct Field {
    o: [i32; 2],
    w: usize,
    h: usize,
    /// highest surface per 1 m cell (f32::MIN = nothing)
    top: Vec<f32>,
    /// tree crowns: shade 0..1 on the ground (moved along the sun) and right below the crown, and the height they start at
    crown: Vec<f32>,
    under: Vec<f32>,
    base: Vec<f32>,
}

impl Field {
    fn at(&self, x: f32, z: f32) -> Option<usize> {
        let (i, k) = (x.floor() as i32 - self.o[0], z.floor() as i32 - self.o[1]);
        (i >= 0 && k >= 0 && (i as usize) < self.w && (k as usize) < self.h).then(|| k as usize * self.w + i as usize)
    }
    fn top(&self, x: f32, z: f32) -> f32 {
        self.at(x, z).map_or(f32::MIN, |i| self.top[i])
    }
    fn put(&mut self, x: f32, y: f32, z: f32) {
        if let Some(i) = self.at(x, z) {
            self.top[i] = self.top[i].max(y);
        }
    }
    fn raster(&mut self, t: [[f32; 3]; 3]) {
        // edges (walls have no area from above), then the inside
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let n = ((b[0] - a[0]).hypot(b[2] - a[2]) / 0.5).ceil().max(1.0) as usize;
            for s in 0..=n {
                let f = s as f32 / n as f32;
                self.put(a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f);
            }
        }
        let [a, b, c] = t;
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-3 {
            return;
        }
        let r = |k: usize| (a[k].min(b[k]).min(c[k]).floor() as i32, a[k].max(b[k]).max(c[k]).floor() as i32);
        let ((x0, x1), (z0, z1)) = (r(0), r(2));
        for z in z0..=z1 {
            for x in x0..=x1 {
                let (px, pz) = (x as f32 + 0.5, z as f32 + 0.5);
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                if w1 >= 0.0 && w2 >= 0.0 && w1 + w2 <= 1.0 {
                    self.put(px, a[1] + (b[1] - a[1]) * w1 + (c[1] - a[1]) * w2, pz);
                }
            }
        }
    }
    /// A crown disc: ground shade moved away from the sun, `under` = straight below.
    fn tree(&mut self, c: [f32; 3], r: f32, lo: f32, hi: f32) {
        let mid = (lo + hi) * 0.5 - c[1];
        let off = [-SUN[0] / SUN[1] * mid, -SUN[2] / SUN[1] * mid];
        let r = r.clamp(0.5, 14.0);
        for (which, cx, cz) in [(0, c[0] + off[0], c[2] + off[1]), (1, c[0], c[2])] {
            let n = r.ceil() as i32 + 2;
            for dz in -n..=n {
                for dx in -n..=n {
                    let (x, z) = (cx.floor() + dx as f32 + 0.5, cz.floor() + dz as f32 + 0.5);
                    let s = 1.0 - smooth(0.55 * r, r + 1.5, (x - cx).hypot(z - cz));
                    if s <= 0.0 {
                        continue;
                    }
                    let Some(i) = self.at(x, z) else { continue };
                    let m = if which == 0 { &mut self.crown[i] } else { &mut self.under[i] };
                    *m = m.max(s);
                    self.base[i] = self.base[i].max(lo);
                }
            }
        }
    }
    /// Is the way to the sun from `p` blocked by the city?
    fn sun_blocked(&self, p: [f32; 3], start: f32) -> bool {
        let h = SUN[0].hypot(SUN[2]);
        let (dx, dz, up) = (SUN[0] / h, SUN[2] / h, SUN[1] / h);
        let mut t = start;
        while t < 90.0 {
            if self.top(p[0] + dx * t, p[2] + dz * t) > p[1] + up * t {
                return true;
            }
            t += if t < 12.0 { 0.8 } else { 1.6 };
        }
        false
    }
    /// Open sky 0..1 from `p` (8 directions; with `n` only the half in front of a wall).
    fn sky(&self, p: [f32; 3], n: Option<[f32; 2]>) -> f32 {
        let (mut s, mut w) = (0.0, 0.0);
        for k in 0..8 {
            let a = (k as f32 + 0.5) * std::f32::consts::FRAC_PI_4;
            let d = [a.cos(), a.sin()];
            if n.is_some_and(|n| n[0] * d[0] + n[1] * d[1] < 0.15) {
                continue;
            }
            let mut m = 0.0f32;
            for t in [1.3f32, 2.4, 4.0, 6.5, 10.0, 15.0, 22.0, 32.0] {
                m = m.max((self.top(p[0] + d[0] * t, p[2] + d[1] * t) - p[1]) / t);
            }
            s += 1.0 - m / (1.0 + m * m).sqrt();
            w += 1.0;
        }
        if w > 0.0 { s / w } else { 1.0 }
    }
    /// (sun 0..1, sky 0..1) for a vertex with the averaged face normal `n`.
    fn vis(&self, p: [f32; 3], n: [f32; 3]) -> (f32, f32) {
        const DISC: [[f32; 2]; 13] = [[0.0, 0.0], [0.45, 0.1], [-0.4, 0.2], [0.05, -0.5], [-0.1, 0.5], [0.9, -0.2], [0.65, 0.65], [0.1, 0.95], [-0.6, 0.75], [-0.95, 0.05], [-0.7, -0.65], [0.0, -0.95], [0.7, -0.7]];
        let nh = n[0].hypot(n[2]);
        let (mut sun, mut sky, mut cnt) = (0.0, 0.0, 0.0);
        if n[1].abs() > 0.5 || nh < 0.2 {
            // ground, roofs, undersides: a soft disc of 2.6 m (the vertices are 2..8 m apart)
            let r = 2.6;
            for (k, d) in DISC.iter().enumerate() {
                let q = [p[0] + d[0] * r, p[1] + 0.4, p[2] + d[1] * r];
                let roofed = self.top(q[0], q[2]) > p[1] + 2.2;
                if !roofed && !self.sun_blocked(q, 0.8) {
                    sun += 1.0;
                }
                if k < 5 {
                    sky += if roofed { 0.25 } else { self.sky(q, None) };
                    cnt += 1.0;
                }
            }
            (sun / 13.0, sky / cnt)
        } else {
            // walls: start in front of the wall (its own cells are as high as its roof)
            let f = [n[0] / nh, n[2] / nh];
            for (k, d) in DISC.iter().enumerate() {
                let y = p[1] + 0.3 + d[1] * 1.2;
                let q = |out: f32| [p[0] + f[0] * out - f[1] * d[0] * 2.0, y, p[2] + f[1] * out + f[0] * d[0] * 2.0];
                let mut a = q(1.5);
                let mut roofed = self.top(a[0], a[2]) > y + 1.5;
                if roofed {
                    a = q(2.6);
                    roofed = self.top(a[0], a[2]) > y + 1.5;
                }
                if !roofed && !self.sun_blocked(a, 0.5) {
                    sun += 1.0;
                }
                if k < 5 {
                    sky += if roofed { 0.3 } else { self.sky(a, Some(f)) };
                    cnt += 1.0;
                }
            }
            (sun / 13.0, sky / cnt)
        }
    }
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---- s36 look36: sunlit white roofs, pavements and signs were lit to 1.38 x a texture that is already 0.8..0.95 = one flat
// white area (USER's shots: Forgive and Forget, its forecourt). Per vertex the light is held back where light x texture would
// leave 0.70: a soft shoulder that never gets past 0.96, so that the texture's own pattern stays. Dark and mid textures keep
// their light. PSP_L36=0 = old.
fn l36_on() -> bool {
    std::env::var("PSP_L36").map_or(true, |v| v.trim() != "0")
}
fn shoulder(x: f32) -> f32 {
    const K: f32 = 0.70;
    const R: f32 = 0.26;
    if x <= K { x } else { K + R * (1.0 - (-(x - K) / R).exp()) }
}
/// Small picture of a finished texture; `None` = never bright enough to matter.
struct Img {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
    hot: bool,
}
impl Img {
    fn new(b: &[u8], lv: usize, clut: usize, w: usize, h: usize, bpp4: bool, all: bool) -> Option<Img> {
        let rb = (if bpp4 { w / 2 } else { w }).max(16) / 16;
        let px: Vec<[u8; 4]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let bx = if bpp4 { x / 2 } else { x };
                let v = b[lv + (bx / 16 + y / 8 * rb) * 128 + bx % 16 + y % 8 * 16];
                let v = if !bpp4 { v } else if x & 1 == 1 { v >> 4 } else { v & 15 } as usize;
                [0, 1, 2, 3].map(|k| b[clut + v * 4 + k])
            })
            .collect();
        let hot = px.iter().filter(|p| p[3] > 127 && p[0].max(p[1]).max(p[2]) > 127).count();
        let hot = hot * 20 > px.len();
        (hot || all).then_some(Img { w, h, px, hot })
    }
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        let f = |x: f32, n: usize| ((x - x.floor()) * n as f32) as usize % n;
        self.px[f(v, self.h) * self.w + f(u, self.w)].map(|c| c as f32 / 255.0)
    }
}
/// The colour most of a triangle shows (the brighter half of the samples without the brightest fifth: painted lines stay out), its mean colour.
fn seen(im: &Img, uv: [[f32; 2]; 3]) -> ([f32; 3], [f32; 3]) {
    const N: usize = 6;
    let mut l = [[0f32; 4]; N * (N + 1) / 2];
    let mut n = 0;
    for i in 0..N {
        for j in 0..N - i {
            let (b, c) = ((i as f32 + 0.33) / N as f32, (j as f32 + 0.33) / N as f32);
            let q = [0, 1].map(|k| uv[0][k] * (1.0 - b - c) + uv[1][k] * b + uv[2][k] * c);
            let p = im.at(q[0], q[1]);
            if p[3] > 0.5 {
                l[n] = p;
                n += 1;
            }
        }
    }
    if n == 0 {
        return ([0.0; 3], [0.0; 3]);
    }
    l[..n].sort_by(|a, b| (a[0] + a[1] + a[2]).total_cmp(&(b[0] + b[1] + b[2])));
    let (a, z) = (n / 2, (n * 4 / 5).max(n / 2 + 1));
    ([0, 1, 2].map(|k| l[a..z].iter().map(|p| p[k]).sum::<f32>() / (z - a) as f32), [0, 1, 2].map(|k| l[..n].iter().map(|p| p[k]).sum::<f32>() / n as f32))
}

struct Look {
    a: [f32; 3],
    b: [f32; 3],
    /// colour factor with no open sky at all, floor of the sun part in a shadow, sun lost under a crown
    ao: f32,
    shadow: f32,
    crown: f32,
}

struct Baker {
    f: Field,
    look: Look,
    memo: std::collections::HashMap<[i32; 6], (f32, f32)>,
    stat: [f64; 4],
}

impl Baker {
    /// 0..1: `p` is inside a building of the height field (rooms of church.pak / the store shells: old light).
    fn roofed(&self, p: [f32; 3], n: [f32; 3]) -> f32 {
        let nh = n[0].hypot(n[2]);
        let hit = |x: f32, z: f32| if self.f.top(x, z) > p[1] + 2.6 { 1.0f32 } else { 0.0 };
        if n[1].abs() < 0.5 && nh > 0.2 {
            return hit(p[0] + n[0] / nh * 1.6, p[2] + n[2] / nh * 1.6) * hit(p[0] + n[0] / nh * 2.8, p[2] + n[2] / nh * 2.8);
        }
        [[1.2, 0.0], [-1.2, 0.0], [0.0, 1.2], [0.0, -1.2]].iter().map(|d| hit(p[0] + d[0], p[2] + d[1])).sum::<f32>() / 4.0
    }

    fn colour(&mut self, p: [f32; 3], n: [f32; 3], l: f32, wall_base: bool, rooms: bool, tex: [f32; 3], tint: [f32; 3]) -> u16 {
        let key = [(p[0] * 4.0).round() as i32, (p[1] * 4.0).round() as i32, (p[2] * 4.0).round() as i32, (n[0] * 3.0).round() as i32, (n[1] * 3.0).round() as i32, (n[2] * 3.0).round() as i32];
        let (sun, sky) = match self.memo.get(&key) {
            Some(v) => *v,
            None => {
                let v = self.f.vis(p, n);
                self.memo.insert(key, v);
                v
            }
        };
        let (mut sun, mut sky) = (sun, sky);
        if let Some(i) = self.f.at(p[0], p[2]) {
            if p[1] < self.f.base[i] - 0.3 {
                sun *= 1.0 - self.look.crown * self.f.crown[i];
                sky *= 1.0 - 0.35 * self.f.under[i];
            }
        }
        let sun_part = (l - 0.5 - 0.09 * (1.0 + n[1])).clamp(0.0, 0.42);
        let mut l1 = l - sun_part * (1.0 - self.look.shadow) * (1.0 - sun);
        let mut k = self.look.ao + (1.0 - self.look.ao) * smooth(0.0, 0.85, sky);
        if wall_base && n[1].abs() < 0.5 {
            // contact: the foot of a wall (ground = the height field in front of it)
            let nh = n[0].hypot(n[2]).max(0.2);
            let g = self.f.top(p[0] + n[0] / nh * 1.8, p[2] + n[2] / nh * 1.8);
            if g > p[1] - 6.0 && g < p[1] + 1.5 {
                k *= 0.80 + 0.20 * smooth(0.0, 2.6, p[1] - g);
            }
        }
        // where the real-time cutscenes play: no shadows / occlusion, so that the GE can undo the ramp exactly there
        let mut zone = 0.0f32;
        for r in CUTSCENES {
            let d = (r[0] - p[0]).max(p[0] - r[2]).max(0.0).hypot((r[1] - p[2]).max(p[2] - r[3]).max(0.0));
            let z = 1.0 - smooth(0.0, 9.0, d);
            zone = zone.max(z);
            k += (1.0 - k) * z;
            l1 += (l - l1) * z;
        }
        self.stat[0] += 1.0;
        self.stat[1] += sun as f64;
        self.stat[2] += sky as f64;
        self.stat[3] += k as f64;
        // the tunnel keeps its own light
        let c = crate::tunnel::covered(p).max(if rooms { self.roofed(p, n) * (1.0 - zone) } else { 0.0 });
        let rgb = [0, 1, 2].map(|i| {
            let new = (self.look.a[i] + self.look.b[i] * l1) * k;
            let v = (new + (l - new) * c) * tint[i];
            let x = v * tex[i]; // s36 look36
            if x > 0.70 { v + (v * shoulder(x) / x - v) * (1.0 - zone) * (1.0 - c) } else { v }
        });
        if tex.iter().zip(rgb).any(|(t, v)| t * v > 0.5) { pack_hue(rgb) } else { pack2x(rgb) } // s36 look36
    }
}

/// s36 look36: 5650 steps are 6.5 % of red / blue and 3.2 % of green: on white walls each vertex got its own pink or cyan
/// cast. Of the eight roundings the one with the smallest colour cast (and brightness error) wins.
fn pack_hue(c: [f32; 3]) -> u16 {
    let m = [31.0f32, 63.0, 31.0];
    let v = [0, 1, 2].map(|i| c[i].clamp(0.0, 2.0) * 0.5 * m[i]);
    let mut best = (f32::MAX, 0u16);
    for k in 0..8u32 {
        let q = [0, 1, 2].map(|i| if k >> i & 1 == 1 { v[i].ceil() } else { v[i].floor() });
        let d = [0, 1, 2].map(|i| (q[i] - v[i]) / m[i]);
        let e = 1.5 * (0.3 * d[0] + 0.6 * d[1] + 0.1 * d[2]).powi(2) + (d[0] - d[1]).powi(2) + (d[2] - d[1]).powi(2) + 0.5 * (d[0] - d[2]).powi(2);
        if e < best.0 {
            best = (e, q[0] as u16 | (q[1] as u16) << 5 | (q[2] as u16) << 11);
        }
    }
    best.1
}

fn pack2x(c: [f32; 3]) -> u16 {
    let q = |v: f32, m: f32| (v.clamp(0.0, 2.0) * 0.5 * m).round() as u16;
    q(c[0], 31.0) | q(c[1], 63.0) << 5 | q(c[2], 31.0) << 11
}

fn u32at(b: &[u8], a: usize) -> u32 {
    u32::from_le_bytes(b[a..a + 4].try_into().unwrap())
}
fn f32at(b: &[u8], a: usize) -> f32 {
    f32::from_bits(u32at(b, a))
}
fn u16at(b: &[u8], a: usize) -> u16 {
    u16::from_le_bytes(b[a..a + 2].try_into().unwrap())
}

/// Triangles (index triples, alpha) of a record's batches: (first index, count, alpha).
struct Rec {
    c: [f32; 3],
    h: [f32; 3],
    vo: usize,
    vn: usize,
    io: usize,
    bat: Vec<(usize, usize, bool)>,
    /// s36 look36: texture and UV scale per batch
    tex: Vec<(usize, f32)>,
    near: f32,
}

impl Rec {
    fn pos(&self, b: &[u8], i: usize) -> [f32; 3] {
        let a = self.vo + i * 12 + 6;
        [0, 1, 2].map(|k| u16at(b, a + k * 2) as i16 as f32 / 32767.0 * self.h[k] + self.c[k])
    }
}

/// Records of a SWP1 pak that starts at `s` in `b` (offsets relative to s).
fn recs(b: &[u8], s: usize) -> Vec<Rec> {
    let v2 = u32at(b, s + 4) >= 2;
    let (cn, co, bo) = (u32at(b, s + 16) as usize, s + u32at(b, s + 20) as usize, s + u32at(b, s + 28) as usize);
    (0..cn)
        .map(|i| {
            let a = co + i * if v2 { 64 } else { 48 };
            let v = |k: usize| f32at(b, a + k * 4);
            let (fb, bc) = (u32at(b, a + 36) as usize, u32at(b, a + 40) as usize);
            let bat = (fb..fb + bc).map(|x| (u32at(b, bo + x * 16 + 8) as usize, u32at(b, bo + x * 16 + 12) as usize, u16at(b, bo + x * 16 + 2) & 1 != 0)).collect();
            let tex = (fb..fb + bc).map(|x| (u16at(b, bo + x * 16) as usize, f32at(b, bo + x * 16 + 4))).collect(); // s36 look36
            Rec { tex, c: [v(0), v(1), v(2)], h: [v(3), v(4), v(5)], vo: s + u32at(b, a + 24) as usize, vn: u32at(b, a + 28) as usize, io: s + u32at(b, a + 32) as usize, bat, near: if v2 { v(13) } else { 0.0 } }
        })
        .collect()
}

/// Recolour one record. `grey` = keep the old light.
fn relight_rec(b: &mut [u8], r: &Rec, bk: &mut Baker, grey: bool, wall_base: bool, rooms: bool, imgs: &[Option<Img>], roofs: Option<&crate::roof36::Roofs>, is_roof: &[bool]) {
    // s36 look36: what the texture shows round each vertex (mean over the faces of one texture that meet there)
    let mut seen_v = vec![[0f32; 3]; r.vn];
    let mut tint_v = vec![[1f32; 3]; r.vn]; // + true / shown colour of far roofs
    if !grey && r.tex.iter().any(|t| imgs.get(t.0).is_some_and(|i| i.is_some())) {
        let mut at: std::collections::HashMap<(usize, [i32; 3]), ([f32; 3], f32, [f32; 3], f32)> = Default::default();
        let q = |p: [f32; 3]| p.map(|v| (v * 8.0).round() as i32);
        for pass in 0..2 {
            for (&(first, n, alpha), &(tex, us)) in r.bat.iter().zip(&r.tex) {
                let Some(Some(im)) = imgs.get(tex) else { continue };
                let roofs = if alpha || !is_roof[tex] { None } else { roofs };
                if !im.hot && roofs.is_none() { continue }
                for t in (first..first + n).step_by(3) {
                    let i = [0, 1, 2].map(|k| u16at(b, r.io + (t + k) * 2) as usize);
                    let p = i.map(|i| r.pos(b, i));
                    if pass == 1 {
                        // only faces that look up take the roof tint (walls share the corner points)
                        let (u, w) = ([0, 1, 2].map(|k| p[1][k] - p[0][k]), [0, 1, 2].map(|k| p[2][k] - p[0][k]));
                        let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                        let up = c[1] > 0.6 * (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
                        for k in 0..3 {
                            let (c, w, t, tw) = at[&(tex, q(p[k]))];
                            for j in 0..3 {
                                seen_v[i[k]][j] = seen_v[i[k]][j].max(c[j] / w);
                                if up && tw > 0.0 { tint_v[i[k]][j] = t[j] / tw; }
                            }
                        }
                        continue;
                    }
                    let uv = i.map(|i| [0, 2].map(|o| u16at(b, r.vo + i * 12 + o) as f32 / 32768.0 * us));
                    let (u, w) = ([0, 1, 2].map(|k| p[1][k] - p[0][k]), [0, 1, 2].map(|k| p[2][k] - p[0][k]));
                    let ar = ((u[1] * w[2] - u[2] * w[1]).powi(2) + (u[2] * w[0] - u[0] * w[2]).powi(2) + (u[0] * w[1] - u[1] * w[0]).powi(2)).sqrt() + 1e-4;
                    let (c, mean) = seen(im, uv);
                    let up = u[2] * w[0] - u[0] * w[2] > 0.6 * ar;
                    let tint = roofs.filter(|_| up).and_then(|f| f.colour(p)).map(|t| [0, 1, 2].map(|k| ((t[k] + 0.02) / (mean[k] + 0.02)).clamp(0.2, 2.0)));
                    for k in 0..3 {
                        let e = at.entry((tex, q(p[k]))).or_insert(([0.0; 3], 0.0, [0.0; 3], 0.0));
                        for j in 0..3 {
                            e.0[j] += c[j] * ar;
                        }
                        e.1 += ar;
                        if let Some(t) = tint {
                            for j in 0..3 {
                                e.2[j] += t[j] * ar;
                            }
                            e.3 += ar;
                        }
                    }
                }
            }
        }
    }
    let pos: Vec<[f32; 3]> = (0..r.vn).map(|i| r.pos(b, i)).collect();
    let mut nrm = vec![[0.0f32; 3]; r.vn];
    if !grey {
        for &(first, n, _) in &r.bat {
            for t in (first..first + n).step_by(3) {
                let i = [0, 1, 2].map(|k| u16at(b, r.io + (t + k) * 2) as usize);
                let [p, q, s] = i.map(|i| pos[i]);
                let (u, w) = ([0, 1, 2].map(|k| q[k] - p[k]), [0, 1, 2].map(|k| s[k] - p[k]));
                let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                let l = c.iter().map(|x| x * x).sum::<f32>().sqrt();
                if l > 1e-9 {
                    for v in i {
                        for k in 0..3 {
                            nrm[v][k] += c[k] / l;
                        }
                    }
                }
            }
        }
    }
    let in_church = |p: [f32; 3]| (crate::church::HIDE[0]..crate::church::HIDE[2]).contains(&p[0]) && (crate::church::HIDE[1]..crate::church::HIDE[3]).contains(&p[2]);
    for i in 0..r.vn {
        let rooms = rooms || (!wall_base && in_church(pos[i])); // props in the church
        let a = r.vo + i * 12 + 4;
        let l = (u16at(b, a) >> 5 & 63) as f32 / 63.0;
        let col = if grey {
            pack2x([l; 3])
        } else {
            let n = nrm[i];
            let m = n.iter().map(|x| x * x).sum::<f32>().sqrt();
            let n = if m > 1e-6 { n.map(|x| x / m) } else { [0.0, 1.0, 0.0] };
            bk.colour(pos[i], n, l, wall_base, rooms, seen_v[i], tint_v[i])
        };
        b[a..a + 2].copy_from_slice(&col.to_le_bytes());
    }
}

/// s36 look36: the bright textures of a SWP1 section.
fn images(b: &[u8], s: usize, all: bool) -> Vec<Option<Img>> {
    if !l36_on() {
        return Vec::new();
    }
    let (n, to) = (u32at(b, s + 8) as usize, s + u32at(b, s + 12) as usize);
    (0..n)
        .map(|i| {
            let a = to + i * 32;
            Img::new(b, s + u32at(b, a + 12) as usize, s + u32at(b, a + 8) as usize, u16at(b, a) as usize, u16at(b, a + 2) as usize, b[a + 5] & 2 != 0, all)
        })
        .collect()
}

pub fn run(packs: &PackSet, dir_in: &str, dir_out: &str) {
    let t0 = std::time::Instant::now();
    let read = |n: &str| dir_in.split(';').find_map(|d| std::fs::read(format!("{d}/{n}.pak")).ok()); // first folder that has it
    let mut city = read("stilwater").expect("stilwater.pak in the in dir (its geometry casts the shadows)");
    let rs = recs(&city, 0);
    // ---- height field: solid batches of the coarse (= whole city once) records
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for r in &rs {
        for (k, j) in [(0, 0), (1, 2)] {
            lo[k] = lo[k].min(r.c[j] - r.h[j]);
            hi[k] = hi[k].max(r.c[j] + r.h[j]);
        }
    }
    let o = lo.map(|v| v.floor() as i32 - 2);
    let (w, h) = ((hi[0].ceil() as i32 + 2 - o[0]) as usize, (hi[1].ceil() as i32 + 2 - o[1]) as usize);
    let mut f = Field { o, w, h, top: vec![f32::MIN; w * h], crown: vec![0.0; w * h], under: vec![0.0; w * h], base: vec![f32::MIN; w * h] };
    let mut cast = 0usize;
    for r in rs.iter().filter(|r| r.near > 0.0) {
        for &(first, n, alpha) in &r.bat {
            if alpha {
                continue;
            }
            for t in (first..first + n).step_by(3) {
                f.raster([0, 1, 2].map(|k| r.pos(&city, u16at(&city, r.io + (t + k) * 2) as usize)));
                cast += 1;
            }
        }
    }
    // ---- tree crowns
    let mut models = crate::trees::Models::new(packs);
    let (mut trees, mut small) = (0usize, 0usize);
    for base in crate::fine::exterior_bases(packs) {
        let Ok(d) = packs.read(&format!("{base}.bbchunk_xbox2")) else { continue };
        for (hash, xf) in crate::trees::placements(&d) {
            let Some(m) = models.get(packs, hash) else { continue };
            let s = xf.transform_vector3(glam::Vec3::Y).length();
            let c = xf.w_axis;
            let r = (if m.imp.is_some() { m.imp_half } else { (m.cmax.x - m.cmin.x).max(m.cmax.z - m.cmin.z) * 0.5 }) * s * 0.85;
            let (lo, hi) = (c.y + m.cmin.y.max(m.cmax.y * 0.25) * s, c.y + m.cmax.y * s);
            if hi - c.y < 3.5 {
                small += 1;
                continue;
            }
            f.tree([c.x, c.y, c.z], r, lo, hi);
            trees += 1;
        }
    }
    println!("light34: field {w}x{h} m, {cast} casting tris, {trees} crowns ({small} small ones skipped), {:.1}s", t0.elapsed().as_secs_f32());
    let (shade, lit) = (env3("PSP_L34_SHADE", [0.64, 0.665, 0.70]), env3("PSP_L34_SUN", [1.38, 1.31, 1.20]));
    let b = [0, 1, 2].map(|k| (lit[k] - shade[k]) / (1.0 - SHADE_L));
    let a = [0, 1, 2].map(|k| shade[k] - b[k] * SHADE_L);
    println!("light34: colour = {a:.4?} + {b:.4?} * l  (graphics.rs L34_A / L34_B must match)");
    let look = Look { a, b, ao: env1("PSP_L34_AO", 0.60), shadow: env1("PSP_L34_SHADOW", 0.12), crown: env1("PSP_L34_CROWN", 0.62) };
    let mut bk = Baker { f, look, memo: Default::default(), stat: [0.0; 4] };
    let _ = std::fs::create_dir_all(dir_out);
    let mut done = |name: &str, b: Vec<u8>, bk: &mut Baker| {
        std::fs::write(format!("{dir_out}/{name}.pak"), &b).expect("write");
        let n = bk.stat[0].max(1.0);
        println!("light34: {name}.pak {} B, {} vertices, mean sun {:.2} sky {:.2} occlusion {:.2}, {:.1}s", b.len(), bk.stat[0], bk.stat[1] / n, bk.stat[2] / n, bk.stat[3] / n, t0.elapsed().as_secs_f32());
        bk.stat = [0.0; 4];
        bk.memo.clear();
    };
    let roofs = (l36_on() && crate::roof36::on()).then(|| crate::roof36::Roofs::new(packs, o, w, h)); // s36 look36
    println!("roof36: {} , {:.1}s", roofs.is_some(), t0.elapsed().as_secs_f32());
    // roofs only: textures that also stand on walls or lie mostly high up; streets on a slope must keep their light
    // and are atlases: under 14 texels a metre (facade.rs' rule; streets, grass and rock tile with dozens)
    let mut use_ = vec![[0f32; 4]; 1 << 16]; // wall, up, up and high, texels
    for r in &recs(&city, 0) {
        for (&(first, n, alpha), &(tex, us)) in r.bat.iter().zip(&r.tex) {
            if alpha {
                continue;
            }
            for t in (first..first + n).step_by(3) {
                let p = [0, 1, 2].map(|k| r.pos(&city, u16at(&city, r.io + (t + k) * 2) as usize));
                let (u, w) = ([0, 1, 2].map(|k| p[1][k] - p[0][k]), [0, 1, 2].map(|k| p[2][k] - p[0][k]));
                let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                let a = c.iter().map(|x| x * x).sum::<f32>().sqrt();
                let uv = [0, 1, 2].map(|k| { let i = u16at(&city, r.io + (t + k) * 2) as usize; [0, 2].map(|o| u16at(&city, r.vo + i * 12 + o) as f32 / 32768.0 * us) });
                let e = u32at(&city, 12) as usize + tex * 32;
                use_[tex][3] += ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[1][1] - uv[0][1]) * (uv[2][0] - uv[0][0])).abs() * u16at(&city, e) as f32 * u16at(&city, e + 2) as f32;
                if c[1] <= 0.6 * a {
                    use_[tex][0] += a;
                } else {
                    use_[tex][1] += a;
                    if roofs.as_ref().is_some_and(|f| f.colour(p).is_some()) { use_[tex][2] += a }
                }
            }
        }
    }
    let is_roof: Vec<bool> = use_.iter().map(|u| (u[0] > 0.12 * (u[0] + u[1]) || u[2] > 0.7 * u[1]) && u[3] < 14.0 * 14.0 * (u[0] + u[1])).collect();
    if std::env::var("PSP_ROOF36").as_deref() == Ok("list") { for (i, u) in use_.iter().enumerate().filter(|(_, u)| u[1] > 0.0) { println!("ROOFTEX {i} wall {:.0} up {:.0} high {:.0} {}", u[0] * 0.5, u[1] * 0.5, u[2] * 0.5, is_roof[i]); } }
    println!("roof36: {} textures count as roofs, {} as ground", is_roof.iter().zip(&use_).filter(|(r, u)| **r && u[1] > 0.0).count(), is_roof.iter().zip(&use_).filter(|(r, u)| !**r && u[1] > 0.0).count());
    // ---- SWP1 files
    for name in ["stilwater", "props", "church"] {
        let mut b = if name == "stilwater" { std::mem::take(&mut city) } else { match read(name) { Some(b) => b, None => { println!("light34: no {name}.pak"); continue } } };
        assert!(&b[0..4] == b"SWP1" && u32at(&b, 56) == 0, "{name}.pak: not SWP1 or already relit");
        let imgs = images(&b, 0, name == "stilwater"); // s36 look36
        println!("look36: {name}: {} of {} textures are bright", imgs.iter().flatten().filter(|i| i.hot).count(), imgs.len());
        for r in recs(&b, 0) {
            relight_rec(&mut b, &r, &mut bk, false, name != "props", name == "church", &imgs, roofs.as_ref().filter(|_| name == "stilwater"), &is_roof);
        }
        b[56..60].copy_from_slice(&FLAG.to_le_bytes());
        done(name, b, &mut bk);
    }
    // ---- walls.pak
    if let Some(mut b) = read("walls") {
        assert!(&b[0..4] == b"SWW1" && u32at(&b, 28) == 0, "walls.pak: not SWW1 or already relit");
        let (n, co) = (u32at(&b, 16) as usize, u32at(&b, 20) as usize);
        let imgs: Vec<Option<Img>> = (0..if l36_on() { u32at(&b, 8) as usize } else { 0 }) // s36 look36
            .map(|i| {
                let a = u32at(&b, 12) as usize + i * 16;
                let (o, bp) = (u32at(&b, a + 8) as usize, b[a + 5] & 2 != 0);
                Img::new(&b, o + if bp { 64 } else { 1024 }, o, u16at(&b, a) as usize, u16at(&b, a + 2) as usize, bp, false)
            })
            .collect();
        for i in 0..n {
            let at = u32at(&b, co + i * 16 + 4) as usize;
            let v = |k: usize| f32at(&b, at + k * 4);
            let ba = at + ((u32at(&b, at + 32) as usize + u32at(&b, at + 36) as usize * 6 + 3) & !3); // s36 look36: its batches
            let bats: Vec<[u32; 4]> = (0..u32at(&b, at + 28) as usize).map(|k| [0, 4, 8, 12].map(|o| u32at(&b, ba + k * 16 + o))).collect();
            let r = Rec { tex: bats.iter().map(|q| ((q[0] & 0xffff) as usize, f32::from_bits(q[1]))).collect(), c: [v(0), v(1), v(2)], h: [v(3), v(4), v(5)], vo: at + 48, vn: u32at(&b, at + 24) as usize, io: at + u32at(&b, at + 32) as usize, bat: bats.iter().map(|q| (q[2] as usize, q[3] as usize, false)).collect(), near: 0.0 };
            relight_rec(&mut b, &r, &mut bk, false, true, false, &imgs, None, &is_roof);
        }
        b[28..32].copy_from_slice(&FLAG.to_le_bytes());
        done("walls", b, &mut bk);
    }
    // ---- interiors.pak: one SWP1 section per store
    if let Some(mut b) = read("interiors") {
        let (n, es) = (u32at(&b, 8) as usize, u32at(&b, 12) as usize);
        let secs: Vec<usize> = (0..n).map(|i| u32at(&b, 16 + i * es + 92) as usize).collect();
        for s in secs {
            assert!(&b[s..s + 4] == b"SWP1" && u32at(&b, s + 56) == 0, "interiors.pak: bad section or already relit");
            let imgs = images(&b, s, false); // s36 look36
            for r in recs(&b, s) {
                // the rooms were baked 0.78..0.87 (interiors.rs kind 2), the shells 0.51..1.0
                let ls: Vec<f32> = (0..r.vn).map(|i| (u16at(&b, r.vo + i * 12 + 4) >> 5 & 63) as f32 / 63.0).collect();
                let room = ls.iter().all(|&l| l > 0.74 && l < 0.90);
                relight_rec(&mut b, &r, &mut bk, room, true, true, &imgs, None, &is_roof);
            }
            b[s + 56..s + 60].copy_from_slice(&FLAG.to_le_bytes());
        }
        done("interiors", b, &mut bk);
    }
}
