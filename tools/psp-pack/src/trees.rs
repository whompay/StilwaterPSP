// SPDX-License-Identifier: Apache-2.0
//! s24 ramp24 (P0, USER 2026-12-11 00:09: "trees, fences & small walls removed ... invisible colliders"):
//! CHEAP TREES for props.pak. Retail places ~17k SpeedTrees per the chunk tail section `movers404`
//! (desktop stilwater trees.rs / sr-props trees.rs); the PSP drew none of them while their trunk
//! colliders block. Each tree here = a 3-sided trunk prism (6 tris, bark texture) + 3 crossed
//! vertical leaf cards and one flat one (8 tris, the leaf atlas' first cluster image), sized from
//! the SpeedTree model (sr-tree) and the placement transform. Same textures for every tree of a
//! species (21 species). props.rs puts them in the class 2 (collider) cells: drawn to the collider
//! distance, never dropped. Env PSP_TREES24=0 = no trees (old pak).
use glam::{Mat4, Vec3};
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

pub fn on() -> bool {
    std::env::var("PSP_TREES24").map_or(true, |v| v.trim() != "0")
}

/// CRC-32 (reflected 0xEDB88320, init 0, lower case) = sr-props tree_hash.
pub fn tree_hash(name: &str) -> u32 {
    let mut c = 0u32;
    for b in name.bytes() {
        c ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    c
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Tree placements of a chunk: (tree hash, engine-space transform incl. scale) (= sr-props tree_placements).
pub fn placements(data: &[u8]) -> Vec<(u32, Mat4)> {
    let mut out = Vec::new();
    let Ok(layout) = sr_chunk::layout::walk(data) else { return out };
    let Ok((sections, _)) = sr_chunk::tail::walk(data, &layout) else { return out };
    let Some(s) = sections.iter().find(|s| s.name == "movers404") else { return out };
    let Some(n) = be32(data, s.start) else { return out };
    let n = n as usize;
    if n > s.end.saturating_sub(s.start + 4) / 96 {
        return out;
    }
    for i in 0..n {
        let at = s.start + 4 + 96 * i;
        let f = |o: usize| be32(data, at + o).map(f32::from_bits).unwrap_or(f32::NAN);
        let pos = [f(12), f(16), f(20)];
        let mut rot = [[0.0f32; 3]; 3];
        for (r, row) in rot.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = f(24 + (r * 3 + c) * 4);
            }
        }
        let scale = f(60);
        let finite = pos.iter().chain(rot.iter().flatten()).all(|v| v.is_finite() && v.abs() < 1.0e5);
        if !finite || !scale.is_finite() || !(0.01..=200.0).contains(&scale) {
            continue;
        }
        let Some(hash) = be32(data, at + 8) else { continue };
        // sr-props math.rs engine_transform: X mirrored
        let sign = [-1.0f32, 1.0, 1.0];
        let mut c = [[0.0f32; 4]; 4];
        for col in 0..3 {
            for row in 0..3 {
                c[col][row] = sign[col] * rot[col][row] * sign[row] * scale;
            }
        }
        c[3] = [-pos[0], pos[1], pos[2], 1.0];
        out.push((hash, Mat4::from_cols_array_2d(&c)));
    }
    out
}

/// A species' cheap form in model space (X mirrored, ~1 unit tall).
#[derive(Clone)]
pub struct Cheap {
    pub peg: String,
    pub bark: String,
    pub leaf: String,
    /// trunk radius at the base, trunk top
    pub r: f32,
    /// s34 light34: trunk radius above the root flare (0 = PSP_TRUNK34=0) and the trunk's centre at the top (it leans)
    pub r_mid: f32,
    pub top_c: Vec3,
    pub trunk_top: f32,
    /// canopy box (model space)
    pub cmin: Vec3,
    pub cmax: Vec3,
    /// s24 trees24b: baked impostor texture name (`t24b_<model>`, see [`impostor`]), its half width and
    /// height in model units (cards from y 0 to `imp_top`)
    pub imp: Option<String>,
    pub imp_half: f32,
    pub imp_top: f32,
}

pub struct Models {
    names: HashMap<u32, String>,
    cache: HashMap<u32, Option<Cheap>>,
}

impl Models {
    pub fn new(packs: &PackSet) -> Self {
        let mut names = HashMap::new();
        for (_, e) in packs.by_extension("spt_xbox2") {
            let n = e.name.to_ascii_lowercase();
            let stem = n.rsplit_once('.').map_or(n.as_str(), |s| s.0).to_owned();
            names.insert(tree_hash(&format!("{stem}.spt")), e.name.clone());
        }
        Models { names, cache: HashMap::new() }
    }

    /// s24 trees24b: every model hash (sorted)
    pub fn hashes(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.names.keys().copied().collect();
        v.sort();
        v
    }

    pub fn get(&mut self, packs: &PackSet, hash: u32) -> Option<Cheap> {
        if let Some(c) = self.cache.get(&hash) {
            return c.clone();
        }
        let built = self.names.get(&hash).and_then(|n| build(packs, n));
        if let Some(c) = &built {
            println!("trees24: model {:08x} {} bark {} leaf {} r {:.3} trunk {:.2} canopy {:.2?}..{:.2?}", hash, c.peg, c.bark, c.leaf, c.r, c.trunk_top, c.cmin, c.cmax);
        } else {
            println!("trees24: model {:08x} NOT built ({:?})", hash, self.names.get(&hash));
        }
        self.cache.insert(hash, built.clone());
        built
    }
}

fn mirror(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

fn build(packs: &PackSet, name: &str) -> Option<Cheap> {
    let data = packs.read(name).ok()?;
    let t = sr_tree::parse(&data).ok()?;
    let (mut bmin, mut bmax) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let (mut lmin, mut lmax) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut leaf_n = 0usize;
    let mut size_sum = 0.0f32;
    for m in &t.meshes {
        for v in &m.vertices {
            let p = mirror(v.position);
            if !p.is_finite() || p.abs().max_element() > 100.0 {
                continue;
            }
            match m.kind {
                sr_tree::MeshKind::Branches => {
                    bmin = bmin.min(p);
                    bmax = bmax.max(p);
                }
                sr_tree::MeshKind::Fronds | sr_tree::MeshKind::Leaves => {
                    lmin = lmin.min(p);
                    lmax = lmax.max(p);
                    leaf_n += 1;
                    if m.kind == sr_tree::MeshKind::Leaves {
                        size_sum += if v.extra[4] > 0.0 { v.extra[4] } else { 1.0 };
                    }
                }
                sr_tree::MeshKind::LeafLod => {}
            }
        }
    }
    let have_b = bmin.x <= bmax.x;
    if leaf_n == 0 && !have_b {
        return None;
    }
    // leaf cards stick out of their centres by ~ the card corner size
    let card = t.leaf_corners.iter().map(|c| c.length()).fold(0.0f32, f32::max) * if leaf_n > 0 { (size_sum / leaf_n as f32).max(0.2) } else { 1.0 };
    let (cmin, cmax) = if leaf_n > 0 { (lmin - Vec3::splat(card * 0.5), lmax + Vec3::splat(card * 0.5)) } else { (bmin, bmax) };
    let height = cmax.y.max(if have_b { bmax.y } else { 0.0 }).max(0.05);
    // trunk: radius of the branch vertices in the lowest 8 % of the tree
    let mut r = 0.0f32;
    if let Some(m) = t.meshes.iter().find(|m| m.kind == sr_tree::MeshKind::Branches) {
        for v in &m.vertices {
            let p = mirror(v.position);
            if p.is_finite() && p.y < height * 0.08 {
                r = r.max(Vec3::new(p.x, 0.0, p.z).length());
            }
        }
    }
    let r = if r > 0.0 { r.min(height * 0.08) } else { height * 0.025 };
    let trunk_top = (cmin.y + (cmax.y - cmin.y) * 0.35).clamp(height * 0.15, height * 0.9);
    // s34 light34: radius (median) and centre of the branch vertices in a height band, near `c`
    let band = |lo: f32, hi: f32, c: Vec3, reach: f32| -> Option<(f32, Vec3)> {
        let m = t.meshes.iter().find(|m| m.kind == sr_tree::MeshKind::Branches)?;
        let p: Vec<Vec3> = m.vertices.iter().map(|v| mirror(v.position)).filter(|p| p.is_finite() && p.y >= lo && p.y <= hi && (p.x - c.x).hypot(p.z - c.z) < reach).collect();
        if p.len() < 6 {
            return None;
        }
        let c = p.iter().copied().sum::<Vec3>() / p.len() as f32;
        let mut d: Vec<f32> = p.iter().map(|p| (p.x - c.x).hypot(p.z - c.z)).collect();
        d.sort_by(f32::total_cmp);
        Some((d[d.len() / 2], c))
    };
    let (mut r_mid, mut top_c) = (0.0, Vec3::ZERO);
    if std::env::var("PSP_TRUNK34").map_or(true, |v| v.trim() != "0") {
        let mid = band(height * 0.09, height * 0.2, Vec3::ZERO, r * 1.6 + height * 0.03);
        r_mid = mid.map_or(r * 0.7, |m| m.0.clamp(r * 0.25, r));
        let c0 = mid.map_or(Vec3::ZERO, |m| m.1);
        top_c = band(trunk_top * 0.8, trunk_top * 1.1, c0, r_mid * 2.0 + height * 0.02).map_or(c0, |m| m.1);
        top_c.y = 0.0;
        println!("trunk34: {name} height {height:.3} r {r:.3} -> mid {r_mid:.3} lean {:.3},{:.3}", top_c.x, top_c.z);
    }
    let peg = format!("{}.peg_xbox2", t.tree_name.to_ascii_lowercase());
    // s24 trees24b: bake the real tree (branches + fronds + leaf cards with the retail leaf atlas) into an
    // impostor texture (PSP_TREES24B=0 = ramp24's cards on the leaf atlas)
    let stem = name.to_ascii_lowercase();
    let stem = stem.rsplit_once('.').map_or(stem.as_str(), |s| s.0).to_owned();
    // s25 trees25: these bake badly (orange_rose: 16 px leaf texture -> black sticks; tall_grass: leaf 'blank.tga'
    // -> almost invisible; LOOKED _engine_scratch/psp/s25/trees25/rust_bake_sheet.png) -> keep the old cards
    let skip25 = ["orange_rose", "tall_grass"].iter().any(|k| stem.starts_with(k));
    let (imp, imp_half, imp_top) = match (on24b() && !skip25).then(|| bake(packs, &t, &peg)).flatten() {
        Some((w, h, rgba, half, top)) => {
            let n = format!("t24b_{stem}");
            IMPOSTORS.lock().unwrap().insert(n.clone(), (w, h, rgba));
            println!("trees24b: baked {n} {w}x{h} half {half:.3} top {top:.3} (model h {height:.3}, old canopy {cmin:.2?}..{cmax:.2?})");
            (Some(n), half, top)
        }
        None => {
            println!("trees24b: {stem} NOT baked (old cards)");
            (None, 0.0, 0.0)
        }
    };
    Some(Cheap { peg, bark: t.bark_texture.to_ascii_lowercase(), leaf: t.leaf_texture.to_ascii_lowercase(), r, r_mid, top_c, trunk_top, cmin, cmax, imp, imp_half, imp_top })
}

// ---------------------------------------------------------------------------------------------
// s24 trees24b (tree looks, coord 01:25): ramp24's cards showed one leaf-cluster quadrant stretched over
// the whole canopy (= flat olive blobs, too big). The retail leaf atlas (`<tree>.tga`, 512x512) = leaf
// cluster images in its left half (top / bottom 256x256, leaf map even / odd) + SpeedTree's own 360-degree
// impostors (right half, ~30x60 px each = too small for near trees). So psp-pack renders each model once:
// orthographic side view of its branches (bark colour), fronds and leaf cards (camera-facing like the
// game's shader: corner offsets in the view plane, cluster image, alpha test), z-buffered, 4x4 super-
// sampled, shaded (lighter at the top and the front) -> RGBA impostor 64..128 px. The cheap tree draws
// it on 3 crossed vertical cards sized to the baked bounds (= the real tree size) + the bark trunk prism.
// ---------------------------------------------------------------------------------------------

/// PSP_TREES24B=0: ramp24's leaf-atlas cards (no bake).
pub fn on24b() -> bool {
    std::env::var("PSP_TREES24B").map_or(true, |v| v.trim() != "0")
}

static IMPOSTORS: std::sync::Mutex<std::collections::BTreeMap<String, (usize, usize, Vec<u8>)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Baked impostor (w, h, RGBA) by texture name (`t24b_<model>`).
pub fn impostor(name: &str) -> Option<(usize, usize, Vec<u8>)> {
    IMPOSTORS.lock().unwrap().get(name).cloned()
}

/// All baked impostors (for `psp-pack <packs> trees24b <dir>`).
pub fn impostors() -> Vec<(String, usize, usize, Vec<u8>)> {
    IMPOSTORS.lock().unwrap().iter().map(|(n, (w, h, d))| (n.clone(), *w, *h, d.clone())).collect()
}

struct BakeTri {
    p: [Vec3; 3],
    uv: Option<[[f32; 2]; 3]>,
    n: Vec3,
    leaf: bool,
}

fn sample(tex: &(usize, usize, Vec<u8>), u: f32, v: f32) -> [u8; 4] {
    let (w, h, d) = tex;
    let x = ((u * *w as f32) as isize).clamp(0, *w as isize - 1) as usize;
    let y = ((v * *h as f32) as isize).clamp(0, *h as isize - 1) as usize;
    let i = (y * w + x) * 4;
    [d[i], d[i + 1], d[i + 2], d[i + 3]]
}

/// (w, h, RGBA, half width, top) of the baked side view, model units (X mirrored).
fn bake(packs: &PackSet, t: &sr_tree::TreeAsset, peg: &str) -> Option<(usize, usize, Vec<u8>, f32, f32)> {
    let data = packs.read(peg).ok()?;
    let entries = sr_formats::peg::entries(&data).ok()?;
    let find = |n: &str| entries.iter().find(|e| e.name.eq_ignore_ascii_case(n)).and_then(|e| sr_formats::peg::decode(&data, e).ok());
    let leaf = find(&t.leaf_texture).filter(|d| d.width >= 64 && d.height >= 64)?;
    let leaf = (leaf.width, leaf.height, leaf.rgba);
    let bark_avg = find(&t.bark_texture).map_or([90.0f32, 80.0, 70.0], |b| {
        let mut s = [0f64; 3];
        for p in b.rgba.chunks_exact(4) {
            for k in 0..3 {
                s[k] += p[k] as f64;
            }
        }
        let n = (b.rgba.len() / 4).max(1) as f64;
        s.map(|v| (v / n) as f32)
    });
    let mut tris: Vec<BakeTri> = Vec::new();
    for m in &t.meshes {
        let n_v = m.vertices.len();
        let ok = |i: &[u32]| i.iter().all(|&k| (k as usize) < n_v);
        match m.kind {
            sr_tree::MeshKind::Branches => {
                for i in m.indices.chunks_exact(3).filter(|i| ok(i)).map(|i| [i[0], i[1], i[2]]) {
                    let v = i.map(|k| &m.vertices[k as usize]);
                    let n = v.iter().map(|v| mirror(Vec3::new(v.extra[0], v.extra[1], v.extra[2]))).sum::<Vec3>().normalize_or(Vec3::Z);
                    tris.push(BakeTri { p: v.map(|v| mirror(v.position)), uv: None, n, leaf: false });
                }
            }
            sr_tree::MeshKind::Fronds => {
                // rows of 3 vertices, the wind weight extra[2] resets at a new frond (desktop trees.rs)
                let rows = n_v / 3;
                let mut uv = vec![[0.0f32; 2]; n_v];
                let mut starts = vec![0usize];
                for r in 1..rows {
                    if m.vertices[r * 3].extra[2] < m.vertices[(r - 1) * 3].extra[2] - 1e-4 {
                        starts.push(r);
                    }
                }
                starts.push(rows);
                for f in starts.windows(2) {
                    let nr = (f[1] - f[0]).max(2);
                    for r in f[0]..f[1] {
                        let tt = (r - f[0]) as f32 / (nr - 1) as f32;
                        for c in 0..3 {
                            uv[r * 3 + c] = [0.5 * (c as f32 * 0.5), 0.5 * (1.0 - tt)];
                        }
                    }
                }
                for i in m.indices.chunks_exact(3).filter(|i| ok(i)).map(|i| [i[0], i[1], i[2]]) {
                    let v = i.map(|k| &m.vertices[k as usize]);
                    let n = v.iter().map(|v| mirror(v.normal)).sum::<Vec3>().normalize_or(Vec3::Z);
                    tris.push(BakeTri { p: v.map(|v| mirror(v.position)), uv: Some(i.map(|k| uv[k as usize])), n, leaf: true });
                }
            }
            sr_tree::MeshKind::Leaves => {
                const CUV: [[f32; 2]; 4] = [[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
                for q in m.vertices.chunks_exact(4) {
                    let c0 = q[0].extra[3] as usize & !3;
                    if c0 + 3 >= t.leaf_corners.len() {
                        continue;
                    }
                    let size = if q[0].extra[4] > 0.0 { q[0].extra[4] } else { 1.0 };
                    let oy = if (q[0].extra[5] as usize) % 2 == 0 { 0.0 } else { 0.5 };
                    let c = mirror(q[0].position);
                    // camera-facing card: corner offsets in the view plane (x right, y up)
                    let p = [0, 1, 2, 3].map(|k| c + Vec3::new(t.leaf_corners[c0 + k].x * size, t.leaf_corners[c0 + k].y * size, 0.0));
                    let uv = CUV.map(|u| [0.5 * u[0], oy + 0.5 * u[1]]);
                    let n = mirror(q[0].normal);
                    for (a, b, d) in [(0, 1, 2), (0, 2, 3)] {
                        tris.push(BakeTri { p: [p[a], p[b], p[d]], uv: Some([uv[a], uv[b], uv[d]]), n, leaf: true });
                    }
                }
            }
            sr_tree::MeshKind::LeafLod => {}
        }
    }
    let pts = || tris.iter().flat_map(|t| t.p.iter()).filter(|p| p.is_finite() && p.abs().max_element() < 100.0);
    if tris.is_empty() {
        return None;
    }
    let half = pts().map(|p| p.x.abs()).fold(0.0f32, f32::max);
    let top = pts().map(|p| p.y).fold(0.0f32, f32::max);
    let (zmin, zmax) = pts().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.z), a.1.max(p.z)));
    if !(half > 1e-3 && top > 1e-3) {
        return None;
    }
    let asp = 2.0 * half / top;
    let (w, h) = if asp < 0.75 { (64usize, 128usize) } else if asp > 1.5 { (128, 64) } else { (128, 128) };
    // s26 near26: near trees were soft mush (128 px over a 10+ m canopy = ~10 px/m, magnified next to the
    // player). Models whose baked top is over PSP_TREES26_TOP MODEL units (default 0.68 = live oak 1.1, aspen
    // 0.8-0.9, apple 0.75-0.85, black gum 0.69-0.77; not poplar 0.6-0.65, boxwood 0.5, spruce 0.37) bake at twice
    // the size (<= 256 px). OPT-IN (PSP_TREES26=1): the real blur was the 32 px mip (pak.rs resident_tex), and
    // 256 px levels cost ~32 KiB resident each.
    let big26 = std::env::var("PSP_TREES26").map_or(false, |v| v.trim() == "1")
        && top > std::env::var("PSP_TREES26_TOP").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.68);
    let (w, h) = if big26 { (w * 2, h * 2) } else { (w, h) };
    const SS: usize = 4;
    let (sw, sh) = (w * SS, h * SS);
    let mut col = vec![[0f32; 3]; sw * sh];
    let mut zb = vec![f32::MIN; sw * sh];
    let sun = Vec3::new(0.45, 0.78, 0.43).normalize();
    for tr in &tris {
        if !tr.p.iter().all(|p| p.is_finite() && p.abs().max_element() < 100.0) {
            continue;
        }
        let sx = tr.p.map(|p| (p.x + half) / (2.0 * half) * sw as f32);
        let sy = tr.p.map(|p| (top - p.y) / top * sh as f32);
        let den = (sy[1] - sy[2]) * (sx[0] - sx[2]) + (sx[2] - sx[1]) * (sy[0] - sy[2]);
        if den.abs() < 1e-9 {
            continue;
        }
        let x0 = sx.iter().copied().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let x1 = (sx.iter().copied().fold(f32::MIN, f32::max).ceil() as isize).min(sw as isize - 1);
        let y0 = sy.iter().copied().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let y1 = (sy.iter().copied().fold(f32::MIN, f32::max).ceil() as isize).min(sh as isize - 1);
        if x1 < 0 || y1 < 0 {
            continue;
        }
        let lam = tr.n.dot(sun).max(0.0);
        for py in y0..=y1 as usize {
            for px in x0..=x1 as usize {
                let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                let l0 = ((sy[1] - sy[2]) * (fx - sx[2]) + (sx[2] - sx[1]) * (fy - sy[2])) / den;
                let l1 = ((sy[2] - sy[0]) * (fx - sx[2]) + (sx[0] - sx[2]) * (fy - sy[2])) / den;
                let l2 = 1.0 - l0 - l1;
                if l0 < 0.0 || l1 < 0.0 || l2 < 0.0 {
                    continue;
                }
                let z = l0 * tr.p[0].z + l1 * tr.p[1].z + l2 * tr.p[2].z;
                let i = py * sw + px;
                if z <= zb[i] {
                    continue;
                }
                let c = match tr.uv {
                    Some(uv) => {
                        let u = l0 * uv[0][0] + l1 * uv[1][0] + l2 * uv[2][0];
                        let v = l0 * uv[0][1] + l1 * uv[1][1] + l2 * uv[2][1];
                        let s = sample(&leaf, u, v);
                        if s[3] < 128 {
                            continue;
                        }
                        [s[0] as f32, s[1] as f32, s[2] as f32]
                    }
                    None => bark_avg,
                };
                let yy = (l0 * tr.p[0].y + l1 * tr.p[1].y + l2 * tr.p[2].y) / top;
                let front = (z - zmin) / (zmax - zmin).max(1e-6);
                let shade = (0.75 + 0.25 * yy) * (0.80 + 0.20 * front) * if tr.leaf { 0.80 + 0.35 * lam } else { 0.75 + 0.45 * lam };
                zb[i] = z;
                col[i] = c.map(|v| v * shade);
            }
        }
    }
    // 4x4 box filter: colour = mean of the covered samples, alpha = coverage (x1.4, the cut-out keeps thin
    // twigs / leaf edges)
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (mut s, mut n) = ([0f32; 3], 0usize);
            for sy in 0..SS {
                for sx in 0..SS {
                    let i = (y * SS + sy) * sw + x * SS + sx;
                    if zb[i] > f32::MIN {
                        for k in 0..3 {
                            s[k] += col[i][k];
                        }
                        n += 1;
                    }
                }
            }
            let o = (y * w + x) * 4;
            if n > 0 {
                for k in 0..3 {
                    rgba[o + k] = (s[k] / n as f32).clamp(0.0, 255.0) as u8;
                }
            }
            rgba[o + 3] = ((n as f32 / (SS * SS) as f32) * 255.0 * 1.4).min(255.0) as u8;
        }
    }
    Some((w, h, rgba, half, top))
}

/// s34 light34: every bark texture as retail has it, `<dir>/<bark>.ppm`.
pub fn dump_bark(packs: &PackSet, m: &mut Models, dir: &str) {
    for h in m.hashes() {
        let Some(c) = m.get(packs, h) else { continue };
        let Ok(d) = packs.read(&c.peg) else { continue };
        let Ok(e) = sr_formats::peg::entries(&d) else { continue };
        let Some(t) = e.iter().find(|e| e.name.eq_ignore_ascii_case(&c.bark)).and_then(|e| sr_formats::peg::decode(&d, e).ok()) else {
            println!("bark34: {} {} missing", c.peg, c.bark);
            continue;
        };
        let mut f = format!("P6\n{} {}\n255\n", t.width, t.height).into_bytes();
        t.rgba.chunks_exact(4).for_each(|p| f.extend_from_slice(&p[..3]));
        let _ = std::fs::write(format!("{dir}/bark_{}_{}.ppm", c.peg.trim_end_matches(".peg_xbox2"), c.bark.trim_end_matches(".tga")), f);
    }
}

/// s24 trees24b: write every baked impostor as `<dir>/<name>.tga` (32-bit, for a look).
pub fn dump(dir: &str) {
    let _ = std::fs::create_dir_all(dir);
    for (n, w, h, d) in impostors() {
        let mut f = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, w as u8, (w >> 8) as u8, h as u8, (h >> 8) as u8, 32, 0x28];
        for p in d.chunks_exact(4) {
            f.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let _ = std::fs::write(format!("{dir}/{n}.tga"), f);
    }
}

/// s34 light34: metres per bark repeat (round the trunk and up).
const BARK_M: f32 = 1.5;
/// The bark textures are 1:4 strips (64x256, 128x512): one repeat is 4 x as high as wide (it was squeezed 4x = the zebra stripes).
const BARK_H: f32 = 4.0;

/// s34 light34: bark contrast: at 64 texels black gaps next to white ridges shimmer as zebra print: pulled 45 % towards the mean, which
/// loses most of its blue / grey cast (by eye, desktop church yard: dark warm brown trunks).
pub fn soften_bark(rgba: &mut [u8]) {
    if std::env::var("PSP_TRUNK34").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let n = (rgba.len() / 4).max(1) as f32;
    let mut m = [0f32; 3];
    rgba.chunks_exact(4).for_each(|p| (0..3).for_each(|k| m[k] += p[k] as f32 / n));
    let l = (m[0] + m[1] + m[2]) / 3.0;
    let t = [1.10, 0.98, 0.84].map(|w| l * w);
    for p in rgba.chunks_exact_mut(4) {
        for k in 0..3 {
            let to = m[k] + (t[k] - m[k]) * 0.6;
            p[k] = (to + (p[k] as f32 - m[k]) * 0.55).clamp(0.0, 255.0) as u8;
        }
    }
}

/// World-space triangles (p, n, uv) of one placed cheap tree: (bark tris, leaf tris).
pub fn tris(c: &Cheap, xf: Mat4) -> (Vec<[([f32; 3], [f32; 3], [f32; 2]); 3]>, Vec<[([f32; 3], [f32; 3], [f32; 2]); 3]>) {
    let w = |p: Vec3| xf.transform_point3(p).to_array();
    let wn = |n: Vec3| xf.transform_vector3(n).normalize_or(Vec3::Y).to_array();
    let mut bark = Vec::new();
    let mut leaf = Vec::new();
    // trunk: 3-sided prism, centre at the origin, base slightly below 0
    let (r, top) = (c.r, c.trunk_top);
    let sc = xf.transform_vector3(Vec3::Y).length().max(0.01);
    let vtile = (top * sc / 2.0).max(1.0); // bark tile ~ every 2 m
    for k in 0..3 {
        let a0 = k as f32 * core::f32::consts::TAU / 3.0;
        let a1 = a0 + core::f32::consts::TAU / 3.0;
        let (p0, p1) = (Vec3::new(a0.cos() * r, 0.0, a0.sin() * r), Vec3::new(a1.cos() * r, 0.0, a1.sin() * r));
        let (mut q0, mut q1) = (Vec3::new(p0.x * 0.6, top, p0.z * 0.6), Vec3::new(p1.x * 0.6, top, p1.z * 0.6));
        // s34 light34: the prism had the radius of the root flare all the way up and 1 bark repeat round a 4-6 m girth = stretched
        // sideways 2-3x. Now: foot 1.35 x / top 0.95 x the trunk's real radius (a triangle has less width than its circle), the
        // lean, and square texels: TRUNK_U repeats round the trunk, as many metres per repeat upwards.
        let (mut p0, mut p1) = (p0, p1);
        if c.r_mid > 0.0 {
            let (rb, rt) = ((c.r_mid * 1.45).min(r.max(c.r_mid)), c.r_mid * 1.0);
            (p0, p1) = (Vec3::new(a0.cos() * rb, 0.0, a0.sin() * rb), Vec3::new(a1.cos() * rb, 0.0, a1.sin() * rb));
            (q0, q1) = (Vec3::new(a0.cos() * rt, top, a0.sin() * rt) + c.top_c, Vec3::new(a1.cos() * rt, top, a1.sin() * rt) + c.top_c);
        }
        let (b0, b1) = (p0 - Vec3::Y * 0.02, p1 - Vec3::Y * 0.02);
        let n0 = Vec3::new(a0.cos(), 0.0, a0.sin());
        let n1 = Vec3::new(a1.cos(), 0.0, a1.sin());
        let girth = 3.0 * 3f32.sqrt() * c.r_mid * sc;
        let turns = if c.r_mid > 0.0 { (girth / BARK_M).round().max(1.0) } else { 1.0 };
        let vtile = if c.r_mid > 0.0 { top * sc / (girth / turns * BARK_H) } else { vtile };
        let (u0, u1) = (k as f32 / 3.0 * turns, (k + 1) as f32 / 3.0 * turns);
        let v = |p: Vec3, n: Vec3, uv: [f32; 2]| (w(p), wn(n), uv);
        // both windings are fine: outward = counter-clockwise seen from outside in engine space? emit the
        // pair in the order desktop bark strips use; props draw opaque with culling, so add both faces cheaply
        // only for the trunk front (3 quads = 6 tris)
        bark.push([v(b0, n0, [u0, vtile]), v(q1, n1, [u1, 0.0]), v(b1, n1, [u1, vtile])]);
        bark.push([v(b0, n0, [u0, vtile]), v(q0, n0, [u0, 0.0]), v(q1, n1, [u1, 0.0])]);
    }
    // s24 trees24b: 3 crossed vertical cards with the baked impostor (bounds = the real tree), per-tree
    // brightness (normal tilted away from the sun by a hash of the position: baked light 0.85..1.0 at the top)
    // and darker towards the bottom (Gouraud); 6 tris
    if c.imp.is_some() {
        let o = xf.w_axis;
        let seed = ((o.x * 12.9898 + o.z * 78.233).sin() * 43758.547).fract().abs();
        let away = Vec3::new(-0.72, 0.0, -0.69);
        let n_top = (Vec3::Y + away * (seed * 0.5)).normalize().to_array();
        let n_bot = (Vec3::Y + away * (seed * 0.5 + 0.8)).normalize().to_array();
        let flip = seed > 0.5; // mirrored image on every other tree
        let (hw, top) = (c.imp_half, c.imp_top);
        for k in 0..3 {
            let a = k as f32 * core::f32::consts::PI / 3.0 + seed * 0.7;
            let d = Vec3::new(a.cos(), 0.0, a.sin()) * hw;
            let (u0, u1) = if (k == 1) ^ flip { (1.0f32, 0.0f32) } else { (0.0, 1.0) };
            let (bl, br) = (-d - Vec3::Y * 0.01, d - Vec3::Y * 0.01);
            let (tl, tr) = (-d + Vec3::Y * top, d + Vec3::Y * top);
            let v = |p: Vec3, n: [f32; 3], uv: [f32; 2]| (w(p), n, uv);
            leaf.push([v(bl, n_bot, [u0, 1.0]), v(tr, n_top, [u1, 0.0]), v(br, n_bot, [u1, 1.0])]);
            leaf.push([v(bl, n_bot, [u0, 1.0]), v(tl, n_top, [u0, 0.0]), v(tr, n_top, [u1, 0.0])]);
        }
        return (bark, leaf);
    }
    // canopy: 3 vertical cards through the canopy centre (60 deg apart) + 1 flat card at 55 % height
    let (lo, hi) = (c.cmin, c.cmax);
    let ctr = (lo + hi) * 0.5;
    let half = ((hi.x - lo.x).max(hi.z - lo.z) * 0.5).max(0.05);
    let (u0, u1, v0, v1) = (0.0f32, 0.5f32, 0.0f32, 0.5f32);
    let up = Vec3::Y;
    for k in 0..3 {
        let a = k as f32 * core::f32::consts::PI / 3.0;
        let d = Vec3::new(a.cos(), 0.0, a.sin()) * half;
        let (bl, br) = (Vec3::new(ctr.x, lo.y, ctr.z) - d, Vec3::new(ctr.x, lo.y, ctr.z) + d);
        let (tl, tr) = (Vec3::new(ctr.x, hi.y, ctr.z) - d, Vec3::new(ctr.x, hi.y, ctr.z) + d);
        let v = |p: Vec3, uv: [f32; 2]| (w(p), wn(up), uv);
        leaf.push([v(bl, [u0, v1]), v(tr, [u1, v0]), v(br, [u1, v1])]);
        leaf.push([v(bl, [u0, v1]), v(tl, [u0, v0]), v(tr, [u1, v0])]);
    }
    let y = lo.y + (hi.y - lo.y) * 0.55;
    let (a, b, cc, d) = (Vec3::new(ctr.x - half, y, ctr.z - half), Vec3::new(ctr.x + half, y, ctr.z - half), Vec3::new(ctr.x + half, y, ctr.z + half), Vec3::new(ctr.x - half, y, ctr.z + half));
    let v = |p: Vec3, uv: [f32; 2]| (w(p), wn(up), uv);
    leaf.push([v(a, [u0, v0]), v(b, [u1, v0]), v(cc, [u1, v1])]);
    leaf.push([v(a, [u0, v0]), v(cc, [u1, v1]), v(d, [u0, v1])]);
    (bark, leaf)
}
