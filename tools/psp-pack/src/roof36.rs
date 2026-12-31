// SPDX-License-Identifier: Apache-2.0
//! s36 look36: true roof colours for the far city. Retail's `_al` atlases show most roofs as a small cream patch, and one atlas
//! serves several houses whose real roofs are gravel, slate or white. The PSP draws only those (walls.pak has walls), so rows
//! of roofs stood there in one bright colour. Here the full chunks are looked at from straight above (1 m cells: highest
//! surface, mean colour of its texture); light34.rs then scales the vertex light of each `_al` roof by true / shown colour.
use crate::facade::Pegs;
use crate::lower;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

pub fn on() -> bool {
    std::env::var("PSP_ROOF36").map_or(true, |v| v.trim() != "0")
}

pub struct Roofs {
    o: [i32; 2],
    w: usize,
    h: usize,
    top: Vec<f32>,
    col: Vec<[u8; 3]>,
    /// lowest surface per 16 m tile
    low: Vec<f32>,
    lw: usize,
}

impl Roofs {
    pub fn new(packs: &PackSet, o: [i32; 2], w: usize, h: usize) -> Roofs {
        let lw = w / 16 + 1;
        let mut r = Roofs { o, w, h, top: vec![f32::MIN; w * h], col: vec![[0; 3]; w * h], low: vec![f32::MAX; lw * (h / 16 + 1)], lw };
        for base in crate::fine::exterior_bases(packs) {
            let Some(ch) = packs.read(&format!("{base}.bbchunk_xbox2")).ok().and_then(|d| sr_chunk::parse(&d).ok()) else { continue };
            let mut pegs = Pegs::new(packs);
            let cp = [format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()];
            let mut mean: HashMap<usize, Option<[u8; 3]>> = HashMap::new();
            for m in &ch.meshes {
                if m.uvs.len() != m.positions.len() {
                    continue;
                }
                for sm in &m.submeshes {
                    let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_ALPHA_HINT;
                    let Some(ti) = sm.texture else { continue };
                    if sm.flags & skip != 0 {
                        continue;
                    }
                    let name = lower(&ch.textures[ti]);
                    if ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| name.starts_with(p)) {
                        continue;
                    }
                    let c = *mean.entry(ti).or_insert_with(|| {
                        let (_, _, px, cut) = pegs.get(&name, &cp)?;
                        let (mut a, mut n) = ([0u64; 3], 0u64);
                        for p in px.chunks_exact(4).filter(|p| p[3] > 128) {
                            for k in 0..3 {
                                a[k] += p[k] as u64;
                            }
                            n += 1;
                        }
                        (n > 0 && !cut).then(|| a.map(|v| (v / n) as u8))
                    });
                    let Some(c) = c else { continue };
                    for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                        let p = [t[0], t[1], t[2]].map(|i| m.positions[i as usize]);
                        if p.iter().flatten().all(|x| x.is_finite()) {
                            r.raster(p, c);
                        }
                    }
                }
            }
        }
        r
    }

    fn raster(&mut self, [a, b, c]: [[f32; 3]; 3], col: [u8; 3]) {
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-3 {
            return;
        }
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], -det, u[0] * v[1] - u[1] * v[0]];
        if n[1].abs() < 0.4 * n.iter().map(|x| x * x).sum::<f32>().sqrt() {
            return; // walls
        }
        let f = |x: f32, k: usize| (x.floor() as i32 - self.o[k]).max(0) as usize;
        let (x0, x1) = (f(a[0].min(b[0]).min(c[0]), 0), f(a[0].max(b[0]).max(c[0]), 0).min(self.w - 1));
        let (z0, z1) = (f(a[2].min(b[2]).min(c[2]), 1), f(a[2].max(b[2]).max(c[2]), 1).min(self.h - 1));
        for z in z0..=z1 {
            for x in x0..=x1 {
                let (px, pz) = ((x as i32 + self.o[0]) as f32 + 0.5, (z as i32 + self.o[1]) as f32 + 0.5);
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                if w1 >= 0.0 && w2 >= 0.0 && w1 + w2 <= 1.0 {
                    let y = a[1] + (b[1] - a[1]) * w1 + (c[1] - a[1]) * w2;
                    let i = z * self.w + x;
                    if y > self.top[i] {
                        self.top[i] = y;
                        self.col[i] = col;
                    }
                    let l = &mut self.low[z / 16 * self.lw + x / 16];
                    *l = l.min(y);
                }
            }
        }
    }

    /// True colour (0..1) under a roof triangle, `None` = not a roof or nothing like it in the full chunks.
    pub fn colour(&self, p: [[f32; 3]; 3]) -> Option<[f32; 3]> {
        let c = [0, 1, 2].map(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0);
        let (cx, cz) = (c[0].floor() as i32 - self.o[0], c[2].floor() as i32 - self.o[1]);
        if cx < 0 || cz < 0 || cx as usize >= self.w || cz as usize >= self.h {
            return None;
        }
        let (tx, tz) = (cx / 16, cz / 16);
        let mut lo = f32::MAX;
        for z in tz - 1..=tz + 1 {
            for x in tx - 1..=tx + 1 {
                if x >= 0 && z >= 0 && (x as usize) < self.lw {
                    lo = lo.min(self.low.get(z as usize * self.lw + x as usize).copied().unwrap_or(f32::MAX));
                }
            }
        }
        if lo == f32::MAX || c[1] < lo + 2.5 {
            return None;
        }
        const N: usize = 9;
        let (mut s, mut n, mut all) = ([0f32; 3], 0f32, 0f32);
        for i in 0..N {
            for j in 0..N - i {
                let (b, d) = ((i as f32 + 0.33) / N as f32, (j as f32 + 0.33) / N as f32);
                let q = [0, 1, 2].map(|k| p[0][k] * (1.0 - b - d) + p[1][k] * b + p[2][k] * d);
                all += 1.0;
                let (x, z) = (q[0].floor() as i32 - self.o[0], q[2].floor() as i32 - self.o[1]);
                if x < 0 || z < 0 || x as usize >= self.w || z as usize >= self.h {
                    continue;
                }
                let k = z as usize * self.w + x as usize;
                if (self.top[k] - q[1]).abs() < 3.0 {
                    for e in 0..3 {
                        s[e] += self.col[k][e] as f32 / 255.0;
                    }
                    n += 1.0;
                }
            }
        }
        (n >= all * 0.35).then(|| s.map(|v| v / n))
    }
}
