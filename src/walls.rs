// SPDX-License-Identifier: Apache-2.0
//! s31 bld31 (USER: "get it to look way better, i'm talking buildings (not a lot though)"): real walls near the camera.
//!
//! The city of stilwater.pak is retail's distant `_al` layer: one 128 px atlas per building = ~2.8 texels per metre,
//! magnified 40-80x at a wall (tss_intro alley, every sidewalk) = a smear. walls.pak (tools/psp-pack walls.rs) holds the
//! full chunks' facade triangles a street-level eye can see, in 24 m tiles. They are streamed round the player / cutscene
//! camera into the stream arena and drawn within RADIUS of the eye; the `_al` walls behind them were moved a few dm
//! inward by psp-pack, so they stay as the backstop and nothing z-fights. Textures (16 colours, <= 128 px) live in the
//! city texture cache (world.rs: CLUT + levels in one sub-slot, "nearest wins"), so they cost no resident RAM.
//! No walls.pak, no RAM or STILWATER_BLD31_OLD build = the old look.

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use glam::{Mat4, Vec3, Vec4};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
pub use crate::church::Stats;
use crate::world::{Mem, Texture, World};

pub const OLD: bool = option_env!("STILWATER_BLD31_OLD").is_some();
/// `Texture::clut` bit of a walls.pak texture (its offset is in walls.pak, CLUT not resident).
pub const WALL: u32 = 1 << 31;
/// Drawn within this distance of the eye (m, to the tile's box) on foot, 60 degree view.
/// s32 mem32: 19 -> 15 m (31503 vs 31504: the walls cost list x1.08 in game, budget 1.05).
const RADIUS: f32 = 15.0;
/// s35 look35: on foot 24 m: shop signs, windows and awnings across the street readable (+330 triangles, +11 draws, +25 KiB
/// of the arena on average, j35004). STILWATER_LOOK35_WALLR=15 build = as before (two digits, metres).
const RADIUS_FOOT: f32 = match option_env!("STILWATER_LOOK35_WALLR") {
    Some(v) => (v.as_bytes()[0] - b'0') as f32 * 10.0 + (v.as_bytes()[1] - b'0') as f32,
    None => 24.0,
};
/// In a car the radius shrinks with the gfx21 governor level (0 = walls off).
const DRIVE_R: [f32; 5] = [RADIUS, 12.0, 0.0, 0.0, 0.0];
/// Loaded this much before they are drawn, dropped KEEP beyond that.
const AHEAD: f32 = 8.0;
const KEEP: f32 = 24.0;
/// Biggest share of the stream arena the walls may take.
const MAX_BYTES: usize = 448 * 1024;
/// s32 mem32: fixed list sizes, reserved once at open (s31 grew them by push in game = kernel blocks reallocated while
/// playing, between long-lived ones). Past these: tile not loaded / batch not drawn this frame.
const MAX_TILES: usize = 48; // 31503: 16 loaded at most on the QA route (radius 19 m)
const MAX_ITEMS: usize = 384; // 31503: <= 110 batches drawn

fn key16(ix: i32, iz: i32) -> u16 {
    ((iz + 128) as u16) << 8 | (ix + 128) as u16
}

struct Tile {
    key: u16,
    centre: Vec3,
    half: Vec3,
    batches: u32,
    idx: u32,
    tris: u32,
    bat: u32,
    data: Mem,
}

struct Walls {
    fd: SceUid,
    tile: f32,
    /// s32 mem32: tile keys (iz + 128) << 8 | (ix + 128), sorted, and their offsets (one sentinel offset at the end);
    /// a tile ends where the next one starts. Was Vec<(u32, u32)> = 8 B a tile, now 6 B (walls.pak ix -52..57, iz -90..74).
    keys: Vec<u16>,
    offs: Vec<u32>,
    tex0: u16,
    loaded: Vec<Tile>,
    /// (alpha << 15 | texture, tile, batch)
    items: Vec<(u16, u16, u16)>,
    bytes: usize,
    last: Vec3,
    stats: Stats,
}

struct Slot(UnsafeCell<Option<Walls>>);
// single-threaded game loop
unsafe impl Sync for Slot {}
static SLOT: Slot = Slot(UnsafeCell::new(None));
/// Radius (cm) of the last draw: `stream` loads for it.
static WANT_CM: AtomicU32 = AtomicU32::new((RADIUS * 100.0) as u32);
/// QA A/B: not drawn while set.
pub static HIDE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn slot() -> &'static mut Option<Walls> {
    unsafe { &mut *SLOT.0.get() }
}
fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(d, at))
}

/// Open walls.pak and append its textures to the city's list (indices tex0..).
pub fn open(textures: &mut Vec<Texture>) {
    if OLD || slot().is_some() {
        return;
    }
    let Some(fd) = [c"walls.pak", c"ms0:/PSP/GAME/StilwaterPSP/walls.pak"].iter().map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) }).find(|fd| fd.0 >= 0) else {
        crate::frontend::log("bld31: no walls.pak (distant walls only)");
        return;
    };
    let mut h = [0u8; 32];
    let ok = unsafe { crate::world::read_file(fd, 0, &mut h) } && &h[0..4] == b"SWW1" && u32_at(&h, 4) == 1;
    let (nt, to, nc, co) = (u32_at(&h, 8) as usize, u32_at(&h, 12), u32_at(&h, 16) as usize, u32_at(&h, 20));
    // item keys have 15 bits for the texture
    if !ok || nc == 0 || nc > 20_000 || textures.len() + nt >= 0x7fff {
        unsafe { sceIoClose(fd) };
        return;
    }
    let mut buf = crate::world::blocks((nt * 16).max(nc * 16));
    let tex0 = textures.len() as u16;
    let (mut keys, mut offs) = (Vec::new(), Vec::new());
    let good = {
        let b = crate::world::bytes_mut(&mut buf);
        let tex_ok = unsafe { crate::world::read_file(fd, to, &mut b[..nt * 16]) };
        tex_ok && {
            textures.reserve_exact(nt);
            for i in 0..nt {
                let a = i * 16;
                let (w, hh, levels, fl, off) = (u16_at(b, a) as u32, u16_at(b, a + 2) as u32, b[a + 4] as u32, b[a + 5], u32_at(b, a + 8));
                let bpp4 = fl & 2 != 0;
                let mut at = off + if bpp4 { 64 } else { 1024 };
                let mut level_off = [0u32; 5];
                for (l, o) in level_off.iter_mut().enumerate().take(levels as usize) {
                    at = at.next_multiple_of(16);
                    *o = at;
                    at += (w >> l) * (hh >> l) / if bpp4 { 2 } else { 1 };
                }
                textures.push(Texture { w16: w as u16, h16: hh as u16, lv8: levels as u8, alpha: fl & 1 != 0, bpp4, clut: off | WALL, level_off });
            }
            unsafe { crate::world::read_file(fd, co, &mut b[..nc * 16]) }
        } && {
            keys.reserve_exact(nc);
            offs.reserve_exact(nc + 1);
            let mut ok = true;
            for i in 0..nc {
                let k = u32_at(b, i * 16);
                let (ix, iz) = ((k & 0xffff) as i32 - 4096, (k >> 16) as i32 - 4096);
                ok &= (-128..128).contains(&ix) && (-128..128).contains(&iz);
                keys.push(key16(ix, iz));
                offs.push(u32_at(b, i * 16 + 4));
            }
            let e = (nc - 1) * 16;
            offs.push(u32_at(b, e + 4) + u32_at(b, e + 8));
            ok && keys.windows(2).all(|p| p[0] < p[1])
        }
    };
    if !good {
        textures.truncate(tex0 as usize);
        unsafe { sceIoClose(fd) };
        return;
    }
    crate::frontend::log(&alloc::format!("bld31: walls.pak {nc} tiles, {nt} textures, resident {} KiB", (keys.len() * 2 + offs.len() * 4 + nt * core::mem::size_of::<Texture>()) / 1024));
    L34.store(matches!(u32_at(&h, 28), crate::graphics::L34_FLAG | crate::skin35::PAK_FLAG), Relaxed);
    STRIP35.store(u32_at(&h, 28) == crate::skin35::PAK_FLAG, Relaxed); // s35 look35
    *slot() = Some(Walls { fd, tile: f32_at(&h, 24), keys, offs, tex0, loaded: Vec::with_capacity(MAX_TILES), items: Vec::with_capacity(MAX_ITEMS), bytes: 0, last: Vec3::ZERO, stats: Stats::default() });
}

/// Read `out` from walls.pak (world.rs texture cache).
pub fn fd() -> Option<SceUid> {
    slot().as_ref().map(|w| w.fd)
}

impl Tile {
    fn base(&self) -> *const u8 {
        self.data.as_ptr().cast()
    }
    fn batch(&self, k: u32) -> (u16, bool, f32, u32, u32) {
        let b = crate::world::bytes(&self.data);
        let a = (self.bat + k * 16) as usize;
        (u16_at(b, a), u16_at(b, a + 2) & 1 != 0, f32_at(b, a + 4), u32_at(b, a + 8), u32_at(b, a + 12))
    }
    /// Distance from `p` to the tile's box in the xz plane.
    fn dist(&self, p: Vec3) -> f32 {
        let (dx, dz) = (((p.x - self.centre.x).abs() - self.half.x).max(0.0), ((p.z - self.centre.z).abs() - self.half.z).max(0.0));
        (dx * dx + dz * dz).sqrt()
    }
}

/// Load at most one tile round `at` (called by World::stream; `idle` = the city loaded nothing this call), drop far ones.
pub fn stream(at: Vec3, idle: bool) -> usize {
    let Some(w) = slot().as_mut() else { return 0 };
    let moved = (at - w.last).length();
    w.last = at;
    let want = WANT_CM.load(Relaxed) as f32 / 100.0;
    let r = if want > 0.0 { want + AHEAD } else { 0.0 };
    let mut freed = 0;
    w.loaded.retain(|t| {
        let d = t.dist(at);
        let keep = !t.data.doomed() && d <= r + KEEP;
        if keep {
            t.data.set_prio((d * 16.0) as u32);
        } else {
            freed += t.data.len() * 16;
        }
        keep
    });
    w.bytes -= freed;
    // driving fast (> ~12 m/s at 30 fps; jumps = cuts are fine): no reads for walls that are gone in a moment
    if !idle || r <= 0.0 || (moved > 0.4 && moved < 5.0) {
        return 0;
    }
    let cell = |v: f32| (v / w.tile).floor() as i32;
    let mut best: Option<(f32, usize)> = None;
    for iz in cell(at.z - r)..=cell(at.z + r) {
        for ix in cell(at.x - r)..=cell(at.x + r) {
            let (x0, z0) = (ix as f32 * w.tile, iz as f32 * w.tile);
            let (dx, dz) = ((x0 - at.x).max(at.x - x0 - w.tile).max(0.0), (z0 - at.z).max(at.z - z0 - w.tile).max(0.0));
            let d = (dx * dx + dz * dz).sqrt();
            if d > r || best.is_some_and(|b| b.0 <= d) {
                continue;
            }
            if !(-128..128).contains(&ix) || !(-128..128).contains(&iz) {
                continue;
            }
            let key = key16(ix, iz);
            if w.loaded.iter().any(|t| t.key == key) {
                continue;
            }
            if let Ok(i) = w.keys.binary_search(&key) {
                best = Some((d, i));
            }
        }
    }
    let Some((d, i)) = best else { return 0 };
    let (key, off) = (w.keys[i], w.offs[i]);
    let len = (w.offs[i + 1] - off) as usize;
    if len < 64 || w.bytes + len > MAX_BYTES || w.loaded.len() >= MAX_TILES {
        return 0;
    }
    let Some(mut data) = crate::world::arena_cell(len, (d * 16.0) as u32) else { return 0 };
    if !unsafe { crate::world::read_file(w.fd, off, &mut crate::world::bytes_mut(&mut data)[..len]) } {
        return 0;
    }
    unsafe { sceKernelDcacheWritebackRange(data.as_ptr().cast(), (data.len() * 16) as u32) };
    let b = crate::world::bytes(&data);
    let v = |k: usize| f32_at(b, k * 4);
    let (nb, idx, tris) = (u32_at(b, 28), u32_at(b, 32), u32_at(b, 36));
    let bat = (idx + tris * 6 + 3) & !3;
    if (bat + nb * 16) as usize > len {
        return 0; // damaged file
    }
    let t = Tile { key, centre: Vec3::new(v(0), v(1), v(2)), half: Vec3::new(v(3), v(4), v(5)), batches: nb, idx, tris, bat, data };
    w.bytes += t.data.len() * 16;
    w.loaded.push(t);
    1
}

/// world.rs stream_textures: every texture of the loaded tiles with the distance of its tile (1/16 m).
pub fn needed(at: Vec3, mut f: impl FnMut(u16, u32)) {
    let Some(w) = slot().as_ref() else { return };
    let r = WANT_CM.load(Relaxed) as f32 / 100.0 + AHEAD;
    for t in &w.loaded {
        let d = t.dist(at);
        if d > r {
            continue;
        }
        for k in 0..t.batches {
            f(t.batch(k).0 + w.tex0, (d * 16.0) as u32);
        }
    }
}

/// s34 light34: walls.pak is relit (halved colours, GE 2x mode).
pub static L34: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s35 look35: triangle strips in walls.pak.
static STRIP35: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// (tiles loaded, KiB) for the logs.
pub fn loaded() -> (usize, usize) {
    slot().as_ref().map_or((0, 0), |w| (w.loaded.len(), w.bytes / 1024))
}
pub fn stats() -> Stats {
    slot().as_ref().map_or(Stats::default(), |w| w.stats)
}

/// Draw the near walls (inside the open display list, textures on, before the city so the hidden `_al` pixels are
/// rejected by the depth test). `fov` = vertical view angle in degrees (a cutscene lens sees farther).
/// Leaves alpha test and culling off; sets its own model matrices and texture scale.
pub unsafe fn draw(world: &World, planes: &[Vec4; 5], eye: Vec3, fov: f32) -> Stats {
    let mut st = Stats::default();
    let r = if fov == 60.0 && crate::graphics::ON_FOOT.load(Relaxed) { RADIUS_FOOT } else { DRIVE_R[crate::graphics::drive_lvl().min(4) as usize] * (60.0 / fov.clamp(20.0, 60.0)).min(1.8) }; // s35 look35
    WANT_CM.store((r * 100.0) as u32, Relaxed);
    let Some(w) = slot().as_mut() else { return st };
    w.stats = st;
    if r <= 0.0 || HIDE.load(Relaxed) || crate::interior::inside() {
        return st;
    }
    w.items.clear();
    for (ti, t) in w.loaded.iter().enumerate() {
        if t.data.doomed() || t.dist(eye) > r {
            continue;
        }
        // box against the frustum planes
        if !planes.iter().all(|p| p.x * t.centre.x + p.y * t.centre.y + p.z * t.centre.z + p.w > -(p.x.abs() * t.half.x + p.y.abs() * t.half.y + p.z.abs() * t.half.z)) {
            continue;
        }
        st.tris += t.tris;
        for k in 0..t.batches {
            let (tex, alpha, ..) = t.batch(k);
            if w.items.len() < MAX_ITEMS && world.texture_ready((tex + w.tex0) as usize) {
                w.items.push(((alpha as u16) << 15 | tex, ti as u16, k as u16));
            }
        }
    }
    w.items.sort_unstable();
    let cull = crate::graphics::CULL.load(Relaxed);
    let (mut bound, mut cur, mut scale, mut alpha_on) = (u16::MAX, u16::MAX, -1.0f32, false);
    unsafe {
        sceGuDisable(GuState::AlphaTest);
        if cull != 0 {
            sceGuFrontFace(if cull == 1 { FrontFaceDirection::Clockwise } else { FrontFaceDirection::CounterClockwise });
            sceGuEnable(GuState::CullFace);
        }
        // s36 perf36: the loop below without repeated state (ge36.rs)
        if !crate::ge36::old() {
            let mut e = crate::ge36::Emit::new(eye, planes, cull == 2);
            let strips = STRIP35.load(Relaxed);
            for &(key, ti, k) in &w.items {
                let t = &w.loaded[ti as usize];
                let (tex, alpha, s, first, count) = t.batch(k as u32);
                if key != bound {
                    bound = key;
                    st.binds += 1;
                    world.emit_texture((tex + w.tex0) as usize, &mut e);
                }
                if alpha != alpha_on {
                    alpha_on = alpha;
                    if alpha {
                        e.out();
                        sceGuEnable(GuState::AlphaTest);
                        sceGuDisable(GuState::CullFace);
                        e.back();
                        e.faces(false);
                    }
                }
                if ti != cur {
                    cur = ti;
                    let m = Mat4::from_translation(t.centre) * Mat4::from_scale(t.half / 32767.0 * 32768.0);
                    e.model(&crate::graphics::model_matrix(m), t.centre, t.half);
                }
                if s != scale {
                    scale = s;
                    e.uv(s);
                }
                st.draws += 1;
                e.draw(strips, t.base().add((t.idx + first * 2) as usize).cast(), count, t.base().add(48));
            }
            e.out();
            st.tris -= e.cut_tris;
        } else {
        for &(key, ti, k) in &w.items {
            let t = &w.loaded[ti as usize];
            let (tex, alpha, s, first, count) = t.batch(k as u32);
            if key != bound {
                bound = key;
                st.binds += 1;
                world.bind_texture((tex + w.tex0) as usize);
            }
            if alpha != alpha_on {
                alpha_on = alpha;
                if alpha {
                    sceGuEnable(GuState::AlphaTest);
                    sceGuDisable(GuState::CullFace);
                }
            }
            if ti != cur {
                cur = ti;
                let m = Mat4::from_translation(t.centre) * Mat4::from_scale(t.half / 32767.0 * 32768.0);
                sceGuSetMatrix(MatrixMode::Model, &crate::graphics::model_matrix(m));
            }
            if s != scale {
                scale = s;
                sceGuTexScale(s, s);
            }
            st.draws += 1;
            crate::skin35::world_draw(STRIP35.load(Relaxed), t.base().add((t.idx + first * 2) as usize).cast(), count, t.base().add(48)); // s35 look35
        }
        }
        sceGuDisable(GuState::CullFace);
        sceGuDisable(GuState::AlphaTest);
    }
    w.stats = st;
    st
}
