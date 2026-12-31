// SPDX-License-Identifier: Apache-2.0
//! Retail texture -> PSP GE texture: power-of-two, <= max px, 8-bit CLUT
//! (256 x RGBA8888 palette, median cut), mip chain, swizzled.

use std::collections::HashMap;

#[derive(Clone)]
pub struct PspTexture {
    pub w: usize,
    pub h: usize,
    /// Swizzled 8-bit index levels, level 0 first.
    pub levels: Vec<Vec<u8>>,
    /// 256 palette entries, little-endian RGBA (GE 8888: R in the low byte).
    pub clut: Vec<u32>,
    pub alpha: bool,
    /// 4-bit indices (16-entry CLUT), one level.
    pub bpp4: bool,
}

fn floor_pow2(v: usize) -> usize {
    let mut p = 1;
    while p * 2 <= v {
        p *= 2;
    }
    p
}

fn resample(w: usize, h: usize, px: &[[u8; 4]], nw: usize, nh: usize) -> Vec<[u8; 4]> {
    // Box filter when shrinking, nearest when growing.
    let mut out = vec![[0u8; 4]; nw * nh];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut acc = [0u32; 4];
            let mut n = 0;
            for sy in y0..y1.min(h) {
                for sx in x0..x1.min(w) {
                    let p = px[sy * w + sx];
                    // weight colour by alpha so cut-out edges don't bleed black
                    let a = p[3] as u32;
                    for c in 0..3 {
                        acc[c] += p[c] as u32 * a;
                    }
                    acc[3] += a;
                    n += 1;
                }
            }
            let a = acc[3].max(1);
            out[y * nw + x] = [
                (acc[0] / a) as u8,
                (acc[1] / a) as u8,
                (acc[2] / a) as u8,
                (acc[3] / n.max(1)) as u8,
            ];
        }
    }
    out
}

fn median_cut(px: &[[u8; 4]], colours: usize) -> Vec<[u8; 4]> {
    let mut hist: HashMap<[u8; 4], u32> = HashMap::new();
    for p in px {
        *hist.entry(*p).or_default() += 1;
    }
    let mut all: Vec<([u8; 4], u32)> = hist.into_iter().collect();
    all.sort_unstable(); // setup189: the same palette in every run (a HashMap's order is random)
    if all.len() <= colours {
        return all.into_iter().map(|c| c.0).collect();
    }
    let mut boxes: Vec<Vec<([u8; 4], u32)>> = vec![all];
    while boxes.len() < colours {
        // split the box with the biggest (range * pixel count)
        let mut best = None;
        for (i, b) in boxes.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            let mut lo = [255u8; 4];
            let mut hi = [0u8; 4];
            let mut n = 0u64;
            for (c, k) in b {
                for ch in 0..4 {
                    lo[ch] = lo[ch].min(c[ch]);
                    hi[ch] = hi[ch].max(c[ch]);
                }
                n += *k as u64;
            }
            let (ch, r) = (0..4).map(|ch| (ch, hi[ch] as u64 - lo[ch] as u64)).max_by_key(|x| x.1).unwrap();
            let score = r * (n as f64).sqrt() as u64;
            if r > 0 && best.is_none_or(|(_, _, s)| score > s) {
                best = Some((i, ch, score));
            }
        }
        let Some((i, ch, _)) = best else { break };
        let mut b = boxes.swap_remove(i);
        b.sort_by_key(|c| c.0[ch]);
        let total: u64 = b.iter().map(|c| c.1 as u64).sum();
        let mut acc = 0;
        let mut cut = 1;
        for (j, c) in b.iter().enumerate() {
            acc += c.1 as u64;
            if acc * 2 >= total {
                cut = (j + 1).clamp(1, b.len() - 1);
                break;
            }
        }
        let rest = b.split_off(cut);
        boxes.push(b);
        boxes.push(rest);
    }
    boxes
        .iter()
        .map(|b| {
            let mut acc = [0u64; 4];
            let mut n = 0u64;
            for (c, k) in b {
                for ch in 0..4 {
                    acc[ch] += c[ch] as u64 * *k as u64;
                }
                n += *k as u64;
            }
            acc.map(|v| (v / n.max(1)) as u8)
        })
        .collect()
}

pub fn swizzle(src: &[u8], wb: usize, h: usize) -> Vec<u8> {
    let mut dst = vec![0u8; src.len()];
    let rowblocks = wb / 16;
    for j in 0..h {
        for i in 0..wb {
            let (bx, by) = (i / 16, j / 8);
            let (x, y) = (i % 16, j % 8);
            dst[(bx + by * rowblocks) * 128 + x + y * 16] = src[j * wb + i];
        }
    }
    dst
}

pub fn convert(w: usize, h: usize, rgba: &[u8], max: usize) -> PspTexture {
    convert_ex(w, h, rgba, max, false, 4)
}

/// s31 cs31: `soft` keeps the alpha ramp in the palette (hair edges, alpha blended) instead of cutting it at 50 %;
/// `mips` = most levels (convert: 4).
pub fn convert_ex(w: usize, h: usize, rgba: &[u8], max: usize, soft: bool, mips: usize) -> PspTexture {
    let cut = |a: u8| if soft { a } else if a >= 128 { 255 } else { 0 };
    let px: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let alpha = px.iter().any(|p| p[3] < 128);
    let nw = floor_pow2(w).min(max).max(16);
    let nh = floor_pow2(h).min(max).max(8);
    let mut level = resample(w, h, &px, nw, nh);
    for p in level.iter_mut() {
        p[3] = if alpha { cut(p[3]) } else { 255 };
    }
    let mut chain = vec![(nw, nh, level.clone())];
    let (mut cw, mut ch) = (nw, nh);
    while cw >= 32 && ch >= 16 && chain.len() < mips {
        let next = resample(cw, ch, &chain.last().unwrap().2, cw / 2, ch / 2);
        cw /= 2;
        ch /= 2;
        let next: Vec<[u8; 4]> = next
            .into_iter()
            .map(|mut p| {
                p[3] = if alpha { cut(p[3]) } else { 255 };
                p
            })
            .collect();
        chain.push((cw, ch, next));
    }
    let mut pal = median_cut(&level, 256);
    pal.resize(256, [0, 0, 0, 0]);
    let mut cache: HashMap<[u8; 4], u8> = HashMap::new();
    let mut nearest = |p: [u8; 4]| -> u8 {
        *cache.entry(p).or_insert_with(|| {
            let mut best = (0usize, i32::MAX);
            for (i, q) in pal.iter().enumerate() {
                let d: i32 = (0..4).map(|c| (p[c] as i32 - q[c] as i32).pow(2) * if c == 3 { 4 } else { 1 }).sum();
                if d < best.1 {
                    best = (i, d);
                }
            }
            best.0 as u8
        })
    };
    level.clear();
    let levels = chain
        .iter()
        .map(|(lw, lh, l)| {
            let idx: Vec<u8> = l.iter().map(|p| nearest(*p)).collect();
            swizzle(&idx, *lw, *lh)
        })
        .collect();
    let clut = pal.iter().map(|c| u32::from_le_bytes(*c)).collect();
    PspTexture { w: nw, h: nh, levels, clut, alpha, bpp4: false }
}

/// A UI texture: soft alpha kept (no alpha test), no mips, shrunk by `scale`
/// (power-of-two container, the content keeps the atlas aspect).
pub struct UiTexture {
    /// Stored (power-of-two) size.
    pub w: usize,
    pub h: usize,
    /// Content size inside the stored texture (top-left).
    pub cw: usize,
    pub ch: usize,
    /// Swizzled 8-bit indices.
    pub data: Vec<u8>,
    pub clut: Vec<u32>,
}

fn ceil_pow2(v: usize) -> usize {
    let mut p = 1;
    while p < v {
        p *= 2;
    }
    p
}

/// Fill fully transparent texels with the colour of their opaque neighbours so
/// bilinear filtering does not pull dark fringes into glyph / sprite edges.
fn dilate(w: usize, h: usize, px: &mut [[u8; 4]]) {
    for _ in 0..3 {
        let src = px.to_vec();
        for y in 0..h {
            for x in 0..w {
                if src[y * w + x][3] != 0 {
                    continue;
                }
                let (mut acc, mut n) = ([0u32; 3], 0u32);
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let q = src[ny as usize * w + nx as usize];
                    if q[3] != 0 {
                        for c in 0..3 {
                            acc[c] += q[c] as u32;
                        }
                        n += 1;
                    }
                }
                if n > 0 {
                    px[y * w + x] = [(acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8, 0];
                }
            }
        }
    }
}

pub fn ui(w: usize, h: usize, rgba: &[u8], scale: f32) -> UiTexture {
    let px: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let cw = ((w as f32 * scale).round() as usize).clamp(1, 512);
    let ch = ((h as f32 * scale).round() as usize).clamp(1, 512);
    let mut level = resample(w, h, &px, cw, ch);
    dilate(cw, ch, &mut level);
    let (sw, sh) = (ceil_pow2(cw).max(16), ceil_pow2(ch).max(8));
    let mut full = vec![[0u8; 4]; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            // repeat the last row / column into the padding (clamped sampling stays clean)
            full[y * sw + x] = level[y.min(ch - 1) * cw + x.min(cw - 1)];
            if x >= cw || y >= ch {
                full[y * sw + x][3] = 0;
            }
        }
    }
    // quantise with a palette that keeps the alpha ramp (16 alpha steps)
    for p in full.iter_mut() {
        p[3] = ((p[3] as u32 * 15 + 127) / 255 * 17) as u8;
    }
    let mut pal = median_cut(&full, 256);
    pal.resize(256, [0, 0, 0, 0]);
    let mut cache: HashMap<[u8; 4], u8> = HashMap::new();
    let mut nearest = |p: [u8; 4]| -> u8 {
        *cache.entry(p).or_insert_with(|| {
            let mut best = (0usize, i32::MAX);
            for (i, q) in pal.iter().enumerate() {
                let d: i32 = (0..4).map(|c| (p[c] as i32 - q[c] as i32).pow(2) * if c == 3 { 6 } else { 1 }).sum();
                if d < best.1 {
                    best = (i, d);
                }
            }
            best.0 as u8
        })
    };
    let idx: Vec<u8> = full.iter().map(|p| nearest(*p)).collect();
    let data = swizzle(&idx, sw, sh);
    let clut = pal.iter().map(|c| u32::from_le_bytes(*c)).collect();
    UiTexture { w: sw, h: sh, cw, ch, data, clut }
}

/// 16-colour texture (GE T4), <= `max` px (min 32 wide), mips down to 32 px wide.
pub fn convert4(w: usize, h: usize, rgba: &[u8], max: usize) -> PspTexture {
    convert4_wh(w, h, rgba, max, max)
}

/// s31 bld31: `convert4` with a width and a height limit (near walls: 128 x 256 = twice the rows of bricks, one 21 KiB page).
pub fn convert4_wh(w: usize, h: usize, rgba: &[u8], max_w: usize, max_h: usize) -> PspTexture {
    let px: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let alpha = px.iter().any(|p| p[3] < 128);
    let nw = floor_pow2(w).min(max_w).max(32);
    let nh = floor_pow2(h).min(max_h).max(8);
    // s12 tex12: see-through texels take their neighbours' colour (were black: dark fringes /
    // black chunks in road lines when filtered or drawn without the alpha test)
    let cut = |mut l: Vec<[u8; 4]>, lw: usize, lh: usize| {
        for p in l.iter_mut() {
            p[3] = if alpha { if p[3] >= 128 { 255 } else { 0 } } else { 255 };
        }
        if alpha {
            dilate(lw, lh, &mut l);
        }
        l
    };
    let mut chain = vec![(nw, nh, cut(resample(w, h, &px, nw, nh), nw, nh))];
    let (mut cw, mut ch) = (nw, nh);
    while cw >= 64 && ch >= 16 && chain.len() < 4 {
        let next = cut(resample(cw, ch, &chain.last().unwrap().2, cw / 2, ch / 2), cw / 2, ch / 2);
        cw /= 2;
        ch /= 2;
        chain.push((cw, ch, next));
    }
    let mut pal = median_cut(&chain[0].2, 16);
    pal.resize(16, [0, 0, 0, 0]);
    let nearest = |p: [u8; 4]| -> u8 {
        let mut best = (0usize, i32::MAX);
        for (i, q) in pal.iter().enumerate() {
            let d: i32 = (0..4).map(|c| (p[c] as i32 - q[c] as i32).pow(2) * if c == 3 { 4 } else { 1 }).sum();
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0 as u8
    };
    let levels = chain
        .iter()
        .map(|(lw, lh, l)| {
            let idx: Vec<u8> = l.iter().map(|p| nearest(*p)).collect();
            let packed: Vec<u8> = idx.chunks_exact(2).map(|c| c[0] | (c[1] << 4)).collect();
            swizzle(&packed, lw / 2, *lh)
        })
        .collect();
    PspTexture { w: nw, h: nh, levels, clut: pal.iter().map(|c| u32::from_le_bytes(*c)).collect(), alpha, bpp4: true }
}

/// s24 ramp24 (P0, USER: "fences ... removed, invisible colliders"): `convert4` for alpha cut-outs that keeps
/// their coverage. convert4 thresholds the box-filtered alpha at 128: a chain-link fence / wire / thin railing
/// (10-40 % opaque texels) averages to alpha < 128 everywhere at 32 px = fully see-through. Here, when a level
/// would keep < 60 % of the source's opaque share, its see-through texels become opaque by a 4x4 ordered
/// dither with probability alpha / 255 (so ~the source coverage stays, as a dot pattern).
/// Returns (texture, source opaque share, old share at the top level, new share at the top level).
pub fn convert4_cov(w: usize, h: usize, rgba: &[u8], max: usize) -> (PspTexture, f32, f32, f32) {
    const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let px: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let alpha = px.iter().any(|p| p[3] < 128);
    let share = |l: &[[u8; 4]]| l.iter().filter(|p| p[3] >= 128).count() as f32 / l.len().max(1) as f32;
    let c0 = share(&px);
    let nw = floor_pow2(w).min(max).max(32);
    let nh = floor_pow2(h).min(max).max(8);
    let cut = |mut l: Vec<[u8; 4]>, lw: usize, lh: usize| {
        let dither = alpha && share(&l) < c0 * 0.6;
        for (i, p) in l.iter_mut().enumerate() {
            let (x, y) = (i % lw, i / lw);
            let b = (BAYER[(y & 3) * 4 + (x & 3)] as u32 * 16 + 8) as u8; // 8..248
            p[3] = if !alpha || p[3] >= 128 || (dither && p[3] > b) { 255 } else { 0 };
        }
        if alpha {
            dilate(lw, lh, &mut l);
        }
        l
    };
    let top = resample(w, h, &px, nw, nh);
    let c1 = if alpha { share(&top) } else { 1.0 };
    let mut chain = vec![(nw, nh, cut(top, nw, nh))];
    let c2 = share(&chain[0].2);
    let (mut cw, mut ch) = (nw, nh);
    while cw >= 64 && ch >= 16 && chain.len() < 4 {
        let next = cut(resample(cw, ch, &chain.last().unwrap().2, cw / 2, ch / 2), cw / 2, ch / 2);
        cw /= 2;
        ch /= 2;
        chain.push((cw, ch, next));
    }
    let mut pal = median_cut(&chain[0].2, 16);
    pal.resize(16, [0, 0, 0, 0]);
    let nearest = |p: [u8; 4]| -> u8 {
        let mut best = (0usize, i32::MAX);
        for (i, q) in pal.iter().enumerate() {
            let d: i32 = (0..4).map(|c| (p[c] as i32 - q[c] as i32).pow(2) * if c == 3 { 4 } else { 1 }).sum();
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0 as u8
    };
    let levels = chain
        .iter()
        .map(|(lw, lh, l)| {
            let idx: Vec<u8> = l.iter().map(|p| nearest(*p)).collect();
            let packed: Vec<u8> = idx.chunks_exact(2).map(|c| c[0] | (c[1] << 4)).collect();
            swizzle(&packed, lw / 2, *lh)
        })
        .collect();
    (PspTexture { w: nw, h: nh, levels, clut: pal.iter().map(|c| u32::from_le_bytes(*c)).collect(), alpha, bpp4: true }, c0, c1, c2)
}

/// s34 road34: a road decal composited over the road colour under it (`base`, n x n over the decal's 0..1 square): 16 colours,
/// index 0 = see-through where the decal's alpha x opacity is below `cut`. Levels down to 8 px (stored 32 px wide = the GE's
/// smallest 4-bit line; src/world.rs bind_texture), so far lines fade into the road instead of flickering.
pub fn road(w: usize, h: usize, rgba: &[u8], op: f32, base: &[[f32; 3]], n: usize, nw: usize, nh: usize, cut: f32, grain: f32) -> PspTexture {
    // premultiplied, area-filtered
    let (nw, nh) = (floor_pow2(nw), floor_pow2(nh));
    let mut lv: Vec<[f32; 4]> = vec![[0.0; 4]; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
            let mut c = [0f32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = &rgba[(sy * w + sx) * 4..][..4];
                    let a = p[3] as f32 / 255.0 * op;
                    (0..3).for_each(|k| c[k] += p[k] as f32 * a);
                    c[3] += a;
                }
            }
            let k = ((x1 - x0) * (y1 - y0)).max(1) as f32;
            lv[y * nw + x] = c.map(|v| v / k);
        }
    }
    let over = |l: &[[f32; 4]], lw: usize, lh: usize| -> Vec<[u8; 4]> {
        l.iter()
            .enumerate()
            .map(|(i, p)| {
                // bilinear, repeating
                let (fx, fy) = (((i % lw) as f32 + 0.5) / lw as f32 * n as f32 - 0.5 + n as f32, ((i / lw) as f32 + 0.5) / lh as f32 * n as f32 - 0.5 + n as f32);
                let (x, y) = (fx as usize, fy as usize);
                let (u, v) = (fx - x as f32, fy - y as f32);
                let at = |x: usize, y: usize, k: usize| base[y % n * n + x % n][k];
                // psp176: big soft stains (retail lets the road's grain through): grain + an edge that breaks up
                let g = if grain > 0.0 && lw * 2 > nw { let q = (i as u32 ^ 0x5bd1_e995).wrapping_mul(0x9e37_79b1); let q = (q ^ q >> 15).wrapping_mul(0x85eb_ca6b); ((q ^ q >> 13) >> 16 & 255) as f32 / 255.0 } else { 0.5 };
                let c = [0, 1, 2].map(|k| {
                    let b = (at(x, y, k) * (1.0 - u) + at(x + 1, y, k) * u) * (1.0 - v) + (at(x, y + 1, k) * (1.0 - u) + at(x + 1, y + 1, k) * u) * v;
                    ((p[k] + b * (1.0 - p[3])) * (1.0 + (g - 0.5) * grain)).round().clamp(0.0, 255.0) as u8
                });
                [c[0], c[1], c[2], if p[3] >= cut + if grain > 0.0 { g * g * op * 0.6 } else { 0.0 } { 255 } else { 0 }]
            })
            .collect()
    };
    let mut chain = vec![(nw, nh, over(&lv, nw, nh))];
    let (mut cw, mut ch) = (nw, nh);
    while cw >= 16 && ch >= 16 && chain.len() < 5 {
        let (hw, hh) = (cw / 2, ch / 2);
        lv = (0..hw * hh)
            .map(|i| {
                let (x, y) = (i % hw * 2, i / hw * 2);
                [0, 1, 2, 3].map(|k| (lv[y * cw + x][k] + lv[y * cw + x + 1][k] + lv[(y + 1) * cw + x][k] + lv[(y + 1) * cw + x + 1][k]) / 4.0)
            })
            .collect();
        (cw, ch) = (hw, hh);
        chain.push((cw, ch, over(&lv, cw, ch)));
    }
    let alpha = chain[0].2.iter().any(|p| p[3] == 0);
    let solid: Vec<[u8; 4]> = chain[0].2.iter().chain(&chain[1.min(chain.len() - 1)].2).copied().filter(|p| p[3] == 255).collect();
    let mut pal = if alpha { median_cut(&solid, 15) } else { median_cut(&solid, 16) };
    if alpha {
        // the see-through colour = the average road, so filtered edges stay road-coloured
        let mut m = [0f32; 3];
        base.iter().for_each(|b| (0..3).for_each(|k| m[k] += b[k] / base.len() as f32));
        pal.insert(0, [m[0] as u8, m[1] as u8, m[2] as u8, 0]);
    }
    pal.resize(16, [0, 0, 0, 0]);
    let used = (solid.len() > 0) as usize * 16;
    let near = |p: [u8; 4], x: usize, y: usize| -> u8 {
        if alpha && p[3] == 0 {
            return 0;
        }
        // the two nearest colours in a checkerboard when the texel lies between them: no bands in soft grime
        let d = |q: &[u8; 4]| -> i32 { (0..3).map(|c| (p[c] as i32 - q[c] as i32).pow(2)).sum() };
        let (mut a, mut b) = ((0usize, i32::MAX), (0usize, i32::MAX));
        for (i, q) in pal.iter().enumerate().take(used) {
            if q[3] == 0 {
                continue;
            }
            let e = d(q);
            if e < a.1 {
                b = a;
                a = (i, e);
            } else if e < b.1 {
                b = (i, e);
            }
        }
        if (x + y) % 2 == 1 && b.1 != i32::MAX {
            let m = [0, 1, 2].map(|c| (pal[a.0][c] as i32 + pal[b.0][c] as i32) / 2);
            let em: i32 = (0..3).map(|c| (p[c] as i32 - m[c]).pow(2)).sum();
            if em * 2 < a.1 {
                return b.0 as u8;
            }
        }
        a.0 as u8
    };
    let levels = chain
        .iter()
        .map(|(lw, lh, l)| {
            let sw = (*lw).max(32);
            let mut packed = vec![0u8; sw / 2 * lh];
            for y in 0..*lh {
                for x in 0..*lw {
                    packed[y * sw / 2 + x / 2] |= near(l[y * lw + x], x, y) << (x % 2 * 4);
                }
            }
            swizzle(&packed, sw / 2, *lh)
        })
        .collect();
    PspTexture { w: nw, h: nh, levels, clut: pal.iter().map(|c| u32::from_le_bytes(*c)).collect(), alpha, bpp4: true }
}
