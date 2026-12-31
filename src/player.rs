// SPDX-License-Identifier: Apache-2.0
//! The retail player on the PSP: `player.pak` (tools/psp-pack player.rs) holds
//! the default-outfit mesh, its textures, the PC rig and every clip the movement
//! controller can ask for. Clips are sampled at 30 Hz and interpolated, the
//! controller's clip changes cross-fade over 0.2 s (stilwater movement.rs BLEND),
//! the CPU computes the 64-bone palette and the GE skins the mesh (8 bones per batch).

use alloc::{string::String, vec::Vec};
use glam::{Mat4, Quat, Vec3};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::world::{Block, Texture, blocks, bytes};

const FPS: f32 = 30.0;
const BLEND: f32 = 0.2;

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(d, at))
}

pub struct Clip {
    pub name: String,
    pub duration: f32,
    frames: u32,
    data_off: u32,
    /// keys per second (s7 paks: 15; older: 30)
    fps: f32,
    pub motion: Vec<(f32, Vec3, f32)>,
}

impl Clip {
    /// Root-motion translation (rig space) at `t`, interpolated between keys.
    pub fn motion_at(&self, t: f32) -> Vec3 {
        let k = &self.motion;
        match k.iter().position(|m| m.0 > t) {
            None => k.last().map_or(Vec3::ZERO, |m| m.1),
            Some(0) => k[0].1,
            Some(i) => {
                let (a, b) = (&k[i - 1], &k[i]);
                let f = ((t - a.0) / (b.0 - a.0).max(1e-4)).clamp(0.0, 1.0);
                a.1.lerp(b.1, f)
            }
        }
    }
}

/// One GE skinning batch: <= 8 bones, vertex weight slot k = `bones[k]`.
pub struct Draw {
    pub vert_first: u32,
    pub idx_first: u32,
    pub idx_count: u32,
    pub tex: u16,
    pub alpha: bool,
    /// s31 cs31: soft-edged hair (psp-pack flag 2): drawn last, alpha blended
    pub soft: bool,
    pub bones: [u8; 8],
    /// s35 look35 (skin35.rs): vertices, strips in the index range, weights the GE blends
    pub vert_count: u32,
    pub strips: crate::skin35::Strips,
    pub weights: u8,
}

/// A weapon of player.pak (psp-pack weapons.rs): rigid mesh held in the right
/// hand, retail ready / fire / reload clips (GML1.xtbl), weapons.xtbl stats.
pub struct Weapon {
    pub name: String,
    pub vert_off: u32,
    pub idx_off: u32,
    pub idx_count: u32,
    pub tex: u16,
    pub alpha: bool,
    pub muzzle: Vec3,
    /// ready, fire, reload clip indices
    pub clips: [Option<usize>; 3],
    pub mag: u32,
    pub max_rounds: u32,
    pub refire: f32,
    pub pellets: u32,
    pub cone_deg: f32,
    pub auto: bool,
}

pub struct Player {
    pub weapons: Vec<Weapon>,
    /// Creator looks: (texture, 4 = skin / 8 = hair, original CLUT) for live recolouring.
    recolour: Vec<(usize, u8, Vec<u32>)>,
    /// Unarmed melee moves (psp-pack melee.rs section, trailer "MELE").
    pub melee: Vec<crate::melee::Move>,
    /// Weapon drawn in the hand (index into `weapons`).
    pub equipped: Option<usize>,
    pub hand_bone: Option<usize>,
    hand_tag: Mat4,
    /// Bones driven by the upper-body (weapon) layer: the spine and everything below it.
    upper_mask: Vec<bool>,
    upper: Option<usize>,
    upper_time: f32,
    upper_loop: bool,
    upper_weight: f32,
    scratch: Vec<(Quat, Vec3)>,
    /// Bone transforms in rig space (forward kinematics of the last pose).
    /// s16 act16: 3x4 affine (was Mat4) - see `Aff`.
    globals: Vec<Aff>,
    data: Vec<Block>,
    /// s17 cloth17: worn clothing pieces (cloth.rs), drawn with this palette
    pub cloth: Option<alloc::boxed::Box<crate::cloth::Wardrobe>>,
    /// s17 cloth17: the creator look's morph weights + skin (sat, lum), for the clothing pieces
    pub morph_w: Vec<(u32, f32)>,
    pub skin: (f32, f32),
    parents: Vec<i32>,
    inv_bind: Vec<Aff>,
    /// s16 act16: bones a GE draw uses (only these need a skinning matrix in `palette`).
    skinned: Vec<bool>,
    pub verts_off: usize,
    pub idx_off: usize,
    pub draws: Vec<Draw>,
    pub textures: Vec<Texture>,
    pub clips: Vec<Clip>,
    // animation state
    clip: usize,
    from: Vec<(Quat, Vec3)>,
    pose: Vec<(Quat, Vec3)>,
    fade: f32,
    loop_time: f32,
    /// Skinning matrix per rig bone (engine space), filled by `animate`.
    pub palette: Vec<ScePspFMatrix4>,
    /// Draws not drawn (creator.pak: head items the look does not wear).
    pub hidden: Vec<bool>,
    /// creator.pak: offset of the "CRC1" section (0 = none).
    pub crtr: usize,
    /// s36 perf36: lighter index lists (lod.pak), None = none
    pub lod: Option<crate::lod36::Lod>,
    /// creator.pak: unmorphed GE vertex positions (filled on the first `apply_morphs`).
    base: Vec<[f32; 3]>,
}

pub(crate) fn read_file(paths: &[&core::ffi::CStr]) -> Option<Vec<Block>> {
    let fd = paths.iter().map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) }).find(|fd| fd.0 >= 0)?;
    unsafe {
        let size = sceIoLseek(fd, 0, IoWhence::End) as usize;
        sceIoLseek(fd, 0, IoWhence::Set);
        let mut buf = blocks(size);
        let out = core::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), size);
        let mut done = 0;
        while done < size {
            let n = sceIoRead(fd, out.as_mut_ptr().add(done).cast(), (size - done) as u32);
            if n <= 0 {
                sceIoClose(fd);
                return None;
            }
            done += n as usize;
        }
        sceIoClose(fd);
        Some(buf)
    }
}

impl Player {
    pub fn open() -> Option<Self> {
        Self::open_file("player.pak")
    }

    /// A creator look (`player_<n>.pak`, psp-pack build_looks) or the default player.pak.
    pub fn open_file(name: &str) -> Option<Self> {
        let local = alloc::ffi::CString::new(name).ok()?;
        let ms = alloc::ffi::CString::new(alloc::format!("ms0:/PSP/GAME/StilwaterPSP/{name}")).ok()?;
        let data = read_file(&[local.as_c_str(), ms.as_c_str()])?;
        let d = bytes(&data);
        if &d[0..4] != b"SWC1" {
            return None;
        }
        let h = |i: usize| u32_at(d, 8 + i * 4) as usize;
        let version = u32_at(d, 4);
        if version != 2 && version != 3 {
            return None;
        }
        let (nb, _nv, _ni, nd, nt, nc) = (h(0), h(1), h(2), h(3), h(4), h(5));
        let (bo, vo, io, dro, to, co) = (h(6), h(7), h(8), h(9), h(10), h(11));
        let mut parents = Vec::with_capacity(nb);
        let mut inv_bind = Vec::with_capacity(nb);
        for i in 0..nb {
            let a = bo + i * 64;
            parents.push(u32_at(d, a) as i32);
            let f = |k: usize| f32_at(d, a + 16 + k * 4);
            // s16 act16: columns (f0..2), (f3..5), (f6..8), translation (f9..11) -> 3x4 rows
            inv_bind.push(Aff([f(0), f(3), f(6), f(9), f(1), f(4), f(7), f(10), f(2), f(5), f(8), f(11)]));
        }
        let draws: Vec<Draw> = (0..nd)
            .map(|i| {
                let a = dro + i * 32;
                let mut bones = [0u8; 8];
                bones.copy_from_slice(&d[a + 20..a + 28]);
                Draw {
                    vert_first: u32_at(d, a),
                    idx_first: u32_at(d, a + 8),
                    idx_count: u32_at(d, a + 12),
                    tex: u16_at(d, a + 16),
                    alpha: u16_at(d, a + 18) & 1 != 0,
                    soft: u16_at(d, a + 18) & 2 != 0 && !crate::graphics::CS31_OLD,
                    bones,
                    vert_count: u32_at(d, a + 4),
                    strips: Default::default(),
                    weights: 8,
                }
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
        let clips: Vec<Clip> = (0..nc)
            .map(|i| {
                let a = co + i * 64;
                let end = (0..32).find(|&k| d[a + k] == 0).unwrap_or(32);
                let name = String::from(core::str::from_utf8(&d[a..a + end]).unwrap_or(""));
                let (mk, mo) = (u32_at(d, a + 44) as usize, u32_at(d, a + 48) as usize);
                let motion = (0..mk)
                    .map(|k| {
                        let m = |j: usize| f32_at(d, mo + k * 20 + j * 4);
                        (m(0), Vec3::new(m(1), m(2), m(3)), m(4))
                    })
                    .collect();
                Clip { name, duration: f32_at(d, a + 32), frames: u32_at(d, a + 36), data_off: u32_at(d, a + 40), fps: Some(f32_at(d, a + 52)).filter(|f| *f > 1.0 && *f < 120.0).unwrap_or(FPS), motion }
            })
            .collect();
        // weapons section (version 3, offset at +60)
        let (mut weapons, mut hand_bone, mut upper_bone, mut hand_tag) = (Vec::new(), None, None, Mat4::IDENTITY);
        if version >= 3 {
            let wo = u32_at(d, 60) as usize;
            let n = u32_at(d, wo) as usize;
            let bone = |v: u32| (v as i32 >= 0 && (v as usize) < nb).then_some(v as usize);
            hand_bone = bone(u32_at(d, wo + 4));
            upper_bone = bone(u32_at(d, wo + 8));
            let f = |k: usize| f32_at(d, wo + 16 + k * 4);
            hand_tag = Mat4::from_cols_array(&[f(0), f(1), f(2), 0.0, f(3), f(4), f(5), 0.0, f(6), f(7), f(8), 0.0, f(9), f(10), f(11), 1.0]);
            for i in 0..n {
                let a = wo + 64 + i * 128;
                let end = (0..24).find(|&k| d[a + k] == 0).unwrap_or(24);
                let clip = |v: u16| (v != 0xffff && (v as usize) < clips.len()).then_some(v as usize);
                weapons.push(Weapon {
                    name: String::from(core::str::from_utf8(&d[a..a + end]).unwrap_or("")),
                    vert_off: u32_at(d, a + 24),
                    idx_off: u32_at(d, a + 32),
                    idx_count: u32_at(d, a + 36),
                    tex: u16_at(d, a + 40),
                    alpha: u16_at(d, a + 42) & 1 != 0,
                    muzzle: Vec3::new(f32_at(d, a + 44), f32_at(d, a + 48), f32_at(d, a + 52)),
                    clips: [clip(u16_at(d, a + 56)), clip(u16_at(d, a + 58)), clip(u16_at(d, a + 60))],
                    mag: u32_at(d, a + 64),
                    max_rounds: u32_at(d, a + 68),
                    refire: f32_at(d, a + 72),
                    pellets: u32_at(d, a + 76),
                    cone_deg: f32_at(d, a + 80),
                    auto: u32_at(d, a + 84) != 0,
                });
            }
        }
        let mut upper_mask = alloc::vec![false; nb];
        if let Some(u) = upper_bone {
            for i in 0..nb {
                let p = parents[i];
                upper_mask[i] = i == u || (p >= 0 && (p as usize) < i && upper_mask[p as usize]);
            }
        }
        unsafe { sceKernelDcacheWritebackAll() };
        // melee section: trailer "MELE" + offset in the last bytes (before the 16-byte padding)
        let mut melee = Vec::new();
        if let Some(t) = (8..=24).rev().map(|k| d.len().saturating_sub(k)).find(|&at| at + 8 <= d.len() && &d[at..at + 4] == b"MELE") {
            let mo = u32_at(d, t + 4) as usize;
            let n = if mo + 4 <= d.len() { u32_at(d, mo) as usize } else { 0 };
            for i in 0..n {
                let a = mo + 4 + i * 64;
                if a + 64 > d.len() {
                    break;
                }
                let end = (0..24).find(|&k| d[a + k] == 0).unwrap_or(24);
                let f = |k: usize| f32_at(d, a + 28 + k * 4);
                let mut next = [[255u8; 4]; 3];
                for (j, l) in next.iter_mut().enumerate() {
                    l.copy_from_slice(&d[a + 52 + j * 4..a + 56 + j * 4]);
                }
                melee.push(crate::melee::Move {
                    name: String::from(core::str::from_utf8(&d[a..a + end]).unwrap_or("")),
                    clip: u16_at(d, a + 24) as usize,
                    flags: u16_at(d, a + 26),
                    range: f(0),
                    radius: f(1),
                    impact: (f(2), f(3)),
                    combo_open: f(4),
                    combo_start: f(5),
                    next,
                });
            }
        }
        // creator section: trailer "CRTR" + offset just before the melee section (creator_pak.rs)
        let mut crtr = 0usize;
        if let Some(t) = (8..=24).rev().map(|k| d.len().saturating_sub(k)).find(|&at| at + 8 <= d.len() && &d[at..at + 4] == b"MELE") {
            let mo = u32_at(d, t + 4) as usize;
            if let Some(c) = (4..=28).map(|k| mo.saturating_sub(k)).find(|&at| at + 8 <= d.len() && &d[at..at + 4] == b"CRTR") {
                let off = u32_at(d, c + 4) as usize;
                if off + 4 <= d.len() && &d[off..off + 4] == b"CRC1" {
                    crtr = off;
                }
            }
        }
        let recolour = (0..nt)
            .filter_map(|i| {
                let fl = d[to + i * 32 + 5] & 12;
                (fl != 0).then(|| {
                    let clut = u32_at(d, to + i * 32 + 8) as usize;
                    (i, fl, (0..256).map(|k| u32_at(d, clut + k * 4)).collect())
                })
            })
            .collect();
        let mut me = Self {
            lod: crate::lod36::Lod::open(name, [_nv as u32, _ni as u32, nd as u32]), // s36 perf36
            hidden: alloc::vec![false; nd],
            crtr,
            base: Vec::new(),
            recolour,
            melee,
            weapons,
            equipped: None,
            hand_bone,
            hand_tag,
            upper_mask,
            upper: None,
            upper_time: 0.0,
            upper_loop: true,
            upper_weight: 0.0,
            scratch: alloc::vec![(Quat::IDENTITY, Vec3::ZERO); nb],
            globals: alloc::vec![Aff::IDENTITY; nb],
            skinned: {
                // s16 act16: bones referenced by a draw's 8 GE slots
                let mut m = alloc::vec![false; nb];
                for dr in &draws {
                    for &b in &dr.bones {
                        if let Some(x) = m.get_mut(b as usize) {
                            *x = true;
                        }
                    }
                }
                m
            },
            parents,
            inv_bind,
            verts_off: vo,
            idx_off: io,
            draws,
            textures,
            clips,
            clip: 0,
            from: alloc::vec![(Quat::IDENTITY, Vec3::ZERO); nb],
            pose: alloc::vec![(Quat::IDENTITY, Vec3::ZERO); nb],
            fade: 1.0,
            loop_time: 0.0,
            palette: (0..nb).map(|_| mat(Mat4::IDENTITY)).collect(),
            data,
            cloth: None, // s17 cloth17
            morph_w: Vec::new(),
            skin: (1.0, 1.0),
        };
        me.optimize35(name);
        Some(me)
    }

    /// s35 look35: strips + fewer weights (skin35.rs), once after loading, before anything draws the body.
    fn optimize35(&mut self, name: &str) {
        if crate::skin35::OFF {
            return;
        }
        let t0 = unsafe { sceKernelGetSystemTimeLow() };
        let d = unsafe { core::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast::<u8>(), self.data.len() * 16) };
        // weights change the vertices: only where no two draws share any
        let mut r: Vec<(u32, u32)> = self.draws.iter().map(|x| (x.vert_first, x.vert_first + x.vert_count)).collect();
        r.sort_unstable();
        let own = r.windows(2).all(|w| w[0].1 <= w[1].0);
        let mut prev = [255u8; 8];
        let (mut tris, mut sent) = (0u32, 0u32);
        for x in &mut self.draws {
            let (a, n) = (self.idx_off + x.idx_first as usize * 2, x.idx_count as usize);
            if a % 2 == 0 && a + n * 2 <= d.len() {
                x.strips = crate::skin35::stripify(unsafe { core::slice::from_raw_parts_mut(d.as_mut_ptr().add(a).cast::<u16>(), n) });
            }
            tris += x.idx_count / 3;
            sent += if x.strips.strips == 0 { x.idx_count } else { x.strips.strip_idx as u32 + x.strips.tail as u32 };
            let (va, vn) = (self.verts_off + x.vert_first as usize * 32, x.vert_count as usize * 32);
            if own && va + vn <= d.len() {
                x.weights = crate::skin35::weights(&mut d[va..va + vn], &mut x.bones, &prev);
                prev = x.bones;
            }
        }
        self.skinned.fill(false);
        for x in &self.draws {
            for &b in &x.bones {
                if let Some(s) = self.skinned.get_mut(b as usize) {
                    *s = true;
                }
            }
        }
        unsafe { sceKernelDcacheWritebackAll() };
        crate::frontend::log(&alloc::format!("skin35 {name}: {tris} tris, {sent} vertices sent (were {}), {} draws, own vertices {own}, {} us", tris * 3, self.draws.len(), unsafe { sceKernelGetSystemTimeLow() }.wrapping_sub(t0)));
    }

    /// Upper-body (weapon) clip: `None` fades the layer out. `restart` replays it from 0.
    pub fn set_upper(&mut self, clip: Option<usize>, looping: bool, restart: bool) {
        if clip != self.upper || restart || (clip.is_some() && self.upper_time == f32::MAX) /* s36 play36: raised again while fading out */ {
            self.upper_time = 0.0;
        }
        if clip.is_some() {
            self.upper = clip;
        }
        self.upper_loop = looping;
        if clip.is_none() {
            self.upper_loop = false;
            self.upper_time = f32::MAX; // fade out
        }
    }

    /// The current one-shot upper clip has played to its end.
    pub fn upper_done(&self) -> bool {
        self.upper.is_none_or(|c| !self.upper_loop && self.upper_time >= self.clips[c].duration)
    }

    pub fn upper_clip(&self) -> Option<usize> {
        self.upper
    }

    /// Weapon-in-hand transform in engine space, relative to the player model
    /// (desktop combat.rs hand_transform: mirror * global[hand] * tag * mirror).
    pub fn hand(&self) -> Option<Mat4> {
        let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        Some(s * self.globals.get(self.hand_bone?)?.mat4() * self.hand_tag * s)
    }

    /// Recolour a creator look: skin = desktop tone_skin (grey + (c - grey) * sat, then
    /// * lum; shader values, 1 = as authored), hair = the palette x the hair tint.
    pub fn set_look(&mut self, sat: f32, lum: f32, hair: [f32; 3]) {
        self.skin = (sat, lum); // s17 cloth17
        crate::gfx35::fence(); // s35 look35: writes the palettes in place
        for (ti, flag, orig) in &self.recolour {
            let clut = self.textures[*ti].clut as usize;
            let d = unsafe { core::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast::<u8>(), self.data.len() * 16) };
            for (k, &c) in orig.iter().enumerate() {
                let [r, g, b, a] = c.to_le_bytes();
                let (r, g, b) = (r as f32, g as f32, b as f32);
                let out = if *flag & 4 != 0 {
                    let grey = r * 0.3 + g * 0.59 + b * 0.11;
                    [r, g, b].map(|x| ((grey + (x - grey) * sat) * lum).clamp(0.0, 255.0) as u8)
                } else {
                    [(r * hair[0]).min(255.0) as u8, (g * hair[1]).min(255.0) as u8, (b * hair[2]).min(255.0) as u8]
                };
                d[clut + k * 4..clut + k * 4 + 4].copy_from_slice(&[out[0], out[1], out[2], a]);
            }
            unsafe { sceKernelDcacheWritebackRange(d.as_ptr().add(clut).cast(), 1024) };
        }
    }

    pub fn bytes(&self) -> &[u8] {
        bytes(&self.data)
    }

    /// s17 cloth17: bones a clothing piece skins with need a palette matrix too.
    pub fn mark_skinned(&mut self, bones: &[u8; 8]) {
        for &b in bones {
            if let Some(x) = self.skinned.get_mut(b as usize) {
                *x = true;
            }
        }
    }

    /// creator.pak: GE vertex positions = base + sum(weight x target delta), for the
    /// (target hash, weight) list of a look (CreatorCatalog::morph_weights).
    pub fn apply_morphs(&mut self, weights: &[(u32, f32)]) {
        self.morph_w.clear(); // s17 cloth17
        self.morph_w.extend_from_slice(weights);
        if self.crtr == 0 {
            return;
        }
        crate::gfx35::fence(); // s35 look35: writes the vertices in place
        let n = self.base_count();
        let d = unsafe { core::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast::<u8>(), self.data.len() * 16) };
        let vo = self.verts_off;
        if self.base.is_empty() {
            self.base = (0..n).map(|g| { let a = vo + g * 32 + 20; [f32_at(d, a), f32_at(d, a + 4), f32_at(d, a + 8)] }).collect();
        }
        let mut pos = self.base.clone();
        // section-relative offsets (creator_pak.rs)
        let to = self.crtr + u32_at(d, self.crtr + 12) as usize;
        let nt = u32_at(d, to) as usize;
        for i in 0..nt {
            let r = to + 4 + i * 12;
            let h = u32_at(d, r);
            let Some(&(_, w)) = weights.iter().find(|(k, _)| *k == h) else { continue };
            if w.abs() < 1e-4 {
                continue;
            }
            let (count, off) = (u32_at(d, r + 4) as usize, self.crtr + u32_at(d, r + 8) as usize);
            let k = w / 8192.0;
            for e in 0..count {
                let a = off + e * 8;
                let g = u16_at(d, a) as usize;
                if let Some(p) = pos.get_mut(g) {
                    for c in 0..3 {
                        p[c] += u16_at(d, a + 2 + c * 2) as i16 as f32 * k;
                    }
                }
            }
        }
        for (g, p) in pos.iter().enumerate() {
            let a = vo + g * 32 + 20;
            for c in 0..3 {
                d[a + c * 4..a + c * 4 + 4].copy_from_slice(&p[c].to_le_bytes());
            }
        }
        unsafe { sceKernelDcacheWritebackAll() };
    }

    /// s7 peds: pose clip `clip` of `donor` (None = this pak's own clips) at `t` with this
    /// body's rig (parents, inverse bind) into `palette`. No cross-fade, no layers.
    pub fn pose_clip(&mut self, donor: Option<&Player>, clip: usize, t: f32) {
        let mut pose = core::mem::take(&mut self.pose);
        match donor {
            Some(d) if clip < d.clips.len() && d.parents.len() == pose.len() => d.sample(clip, t, &mut pose),
            None if clip < self.clips.len() => self.sample(clip, t, &mut pose),
            _ => {}
        }
        self.fk(|i| pose[i]);
        self.pose = pose;
    }

    /// s16 act16: forward kinematics + skinning palette from per-bone local (rotation, translation).
    /// Rotations need not be unit length (the matrix divides by |q|^2), so callers skip normalising
    /// and the 1/32767 key scale. 3x4 affine math (~90 multiplies per bone instead of ~280 with Mat4),
    /// palette only for bones a draw uses. palette = S * global * inverse_bind * S, S = diag(-1, 1, 1).
    #[inline(always)]
    fn fk(&mut self, mut local: impl FnMut(usize) -> (Quat, Vec3)) {
        let n = self.parents.len().min(self.globals.len()).min(self.palette.len()).min(self.inv_bind.len());
        for i in 0..n {
            let (q, p) = local(i);
            let m = Aff::from_qt(q, p);
            let g = match self.parents[i] {
                pi if pi >= 0 && (pi as usize) < i => self.globals[pi as usize].mul(&m),
                _ => m,
            };
            self.globals[i] = g;
            if self.skinned[i] {
                self.palette[i] = g.mul(&self.inv_bind[i]).palette();
            }
        }
    }

    /// s11 cine11 (real-time cutscenes): bones of the rig.
    pub fn bone_count(&self) -> usize {
        self.parents.len()
    }

    /// s11 cine11: pose from per-bone local (rotation, translation) given by `local` (rig space,
    /// parent-relative, like the clip frames) into `palette` / `globals`. No blending, no layers.
    pub fn pose_locals(&mut self, local: impl FnMut(usize) -> (Quat, Vec3)) {
        self.fk(local); // s16 act16
    }

    /// GE vertex count of the body (the draws' vertex ranges).
    fn base_count(&self) -> usize {
        self.draws.iter().map(|d| {
            if d.vert_count > 0 {
                return d.vert_first as usize + d.vert_count as usize; // s35 look35: the index range also holds strip lengths now
            }
            let idx = unsafe { core::slice::from_raw_parts(self.ptr((self.idx_off + d.idx_first as usize * 2) as u32).cast::<u16>(), d.idx_count as usize) };
            d.vert_first as usize + idx.iter().copied().max().unwrap_or(0) as usize + 1
        }).max().unwrap_or(0)
    }

    /// s31 cs31: where the posed body stands (engine space, relative to its model matrix): mean of the skinned bones in
    /// x / z, the lowest one in y, and how far they spread sideways.
    pub fn footprint(&self) -> (Vec3, f32) {
        let (mut x, mut z, mut y, mut n) = (0.0f32, 0.0f32, f32::MAX, 0.0f32);
        for (g, &s) in self.globals.iter().zip(&self.skinned) {
            if s {
                x -= g.0[3];
                z += g.0[11];
                y = y.min(g.0[7]);
                n += 1.0;
            }
        }
        if n < 1.0 {
            return (Vec3::ZERO, 0.3);
        }
        let (x, z) = (x / n, z / n);
        let mut r = 0.0f32;
        for (g, &s) in self.globals.iter().zip(&self.skinned) {
            if s {
                r += (-g.0[3] - x).abs() + (g.0[11] - z).abs();
            }
        }
        (Vec3::new(x, y, z), r / n)
    }

    /// s31 cs31: a bigger top level for texture `ti` (w x h = exactly twice the current size) at `at` in RAM (kept
    /// alive by the caller, 16-byte aligned, written back).
    pub fn add_level(&mut self, ti: usize, w: u32, h: u32, at: *const u8) -> bool {
        let Some(t) = self.textures.get_mut(ti) else { return false };
        if t.bpp4 || t.levels() >= 5 || w != t.w() * 2 || h != t.h() * 2 || w > 512 || h > 512 {
            return false;
        }
        t.level_off.copy_within(0..4, 1);
        t.level_off[0] = at as u32;
        t.lv8 += 1;
        t.w16 = w as u16;
        t.h16 = h as u16;
        true
    }

    pub fn ptr(&self, off: u32) -> *const u8 {
        if off >= 0x0800_0000 {
            return off as *const u8; // s31 cs31: add_level: an address, not a file offset
        }
        unsafe { bytes(&self.data).as_ptr().add(off as usize) }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name))
    }

    fn sample(&self, clip: usize, t: f32, out: &mut [(Quat, Vec3)]) {
        let d = bytes(&self.data);
        let c = &self.clips[clip];
        let nb = self.parents.len();
        let f = (t.clamp(0.0, c.duration) * c.fps).min((c.frames - 1) as f32);
        let f0 = f as u32;
        let f1 = (f0 + 1).min(c.frames - 1);
        let k = f - f0 as f32;
        let key = |frame: u32, b: usize| {
            let a = c.data_off as usize + (frame as usize * nb + b) * 16;
            let s = |j: usize| u16_at(d, a + j * 2) as i16 as f32;
            // s16 act16: raw i16 rotation (scale-free, see fk), * (1/1024) instead of a division
            (Quat::from_xyzw(s(0), s(1), s(2), s(3)), Vec3::new(s(4), s(5), s(6)) * (1.0 / 1024.0))
        };
        for (b, o) in out.iter_mut().enumerate() {
            let (q0, p0) = key(f0, b);
            let (q1, p1) = key(f1, b);
            let q1 = if q0.dot(q1) < 0.0 { -q1 } else { q1 };
            *o = (nlerp(q0, q1, k), p0.lerp(p1, k));
        }
    }

    /// Pose for the controller's clip `name` at `time`; cross-fades on a clip change.
    /// Looping clips run on our own clock (the controller only times one-shots).
    pub fn animate(&mut self, name: &str, time: f32, looping: bool, dt: f32) {
        let Some(clip) = self.find(name).or_else(|| self.find("gml1_bs_sd")) else { return };
        if clip != self.clip {
            self.from.clone_from(&self.pose);
            self.clip = clip;
            self.fade = 0.0;
            self.loop_time = 0.0;
        }
        let time = if looping {
            let d = self.clips[clip].duration.max(0.05);
            self.loop_time = (self.loop_time + dt) % d;
            self.loop_time
        } else {
            time
        };
        self.fade = (self.fade + dt / BLEND).min(1.0);
        let mut target = core::mem::take(&mut self.pose);
        self.sample(clip, time, &mut target);
        if self.fade < 1.0 {
            for (t, f) in target.iter_mut().zip(&self.from) {
                let q1 = if f.0.dot(t.0) < 0.0 { -t.0 } else { t.0 };
                *t = (nlerp(f.0, q1, self.fade), f.1.lerp(t.1, self.fade)); // s16 act16
            }
        }
        // upper-body weapon layer over the movement pose (spine and below)
        let active = self.upper.is_some() && self.upper_time != f32::MAX;
        self.upper_weight = if active { (self.upper_weight + dt / 0.12).min(1.0) } else { (self.upper_weight - dt / 0.2).max(0.0) };
        if let Some(c) = self.upper.filter(|_| self.upper_weight > 0.0) {
            let dur = self.clips[c].duration.max(0.05);
            if active {
                self.upper_time += dt;
            }
            let t = if self.upper_loop { self.upper_time % dur } else { self.upper_time.min(dur) };
            let mut up = core::mem::take(&mut self.scratch);
            self.sample(c, t, &mut up);
            let w = self.upper_weight;
            for (b, (p, u)) in target.iter_mut().zip(&up).enumerate() {
                if self.upper_mask[b] {
                    let q1 = if p.0.dot(u.0) < 0.0 { -u.0 } else { u.0 };
                    *p = (nlerp(p.0, q1, w), p.1.lerp(u.1, w)); // s16 act16
                }
            }
            self.scratch = up;
        } else if !active {
            self.upper = None;
        }
        // forward kinematics -> palette (s16 act16: shared 3x4 path, no per-frame Vec)
        self.fk(|i| target[i]);
        self.pose = target;
    }
}

/// s16 act16: blend two rotations without normalising (fk is scale-free). Both keep roughly
/// the key scale; a blend of rotations within 180 deg (sign-fixed by the caller) never shrinks
/// below ~0.7 of it, so there is no degenerate case.
#[inline(always)]
fn nlerp(a: Quat, b: Quat, k: f32) -> Quat {
    let j = 1.0 - k;
    Quat::from_xyzw(a.x * j + b.x * k, a.y * j + b.y * k, a.z * j + b.z * k, a.w * j + b.w * k)
}

/// s16 act16: 3x4 affine transform, row-major: [r00 r01 r02 tx, r10 r11 r12 ty, r20 r21 r22 tz]
/// (column-vector convention, like glam's Mat4).
#[derive(Clone, Copy)]
pub struct Aff(pub [f32; 12]);

impl Aff {
    pub const IDENTITY: Aff = Aff([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);

    /// Rotation `q` (any non-zero length) + translation `t`.
    #[inline(always)]
    pub fn from_qt(q: Quat, t: Vec3) -> Aff {
        let (x, y, z, w) = (q.x, q.y, q.z, q.w);
        let n = x * x + y * y + z * z + w * w;
        let s = if n > 1e-20 { 2.0 / n } else { 0.0 };
        let (xs, ys, zs) = (x * s, y * s, z * s);
        let (wx, wy, wz) = (w * xs, w * ys, w * zs);
        let (xx, xy, xz) = (x * xs, x * ys, x * zs);
        let (yy, yz, zz) = (y * ys, y * zs, z * zs);
        Aff([
            1.0 - (yy + zz), xy - wz, xz + wy, t.x,
            xy + wz, 1.0 - (xx + zz), yz - wx, t.y,
            xz - wy, yz + wx, 1.0 - (xx + yy), t.z,
        ])
    }

    /// self * o
    #[inline(always)]
    pub fn mul(&self, o: &Aff) -> Aff {
        let a = &self.0;
        let b = &o.0;
        let mut r = [0.0f32; 12];
        for row in 0..3 {
            let (a0, a1, a2, a3) = (a[row * 4], a[row * 4 + 1], a[row * 4 + 2], a[row * 4 + 3]);
            r[row * 4] = a0 * b[0] + a1 * b[4] + a2 * b[8];
            r[row * 4 + 1] = a0 * b[1] + a1 * b[5] + a2 * b[9];
            r[row * 4 + 2] = a0 * b[2] + a1 * b[6] + a2 * b[10];
            r[row * 4 + 3] = a0 * b[3] + a1 * b[7] + a2 * b[11] + a3;
        }
        Aff(r)
    }

    pub fn mat4(&self) -> Mat4 {
        let m = &self.0;
        Mat4::from_cols_array(&[m[0], m[4], m[8], 0.0, m[1], m[5], m[9], 0.0, m[2], m[6], m[10], 0.0, m[3], m[7], m[11], 1.0])
    }

    /// GE bone matrix of S * self * S, S = diag(-1, 1, 1): entries with exactly one index 0 flip sign.
    #[inline(always)]
    pub fn palette(&self) -> ScePspFMatrix4 {
        let m = &self.0;
        ScePspFMatrix4 {
            x: ScePspFVector4 { x: m[0], y: -m[4], z: -m[8], w: 0.0 },
            y: ScePspFVector4 { x: -m[1], y: m[5], z: m[9], w: 0.0 },
            z: ScePspFVector4 { x: -m[2], y: m[6], z: m[10], w: 0.0 },
            w: ScePspFVector4 { x: -m[3], y: m[7], z: m[11], w: 1.0 },
        }
    }
}

fn mat(m: Mat4) -> ScePspFMatrix4 {
    let c = |p: glam::Vec4| ScePspFVector4 { x: p.x, y: p.y, z: p.z, w: p.w };
    ScePspFMatrix4 { x: c(m.x_axis), y: c(m.y_axis), z: c(m.z_axis), w: c(m.w_axis) }
}
