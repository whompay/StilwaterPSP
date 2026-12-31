// SPDX-License-Identifier: Apache-2.0
//! s34 wall34: sharp facades beyond the near walls.
//!
//! The city the PSP draws is retail's `_al` layer: one 128 px atlas per building type, ~2.8 texels per metre = mush at
//! 15..60 m, where retail shows the full chunk. Here every facade atlas is painted again at 2x the size from what the
//! full chunk really shows there: for each texel, its place on the `_al` wall in the world, a ray into the full chunk's
//! wall, that wall's own brick / window / sign texture, averaged over the texel. 16 colours
//! (GE T4) instead of 256: 256 x 256 costs 2x the streamed bytes of the old 128 x 128 T8, and ~1.7 KB less resident RAM
//! per atlas (CLUT + small levels). Same triangles, same draws. ON since psp176 (LOOKED in game, 34453); PSP_FACADE34=0 = old.
use crate::pak::HeightMap;
use crate::texture::PspTexture;
use crate::walls::{Grid, cross, dot, each, ray, sub};
use crate::{Tri, V, lower, stem};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub fn on() -> bool {
    std::env::var("PSP_FACADE34").map_or(true, |v| v.trim() != "0")
}
fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// Ray start in front of the `_al` wall / deepest hit behind it (m).
const OUT: f32 = 1.6;
const IN: f32 = 2.6;
/// psp176: LOOKED at every atlas below 0.8 likeness (psp176/d*.png): these still mix two buildings (wedges) or lose what retail shows
/// -> they keep retail's own picture.
const KEEP: [&str; 14] = [
    "bstone_sr01_lod01", "bstone_sr01_lod02", "blsh_rld04_lod01", "bsrl1a_al01", "bsrd3a_al01", "ilrl1a_al01", "rhpr1a_al01",
    "al_bridgedet_me", "al_sbrdgebeam1_me", "gsap1a_al01", "moddwnt12a_al01", "stripclubrld01aal01", "condo_vk07b_al", "retail_her10b_al",
];
/// Rays per texel side.
const SS: usize = 3;

pub struct Pegs<'a> {
    packs: &'a PackSet,
    cache: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>>,
}
impl<'a> Pegs<'a> {
    pub fn new(packs: &'a PackSet) -> Self {
        Self { packs, cache: HashMap::new() }
    }
    /// (w, h, rgba, cut-out)
    pub fn get(&mut self, name: &str, pegs: &[String]) -> Option<(usize, usize, Vec<u8>, bool)> {
        for p in pegs {
            let packs = self.packs;
            let e = self.cache.entry(p.clone()).or_insert_with(|| {
                let d = packs.read(&lower(p)).ok()?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((d, es)) = e else { continue };
            let e = es.iter().find(|e| lower(&e.name) == *name).or_else(|| es.iter().find(|e| stem(&lower(&e.name)) == stem(name) && !lower(&e.name).ends_with(".tgn")));
            if let Some(Ok(x)) = e.map(|e| sr_formats::peg::decode(d, e)) {
                return Some((x.width, x.height, x.rgba, x.has_cutout));
            }
        }
        None
    }
}

/// Box mip chain of a full-chunk texture, levels <= 128 px only (a texel here covers 5..20 of its texels).
struct Src {
    lv: Vec<(usize, usize, Vec<[u8; 4]>)>,
    w0: usize,
    h0: usize,
}
fn half(w: usize, h: usize, px: &[[u8; 4]]) -> (usize, usize, Vec<[u8; 4]>) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut o = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let mut a = [0u32; 4];
            let mut n = 0;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = px[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                for k in 0..3 {
                    a[k] += p[k] as u32 * (p[3] as u32 + 1);
                }
                a[3] += p[3] as u32;
                n += p[3] as u32 + 1;
            }
            o.push([(a[0] / n) as u8, (a[1] / n) as u8, (a[2] / n) as u8, (a[3] / 4) as u8]);
        }
    }
    (nw, nh, o)
}
impl Src {
    fn new(w: usize, h: usize, rgba: &[u8]) -> Self {
        let mut cur = (w, h, rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect::<Vec<_>>());
        while cur.0.max(cur.1) > 128 {
            cur = half(cur.0, cur.1, &cur.2);
        }
        let mut lv = vec![cur];
        while lv.last().unwrap().0.max(lv.last().unwrap().1) > 1 {
            let l = lv.last().unwrap();
            let n = half(l.0, l.1, &l.2);
            lv.push(n);
        }
        Self { lv, w0: w, h0: h }
    }
    /// Colour at `uv`, `step` = sample spacing in repeats.
    fn at(&self, uv: [f32; 2], step: f32) -> [f32; 4] {
        let t = (step * self.lv[0].0.max(self.lv[0].1) as f32).max(1.0).log2().round() as usize;
        let (w, h, px) = &self.lv[t.min(self.lv.len() - 1)];
        let f = |v: f32, n: usize| ((v - v.floor()) * n as f32) as usize % n;
        px[f(uv[1], *h) * w + f(uv[0], *w)].map(|c| c as f32)
    }
}

/// A full-chunk triangle.
struct F {
    p: [[f32; 3]; 3],
    uv: [[f32; 2]; 3],
    tex: u16,
    alpha: bool,
    light: f32,
    /// texture repeats per metre
    rep: f32,
}

struct Atlas {
    w: usize,
    h: usize,
    ow: usize,
    oh: usize,
    orig: Vec<u8>,
    col: Vec<[f32; 3]>,
    /// 0 = nothing, else priority of the triangle that painted it
    pri: Vec<f32>,
    /// s36 look36: stays retail's picture (KEEP), only its roofs are checked
    keep: bool,
}

fn sample_orig(a: &Atlas, x: f32, y: f32) -> [f32; 3] {
    // bilinear, wrapped; x y in 0..1
    let (fx, fy) = (x * a.ow as f32 - 0.5, y * a.oh as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let g = |dx: i64, dy: i64| {
        let (x, y) = ((x0 as i64 + dx).rem_euclid(a.ow as i64) as usize, (y0 as i64 + dy).rem_euclid(a.oh as i64) as usize);
        [0, 1, 2].map(|k| a.orig[(y * a.ow + x) * 4 + k] as f32)
    };
    let (a0, a1, b0, b1) = (g(0, 0), g(1, 0), g(0, 1), g(1, 1));
    [0, 1, 2].map(|k| (a0[k] * (1.0 - tx) + a1[k] * tx) * (1.0 - ty) + (b0[k] * (1.0 - tx) + b1[k] * tx) * ty)
}

/// Paint the facade atlases; `al_src` = main.rs source ids (layer in the top bits). Returns texture index -> texture.
pub(crate) fn bake(packs: &PackSet, bases: &[String], low: &HeightMap, src: &[Tri], al_src: &[u32], al_n: usize, names: &[String], tex_pegs: &[Vec<String>], uvs: &mut Vec<(u32, [[f32; 2]; 3])>) -> HashMap<u16, PspTexture> {
    let t0 = std::time::Instant::now();
    let mut out = HashMap::new();
    if !on() {
        return out;
    }
    let mut pegs = Pegs::new(packs);
    // ---- which textures are facade atlases: walls, UVs within a few repeats, few texels per metre
    #[derive(Default, Clone)]
    struct Use {
        area: f32,
        wall: f32,
        uv: f32,
        span: f32,
        n: usize,
    }
    let mut use_ = vec![Use::default(); names.len()];
    let geo = |t: &Tri| {
        let p = t.v.map(|v| v.p);
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = dot(n, n).sqrt();
        let (a, b, c) = (t.v[0].uv, t.v[1].uv, t.v[2].uv);
        let au = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5;
        (l * 0.5, if l > 1e-9 { n.map(|x| x / l) } else { [0.0, 1.0, 0.0] }, au)
    };
    for t in &src[..al_n] {
        let (a, n, au) = geo(t);
        let u = &mut use_[t.tex as usize];
        u.area += a;
        u.uv += au;
        u.n += 1;
        if n[1].abs() < 0.5 {
            u.wall += a;
        }
        for k in 0..2 {
            let (mn, mx) = (t.v.iter().map(|v| v.uv[k]).fold(f32::MAX, f32::min), t.v.iter().map(|v| v.uv[k]).fold(f32::MIN, f32::max));
            u.span = u.span.max(mx - mn);
        }
    }
    let mut atlas: HashMap<u16, Atlas> = HashMap::new();
    let only = std::env::var("PSP_FACADE_ONLY").ok();
    for (i, u) in use_.iter().enumerate() {
        let keep = KEEP.contains(&stem(&names[i]));
        if u.n == 0 || (keep && !crate::roof36::on()) || u.wall < 60.0 || u.wall < u.area * 0.25 || u.uv < 1e-3 || only.as_ref().is_some_and(|o| !o.split(',').any(|o| names[i].contains(o))) {
            continue;
        }
        let Some((w, h, rgba, cut)) = pegs.get(&names[i], &tex_pegs[i]) else { continue };
        let dens = (u.uv * (w * h) as f32 / u.area).sqrt();
        // a tiling material has dozens of texels per metre
        if cut || dens > 14.0 || u.span > 2.6 || w < 32 || h < 32 || !w.is_power_of_two() || !h.is_power_of_two() {
            continue;
        }
        // 2x, at least ~5.5 texels per metre when 256 px allow it
        let k = if dens < 5.0 { 2 } else { 1 };
        let (nw, nh) = if keep { (w, h) } else { ((w * k).clamp(64, 256), (h * k).clamp(32, 256)) };
        println!("facade: {} {w}x{h} {:.1} tx/m {} tris {:.0} m2 -> {nw}x{nh}", names[i], dens, u.n, u.area);
        atlas.insert(i as u16, Atlas { w: nw, h: nh, ow: w, oh: h, orig: rgba, col: vec![[0.0; 3]; nw * nh], pri: vec![0.0; nw * nh], keep });
    }
    // ---- s36 look36: roofs. Each patch of an atlas that roofs use is painted from ONE house (the one whose true roof colour is the
    // most usual among all that share the patch), light34.rs then tints the others by vertex colour. The walls' likeness test
    // threw most true roofs out (retail's far roofs are cream patches) or took the halves of one roof from different houses.
    let roofs = if crate::roof36::on() { roof_plan(packs, src, al_src, &atlas) } else { RoofPlan::default() };
    // ---- jobs: one per distinct UV triangle, tried on several of the walls that use it
    type Key = (u16, [i32; 6]);
    let mut jobs: HashMap<Key, Vec<u32>> = HashMap::new();
    let mut roof_job: std::collections::HashSet<Key> = Default::default();
    for (i, t) in src[..al_n].iter().enumerate() {
        if atlas.get(&t.tex).is_none_or(|a| a.keep) || roofs.skip.contains(&(i as u32)) {
            continue;
        }
        let s = [0, 1].map(|k| t.v.iter().map(|v| v.uv[k]).fold(f32::MAX, f32::min).floor());
        let q = |v: &V, k: usize| ((v.uv[k] - s[k]) * 512.0).round() as i32;
        let key = (t.tex, [q(&t.v[0], 0), q(&t.v[0], 1), q(&t.v[1], 0), q(&t.v[1], 1), q(&t.v[2], 0), q(&t.v[2], 1)]);
        if roofs.paint.contains(&(i as u32)) { roof_job.insert(key); }
        let l = jobs.entry(key).or_default();
        if l.len() < 24 {
            l.push(i as u32);
        }
    }
    let mut keys: Vec<Key> = jobs.keys().copied().collect();
    keys.sort_by_key(|k| (k.0, jobs[k][0]));
    println!("facade: {} atlases, {} distinct wall triangles, {:.1}s", atlas.len(), keys.len(), t0.elapsed().as_secs_f32());
    // chunk -> [(job, triangle)]
    let mut per: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for (ji, k) in keys.iter().enumerate() {
        for &t in &jobs[k] {
            per.entry(al_src[t as usize] >> 20).or_default().push((ji as u32, t));
        }
    }
    let mut best = vec![0f32; keys.len()];
    type Texel = (u32, f32, [f32; 3]);
    let mut done: Vec<Vec<Texel>> = (0..keys.len()).map(|_| Vec::new()).collect();
    let mut chunks: Vec<u32> = per.keys().copied().collect();
    chunks.sort();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let mut srcs: HashMap<String, std::sync::Arc<Src>> = HashMap::new();
    // both made diagonal edges (reference taken per triangle), off
    let lit_on = env_f("PSP_FACADE_LIT", 0.0) > 0.0;
    let recess = env_f("PSP_FACADE_AO", 0.0);
    for li in chunks {
        let base = &bases[li as usize];
        let todo: Vec<(u32, u32)> = per[&li].iter().copied().filter(|j| best[j.0 as usize] < 0.93).collect();
        if todo.is_empty() {
            continue;
        }
        let Some(ch) = packs.read(&format!("{base}.bbchunk_xbox2")).ok().and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
        let cp = vec![format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()];
        // box round this chunk's walls
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &(_, t) in &todo {
            for v in &src[t as usize].v {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.p[k] - 3.0);
                    hi[k] = hi[k].max(v.p[k] + 3.0);
                }
            }
        }
        let mut f: Vec<F> = Vec::new();
        let mut tid: HashMap<usize, u16> = HashMap::new();
        let mut tl: Vec<std::sync::Arc<Src>> = Vec::new();
        each(&ch, low, |_, v, ti, alpha, prop| {
            if prop {
                return;
            }
            let p = v.map(|x| x.p);
            let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            let l = dot(n, n).sqrt();
            if l < 1e-7 {
                return;
            }
            let tex = *tid.entry(ti).or_insert_with(|| {
                let name = lower(&ch.textures[ti]);
                let s = srcs.entry(format!("{base}/{name}")).or_insert_with(|| {
                    std::sync::Arc::new(pegs.get(&name, &cp).map_or_else(|| Src::new(1, 1, &[120, 115, 110, 255]), |x| Src::new(x.0, x.1, &x.2)))
                });
                tl.push(s.clone());
                (tl.len() - 1) as u16
            });
            let uv = v.map(|x| x.uv);
            let au = ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[1][1] - uv[0][1]) * (uv[2][0] - uv[0][0])).abs();
            f.push(F { p, uv, tex, alpha, light: crate::light(v[0].n), rep: (au / l).sqrt() });
        });
        srcs.clear(); // per chunk (names repeat, pegs differ)
        let g = Grid::new(lo, hi, f.len(), |i| f[i].p);
        // colour of one ray: (rgb, depth behind the `_al` plane)
        let shoot = |q: [f32; 3], n: [f32; 3], al_light: f32, step: f32| -> Option<([f32; 3], f32)> {
            let o = [0, 1, 2].map(|k| q[k] + n[k] * OUT);
            let d = n.map(|x| -x);
            let mut hits: [(f32, u32); 12] = [(f32::MAX, 0); 12];
            let mut nh = 0;
            g.walk(o, d, OUT + IN, |items, exit| {
                for &i in items {
                    if let Some((k, true)) = ray(o, d, &f[i as usize].p) {
                        if k < OUT + IN && nh < hits.len() && !hits[..nh].iter().any(|h| h.1 == i) {
                            hits[nh] = (k, i);
                            nh += 1;
                        }
                    }
                }
                hits[..nh].iter().any(|h| h.0 <= exit && !f[h.1 as usize].alpha)
            });
            let h = &mut hits[..nh];
            // decals (alpha) lie on the wall: 3 cm in front of it in the order
            let z = |x: &(f32, u32)| x.0 - if f[x.1 as usize].alpha { 0.03 } else { 0.0 };
            h.sort_by(|a, b| z(a).total_cmp(&z(b)));
            for &(k, i) in h.iter() {
                let t = &f[i as usize];
                let x = [0, 1, 2].map(|j| o[j] + d[j] * k);
                let (e1, e2, e0) = (sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]), sub(x, t.p[0]));
                let (d00, d01, d11, d20, d21) = (dot(e1, e1), dot(e1, e2), dot(e2, e2), dot(e0, e1), dot(e0, e2));
                let den = d00 * d11 - d01 * d01;
                if den.abs() < 1e-12 {
                    continue;
                }
                let (b, c) = ((d11 * d20 - d01 * d21) / den, (d00 * d21 - d01 * d20) / den);
                let uv = [0, 1].map(|j| t.uv[0][j] * (1.0 - b - c) + t.uv[1][j] * b + t.uv[2][j] * c);
                let s = tl[t.tex as usize].at(uv, step * t.rep);
                if t.alpha && s[3] < 128.0 {
                    continue;
                }
                let lit = if lit_on { (t.light / al_light).clamp(0.6, 1.25) } else { 1.0 };
                return Some(([s[0] * lit, s[1] * lit, s[2] * lit], k - OUT));
            }
            None
        };
        let next = AtomicUsize::new(0);
        // jobs of one key stay together (best candidate wins)
        let mut groups: Vec<(u32, Vec<u32>)> = Vec::new();
        for (j, t) in todo {
            match groups.last_mut() {
                Some(g) if g.0 == j => g.1.push(t),
                _ => groups.push((j, vec![t])),
            }
        }
        let res = std::sync::Mutex::new(Vec::<(u32, f32, Vec<Texel>)>::new());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let gi = next.fetch_add(1, Relaxed);
                    let Some((ji, list)) = groups.get(gi) else { break };
                    let a = &atlas[&keys[*ji as usize].0];
                    let frame = |ti: u32| {
                        let t = &src[ti as usize];
                        let (_, mut n, _) = geo(t);
                        let vn = [0, 1, 2].map(|k| t.v[0].n[k] + t.v[1].n[k] + t.v[2].n[k]);
                        if dot(n, vn) < 0.0 {
                            n = n.map(|x| -x);
                        }
                        (t, n, crate::light(t.v[0].n))
                    };
                    // psp176: how well does the wall behind a candidate look like retail's own `_al` picture of it? (score, bad) from
                    // the share of rays that hit, the correlation of the brightness and the colour. One atlas serves several
                    // buildings: without this the two halves of a wall came from different ones (yellow / black wedges).
                    let rate = |ti: u32, m: usize| -> (f32, bool) {
                        let (t, n, l) = frame(ti);
                        let (mut hit, mut all) = (0f32, 0f32);
                        let (mut mp, mut mr) = ([0f32; 3], [0f32; 3]);
                        let (mut sp, mut sr, mut pp, mut rr, mut pr) = (0f32, 0f32, 0f32, 0f32, 0f32);
                        for i in 0..m {
                            for j in 0..m - i {
                                let (b, c) = ((i as f32 + 0.33) / m as f32, (j as f32 + 0.33) / m as f32);
                                let q = [0, 1, 2].map(|k| t.v[0].p[k] * (1.0 - b - c) + t.v[1].p[k] * b + t.v[2].p[k] * c);
                                all += 1.0;
                                let Some((x, _)) = shoot(q, n, l, 0.3) else { continue };
                                let uv = [0, 1].map(|k| t.v[0].uv[k] * (1.0 - b - c) + t.v[1].uv[k] * b + t.v[2].uv[k] * c);
                                let y = sample_orig(a, uv[0], uv[1]);
                                hit += 1.0;
                                for k in 0..3 {
                                    mp[k] += x[k];
                                    mr[k] += y[k];
                                }
                                let (x, y) = ((x[0] + x[1] + x[2]) / 3.0, (y[0] + y[1] + y[2]) / 3.0);
                                sp += x;
                                sr += y;
                                pp += x * x;
                                rr += y * y;
                                pr += x * y;
                            }
                        }
                        if hit < 4.0 {
                            return (0.0, true);
                        }
                        let (vp, vr) = ((pp / hit - (sp / hit).powi(2)).max(0.0).sqrt(), (rr / hit - (sr / hit).powi(2)).max(0.0).sqrt());
                        let flat = vr < 5.0;
                        let sim = if flat { 0.6 } else { ((pr / hit - sp * sr / (hit * hit)) / (vp * vr).max(1.0)).max(0.0) };
                        let dc: f32 = (0..3).map(|k| (mp[k] / (sp * 3.0).max(1.0) - mr[k] / (sr * 3.0).max(1.0)).abs()).sum();
                        let dl = ((sp + 1.0) / (sr + 1.0)).ln().abs();
                        let ct = (1.0 - dc * 3.0 - 0.35 * (dl - 0.35).max(0.0)).clamp(0.0, 1.0);
                        (hit / all * (0.35 + 0.4 * sim + 0.25 * ct), ct < 0.15 || sp / hit < 10.0 || (!flat && sim < 0.12 && ct < 0.6))
                    };
                    let roof = roof_job.contains(&keys[*ji as usize]);
                    let mut pick = (best[*ji as usize], u32::MAX);
                    if roof {
                        pick = (0.94, list[0]);
                    }
                    for &ti in if roof { &[][..] } else { &list[..] } {
                        let (sc, bad) = rate(ti, 14);
                        if !bad && sc > pick.0 + 0.02 {
                            pick = (sc, ti);
                        }
                    }
                    if pick.1 == u32::MAX {
                        continue;
                    }
                    let (t, n, l) = frame(pick.1);
                    let sh = [0, 1].map(|k| t.v.iter().map(|v| v.uv[k]).fold(f32::MAX, f32::min).floor());
                    let p = t.v.map(|v| [(v.uv[0] - sh[0]) * a.w as f32, (v.uv[1] - sh[1]) * a.h as f32]);
                    let det = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
                    if det.abs() < 1e-6 {
                        continue;
                    }
                    let (area, _, _) = geo(t);
                    let step = (area * 2.0 / det.abs()).sqrt() / SS as f32;
                    // edge lengths: distance of a texel to an edge = barycentric * height
                    let hgt = [0, 1, 2].map(|k| {
                        let (e, g) = (p[(k + 1) % 3], p[(k + 2) % 3]);
                        det.abs() / ((e[0] - g[0]).hypot(e[1] - g[1])).max(1e-6)
                    });
                    let bx = |k: usize| (p.iter().map(|q| q[k]).fold(f32::MAX, f32::min) - 1.0, p.iter().map(|q| q[k]).fold(f32::MIN, f32::max) + 1.0);
                    let ((x0, x1), (y0, y1)) = (bx(0), bx(1));
                    let bary = |x: f32, y: f32| {
                        let b = ((x - p[0][0]) * (p[2][1] - p[0][1]) - (y - p[0][1]) * (p[2][0] - p[0][0])) / det;
                        let c = ((p[1][0] - p[0][0]) * (y - p[0][1]) - (p[1][1] - p[0][1]) * (x - p[0][0])) / det;
                        [1.0 - b - c, b, c]
                    };
                    let mut tx: Vec<(u32, f32, [f32; 3], f32)> = Vec::new();
                    for y in y0.floor() as i32..=y1.ceil() as i32 {
                        for x in x0.floor() as i32..=x1.ceil() as i32 {
                            let m = bary(x as f32 + 0.5, y as f32 + 0.5);
                            let inside = (0..3).map(|k| m[k] * hgt[k]).fold(f32::MAX, f32::min);
                            if inside < -0.8 {
                                continue;
                            }
                            let (mut c, mut z, mut cnt) = ([0f32; 3], 0f32, 0f32);
                            for sy in 0..SS {
                                for sx in 0..SS {
                                    let b = bary(x as f32 + (sx as f32 + 0.5) / SS as f32, y as f32 + (sy as f32 + 0.5) / SS as f32);
                                    let q = [0, 1, 2].map(|k| t.v[0].p[k] * b[0] + t.v[1].p[k] * b[1] + t.v[2].p[k] * b[2]);
                                    if let Some((s, d)) = shoot(q, n, l, step) {
                                        for k in 0..3 {
                                            c[k] += s[k] * s[k];
                                        }
                                        z += d;
                                        cnt += 1.0;
                                    }
                                }
                            }
                            let i = (y.rem_euclid(a.h as i32) as usize * a.w + x.rem_euclid(a.w as i32) as usize) as u32;
                            if cnt >= 3.0 {
                                if roof && roofs.wall[&keys[*ji as usize].0][i as usize] {
                                    continue; // a wall shows this texel
                                }
                                tx.push((i, if roof { if inside >= 0.0 { 1.9 } else { 0.9 + inside } } else if inside >= 0.0 { 2.0 + pick.0 } else { 1.0 + inside }, c.map(|v| (v / cnt).sqrt()), z / cnt));
                            }
                        }
                    }
                    // recesses (windows, doors) darker, ledges a little lighter, against the wall's usual depth
                    let mut zs: Vec<f32> = tx.iter().map(|t| t.3).collect();
                    zs.sort_by(f32::total_cmp);
                    let zm = zs.get(zs.len() / 2).copied().unwrap_or(0.0);
                    let texels = tx
                        .into_iter()
                        .map(|(i, pr, c, z)| {
                            let r = z - zm;
                            let k = 1.0 - recess * ((r - 0.06) / 0.5).clamp(0.0, 1.0) + 0.10 * ((-r - 0.06) / 0.4).clamp(0.0, 1.0);
                            (i, pr, c.map(|v| (v * k).min(255.0)))
                        })
                        .collect();
                    res.lock().unwrap().push((*ji, pick.0, texels));
                });
            }
        });
        let mut n = 0;
        for (j, sc, tx) in res.into_inner().unwrap() {
            best[j as usize] = sc;
            done[j as usize] = tx;
            n += 1;
        }
        println!("facade: {base}: {} full triangles, {} of {} wall triangles painted, {:.1}s", f.len(), n, groups.len(), t0.elapsed().as_secs_f32());
    }
    let good = best.iter().filter(|b| **b > 0.6).count();
    println!("facade: {} wall triangles, {good} with a good likeness, {} with none", keys.len(), best.iter().filter(|b| **b == 0.0).count());
    for (j, k) in keys.iter().enumerate() {
        let a = atlas.get_mut(&k.0).unwrap();
        for &(i, pr, c) in &done[j] {
            if pr > a.pri[i as usize] {
                a.pri[i as usize] = pr;
                a.col[i as usize] = c;
            }
        }
    }
    drop(done);
    // s36 look36: holes in a roof patch (chimneys, open shafts) get the patch's own colour, not retail's cream
    for (tex, texels, col) in &roofs.patch {
        let a = atlas.get_mut(tex).unwrap();
        let (mut s, mut n) = ([0f32; 3], 0f32);
        for &i in texels {
            if a.pri[i as usize] >= 1.0 && a.pri[i as usize] < 2.0 {
                for k in 0..3 {
                    s[k] += a.col[i as usize][k];
                }
                n += 1.0;
            }
        }
        let c = if n >= 4.0 { s.map(|v| v / n) } else { col.map(|v| v * 255.0) };
        for &i in texels {
            if a.pri[i as usize] == 0.0 && !roofs.wall[tex][i as usize] {
                a.pri[i as usize] = 0.5;
                a.col[i as usize] = c;
            }
        }
    }
    // s36 look36: roofs that show a piece of a wall (windows, bricks) go to the plainest spot of their atlas; the vertex colour does the rest
    let mut n_moved = (0, 0);
    for (tex, want, houses, texels) in &roofs.moved {
        let a = &atlas[tex];
        let lum = |c: [f32; 3]| (c[0] + c[1] + c[2]) / 3.0;
        let shown = |i: usize| if a.pri[i] > 0.0 { a.col[i] } else { sample_orig(a, ((i % a.w) as f32 + 0.5) / a.w as f32, ((i / a.w) as f32 + 0.5) / a.h as f32) };
        let sd = |l: &mut dyn Iterator<Item = usize>| {
            let (mut n, mut m, mut v, mut c3) = (0f32, 0f32, 0f32, [0f32; 3]);
            for i in l {
                let c = shown(i);
                n += 1.0;
                m += lum(c);
                v += lum(c).powi(2);
                for k in 0..3 { c3[k] += c[k]; }
            }
            let n = n.max(1.0);
            ((v / n - (m / n).powi(2)).max(0.0).sqrt(), c3.map(|c| c / n))
        };
        n_moved.0 += 1;
        let (dev, m) = sd(&mut texels.iter().map(|&i| i as usize));
        let l = lum(m).max(1.0);
        let hue: f32 = (0..3).map(|k| (m[k] / l - want[k] / lum(*want).max(0.01)).abs()).sum();
        let ratio = lum(*want) * 255.0 / l;
        // plain, or the picture of the true roof (tiles, slates); an empty patch = retail maps the roof to one point
        let keep = texels.is_empty() || dev < 5.0 && ratio < 1.9 || dev < 12.0 && hue < 0.12 && ratio > 0.75 && ratio < 1.35 || dev < 45.0 && hue < 0.18 && ratio > 0.88 && ratio < 1.15;
        if std::env::var("PSP_ROOF36").as_deref() == Ok("list") {
            println!("roof36: {} {} texels sd {dev:.1} hue {hue:.2} ratio {ratio:.2} keep {keep} at {:?}", names[*tex as usize], texels.len(), src[houses[0][0] as usize].v[0].p.map(|v| v.round()));
        }
        if keep {
            continue;
        }
        n_moved.1 += 1;
        let mut best = (f32::MAX, 0, 0);
        for y in (0..a.h - 7).step_by(2) {
            for x in (0..a.w - 7).step_by(2) {
                let (sd, m) = sd(&mut (0..64).map(|j| (y + j / 8) * a.w + x + j % 8));
                let l = lum(m).max(1.0);
                let hue: f32 = (0..3).map(|k| (m[k] / l - want[k] / lum(*want).max(0.01)).abs()).sum();
                // the light can make it at most ~1.4x brighter without clipping
                let dark = (lum(*want) * 255.0 / 1.4 - l).max(0.0);
                let e = sd + hue * 60.0 + dark * 0.8;
                if e < best.0 {
                    best = (e, x, y);
                }
            }
        }
        for h in houses {
            // the house's roof spans 5 x 5 texels of the plain spot
            let r = |k: usize| h.iter().flat_map(|&i| src[i as usize].v.iter().map(move |v| v.p[k])).fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v), a.1.max(v)));
            let (rx, rz) = (r(0), r(2));
            let at = |v: f32, r: (f32, f32)| 1.5 + 5.0 * (v - r.0) / (r.1 - r.0).max(0.1);
            for &i in h {
                uvs.push((i, src[i as usize].v.map(|v| [(best.1 as f32 + at(v.p[0], rx)) / a.w as f32, (best.2 as f32 + at(v.p[2], rz)) / a.h as f32])));
            }
        }
    }
    println!("roof36: {} wall pieces on roofs, {} moved to a plain spot", n_moved.0, n_moved.1);
    // ---- finish: gaps from the retail atlas in the painted colours, 16 colours, sharpened mips
    let dump = std::env::var("PSP_FACADE_DUMP").ok();
    let mut ids: Vec<u16> = atlas.iter().filter(|a| !a.1.keep).map(|a| *a.0).collect();
    ids.sort();
    let next = AtomicUsize::new(0);
    let res = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some(&id) = ids.get(next.fetch_add(1, Relaxed)) else { break };
                let a = &atlas[&id];
                // painted / retail colour ratio round each hole: means over 32 px blocks, then the whole atlas
                let (mut p, mut o, mut n) = ([0f32; 3], [0f32; 3], 0f32);
                for i in 0..a.w * a.h {
                    if a.pri[i] >= 1.0 {
                        let q = sample_orig(a, ((i % a.w) as f32 + 0.5) / a.w as f32, ((i / a.w) as f32 + 0.5) / a.h as f32);
                        for k in 0..3 {
                            p[k] += a.col[i][k];
                            o[k] += q[k];
                        }
                        n += 1.0;
                    }
                }
                let gain = [0, 1, 2].map(|k| if n > 0.0 { (p[k] / o[k].max(1.0)).clamp(0.4, 2.5) } else { 1.0 });
                let share = n / (a.w * a.h) as f32;
                let px: Vec<[f32; 3]> = (0..a.w * a.h)
                    .map(|i| if a.pri[i] > 0.0 { a.col[i] } else {
                        let q = sample_orig(a, ((i % a.w) as f32 + 0.5) / a.w as f32, ((i / a.w) as f32 + 0.5) / a.h as f32);
                        [0, 1, 2].map(|k| (q[k] * gain[k]).min(255.0))
                    })
                    .collect();
                let t = quantise(a.w, a.h, &px);
                if let Some(d) = &dump {
                    let _ = std::fs::create_dir_all(d);
                    let mut b = format!("P6\n{} {}\n255\n", a.w * 3, a.h).into_bytes();
                    let q = decode(&t);
                    for y in 0..a.h {
                        for x in 0..a.w {
                            b.extend(sample_orig(a, (x as f32 + 0.5) / a.w as f32, (y as f32 + 0.5) / a.h as f32).map(|v| v as u8));
                        }
                        for x in 0..a.w {
                            b.extend(px[y * a.w + x].map(|v| v as u8));
                        }
                        for x in 0..a.w {
                            b.extend(&q[y * a.w + x][..3]);
                        }
                    }
                    let _ = std::fs::write(format!("{d}/{}.ppm", stem(&names[id as usize])), b);
                }
                println!("facade: {} painted {:.0} % gain {gain:.2?}", names[id as usize], share * 100.0);
                res.lock().unwrap().push((id, share, t));
            });
        }
    });
    let min = env_f("PSP_FACADE_MIN", 0.15);
    for (id, share, t) in res.into_inner().unwrap() {
        if share >= min {
            out.insert(id, t);
        }
    }
    println!("facade: {} atlases replaced, {:.1}s", out.len(), t0.elapsed().as_secs_f32());
    out
}

/// s36 look36: what to do with the roofs that use a facade atlas.
#[derive(Default)]
struct RoofPlan {
    /// triangles that paint their patch / that take no part in the painting
    paint: std::collections::HashSet<u32>,
    skip: std::collections::HashSet<u32>,
    /// texels walls show, per atlas
    wall: HashMap<u16, Vec<bool>>,
    /// (atlas, texels, colour 0..1)
    patch: Vec<(u16, Vec<u32>, [f32; 3])>,
    /// roofs that show a piece of a wall: (atlas, true colour, triangles per house, texels)
    moved: Vec<(u16, [f32; 3], Vec<Vec<u32>>, Vec<u32>)>,
}

fn roof_plan(packs: &PackSet, src: &[Tri], al_src: &[u32], atlas: &HashMap<u16, Atlas>) -> RoofPlan {
    let mut plan = RoofPlan::default();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for t in src {
        for v in &t.v {
            lo = [lo[0].min(v.p[0]), lo[1].min(v.p[2])];
            hi = [hi[0].max(v.p[0]), hi[1].max(v.p[2])];
        }
    }
    let o = lo.map(|v| v.floor() as i32 - 2);
    let map = crate::roof36::Roofs::new(packs, o, (hi[0].ceil() as i32 + 2 - o[0]) as usize, (hi[1].ceil() as i32 + 2 - o[1]) as usize);
    // texels whose centre a UV triangle covers
    let texels = |t: &Tri, a: &Atlas, f: &mut dyn FnMut(usize)| {
        let sh = [0, 1].map(|k| t.v.iter().map(|v| v.uv[k]).fold(f32::MAX, f32::min).floor());
        let p = t.v.map(|v| [(v.uv[0] - sh[0]) * a.w as f32, (v.uv[1] - sh[1]) * a.h as f32]);
        let det = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if det.abs() < 1e-6 {
            return;
        }
        let b = |k: usize| (p.iter().map(|q| q[k]).fold(f32::MAX, f32::min).floor() as i32, p.iter().map(|q| q[k]).fold(f32::MIN, f32::max).ceil() as i32);
        let ((x0, x1), (y0, y1)) = (b(0), b(1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let b = ((fx - p[0][0]) * (p[2][1] - p[0][1]) - (fy - p[0][1]) * (p[2][0] - p[0][0])) / det;
                let c = ((p[1][0] - p[0][0]) * (fy - p[0][1]) - (p[1][1] - p[0][1]) * (fx - p[0][0])) / det;
                if b >= 0.0 && c >= 0.0 && b + c <= 1.0 {
                    f(y.rem_euclid(a.h as i32) as usize * a.w + x.rem_euclid(a.w as i32) as usize);
                }
            }
        }
    };
    // roof triangles (steeper ones and walls claim their texels)
    let mut list: Vec<(u32, [f32; 3])> = Vec::new();
    for (i, t) in src.iter().enumerate() {
        let Some(a) = atlas.get(&t.tex) else { continue };
        let p = t.v.map(|v| v.p);
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = dot(n, n).sqrt().max(1e-9);
        let up = n[1].abs() > 0.6 * l && t.v[0].n[1] > 0.0 && !t.alpha;
        match if up { map.colour(p) } else { None } {
            Some(c) => list.push((i as u32, c)),
            None => {
                let m = plan.wall.entry(t.tex).or_insert_with(|| vec![false; a.w * a.h]);
                if !up { texels(t, a, &mut |i| m[i] = true) }
            }
        }
    }
    for (k, a) in atlas {
        plan.wall.entry(*k).or_insert_with(|| vec![false; a.w * a.h]);
    }
    // patches: roof triangles that share texels
    let mut owner: HashMap<(u16, u32), u32> = HashMap::new();
    let mut up: Vec<u32> = (0..list.len() as u32).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for (k, (i, _)) in list.iter().enumerate() {
        let t = &src[*i as usize];
        texels(t, &atlas[&t.tex], &mut |x| {
            let o = *owner.entry((t.tex, x as u32)).or_insert(k as u32);
            let (a, b) = (root(&mut up, o), root(&mut up, k as u32));
            if a != b {
                up[a.max(b) as usize] = a.min(b);
            }
        });
    }
    // two halves of one roof: same mesh, same atlas, a shared edge (UV and place)
    let mut edge: HashMap<(u32, u16, [i32; 4]), u32> = HashMap::new();
    for (k, (i, _)) in list.iter().enumerate() {
        let t = &src[*i as usize];
        for e in 0..3 {
            let q = |v: &V| [(v.uv[0] * 512.0).round() as i32, (v.uv[1] * 512.0).round() as i32, (v.p[0] * 8.0).round() as i32, (v.p[2] * 8.0).round() as i32];
            let (a, b) = (q(&t.v[e]), q(&t.v[(e + 1) % 3]));
            let m = [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
            let o = *edge.entry((al_src[*i as usize] >> 8, t.tex, m)).or_insert(k as u32);
            let (a, b) = (root(&mut up, o), root(&mut up, k as u32));
            if a != b {
                up[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut isl: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
    for k in 0..list.len() as u32 {
        let r = root(&mut up, k);
        isl.entry(r).or_default().push(k);
    }
    let mut own: HashMap<u32, Vec<(u16, u32)>> = HashMap::new();
    for (k, o) in &owner {
        let r = root(&mut up, *o);
        own.entry(r).or_default().push(*k);
    }
    let (mut n_paint, mut n_move) = ((0, 0f32), (0, 0f32));
    for (r, ks) in &isl {
        let tex = src[list[ks[0] as usize].0 as usize].tex;
        let a = &atlas[&tex];
        let mut tx: Vec<u32> = own.remove(r).unwrap_or_default().iter().map(|k| k.1).collect();
        tx.sort_unstable();
        let area = |k: u32| { let p = src[list[k as usize].0 as usize].v.map(|v| v.p); let n = cross(sub(p[1], p[0]), sub(p[2], p[0])); dot(n, n).sqrt() * 0.5 };
        let total: f32 = ks.iter().map(|&k| area(k)).sum();
        // houses: their area, texels and true colour
        let mut houses: std::collections::BTreeMap<u32, (f32, [f32; 3], Vec<u32>)> = Default::default();
        for &k in ks {
            let (i, c) = list[k as usize];
            let h = houses.entry(al_src[i as usize] >> 8).or_insert((0.0, [0.0; 3], Vec::new()));
            let ar = area(k);
            h.0 += ar;
            for j in 0..3 {
                h.1[j] += c[j] * ar;
            }
            h.2.push(k);
        }
        let mean: Vec<(u32, f32, [f32; 3])> = houses.iter().map(|(m, h)| (*m, h.0, h.1.map(|v| v / h.0))).collect();
        let far = |c: &[f32; 3]| mean.iter().map(|m| m.1 * (0..3).map(|k| (m.2[k] - c[k]).abs()).sum::<f32>()).sum::<f32>();
        let clash = tx.iter().filter(|x| plan.wall[&tex][**x as usize]).count();
        if clash * 3 > tx.len() || tx.is_empty() || a.keep {
            // a piece of a wall on the roof (kept only if it is still plain when the walls are painted)
            for &k in ks { plan.skip.insert(list[k as usize].0); }
            let c = mean.iter().min_by(|a, b| far(&a.2).total_cmp(&far(&b.2))).unwrap().2;
            plan.moved.push((tex, c, houses.values().map(|h| h.2.iter().map(|&k| list[k as usize].0).collect()).collect(), tx));
            n_move = (n_move.0 + 1, n_move.1 + total);
            continue;
        }
        // the house: covers most of the patch, usual colour
        let cover = |h: &Vec<u32>| { let mut s = std::collections::HashSet::new(); for &k in h { texels(&src[list[k as usize].0 as usize], a, &mut |x| { s.insert(x); }) } s.len() };
        let cov: HashMap<u32, usize> = houses.iter().filter(|h| h.0 >> 12 != 0xfff).take(400).map(|(m, h)| (*m, cover(&h.2))).collect();
        let most = cov.values().copied().max().unwrap_or(0);
        let Some(m) = mean.iter().filter(|m| m.0 >> 12 != 0xfff && cov.get(&m.0).is_some_and(|c| *c * 10 >= most * 9)).min_by(|a, b| far(&a.2).total_cmp(&far(&b.2))) else { continue };
        let set: std::collections::HashSet<u32> = houses[&m.0].2.iter().copied().collect();
        for &k in ks {
            if set.contains(&k) { plan.paint.insert(list[k as usize].0); } else { plan.skip.insert(list[k as usize].0); }
        }
        if clash * 20 > tx.len() {
            // some wall texels inside: checked again when everything is painted
            plan.moved.push((tex, m.2, houses.values().map(|h| h.2.iter().map(|&k| list[k as usize].0).collect()).collect(), tx.clone()));
        }
        plan.patch.push((tex, tx, m.2));
        n_paint = (n_paint.0 + 1, n_paint.1 + total);
    }
    println!("roof36: {} roof triangles on atlases; patches painted {} ({:.0} m2), pieces of walls {} ({:.0} m2)", list.len(), n_paint.0, n_paint.1, n_move.0, n_move.1);
    plan
}

/// Level 0 of a T4 texture as RGBA (dumps).
fn decode(t: &PspTexture) -> Vec<[u8; 4]> {
    let wb = t.w / 2;
    let mut o = vec![[0u8; 4]; t.w * t.h];
    for y in 0..t.h {
        for x in 0..t.w {
            let i = x / 2;
            let b = t.levels[0][(i / 16 + (y / 8) * (wb / 16)) * 128 + i % 16 + (y % 8) * 16];
            o[y * t.w + x] = t.clut[(b >> (4 * (x & 1)) & 15) as usize].to_le_bytes();
        }
    }
    o
}

fn sharpen(w: usize, h: usize, px: &[[f32; 3]], k: f32) -> Vec<[f32; 3]> {
    let at = |x: i32, y: i32| px[y.rem_euclid(h as i32) as usize * w + x.rem_euclid(w as i32) as usize];
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let c = px[i];
            let n = [at(x - 1, y), at(x + 1, y), at(x, y - 1), at(x, y + 1)];
            [0, 1, 2].map(|j| {
                let m = (n[0][j] + n[1][j] + n[2][j] + n[3][j]) * 0.25;
                let (lo, hi) = (n.iter().map(|q| q[j]).fold(c[j], f32::min), n.iter().map(|q| q[j]).fold(c[j], f32::max));
                // no ringing past the neighbours by more than a quarter of their range
                let r = (hi - lo) * 0.25;
                (c[j] + (c[j] - m) * k).clamp((lo - r).max(0.0), (hi + r).min(255.0))
            })
        })
        .collect()
}

/// 16-colour palette by k-means over every level, sharpened mips, GE T4 (levels down to 32 px wide).
pub fn quantise(w: usize, h: usize, px: &[[f32; 3]]) -> PspTexture {
    let ks = env_f("PSP_FACADE_SHARP", 0.6);
    let mut lin = px.to_vec();
    let (mut cw, mut ch) = (w, h);
    let mut lv = vec![(w, h, sharpen(w, h, px, ks))];
    while cw >= 64 && ch >= 16 && lv.len() < 4 {
        let (nw, nh) = (cw / 2, ch / 2);
        lin = (0..nw * nh)
            .map(|i| {
                let (x, y) = (i % nw * 2, i / nw * 2);
                [0, 1, 2].map(|k| ((lin[y * cw + x][k].powi(2) + lin[y * cw + x + 1][k].powi(2) + lin[(y + 1) * cw + x][k].powi(2) + lin[(y + 1) * cw + x + 1][k].powi(2)) * 0.25).sqrt())
            })
            .collect();
        (cw, ch) = (nw, nh);
        lv.push((cw, ch, sharpen(cw, ch, &lin, ks * 0.7)));
    }
    const W: [f32; 3] = [0.8, 1.2, 0.6];
    let d2 = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|k| ((a[k] - b[k]) * W[k]).powi(2)).sum::<f32>();
    let all: Vec<[f32; 3]> = lv.iter().flat_map(|l| l.2.iter().copied()).collect();
    // farthest-point start from the mean, then k-means
    let mean = [0, 1, 2].map(|k| all.iter().map(|p| p[k]).sum::<f32>() / all.len() as f32);
    let mut pal = vec![mean];
    let few: Vec<[f32; 3]> = all.iter().step_by((all.len() / 6000).max(1)).copied().collect();
    let mut dist: Vec<f32> = few.iter().map(|p| d2(p, &mean)).collect();
    while pal.len() < 16 {
        // the point that takes away the most error if it became a colour (greedy, among 64 trials)
        let mut bi = (0f32, 0usize);
        for t in 0..64 {
            let c = few[(t * 7919 + pal.len() * 104729) % few.len()];
            let g: f32 = few.iter().zip(&dist).map(|(p, d)| (d - d2(p, &c)).max(0.0)).sum();
            if g > bi.0 {
                bi = (g, (t * 7919 + pal.len() * 104729) % few.len());
            }
        }
        let c = few[bi.1];
        pal.push(c);
        for (p, d) in few.iter().zip(dist.iter_mut()) {
            *d = d.min(d2(p, &c));
        }
    }
    let near = |pal: &[[f32; 3]], p: &[f32; 3]| (0..pal.len()).min_by(|&a, &b| d2(&pal[a], p).total_cmp(&d2(&pal[b], p))).unwrap_or(0);
    for _ in 0..10 {
        let mut s = vec![([0f32; 3], 0f32); 16];
        for p in &few {
            let i = near(&pal, p);
            for k in 0..3 {
                s[i].0[k] += p[k];
            }
            s[i].1 += 1.0;
        }
        for (c, (a, n)) in pal.iter_mut().zip(s) {
            if n > 0.0 {
                *c = a.map(|v| v / n);
            }
        }
    }
    // error diffusion (part of the error: hides the 16 steps without speckles)
    let kd = env_f("PSP_FACADE_DITHER", 0.55);
    let levels = lv
        .iter()
        .map(|(w, h, l)| {
            let mut e = l.clone();
            let mut idx = vec![0u8; w * h];
            for y in 0..*h {
                for x in 0..*w {
                    let p = e[y * w + x];
                    let i = near(&pal, &p);
                    idx[y * w + x] = i as u8;
                    let r = [0, 1, 2].map(|k| (p[k] - pal[i][k]) * kd);
                    for (dx, dy, f) in [(1i32, 0, 7.0 / 16.0), (-1, 1, 3.0 / 16.0), (0, 1, 5.0 / 16.0), (1, 1, 1.0 / 16.0)] {
                        let (nx, ny) = (x as i32 + dx, y + dy);
                        if nx >= 0 && nx < *w as i32 && ny < *h {
                            for k in 0..3 {
                                e[ny * w + nx as usize][k] += r[k] * f;
                            }
                        }
                    }
                }
            }
            let packed: Vec<u8> = idx.chunks_exact(2).map(|c| c[0] | c[1] << 4).collect();
            crate::texture::swizzle(&packed, w / 2, *h)
        })
        .collect();
    let clut = pal.iter().map(|c| u32::from_le_bytes([c[0].round() as u8, c[1].round() as u8, c[2].round() as u8, 255])).collect();
    PspTexture { w, h, levels, clut, alpha: false, bpp4: true }
}
