// SPDX-License-Identifier: Apache-2.0
//! GE renderer for the converted city: 16-bit frame buffers, per-cell culling,
//! 8-bit CLUT mip-mapped retail textures, baked vertex light, distance fog.

use alloc::{boxed::Box, vec::Vec};
use core::{ffi::c_void, ptr::null};
use glam::{Mat4, Vec3, Vec4};
use psp::sys::*;

use crate::float::FloatExt as _;
use crate::game::Game;
use crate::sr1::{forward, right};
use crate::player::Player;
use crate::sr_ui::UiQuad;
use crate::ui::{UiDraw, UiPak};
use crate::world::{Texture, World};

mod models;

const STRIDE: i32 = 512;
const WIDTH: i32 = 480;
const HEIGHT: i32 = 272;
const FB_SIZE: usize = STRIDE as usize * HEIGHT as usize * 2;
/// PSP-1000 budget: the GE manages roughly 450k triangles/s, so the view ends at 200 m in haze
/// (Liberty City Stories draws about as far).
pub const FAR: f32 = 200.0;
/// props.pak cells draw to this share of their baked distance (50 / 90 m -> 35 / 63 m).
/// s16 gfx16: QA build with STILWATER_QA_GFX_OLD = the s15 draw settings (BEFORE numbers).
pub const GFX_OLD: bool = option_env!("STILWATER_QA_GFX_OLD").is_some();
const PROP_FAR_SCALE: f32 = if GFX_OLD { 0.7 } else { 0.6 }; // s16 gfx16: was 0.7 (35 / 63 m -> 30 / 54 m, the haze starts at 48 m)
/// s16 gfx16: back-face culling of the city's solid batches: 0 off, 1 = front face clockwise,
/// 2 = counter-clockwise (QA_GFX A/B; the default is decided from those shots).
/// QA job 16101: mode 2 looks identical to no culling at all 4 spots (mode 1 drops the ground) -> default 2.
pub const CULL_DEFAULT: u8 = if GFX_OLD { 0 } else { 2 };
pub static CULL: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(CULL_DEFAULT);
/// Options > View Distance (metres, set by the console each frame).
pub static VIEW_FAR: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(200);
/// s21 gfx21 G1: driving LOD governor. Real PSP (s16): driving 83 ms/frame, GE-bound (tris/draws). In a car the
/// level is >= 1 (fixed saving: view far -15 m, clutter props, peds, traffic draw distance); every 60 frames the
/// smoothed frame time steps it up (> 45 ms) or down (< 30 ms) between 1 and 4. On foot = level 0 = old settings.
/// STILWATER_QA_DRIVE_OLD build = always level 0 (BEFORE A/B). QA_GOV: 0 normal, 1 force level 0, 2 force level 4.
/// s23 drive23 (USER real PSP, 3 crashes): 'OUT OF MEMORY: allocating 1048576 bytes' ~150-190 frames after
/// getting into a car = when this governor reaches level 4 (steps at in-car frames 59 / 119 / 179; PPSSPP never
/// leaves level 1). The 1 MiB allocation is not found yet -> governor OFF by default (= s20 driving settings);
/// build with STILWATER_DRIVE_GOV to turn it on (every level change is logged).
pub const DRIVE_OLD: bool = option_env!("STILWATER_QA_DRIVE_OLD").is_some() || option_env!("STILWATER_DRIVE_GOV").is_none();
pub static DRIVE_LVL: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
pub static QA_GOV: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static GOV_TICK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// View far for this frame (console.rs, before streaming): `base` = Options > View Distance.
pub fn drive_gov(in_car: bool, frame_us: i64, base: u32) -> u32 {
    use core::sync::atomic::Ordering::Relaxed;
    let mut lvl = DRIVE_LVL.load(Relaxed);
    if DRIVE_OLD || !in_car {
        lvl = 0;
    } else {
        lvl = lvl.max(1);
        let tick = GOV_TICK.fetch_add(1, Relaxed);
        if tick % 60 == 59 {
            if frame_us > 45_000 && lvl < 4 {
                lvl += 1;
            } else if frame_us < 30_000 && lvl > 1 {
                lvl -= 1;
            }
        }
    }
    let was = DRIVE_LVL.swap(lvl, Relaxed);
    if was != lvl && (lvl >= 2 || was >= 2) {
        // s23 drive23: rare (every 60 frames at most) -> one Memory Stick line per change
        crate::frontend::log(&alloc::format!("gov: level {was} -> {lvl}, frame {} ms, free {} KiB, largest {} KiB", frame_us / 1000, unsafe { psp::sys::sceKernelTotalFreeMemSize() } / 1024, unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024));
    }
    let lvl = drive_lvl();
    (base.saturating_sub(lvl as u32 * 12)).max(base.min(105)) // 160 -> 148 / 136 / 124 / 112 m
}
/// Level in effect (QA override included).
pub fn drive_lvl() -> u8 {
    use core::sync::atomic::Ordering::Relaxed;
    match QA_GOV.load(Relaxed) { 1 => 0, 2 => 4, v @ 3..=6 => v - 2 /* s24 oom24 QA_GOV4 ramp */, _ => DRIVE_LVL.load(Relaxed) }
}
/// s35 look35: the frame drawn now is the street on foot.
pub static ON_FOOT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s35 look35: STILWATER_LOOK35_PROPS_FAR build = street furniture on foot to 40 / 72 m instead of 30 / 54 m. OFF: +700 triangles on
/// average, +2-3k in some views, and hardly anything to see for it (j35005 pairs, props35.jpg).
const PROP_FAR_FOOT: f32 = if option_env!("STILWATER_LOOK35_PROPS_FAR").is_none() { PROP_FAR_SCALE } else { 0.8 };
/// props.pak clutter draw share (collider records are never scaled: fence20).
fn prop_far_scale() -> f32 {
    if ON_FOOT.load(core::sync::atomic::Ordering::Relaxed) {
        return PROP_FAR_FOOT; // s35 look35
    }
    if GFX_OLD { PROP_FAR_SCALE } else { [PROP_FAR_SCALE, 0.52, 0.46, 0.4, 0.35][drive_lvl() as usize] }
}
/// City fine-record range share (world.rs stream: the fine/coarse switch moves closer while driving).
pub fn drive_fine_scale() -> f32 {
    [1.0, 0.9, 0.82, 0.76, 0.7][drive_lvl() as usize] // j21009: 0.6 at level 4 showed sky gaps next to the church
}
/// Ped / traffic car draw distance (peds.rs / cars.rs).
pub fn drive_ped_far(old: f32) -> f32 {
    [old, 45.0, 40.0, 34.0, 28.0][drive_lvl() as usize].min(old)
}
pub fn drive_car_far(old: f32) -> f32 {
    [old, 70.0, 64.0, 58.0, 50.0][drive_lvl() as usize].min(old)
}
/// QA: straight-down camera (console.rs sets it near the end of the test route).
pub static TOP_DOWN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Near plane: the 16-bit depth buffer's precision scales with it (0.4 made the
/// far ground and the water sheet fight).
const NEAR: f32 = 0.75;
/// s20 wall20: QA A/B overrides (0 / false = normal): near plane in cm, car chase camera on foot.
pub static QA_NEAR_CM: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static QA_CAR_CAM: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s20 wall20: QA A/B: the old camera pull-in (eye point test only).
pub static CAM_OLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s21 gfx21: QA A/B: no over-the-head camera when pinned at a wall.
pub static PIN_OLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s36 play36: QA A/B: true = the s35 rules (camera at the right shoulder only, cut bodies drawn, followers behind the player).
pub static PLAY36_OLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s36 play36: the near plane cuts through this body (feet at `at`): with the eye pinned at a wall only the arm with the gun was
/// left, floating in the air (s34 too). Such a body is not drawn at all. Not from above (the over-the-head view: it is below the picture).
pub fn body_cut(planes: &[Vec4; 5], at: Vec3, eye: Vec3) -> bool {
    planes[4].truncate().dot(at + Vec3::Y * 1.3) + planes[4].w < 0.22 && eye.y < at.y + 2.3 && !PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed)
}
/// s20 wall20: the near plane's left / centre / right points (0.85 m ahead of `eye` towards `at`, the near
/// plane is 0.75 m ahead and +-0.76 m wide) are outside the camera height map.
fn near_free(world: &World, eye: Vec3, at: Vec3) -> bool {
    let f = (at - eye).normalize_or_zero();
    let r = Vec3::new(-f.z, 0.0, f.x).normalize_or_zero() * 0.85;
    let c = eye + f * 0.85;
    !world.camera_solid(c) && !world.camera_solid(c + r) && !world.camera_solid(c - r)
}
// s27 gfx27: VRAM after the 3 colour buffers + depth buffer (1088 KiB of 2 MiB) was unused: a 256x64 RGB565 sky
// panorama (gradient + baked clouds, drawn instead of the flat 2-band gradient = same fill), then the rest = city
// texture cache pages (world.rs init_texture_cache). STILWATER_GFX27_OLD build = old sky + old cache.
const SKY_W: usize = 256;
const SKY_H: usize = 64;
const SKY_OFF: usize = 4 * FB_SIZE;
const VRAM_CACHE_OFF: usize = SKY_OFF + SKY_W * SKY_H * 2;
const SKY27: bool = !crate::world::GFX27_OLD;
static VRAM_CLAIMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Elevation (rad) of the sky texture's top row (row SKY_H - 1 = horizon).
const SKY_EMAX: f32 = 0.8;
pub static SKY_DRIFT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// s27 gfx27: the VRAM left for the texture cache (once): (cached address, bytes).
pub fn vram_cache() -> Option<(usize, usize)> {
    if crate::world::GFX27_OLD || VRAM_CLAIMED.swap(true, core::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let size = unsafe { sceGeEdramGetSize() } as usize;
    (size > VRAM_CACHE_OFF + 65_536).then(|| (unsafe { sceGeEdramGetAddr() } as usize + VRAM_CACHE_OFF, size - VRAM_CACHE_OFF))
}
fn sky_hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x2c1b_3c6d;
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}
/// Value noise, period `px` lattice cells in x (the panorama wraps), lattice cell = `cell` texels.
fn sky_noise(x: f32, y: f32, cell: f32, px: i32) -> f32 {
    let (fx, fy) = (x / cell, y / cell);
    let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - ix as f32, fy - iy as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let w = |i: i32| i.rem_euclid(px);
    let a = sky_hash(w(ix), iy) + (sky_hash(w(ix + 1), iy) - sky_hash(w(ix), iy)) * sx;
    let b = sky_hash(w(ix), iy + 1) + (sky_hash(w(ix + 1), iy + 1) - sky_hash(w(ix), iy + 1)) * sx;
    a + (b - a) * sy
}
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// Bake the sky panorama (row 0 = SKY_EMAX up, last row = horizon haze) into `dst` (RGB565, PSP order).
/// s36 perf36: the two panoramas (world, cutscenes) stay in RAM once painted (32 KiB each): painting one took 88 ms in PPSSPP
/// (more on a PSP) in the first frame after EVERY cutscene; now it is copied to VRAM.
struct Skies(core::cell::UnsafeCell<[Vec<crate::world::Block>; 2]>);
unsafe impl Sync for Skies {} // main thread only
static SKIES: Skies = Skies(core::cell::UnsafeCell::new([Vec::new(), Vec::new()]));
unsafe fn sky_put(dst: *mut u16, new: bool) {
    unsafe {
        let s = &mut (*SKIES.0.get())[new as usize];
        if s.is_empty() {
            let mut b = crate::world::blocks(SKY_W * SKY_H * 2);
            sky_bake(b.as_mut_ptr().cast(), new);
            *s = b;
        }
        let (src, dst) = (s.as_ptr().cast::<u32>(), dst.cast::<u32>());
        for k in 0..SKY_W * SKY_H / 2 {
            dst.add(k).write_volatile(*src.add(k));
        }
    }
}
unsafe fn sky_bake(dst: *mut u16, new: bool) {
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let f = |c: [u8; 3]| c.map(|v| v as f32);
    let (haze, mid, top) = if new { (f(HAZE34), f(SKY34_MID), f(SKY34_TOP)) } else { (f(HAZE), [146.0, 172.0, 206.0], f(SKY_TOP)) }; // s34 light34
    for r in 0..SKY_H {
        let e = SKY_EMAX * (1.0 - (r as f32 + 0.5) / SKY_H as f32);
        let em = if new { 0.17 } else { 0.22 }; // s34 light34: the camera sees 0..0.45 rad
        let grad = if e < em { mix(haze, mid, smooth(0.0, em, e)) } else { mix(mid, top, smooth(em, SKY_EMAX, e)) };
        // clouds on a plane above the city: rows near the horizon see them squashed
        let cy = 34.0 / (e.tan() + 0.14);
        for x in 0..SKY_W {
            let xf = x as f32;
            let n = (sky_noise(xf, cy, 32.0, 8) * 0.5 + sky_noise(xf, cy, 16.0, 16) * 0.25 + sky_noise(xf, cy, 8.0, 32) * 0.125 + sky_noise(xf, cy, 4.0, 64) * 0.0625) / 0.9375;
            let cover = smooth(0.46, 0.76, n) * smooth(0.02, 0.2, e);
            let cloud = mix([196.0, 203.0, 214.0], [246.0, 247.0, 250.0], smooth(0.55, 0.9, n));
            let c = mix(grad, mix(cloud, haze, 1.0 - smooth(0.0, 0.3, e)), cover * 0.88);
            let d = BAYER[(r & 3) * 4 + (x & 3)] / 16.0 - 0.47;
            let q = |v: f32, step: f32| ((v + d * step).clamp(0.0, 255.0) as u32 * if step > 5.0 { 31 } else { 63 } / 255) as u16;
            let px = q(c[0], 8.0) | (q(c[1], 4.0) << 5) | (q(c[2], 8.0) << 11);
            unsafe { dst.add(r * SKY_W + x).write_volatile(px) };
        }
    }
}
// ---- s34 light34 (USER: "sexify it a bit"): warm sun / cool shade baked into the paks (psp-pack light34.rs), drawn in the GE's
// 2x texture mode, sky / haze / actor lights to match. Cutscenes undo the ramp in the GE lighting and keep the old sky, fog
// and actor lights. Build env STILWATER_LIGHT34_OLD = old sky / haze / actor lights (old paks look old by themselves: no flag).
pub const L34_OLD: bool = option_env!("STILWATER_LIGHT34_OLD").is_some();
/// Header flag of a relit pak.
pub const L34_FLAG: u32 = 0x3433_4c31;
/// The baked ramp: colour = A + B * old light (psp-pack light34.rs prints both).
const L34_B: Vec3 = Vec3::new((1.38 - 0.64) / 0.41, (1.31 - 0.665) / 0.41, (1.20 - 0.70) / 0.41);
const L34_A: Vec3 = Vec3::new(1.38 - L34_B.x, 1.31 - L34_B.y, 1.20 - L34_B.z);
/// Actor lights in the open world (1.0 = the texture as authored; 2x mode): the city's shade and sun, a little lifted so that faces read.
const L34_AMB: Vec3 = Vec3::new(0.63, 0.65, 0.69);
const L34_SUN: Vec3 = Vec3::new(0.74, 0.66, 0.51);
/// Hazy blue-grey with a little of retail's warm fog (time_of_day.xtbl Midday1: Haze 182/182/204, Fog 200/169/166).
const HAZE34: [u8; 3] = [190, 192, 204];
const SKY34_MID: [u8; 3] = [112, 156, 218];
const SKY34_TOP: [u8; 3] = [58, 104, 186];
const FOG34_NEAR: f32 = 52.0;
/// Set while `draw` (the open world) draws its actors.
static L34_WORLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Which sky the VRAM panorama holds (true = s34).
static SKY_IS34: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// The panorama for the open world (`new`) / the cutscenes: rebaked only when it changes (start / end of a cutscene).
unsafe fn sky_select(new: bool) {
    let new = new && !L34_OLD;
    if SKY27 && SKY_IS34.swap(new, core::sync::atomic::Ordering::Relaxed) != new {
        crate::gfx35::fence(); // s35 look35: the running list may show the old panorama
        unsafe { sky_put((sceGeEdramGetAddr() as usize + SKY_OFF | 0x4000_0000) as *mut u16, new) };
    }
}
/// GE state for a pak: 2x mode for relit colours.
unsafe fn tex2x(on: bool) {
    unsafe { if on { sceGuEnable(GuState::Fragment2X) } else { sceGuDisable(GuState::Fragment2X) } }
}
/// Cutscenes: the old light times `tint` out of a relit pak: ambient x colour + emissive, doubled by the 2x mode.
/// `room` = the church hall (old light, only halved). Old paks: the plain tint.
unsafe fn cs_light(l34: bool, tint: Vec3, room: bool) {
    let tint = tint.clamp(Vec3::ZERO, Vec3::ONE);
    let (amb, emi) = if !l34 || room { (tint, Vec3::ZERO) } else { (tint / L34_B, -tint * L34_A / (2.0 * L34_B)) };
    unsafe {
        tex2x(l34);
        sceGuAmbient(col8(amb));
        sceGuSendCommandi(GeCommand::MaterialEmissive, (col8(emi) & 0xff_ffff) as i32);
    }
}
const FOG_NEAR: f32 = 60.0;
/// s35 look35: sky and water after the city (STILWATER_LOOK35_SKY_OLD build = first, under everything).
const SKY_LAST: bool = SKY27 && option_env!("STILWATER_LOOK35_SKY_OLD").is_none();
const HAZE: [u8; 3] = [178, 190, 199];
const SKY_TOP: [u8; 3] = [92, 132, 182];
/// s34 road34: 32 m tiles of the water sheet that are partly / wholly dry: u16 key (row * 120 + column from (-2304, -2368)), u16 bits
/// (8 m cells, x fastest), sorted by key.
static SEA34: &[u8] = include_bytes!("sea34.bin");
fn sea34_dry(x: f32, z: f32) -> u16 {
    let (i, j) = (((x + 2304.0) / 32.0) as i32, ((z + 2368.0) / 32.0) as i32);
    if x < -2304.0 || z < -2368.0 || i >= 120 || j >= 132 {
        return 0;
    }
    let (key, at) = ((j * 120 + i) as u16, |n: usize| u16::from_le_bytes([SEA34[n * 2], SEA34[n * 2 + 1]]));
    let (mut lo, mut hi) = (0usize, SEA34.len() / 4);
    while lo < hi {
        let m = (lo + hi) / 2;
        if at(m * 2) < key { lo = m + 1 } else { hi = m }
    }
    if lo < SEA34.len() / 4 && at(lo * 2) == key { at(lo * 2 + 1) } else { 0 }
}
const WATER: [u8; 3] = [58, 84, 92];

#[repr(C, align(16))]
struct DisplayList([u32; 131_072]);

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Vertex {
    color: u32,
    point: [f32; 3],
}

impl Vertex {
    pub fn new(point: Vec3, color: u32) -> Self {
        Self { point: point.to_array(), color }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub cells: u32,
    pub batches: u32,
    pub tris: u32,
    pub tex_binds: u32,
    pub prop_tris: u32,
    /// s18 perf18: triangle breakdown (city fine records, church.pak, player, peds, cars)
    pub fine_tris: u32,
    pub church_tris: u32,
    pub wall_tris: u32, // s31 bld31
    pub player_tris: u32,
    pub ped_tris: u32,
    pub car_tris: u32,
    /// s20 fence20: props.pak collider records (fences / low walls) drawn: triangles, records
    pub coll_tris: u32,
    pub coll_cells: u32,
    pub skin_us: u32,
    /// CPU time building the display list, and time then spent waiting for the GE.
    pub build_us: u32,
    pub ge_us: u32,
}

/// One visible batch, for drawing sorted by texture.
#[derive(Clone, Copy)]
struct Item {
    key: u32,
    vis: u16,
    uv_scale: f32,
    first: u32,
    count: u32,
    /// s36 perf36: visible groups of the batch (0 = the range above) and its table of index counts
    segs: u32,
    tab: *const u32,
}

/// A shot: tracer from `from` to `to`, `age` seconds old, `big` = rocket impact.
pub struct Shot {
    pub from: Vec3,
    pub to: Vec3,
    pub age: f32,
    pub big: bool,
}

pub struct Renderer {
    pub shots: Vec<Shot>,
    /// Gunfire effect cards of this frame (the ported desktop fx.rs).
    pub fx_cards: Vec<crate::fxcard::ParticleCard>,
    soft: Box<crate::fxcard::SoftMask>,
    list: Box<DisplayList>,
    actors: Vec<Vertex>,
    sky: Vec<Vertex>,
    water: Vec<Vertex>,
    /// s35 look35: actors / water of the list that may still run (swapped at every `draw`)
    spare: (Vec<Vertex>, Vec<Vertex>),
    pub stats: Stats,
    items: Vec<Item>,
    order: alloc::boxed::Box<crate::box34::Order>, // s34 wall34
    /// Per visible cell: (layer, cell index, model matrix).
    vis: Vec<(u8, u32, ScePspFMatrix4)>,
    /// Frame buffer being drawn (0..3, triple buffering).
    fb: usize,
    /// s31 cs31: guard-band triangle lists per cell (see GB31), freed by gb_free at the end of a cutscene
    gb_cells: Vec<GbCell>,
    /// s31 cs31: (visible-cell slot, index position) of this frame's triangles the GE would drop, sorted
    gb_bad: crate::highmem::HighVec<(u16, u32)>, // s32 mem32
    gb_tick: u32,
}

pub const fn rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_le_bytes([r, g, b, 255])
}

pub fn shade(color: [u8; 3], light: f32) -> u32 {
    rgb(color.map(|value| (value as f32 * light).min(255.0) as u8))
}

pub fn quad(mesh: &mut Vec<Vertex>, points: [Vec3; 4], color: u32) {
    for i in [0, 1, 2, 0, 2, 3] {
        mesh.push(Vertex::new(points[i], color));
    }
}

pub fn identity() -> ScePspFMatrix4 {
    matrix(Mat4::IDENTITY)
}

pub(crate) fn matrix(m: Mat4) -> ScePspFMatrix4 {
    let c = |p: Vec4| ScePspFVector4 { x: p.x, y: p.y, z: p.z, w: p.w };
    ScePspFMatrix4 { x: c(m.x_axis), y: c(m.y_axis), z: c(m.z_axis), w: c(m.w_axis) }
}

/// s29 cs29 (USER HW test: camera, actors and props in real-time cutscenes 'moving back and forth rapidly'):
/// the GE keeps every matrix as a 24-bit float (float32 >> 8 = 16-bit mantissa), so a world translation of ~740 m
/// (tss01 church, eye x 735-743) is stored to 1/64 m and ~550 m (tss_intro) to 1/128 m. View and model are rounded
/// independently and differently every frame -> vertices jump cm (px in close-ups) back and forth while the camera
/// moves. Offline sim of the GE rounding on the cs paks (_engine_scratch/psp/s29/cs29/sim24.py): head-vertex screen
/// jerk mean 0.80 -> 0.05 px, direction reversals 339 -> 1 (tss01_scene01). Fix = camera-relative drawing:
/// draw_cs sets the render origin to the eye, uploads a view AT the origin, and every model matrix goes through
/// model_matrix (translation - origin, in f32 on the CPU). Outside draw_cs the origin is ZERO = matrices unchanged.
/// Build env STILWATER_CS29_OLD = old (world-space matrices, no culling in cutscenes).
pub const CS29_OLD: bool = option_env!("STILWATER_CS29_OLD").is_some();
static ORIGIN: [core::sync::atomic::AtomicU32; 3] = [core::sync::atomic::AtomicU32::new(0), core::sync::atomic::AtomicU32::new(0), core::sync::atomic::AtomicU32::new(0)];
fn set_origin(o: Vec3) {
    for (a, v) in ORIGIN.iter().zip([o.x, o.y, o.z]) {
        a.store(v.to_bits(), core::sync::atomic::Ordering::Relaxed);
    }
}
pub(crate) fn render_origin() -> Vec3 {
    let g = |i: usize| f32::from_bits(ORIGIN[i].load(core::sync::atomic::Ordering::Relaxed));
    Vec3::new(g(0), g(1), g(2))
}
/// s29 cs29: a MODEL matrix for the GE (affine `m`, world space) relative to the render origin.
pub(crate) fn model_matrix(m: Mat4) -> ScePspFMatrix4 {
    let o = render_origin();
    let mut m = m;
    m.w_axis -= o.extend(0.0);
    matrix(m)
}

/// s29 cs29 (USER HW test: in tss_intro 'at points the wall even disappears'): the GE drops a WHOLE triangle when a
/// vertex projects outside its 4096 px guard band (|x_ndc| > 2048/240 = 8.53, |y_ndc| > 2048/136 = 15.06) - also the
/// vertices it MAKES when it clips a triangle at the near plane (0.5 m): at fovy 26 a wall crossing the camera plane
/// more than ~1.75 m to the side of the eye is dropped. tss_intro t 8: the 15 m wall piece behind the watch seller has
/// one vertex 3.8 m behind the camera, its near-plane point lands at x_ndc 14.9 (pick.py) -> the wall vanished in
/// PPSSPP's SOFTWARE renderer (= GE model, job 29003, LOOKED stilwater/out/psp/s29_cs29_soft_zoom.png) while Vulkan
/// draws it. Cutscene lenses (fovy 17-40) make it 1.5-3.5x worse than the game's 60. Fix (draw_cs only): cells whose
/// box (its front part and its section with the near plane) is not wholly inside the band get per-vertex flags;
/// their triangles with a front vertex outside GB_BAD, or crossing the near plane outside GB_BAD, are clipped on the
/// CPU (near plane + GB_CLIP, still far outside the 480x272 screen) and drawn as float vertices; the rest as before.
const GB_BAD: (f32, f32) = (8.0, 14.0);
const GB_CLIP: (f32, f32) = (7.0, 12.0);
/// QA: (risky cells, bad triangles, clipped triangles drawn, CPU us in the guard-band path, vertices flagged) of the
/// last draw_cs frame.
pub static GUARD: [core::sync::atomic::AtomicU32; 5] = [const { core::sync::atomic::AtomicU32::new(0) }; 5];
#[derive(Clone, Copy, Default)]
struct Gv {
    p: Vec3,
    c: Vec4,
    uv: (f32, f32),
    rgb: Vec3,
}
impl Gv {
    fn lerp(&self, o: &Gv, t: f32) -> Gv {
        Gv { p: self.p.lerp(o.p, t), c: self.c.lerp(o.c, t), uv: (self.uv.0 + (o.uv.0 - self.uv.0) * t, self.uv.1 + (o.uv.1 - self.uv.1) * t), rgb: self.rgb.lerp(o.rgb, t) }
    }
}
#[inline(always)]
fn gb_in(q: Vec4) -> bool {
    q.x.abs() <= GB_BAD.0 * q.w && q.y.abs() <= GB_BAD.1 * q.w
}
/// Cell box (origin-relative centre, half extents) safe for the GE: every front corner and every point where a box edge
/// crosses the near plane inside the band (the front part of the box is their convex hull, the band a convex cone).
fn gb_cell_safe(vp: &Mat4, c: Vec3, h: Vec3) -> bool {
    let mut q = [Vec4::ZERO; 8];
    for (k, qk) in q.iter_mut().enumerate() {
        let s = Vec3::new(if k & 1 != 0 { 1.0 } else { -1.0 }, if k & 2 != 0 { 1.0 } else { -1.0 }, if k & 4 != 0 { 1.0 } else { -1.0 });
        *qk = *vp * (c + h * s).extend(1.0);
    }
    let f = |q: &Vec4| q.z + q.w;
    for a in 0..8 {
        if f(&q[a]) >= 0.0 && !gb_in(q[a]) {
            return false;
        }
        for bit in [1, 2, 4] {
            if a & bit != 0 {
                continue;
            }
            let b = a | bit;
            let (fa, fb) = (f(&q[a]), f(&q[b]));
            if (fa >= 0.0) != (fb >= 0.0) && !gb_in(q[a].lerp(q[b], fa / (fa - fb))) {
                return false;
            }
        }
    }
    true
}
/// Triangle (clip coords) that the GE would drop: a front vertex or a near-plane crossing outside GB_BAD.
fn gb_tri_bad(c: [Vec4; 3]) -> bool {
    let f = |q: &Vec4| q.z + q.w;
    for i in 0..3 {
        let (a, b) = (c[i], c[(i + 1) % 3]);
        let (fa, fb) = (f(&a), f(&b));
        if fa >= 0.0 && !gb_in(a) {
            return true;
        }
        if (fa >= 0.0) != (fb >= 0.0) && !gb_in(a.lerp(b, fa / (fa - fb))) {
            return true;
        }
    }
    false
}
/// Triangle wholly outside one side of the view frustum (never on screen).
fn gb_tri_off(c: [Vec4; 3]) -> bool {
    let all = |t: &dyn Fn(&Vec4) -> bool| c.iter().all(t);
    all(&|q| q.x > q.w) || all(&|q| q.x < -q.w) || all(&|q| q.y > q.w) || all(&|q| q.y < -q.w) || all(&|q| q.z + q.w < 0.0)
}
/// One city vertex (TEXTURE_16BIT u, v | COLOR_5650 | VERTEX_16BIT x, y, z = 12 B) as a clip vertex.
#[inline(always)]
unsafe fn gb_vert(vp: &Mat4, base: *const u8, i: u16, centre: Vec3, scale: Vec3, uvk: f32) -> Gv {
    unsafe {
        let p = base.add(i as usize * 12);
        let r = |o: usize| core::ptr::read_unaligned(p.add(o).cast::<u16>());
        let pos = Vec3::new(r(6) as i16 as f32, r(8) as i16 as f32, r(10) as i16 as f32) * scale + centre;
        let col = r(4);
        let rgb = Vec3::new((col & 31) as f32 * (255.0 / 31.0), ((col >> 5) & 63) as f32 * (255.0 / 63.0), (col >> 11) as f32 * (255.0 / 31.0));
        Gv { p: pos, c: *vp * pos.extend(1.0), uv: (r(0) as f32 * uvk, r(2) as f32 * uvk), rgb }
    }
}
/// s31 cs31: guard band v3 (v2 = every vertex of the risky cells transformed every frame = 10-16 ms). A triangle can
/// only lose its visible part to the guard band when it is long (it reaches from the picture to > 8 half-widths beside
/// it): per risky cell the triangles with an edge over GB_EDGE are listed ONCE with their bounding spheres; per frame
/// only the spheres near the camera plane are tested, and only the triangles the GE would drop are clipped on the CPU.
/// Build env STILWATER_GB31_OFF = off.
const GB31: bool = option_env!("STILWATER_GB31_OFF").is_none() && !CS31_OLD;
const GB_EDGE: f32 = 1.2;
const GB_CELLS: usize = 8;
const GB_TRIS: usize = 420; // 20 B each (s35 look35: + 3 vertices; was 500 x 12 B): 67 KiB at most
struct GbCell {
    /// cell index + the address of its data (a reloaded cell is listed again)
    key: (u32, usize),
    used: u32,
    tris: crate::highmem::HighVec<GbTri>, // s32 mem32 (was a Vec grown per push: low-RAM churn in every cutscene)
    /// s32 mem32: per GB_CHUNK listed triangles one sphere (world centre, radius) holding all of theirs. The per-frame
    /// tests (z band, frustum) are monotonic in the radius, so a chunk that fails them has no triangle that passes.
    chunks: crate::highmem::HighVec<[f32; 4]>,
}
const GB_CHUNK: usize = 16;
/// s32 mem32: no new guard-band list below this much free RAM (PSP31_RULES cutscene reserve).
const GB_RESERVE: usize = 450 * 1024;
#[derive(Clone, Copy)]
struct GbTri {
    pos: u32,
    /// s35 look35: its vertices
    v: [u16; 3],
    /// box centre in the cell's i16 units, radius in cm (rounded up)
    c: [i16; 3],
    r: u16,
}
/// Clip a triangle to the near plane + GB_CLIP and draw it (float vertices, origin-relative, identity model).
unsafe fn gb_draw_clipped(t: [Gv; 3]) -> u32 {
    let mut a: [Gv; 10] = [Gv::default(); 10];
    let mut b: [Gv; 10] = [Gv::default(); 10];
    a[..3].copy_from_slice(&t);
    let mut n = 3;
    for plane in 0..5 {
        let d = |v: &Gv| match plane {
            0 => v.c.z + v.c.w,
            1 => GB_CLIP.0 * v.c.w - v.c.x,
            2 => GB_CLIP.0 * v.c.w + v.c.x,
            3 => GB_CLIP.1 * v.c.w - v.c.y,
            _ => GB_CLIP.1 * v.c.w + v.c.y,
        };
        let mut m = 0;
        for i in 0..n {
            let (p, q) = (&a[i], &a[(i + 1) % n]);
            let (dp, dq) = (d(p), d(q));
            if dp >= 0.0 && m < 10 {
                b[m] = *p;
                m += 1;
            }
            if (dp >= 0.0) != (dq >= 0.0) && m < 10 {
                let den = dp - dq;
                if den.abs() > 1e-12 {
                    b[m] = p.lerp(q, dp / den);
                    m += 1;
                }
            }
        }
        n = m;
        if n < 3 {
            return 0;
        }
        core::mem::swap(&mut a, &mut b);
    }
    // TEXTURE_32BITF (u, v) | COLOR_8888 | VERTEX_32BITF = 24 B, fan as a triangle list
    let tris = n - 2;
    unsafe {
        let mem = sceGuGetMemory((tris * 3 * 24) as i32) as *mut u32;
        let mut k = 0;
        for i in 1..n - 1 {
            for v in [&a[0], &a[i], &a[i + 1]] {
                let c = v.rgb.clamp(Vec3::ZERO, Vec3::splat(255.0));
                let col = 0xff00_0000 | ((c.z as u32) << 16) | ((c.y as u32) << 8) | c.x as u32;
                let w = [v.uv.0.to_bits(), v.uv.1.to_bits(), col, v.p.x.to_bits(), v.p.y.to_bits(), v.p.z.to_bits()];
                core::ptr::copy_nonoverlapping(w.as_ptr(), mem.add(k * 6), 6);
                k += 1;
            }
        }
        sceGuDrawArray(GuPrimitive::Triangles, VertexType::TEXTURE_32BITF | VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_3D, (tris * 3) as i32, null(), mem as *const c_void);
    }
    tris as u32
}

unsafe fn gpu(mesh: &[Vertex]) -> *const c_void {
    let pointer = mesh.as_ptr().cast();
    unsafe { sceKernelDcacheWritebackRange(pointer, core::mem::size_of_val(mesh) as u32) };
    pointer
}

/// Sun direction (world space) shared with the city's baked light (tools/psp-pack light()).
pub const SUN: Vec3 = Vec3::new(0.45, 0.78, 0.43);

pub(crate) unsafe fn bind(t: &Texture, at: impl Fn(u32) -> *const u8) {
    unsafe {
        if t.bpp4 {
            sceGuTexMode(TexturePixelFormat::PsmT4, 0, 0, 1);
            sceGuClutLoad(2, at(t.clut).cast());
            sceGuTexImage(MipmapLevel::None, t.w() as i32, t.h() as i32, t.w() as i32, at(t.level_off[0]).cast());
            return;
        }
        sceGuTexMode(TexturePixelFormat::PsmT8, t.levels() as i32 - 1, 0, 1);
        sceGuClutLoad(32, at(t.clut).cast());
        for l in 0..t.levels() as usize {
            let (lw, lh) = ((t.w() >> l) as i32, (t.h() >> l) as i32);
            sceGuTexImage(LEVELS[l], lw, lh, lw, at(t.level_off[l]).cast());
        }
    }
}

const LEVELS: [MipmapLevel; 5] = [MipmapLevel::None, MipmapLevel::Level1, MipmapLevel::Level2, MipmapLevel::Level3, MipmapLevel::Level4];

impl Renderer {
    pub fn new() -> Self {
        let mut list = Box::<DisplayList>::new_uninit();
        let list = unsafe {
            list.as_mut_ptr().write_bytes(0, 1);
            list.assume_init()
        };
        let mut r = Self { shots: Vec::new(), fx_cards: Vec::new(), soft: crate::fxcard::SoftMask::new(), list, actors: Vec::with_capacity(384), sky: Vec::new(), water: Vec::new(), spare: (Vec::with_capacity(384), Vec::new()), stats: Stats::default(), items: Vec::with_capacity(2048), order: crate::box34::Order::new(), vis: Vec::with_capacity(512), fb: 0, gb_cells: Vec::new(), gb_bad: Default::default(), gb_tick: 0 };
        unsafe {
            sceGuInit();
            crate::gfx35::init(r.list.0.as_mut_ptr() as usize, core::mem::size_of::<DisplayList>()); // s35 look35
            sceGuStart(GuContextType::Direct, r.list.0.as_mut_ptr().cast());
            sceGuDrawBuffer(DisplayPixelFormat::Psm5650, null::<c_void>() as *mut c_void, STRIDE);
            sceGuDispBuffer(WIDTH, HEIGHT, FB_SIZE as *mut c_void, STRIDE);
            // three colour buffers (triple buffering, no vblank wait) then the depth buffer: 1 MB of VRAM
            sceGuDepthBuffer((3 * FB_SIZE) as *mut c_void, STRIDE);
            sceGuOffset(2048 - WIDTH as u32 / 2, 2048 - HEIGHT as u32 / 2);
            sceGuViewport(2048, 2048, WIDTH, HEIGHT);
            sceGuScissor(0, 0, WIDTH, HEIGHT);
            sceGuEnable(GuState::ScissorTest);
            sceGuEnable(GuState::ClipPlanes);
            sceGuEnable(GuState::Dither);
            sceGuDepthRange(65_535, 0);
            sceGuDepthFunc(DepthFunc::GreaterOrEqual);
            sceGuClearDepth(0);
            sceGuShadeModel(ShadingModel::Smooth);
            sceGuDisable(GuState::CullFace);
            sceGuClearColor(rgb(HAZE));
            sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
            sceGuFinish();
            sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
            sceDisplayWaitVblankStart();
            sceGuDisplay(true);
        }
        // sky: vertical gradient, top of screen -> horizon haze
        let (top, low) = (rgb(SKY_TOP), rgb(HAZE));
        for (y0, y1, c0, c1) in [(0.0, 150.0, top, low), (150.0, 272.0, low, low)] {
            let p = |x: f32, y: f32, c| Vertex::new(Vec3::new(x, y, 0.0), c);
            r.sky.extend_from_slice(&[p(0.0, y0, c0), p(480.0, y0, c0), p(480.0, y1, c1), p(0.0, y0, c0), p(480.0, y1, c1), p(0.0, y1, c1)]);
        }
        if SKY27 {
            // s27 gfx27: written through the uncached VRAM mirror (no dcache writeback needed)
            unsafe { sky_put((sceGeEdramGetAddr() as usize + SKY_OFF | 0x4000_0000) as *mut u16, !L34_OLD) }; // s34 light34
            SKY_IS34.store(!L34_OLD, core::sync::atomic::Ordering::Relaxed);
        }
        r
    }

    /// Simple "Loading" frame: sky only.
    pub fn blank(&mut self) {
        crate::gfx35::fence(); // s35 look35
        unsafe {
            sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
            sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
            self.draw_sky();
            sceGuFinish();
            sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
            sceDisplayWaitVblankStart();
            sceGuSwapBuffers();
            crate::watchdog::shown(); // s15 freeze15
        }
    }

    /// Front end: one 2D frame for the front end: clear to `clear`, run `f`
    /// inside the open display list (GE through-mode drawing), show it like `draw` does.
    /// Returns the frame buffer offset (for `capture`).
    pub fn frame_2d(&mut self, clear: u32, f: impl FnOnce()) -> u32 {
        crate::perf16::mark_other(); // s35 look35
        crate::gfx35::fence(); // s35 look35
        unsafe {
            sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
            sceGuDrawBufferList(DisplayPixelFormat::Psm5650, (self.fb * FB_SIZE) as *mut c_void, STRIDE);
            sceGuClearColor(clear);
            sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
            sceGuClearColor(rgb(HAZE));
            sceGuDisable(GuState::DepthTest);
            sceGuDisable(GuState::Fog);
            f();
            sceGuFinish();
            sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
            let shown = self.fb * FB_SIZE;
            sceDisplaySetFrameBuf((sceGeEdramGetAddr() as usize + shown) as *const u8, STRIDE as usize, DisplayPixelFormat::Psm5650, DisplaySetBufSync::NextFrame);
            crate::watchdog::shown(); // s15 freeze15
            self.fb = (self.fb + 1) % 3;
            shown as u32
        }
    }

    /// s31 cs31: free the guard-band lists (end of a cutscene).
    pub fn gb_free(&mut self) {
        self.gb_cells = Vec::new();
        self.gb_bad = Default::default();
    }

    unsafe fn draw_sky(&self) {
        unsafe {
            sceGuDisable(GuState::DepthTest);
            sceGuDisable(GuState::Fog);
            sceGuDisable(GuState::Texture2D);
            sceGuDrawArray(
                GuPrimitive::Triangles,
                VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_2D,
                self.sky.len() as i32,
                null(),
                gpu(&self.sky),
            );
        }
    }

    /// s27 gfx27: the sky panorama for a camera looking along `dir` (through mode, 8 x 6 grid so the yaw / elevation
    /// of each screen column / row follows the perspective). Leaves texturing off, fog off, depth test off.
    unsafe fn draw_sky27(&self, dir: Vec3) {
        unsafe { self.draw_sky27_ex(dir, 60.0, None, false) }
    }

    /// s31 cs31: + vertical fov (cutscene lenses) and a colour multiplier (night / dusk skies: same single fill).
    /// s35 look35: `behind` = only where the depth buffer is still clear (depth test on, no depth write by the caller).
    unsafe fn draw_sky27_ex(&self, dir: Vec3, fov: f32, tint: Option<u32>, behind: bool) {
        let f = 136.0 / (fov * 0.5).to_radians().tan();
        let yaw = dir.x.atan2(dir.z);
        let pitch = dir.y.clamp(-1.0, 1.0).asin();
        let drift = SKY_DRIFT.fetch_add(1, core::sync::atomic::Ordering::Relaxed) % 51_200;
        let u0 = -yaw * SKY_W as f32 / core::f32::consts::TAU + drift as f32 * 0.005;
        let (cols, rows) = (8usize, 6usize);
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct V {
            u: f32,
            v: f32,
            x: f32,
            y: f32,
            z: f32,
        }
        unsafe {
            if !behind {
                sceGuDisable(GuState::DepthTest);
            }
            sceGuDisable(GuState::Fog);
            sceGuEnable(GuState::Texture2D);
            sceGuTexMode(TexturePixelFormat::Psm5650, 0, 0, 0);
            sceGuTexImage(MipmapLevel::None, SKY_W as i32, SKY_H as i32, SKY_W as i32, (sceGeEdramGetAddr() as usize + SKY_OFF) as *const c_void);
            match tint {
                Some(c) => {
                    sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgb);
                    sceGuColor(c);
                }
                None => sceGuTexFunc(TextureEffect::Replace, TextureColorComponent::Rgb),
            }
            sceGuTexFilter(TextureFilter::Linear, TextureFilter::Linear);
            sceGuTexWrap(GuTexWrapMode::Repeat, GuTexWrapMode::Clamp);
            let n = cols * rows * 6;
            let mem = sceGuGetMemory((n * core::mem::size_of::<V>()) as i32) as *mut V;
            // per column / row angle once (9 + 7 atan2 per frame)
            let mut cu = [0.0f32; 9];
            let mut rv = [0.0f32; 7];
            for (i, c) in cu.iter_mut().enumerate() {
                *c = u0 + (i as f32 * 480.0 / cols as f32 - 240.0).atan2(f) * SKY_W as f32 / core::f32::consts::TAU;
            }
            for (j, r) in rv.iter_mut().enumerate() {
                *r = (1.0 - (pitch + (136.0 - j as f32 * 272.0 / rows as f32).atan2(f)) / SKY_EMAX) * SKY_H as f32;
            }
            let at = |i: usize, j: usize| V { u: cu[i], v: rv[j], x: i as f32 * 480.0 / cols as f32, y: j as f32 * 272.0 / rows as f32, z: 0.0 };
            let mut k = 0;
            for j in 0..rows {
                for i in 0..cols {
                    for (a, b) in [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)] {
                        mem.add(k).write(at(i + a, j + b));
                        k += 1;
                    }
                }
            }
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::TEXTURE_32BITF | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_2D, n as i32, null(), mem as *const c_void);
            sceGuDisable(GuState::Texture2D);
        }
    }

    /// Player creator: the skinned player on a turntable in front of a studio gradient.
    pub fn draw_preview(&mut self, p: &Player, yaw: f32, ui: Option<(&mut UiDraw, Option<&UiPak>, &[UiQuad])>) -> u32 {
        let eye = Vec3::new(0.0, 1.05, 3.7);
        let target = Vec3::new(-0.45, 0.92, 0.0);
        self.draw_studio(p, Mat4::from_rotation_y(yaw), eye, target, 35.0, [[70, 70, 78], [16, 16, 20]], ui)
    }

    /// The retail creator: the body (`model`) seen from `eye` towards `target` (fov in
    /// degrees, vertical) in front of a vertical gradient `bg` (top, bottom), UI on top.
    pub fn draw_studio(&mut self, p: &Player, model: Mat4, eye: Vec3, target: Vec3, fov: f32, bg: [[u8; 3]; 2], ui: Option<(&mut UiDraw, Option<&UiPak>, &[UiQuad])>) -> u32 {
        crate::gfx35::fence(); // s35 look35
        let projection = Mat4::perspective_rh_gl(fov.to_radians(), WIDTH as f32 / HEIGHT as f32, 0.05, 30.0);
        let view = Mat4::look_at_rh(eye, target, Vec3::Y);
        unsafe {
            sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
            sceGuDrawBufferList(DisplayPixelFormat::Psm5650, (self.fb * FB_SIZE) as *mut c_void, STRIDE);
            sceGuClearColor(rgb([24, 24, 28]));
            sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
            sceGuClearColor(rgb(HAZE));
            // studio backdrop: vertical gradient
            sceGuDisable(GuState::DepthTest);
            sceGuDisable(GuState::Fog);
            sceGuDisable(GuState::Texture2D);
            let (top, low) = (rgb(bg[0]), rgb(bg[1]));
            let mem = sceGuGetMemory((6 * core::mem::size_of::<Vertex>()) as i32) as *mut Vertex;
            let v = |x: f32, y: f32, c| Vertex::new(Vec3::new(x, y, 0.0), c);
            core::ptr::copy_nonoverlapping([v(0.0, 0.0, top), v(480.0, 0.0, top), v(480.0, 272.0, low), v(0.0, 0.0, top), v(480.0, 272.0, low), v(0.0, 272.0, low)].as_ptr(), mem, 6);
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_2D, 6, null(), mem as *const c_void);
            sceGuEnable(GuState::DepthTest);
            sceGuSetMatrix(MatrixMode::Projection, &matrix(projection));
            sceGuSetMatrix(MatrixMode::View, &matrix(view));
            // floor disc
            let mut floor: Vec<Vertex> = Vec::with_capacity(96);
            for k in 0..32 {
                let a0 = k as f32 * core::f32::consts::TAU / 32.0;
                let a1 = (k + 1) as f32 * core::f32::consts::TAU / 32.0;
                for (x, z, c) in [(0.0, 0.0, rgb([58, 58, 64])), (a0.cos() * 1.3, a0.sin() * 1.3, rgb([28, 28, 32])), (a1.cos() * 1.3, a1.sin() * 1.3, rgb([28, 28, 32]))] {
                    floor.push(Vertex::new(Vec3::new(x, 0.0, z), c));
                }
            }
            sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF, floor.len() as i32, null(), gpu(&floor));
            sceGuEnable(GuState::Texture2D);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
            sceGuTexWrap(GuTexWrapMode::Repeat, GuTexWrapMode::Repeat);
            sceGuTexFilter(TextureFilter::LinearMipmapNearest, TextureFilter::Linear);
            sceGuTexLevelMode(TextureLevelMode::Auto, 0.0);
            sceGuTexOffset(0.0, 0.0);
            sceGuClutMode(ClutPixelFormat::Psm8888, 0, 0xff, 0);
            sceGuAlphaFunc(AlphaFunc::Greater, 0x80, 0xff);
            draw_skinned(p, model);
            sceGuDisable(GuState::AlphaTest);
            sceGuDisable(GuState::Texture2D);
            if let Some((d, pak, quads)) = ui {
                d.draw(pak, quads);
            }
            sceGuFinish();
            sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
            let shown = self.fb * FB_SIZE;
            sceDisplaySetFrameBuf((sceGeEdramGetAddr() as usize + shown) as *const u8, STRIDE as usize, DisplayPixelFormat::Psm5650, DisplaySetBufSync::NextFrame);
            crate::watchdog::shown(); // s15 freeze15
            sceDisplayWaitVblankStart();
            self.fb = (self.fb + 1) % 3;
            shown as u32
        }
    }

    /// s36 play36: `camera_at`, and on foot with a car behind the player the eye goes up over its roof (it sat in the car: vk_05 of
    /// 36002, roof and seats across the picture). Same view direction; under a low ceiling as before.
    pub fn camera(game: &Game, world: &World) -> (Vec3, Vec3) {
        let (eye, at) = Self::camera_at(game, world);
        if game.in_car || game.cars36_n == 0 || game.debug_cam.is_some() || PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed) {
            return (eye, at);
        }
        let up = game.cars36[..game.cars36_n].iter().map(|b| if eye.y < b.at.y - 0.5 { 0.0 } else { (b.top + 0.6 - eye.y).max(0.0) * ((0.9 - b.beside(eye)) * 2.0).clamp(0.0, 1.0) }).fold(0.0, f32::max);
        if up <= 0.0 || up > 3.0 || world.camera_solid(eye + Vec3::Y * up) {
            return (eye, at);
        }
        (eye + Vec3::Y * up, at + Vec3::Y * up)
    }

    fn camera_at(game: &Game, world: &World) -> (Vec3, Vec3) {
        // QA only: a straight-down view from 45 m (compare with psp-pack PSP_TOPDOWN)
        if let Some(c) = game.debug_cam {
            return c;
        }
        if TOP_DOWN.load(core::sync::atomic::Ordering::Relaxed) {
            return (game.focus() + Vec3::new(0.0, 45.0, 0.01), game.focus());
        }
        let heading = forward(game.camera_yaw);
        let anchor = game.focus() + Vec3::Y * 1.45;
        // aiming (hold L with a gun): closer, over the right shoulder
        let back = if game.in_car || QA_CAR_CAM.load(core::sync::atomic::Ordering::Relaxed) { // s20 wall20: QA car camera
            -heading * 7.0 + Vec3::Y * 2.4
        } else if game.aiming { -heading * 2.3 + Vec3::Y * 0.45 + right(heading) * 0.75 } else { -heading * 4.6 + Vec3::Y * 1.4 + right(heading) * 0.55 };
        // pull in until the eye is clear of the height map (walls/roofs)
        if CAM_OLD.load(core::sync::atomic::Ordering::Relaxed) {
            let mut eye = anchor;
            for s in 1..=20 {
                let p = anchor + back * (s as f32 / 20.0);
                if world.camera_solid(p) { // s10 coll10: fine map (church interior)
                    break;
                }
                eye = p;
            }
            return (eye, anchor + heading * 2.2 + right(heading) * 0.35);
        }
        // s20 wall20: the old pull-in only tested the eye point, so the eye could stop cm from a wall and the
        // near plane (0.75 m ahead, +-0.76 m wide) cut the wall open = see-through building walls. Now the eye
        // is the farthest point of the unblocked path whose near-plane points (left / centre / right, 0.85 m
        // ahead) are free of the height map; none -> the shoulder offset is dropped, then mirrored; still
        // none -> the old eye (the near plane then cuts the player as before, never a wall far away).
        let target = anchor + heading * 2.2 + right(heading) * 0.35;
        let side = right(heading) * 0.55;
        let (mut first_free, mut close) = (None, None);
        let store = !PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed) && crate::interior::inside(); // s36 play36
        // s36 play36: aiming with a wall at the right shoulder pinned the eye inside the player: look over the left one then
        // (same view direction, so the aim does not jump)
        let left = game.aiming && !PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed);
        let variants = if left { [back, back - right(heading) * 1.5, back] } else { [back, back - side, back - side * 2.0] };
        for (v, b) in variants.into_iter().enumerate() {
            if v > left as usize && game.aiming {
                break; // aiming: keep the over-the-shoulder offset
            }
            let mut s_max = 0;
            for s in 1..=20 {
                let p = anchor + b * (s as f32 / 20.0);
                if world.camera_solid(p) || (store && crate::interior::past_door(p)) {
                    break;
                }
                s_max = s;
            }
            if v == 0 {
                first_free = Some(anchor + b * (s_max as f32 / 20.0));
            }
            for s in (1..=s_max).rev() {
                let p = anchor + b * (s as f32 / 20.0);
                let target = if left && v == 1 { p + heading * 4.5 - right(heading) * 0.4 - Vec3::Y * 0.45 } else { target }; // s36 play36
                if near_free(world, p, target) {
                    if s >= 6 || v == 2 {
                        return (p, target);
                    }
                    if v == 0 {
                        close = Some(p);
                    }
                    break; // too close to the player on this side: try the next variant
                }
            }
        }
        let eye = close.or(first_free).unwrap_or(anchor);
        // s21 gfx21: pinned (player hugging a wall, the free eye is < 1.3 m behind the anchor): the near plane cut
        // the player's body open. Then look over the head (eye 1 m above the anchor, slightly back, looking
        // forward-down: the player is below the view) if that eye and its near plane are free. PIN_OLD = QA A/B.
        if !game.in_car && !game.aiming && !PIN_OLD.load(core::sync::atomic::Ordering::Relaxed) && (eye - anchor).length() < 1.3 {
            // (21004: also 0.6 m to either side, then with only the near plane's centre free: a wall right beside
            // the player put the side near-plane points inside it at spot 3 of QA_WALL)
            if !world.camera_solid(anchor + Vec3::Y * 0.5) {
                for strict in [true, false] {
                    for off in [0.0, 0.6, -0.6] {
                        let hi = anchor + Vec3::Y * 1.0 - heading * 0.3 + right(heading) * off;
                        let at = anchor + heading * 3.0 - Vec3::Y * 0.6 + right(heading) * off;
                        let free = if strict { near_free(world, hi, at) } else { !world.camera_solid(hi + (at - hi).normalize_or_zero() * 0.85) };
                        if !world.camera_solid(hi) && free {
                            return (hi, at);
                        }
                    }
                }
            }
        }
        (eye, target)
    }

    /// The player's model matrix (as drawn).
    pub fn player_model(game: &Game) -> Mat4 {
        Mat4::from_translation(game.player) * Mat4::from_rotation_y(game.facing + core::f32::consts::PI)
    }

    /// s35 look35: the water sheet (moved out of `draw`). It writes no depth: wherever the city has ground, the ground wins.
    unsafe fn draw_water(&self, eye: Vec3, world: &World) {
        // s33 vis33: the tunnel road lies below the sheet: from in there it covered the sky in the mouths
        // s13 int13: no water sheet in a store (city released)
        if eye.y > world.water_y + 0.2 && !crate::interior::inside() && !self.water.is_empty() {
            unsafe {
                sceGuDisable(GuState::Texture2D);
                sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
                sceGuDepthMask(1);
                sceGuDrawArray(GuPrimitive::Triangles, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF, self.water.len() as i32, null(), gpu(&self.water));
            }
        }
        unsafe { sceGuDepthMask(0) };
    }

    /// s35 look35: texture state of the city and the actors (moved out of `draw`).
    unsafe fn city_state() {
        unsafe {
            sceGuEnable(GuState::Texture2D);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
            sceGuTexWrap(GuTexWrapMode::Repeat, GuTexWrapMode::Repeat);
            sceGuTexFilter(TextureFilter::LinearMipmapNearest, TextureFilter::Linear);
            sceGuTexLevelMode(TextureLevelMode::Auto, 0.0);
            sceGuTexOffset(0.0, 0.0);
            sceGuClutMode(ClutPixelFormat::Psm8888, 0, 0xff, 0);
            sceGuAlphaFunc(AlphaFunc::Greater, 0x80, 0xff);
        }
    }

    pub fn draw(&mut self, game: &Game, world: &World, props: Option<&World>, player: Option<&mut Player>, peds: Option<&mut crate::peds::Peds>, cars: Option<&crate::cars::Cars>, ui: Option<(&mut UiDraw, Option<&UiPak>, &[UiQuad])>) -> u32 {
        let (eye, target) = Self::camera(game, world);
        ON_FOOT.store(!game.in_car && !GFX_OLD, core::sync::atomic::Ordering::Relaxed); // s35 look35
        let far_m = VIEW_FAR.load(core::sync::atomic::Ordering::Relaxed) as f32;
        let near = match QA_NEAR_CM.load(core::sync::atomic::Ordering::Relaxed) { 0 => NEAR, cm => cm as f32 / 100.0 }; // s20 wall20: QA A/B
        let projection = Mat4::perspective_rh_gl(60_f32.to_radians(), WIDTH as f32 / HEIGHT as f32, near, far_m);
        let view = Mat4::look_at_rh(eye, target, Vec3::Y);
        let vp = projection * view;
        let planes = frustum(vp);

        // s35 look35: the last list may still read its own two
        core::mem::swap(&mut self.actors, &mut self.spare.0);
        core::mem::swap(&mut self.water, &mut self.spare.1);
        self.actors.clear();
        // shots: tracer (thin quad facing the eye, 0.1 s), muzzle flash and impact flash
        for s in &self.shots {
            let dir = (s.to - s.from).normalize_or_zero();
            let side = dir.cross(((s.from + s.to) * 0.5 - eye).normalize_or_zero()).normalize_or_zero();
            if s.age < 0.06 {
                let w = side * 0.03;
                quad(&mut self.actors, [s.from - w, s.from + w, s.to + w, s.to - w], rgb([255, 236, 140]));
                let f = side * 0.18;
                let u = Vec3::Y * 0.18;
                quad(&mut self.actors, [s.from - f, s.from - u, s.from + f, s.from + u], rgb([255, 190, 60]));
            }
            let r = if s.big { 2.5 * (1.0 - s.age).max(0.2) } else { 0.25 };
            if s.age < if s.big { 0.8 } else { 0.12 } {
                let to_eye = (eye - s.to).normalize_or_zero();
                let a = to_eye.cross(Vec3::Y).normalize_or_zero() * r;
                let b = to_eye.cross(a).normalize_or_zero() * r;
                let p = s.to + to_eye * 0.1;
                quad(&mut self.actors, [p - a, p - b, p + a, p + b], rgb(if s.big { [255, 120, 30] } else { [255, 220, 120] }));
            }
        }
        let yaw = game.facing + core::f32::consts::PI;
        let player_model = Mat4::from_translation(game.player) * Mat4::from_rotation_y(yaw);
        let skin_us = 0;
        let player = player.map(|p| &*p);
        if player.is_none() && !game.in_car {
            draw_player(&mut self.actors, game);
        }

        // water: a tiled sheet around the eye (cells are small enough for the GE)
        self.water.clear();
        let w = WATER;
        let (cx, cz) = ((eye.x / 32.0).floor() * 32.0, (eye.z / 32.0).floor() * 32.0);
        for i in -10..10 {
            for j in -10..10 {
                let (x, z) = (cx + i as f32 * 32.0, cz + j as f32 * 32.0);
                let y = world.water_y;
                // s16 gfx16: only the tiles in view and in range (was all 400 quads every frame)
                let c = Vec3::new(x + 16.0, y, z + 16.0);
                if !GFX_OLD && ((c - eye).length() - 23.0 > far_m || !visible(&planes, c, 23.0)) {
                    continue;
                }
                // s34 road34: no sheet over ground below the water height that is dry in retail (park hollow, beach dip, underpasses,
                // s33 vis33: the land round the highway tunnel): 8 m cells left out, from retail's own sea mesh (tools sea7.py).
                // s33 vis33's rectangle at the tunnel is part of the table.
                let dry = sea34_dry(x, z);
                if dry != 0 {
                    for k in 0..16 {
                        if dry & (1 << k) == 0 {
                            let (x, z) = (x + (k & 3) as f32 * 8.0, z + (k >> 2) as f32 * 8.0);
                            quad(&mut self.water, [Vec3::new(x, y, z), Vec3::new(x + 8.0, y, z), Vec3::new(x + 8.0, y, z + 8.0), Vec3::new(x, y, z + 8.0)], rgb(w));
                        }
                    }
                    continue;
                }
                quad(&mut self.water, [Vec3::new(x, y, z), Vec3::new(x + 32.0, y, z), Vec3::new(x + 32.0, y, z + 32.0), Vec3::new(x, y, z + 32.0)], rgb(w));
            }
        }

        let mut stats = Stats { skin_us, ..Stats::default() };
        let t_build = unsafe { sceKernelGetSystemTimeWide() };
        unsafe {
            if crate::gfx35::OFF {
                sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
            } else {
                sceGuStart(GuContextType::Direct, crate::gfx35::begin()); // s35 look35: not started yet (submit below)
                crate::gfx35::limit();
            }
            sceGuDrawBufferList(DisplayPixelFormat::Psm5650, (self.fb * FB_SIZE) as *mut c_void, STRIDE);
            if SKY27 {
                // s27 gfx27: the panorama covers the whole screen -> depth-only clear (one full-screen colour fill less)
                sky_select(true); // s34 light34
                sceGuClear(ClearBuffer::DEPTH_BUFFER_BIT);
                if !SKY_LAST {
                    self.draw_sky27((target - eye).normalize_or_zero());
                }
            } else {
                sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
                self.draw_sky();
            }

            sceGuEnable(GuState::DepthTest);
            sceGuEnable(GuState::Fog);
            if L34_OLD {
                sceGuFog(FOG_NEAR * far_m / FAR, far_m - 10.0, rgb(HAZE));
            } else {
                sceGuFog(FOG34_NEAR * far_m / FAR, far_m - 6.0, rgb(HAZE34)); // s34 light34
            }
            sceGuSetMatrix(MatrixMode::Projection, &matrix(projection));
            sceGuSetMatrix(MatrixMode::View, &matrix(view));
            sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
            if !SKY_LAST {
                self.draw_water(eye, world);
            }
            Self::city_state();
            // visible cells (only the loaded ones are looked at), then their batches sorted by
            // texture: every texture switch reloads a 1 KB CLUT, so it is bound once per frame
            self.vis.clear();
            self.items.clear();
            let layers = [Some(world), props];
            // s10 church10: church.pak drawn instead of the city records inside its rectangle
            let church_in = crate::church::active();
            // s35 look35: + near; the player inside or within 12 m of it always gets church.pak, wherever the camera is
            let church_on = church_in && !crate::interior::inside() /* s36 perf36 */ && (crate::church::near(eye) || {
                let (h, p) = (crate::church::HIDE, game.focus());
                p.x > h[0] - 12.0 && p.x < h[2] + 12.0 && p.z > h[1] - 12.0 && p.z < h[3] + 12.0
            });
            let int_on = crate::interior::active(); // s12 int12
            for (layer, w) in layers.iter().enumerate() {
                let Some(w) = w else { continue };
                for &ci in &w.loaded {
                    let cell = &w.cells[ci as usize];
                    let Some(_) = &cell.data else { continue };
                    let d = { let v = cell.center - eye; v.dot(v).sqrt() } - cell.radius; // s18 perf18: hardware sqrt
                    let far = if cell.group != 0 { far_m } else { far_m.min(if layer == 1 && crate::world::coll_far(cell.far) { crate::world::coll_dist(cell.far) /* s22 liq22 */ } else { cell.far * if layer == 1 { prop_far_scale() /* s21 gfx21 G1 */ } else { 1.0 } }) }; // s20 fence20: collider records unscaled
                    if cell.hide || d > far || !visible(&planes, cell.center, cell.radius) || self.vis.len() >= u16::MAX as usize {
                        continue;
                    }
                    if (if layer == 1 { church_in || crate::church::expected() /* s35 look35 + build35: its furniture never shows in the closed far church */ } else { church_on }) && crate::church::hides(layer, cell.far) {
                        continue; // s10 church10
                    }
                    if int_on && crate::interior::hides(layer, cell.far, cell.center) {
                        continue; // s12 int12
                    }
                    // s22 liq22: beyond the old collider distance only the far forms (gfx21 LOD records) are drawn
                    let xfar = layer == 1 && crate::world::coll_xfar(cell.far, d);
                    if xfar && w.lod_table(cell).is_none() {
                        continue;
                    }
                    // s18 perf18: city records carry a quadrant table: only the quadrants in view are drawn
                    let quads = if layer == 0 && !QUADS_OFF { w.quads(cell, |c, r| visible(&planes, c, r)) } else { None };
                    if quads.is_some_and(|q| q.0 & q.1 == 0) {
                        continue;
                    }
                    let model = Mat4::from_translation(cell.center) * Mat4::from_scale(cell.half / 32767.0 * 32768.0);
                    let vis = self.vis.len() as u16;
                    self.vis.push((layer as u8, ci, matrix(model)));
                    let mut drawn = 0u32;
                    let lod = if layer == 1 { w.lod_table(cell) } else { None }; // s21 gfx21: collider near/far LOD
                    let lmask = if lod.is_some() { crate::world::lod_mask(cell, eye) | if xfar { crate::world::LOD_NO_ALWAYS } else { 0 } } else { 0 }; // s22 liq22
                    let boxes = crate::box34::of(w, cell, layer, &planes); // s34 wall34
                    let join = !crate::ge36::old() && w.strip35; // s36 perf36
                    let segs = if lod.is_some() { crate::world::lod_segs(lmask) } else { 0 };
                    for (k, b) in w.batches(cell.first_batch, cell.batch_count).enumerate() {
                        let key = ((layer as u32) << 31) | ((b.alpha as u32) << 30) | b.tex as u32;
                        if quads.is_none() && boxes.as_ref().is_some_and(|x| !x.any(k)) {
                            continue; // s34 wall34
                        }
                        if join {
                            // s36 perf36: one item per batch with the mask of its visible groups
                            let (tab, n, mut m) = match (lod, quads) {
                                (Some(t), _) => (t.add(k * crate::world::LOD_SEGS), crate::world::LOD_SEGS, segs),
                                (_, Some((mask, _, counts))) => (counts.add(k * 4), 4, mask),
                                _ => (null(), 0, 0),
                            };
                            let mut count = b.index_count;
                            if n > 0 {
                                count = 0;
                                for s in 0..n {
                                    if m & (1 << s) != 0 {
                                        let c = *tab.add(s);
                                        if c == 0 || (n == 4 && boxes.as_ref().is_some_and(|x| !x.vis(k, s))) {
                                            m &= !(1 << s);
                                        } else {
                                            count += c;
                                        }
                                    }
                                }
                            }
                            if count > 0 {
                                self.items.push(Item { key, vis, uv_scale: b.uv_scale, first: b.first_index, count, segs: m, tab });
                                drawn += count;
                            }
                            continue;
                        }
                        if w.strip35 {
                            // s35 look35: every group is its own set of strips: one item each
                            let (items, at) = (&mut self.items, &mut drawn);
                            let mut put = |first: u32, count: u32| {
                                items.push(Item { key, vis, uv_scale: b.uv_scale, first, count, segs: 0, tab: null() });
                                *at += count;
                            };
                            if let Some(t) = lod {
                                crate::world::lod_groups(t, k, b.first_index, lmask, put);
                            } else if let Some((mask, _, counts)) = quads {
                                let c = unsafe { core::ptr::read_unaligned(counts.add(k * 4) as *const [u32; 4]) };
                                let mut first = b.first_index;
                                for q in 0..4 {
                                    if c[q] != 0 && mask & (1 << q) != 0 && boxes.as_ref().is_none_or(|x| x.vis(k, q)) {
                                        put(first, c[q]);
                                    }
                                    first += c[q];
                                }
                            } else {
                                put(b.first_index, b.index_count);
                            }
                            continue;
                        }
                        if let Some(t) = lod {
                            let items = &mut self.items;
                            crate::world::lod_runs(t, k, b.first_index, lmask, |first, count| {
                                items.push(Item { key, vis, uv_scale: b.uv_scale, first, count, segs: 0, tab: null() });
                                drawn += count;
                            });
                            continue;
                        }
                        match quads {
                            Some((mask, _, counts)) if mask != 0xf || boxes.is_some() => {
                                let c = unsafe { core::ptr::read_unaligned(counts.add(k * 4) as *const [u32; 4]) };
                                let (mut first, mut run0, mut run_n) = (b.first_index, b.first_index, 0u32);
                                // s34 wall34: + the batch's own box in the quadrant; short gaps are drawn along
                                for q in 0..4 {
                                    if c[q] != 0 && mask & (1 << q) != 0 && boxes.as_ref().is_none_or(|x| x.vis(k, q)) {
                                        if run_n > 0 && first - (run0 + run_n) > crate::box34::BRIDGE {
                                            self.items.push(Item { key, vis, uv_scale: b.uv_scale, first: run0, count: run_n, segs: 0, tab: null() });
                                            drawn += run_n;
                                            run_n = 0;
                                        }
                                        if run_n == 0 {
                                            run0 = first;
                                        }
                                        run_n = first + c[q] - run0;
                                    }
                                    first += c[q];
                                }
                                if run_n > 0 {
                                    self.items.push(Item { key, vis, uv_scale: b.uv_scale, first: run0, count: run_n, segs: 0, tab: null() });
                                    drawn += run_n;
                                }
                            }
                            _ => {
                                self.items.push(Item { key, vis, uv_scale: b.uv_scale, first: b.first_index, count: b.index_count, segs: 0, tab: null() });
                                drawn += b.index_count;
                            }
                        }
                    }
                    let tris = drawn / 3;
                    if layer == 1 {
                        stats.prop_tris += tris;
                        if crate::world::coll_far(cell.far) {
                            stats.coll_tris += tris; // s20 fence20
                            stats.coll_cells += 1;
                        }
                    } else if cell.group != 0 && cell.near == 0.0 {
                        stats.fine_tris += tris; // s18 perf18
                    }
                    stats.cells += 1;
                    stats.tris += tris;
                }
            }
            crate::box34::mark(0, t_build);
            crate::gfx35::poll(); // s35 look35
            crate::ge36::part(1); // s36 perf36
            {
                // s31 bld31: full-detail walls near the eye (walls.pak)
                tex2x(crate::walls::L34.load(core::sync::atomic::Ordering::Relaxed)); // s34 light34
                let cs = crate::walls::draw(world, &planes, eye, 60.0);
                stats.tris += cs.tris;
                stats.wall_tris = cs.tris;
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            crate::ge36::part(2);
            if church_on {
                // s10 church10: leaves alpha test off (as the loop below expects)
                tex2x(crate::church::l34()); // s34 light34
                let cs = crate::church::draw(&planes, eye, far_m);
                stats.tris += cs.tris;
                stats.church_tris = cs.tris; // s18 perf18
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            crate::ge36::part(3);
            if int_on {
                // s12 int12: store interior (leaves alpha test off, texture scale 1)
                tex2x(crate::interior::l34()); // s34 light34
                let cs = crate::interior::draw(&planes, eye, far_m);
                stats.tris += cs.tris;
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            let l34 = [world.l34, props.is_some_and(|p| p.l34)]; // s34 light34
            tex2x(l34[0]);
            crate::box34::mark(1, t_build);
            crate::ge36::part(4);
            // s34 wall34: grouped by key without a full sort
            let items = &self.items;
            let sorted = self.order.build(items.len(), |i| items[i].key);
            if !sorted {
                self.items.sort_unstable_by_key(|i| (i.key, i.vis));
            }
            let order = if sorted { &self.order.list[..] } else { &[] };
            crate::box34::mark(2, t_build);
            let (mut bound, mut cur_vis, mut scale, mut alpha_on) = (u32::MAX, u16::MAX, -1.0f32, false);
            // s16 gfx16: back faces of solid batches skipped by the GE (alpha cut-outs stay two-sided)
            let cull = CULL.load(core::sync::atomic::Ordering::Relaxed);
            if cull != 0 {
                sceGuFrontFace(if cull == 1 { FrontFaceDirection::Clockwise } else { FrontFaceDirection::CounterClockwise });
                sceGuEnable(GuState::CullFace);
            }
            if !crate::ge36::old() {
                // s36 perf36: the loop below, written straight into the list without repeated state (ge36.rs)
                let mut e = crate::ge36::Emit::new(eye, &planes, cull == 2);
                let mut city = true;
                for n in 0..self.items.len() {
                    let it = &self.items[if sorted { order[n] as usize } else { n }];
                    let (layer, ci, ref m) = self.vis[it.vis as usize];
                    let w = if layer == 0 { world } else { props.unwrap() };
                    stats.batches += 1;
                    if it.key != bound {
                        if city && layer == 1 {
                            city = false;
                            if crate::ge36::CENSUS || l34[0] != l34[1] {
                                e.out();
                                crate::ge36::part(5);
                                if l34[0] != l34[1] {
                                    tex2x(l34[1]);
                                }
                                e.back();
                            }
                        }
                        bound = it.key;
                        stats.tex_binds += 1;
                        w.emit_texture((it.key & 0xffff) as usize, &mut e);
                        let alpha = it.key & (1 << 30) != 0;
                        if alpha != alpha_on {
                            alpha_on = alpha;
                            e.out();
                            if alpha { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
                            if cull != 0 {
                                if alpha { sceGuDisable(GuState::CullFace) } else { sceGuEnable(GuState::CullFace) }
                            }
                            e.back();
                            e.faces(cull == 2 && !alpha);
                        }
                    }
                    if it.vis != cur_vis {
                        cur_vis = it.vis;
                        let c = &w.cells[ci as usize];
                        e.model(m, c.center, c.half);
                    }
                    if it.uv_scale != scale {
                        scale = it.uv_scale;
                        e.uv(scale);
                    }
                    let cell = &w.cells[ci as usize];
                    let base: *const u8 = cell.data.as_ref().unwrap().as_ptr().cast();
                    let idx = base.add((cell.idx_off - cell.vert_off) as usize);
                    let idx = idx.add(it.first as usize * 2).cast();
                    if it.segs != 0 {
                        stats.batches += it.segs.count_ones() - 1;
                        e.groups(w.strip35, idx, it.segs, it.tab, base);
                    } else {
                        e.draw(w.strip35, idx, it.count, base);
                    }
                }
                e.out();
                stats.tris -= e.cut_tris;
            } else {
            for n in 0..self.items.len() {
                let it = &self.items[if sorted { order[n] as usize } else { n }];
                let (layer, ci, ref m) = self.vis[it.vis as usize];
                let w = if layer == 0 { world } else { props.unwrap() };
                stats.batches += 1;
                if it.key != bound {
                    if bound >> 31 != it.key >> 31 && l34[0] != l34[1] {
                        tex2x(l34[(it.key >> 31) as usize]); // s34 light34
                    }
                    bound = it.key;
                    stats.tex_binds += 1;
                    w.bind_texture((it.key & 0xffff) as usize);
                    let alpha = it.key & (1 << 30) != 0;
                    if alpha != alpha_on {
                        alpha_on = alpha;
                        if alpha { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
                        if cull != 0 {
                            if alpha { sceGuDisable(GuState::CullFace) } else { sceGuEnable(GuState::CullFace) } // s16 gfx16
                        }
                    }
                }
                if it.vis != cur_vis {
                    cur_vis = it.vis;
                    sceGuSetMatrix(MatrixMode::Model, m);
                }
                if it.uv_scale != scale {
                    scale = it.uv_scale;
                    sceGuTexScale(scale, scale);
                }
                let cell = &w.cells[ci as usize];
                let base: *const u8 = cell.data.as_ref().unwrap().as_ptr().cast();
                let idx = base.add((cell.idx_off - cell.vert_off) as usize);
                crate::skin35::world_draw(w.strip35, idx.add(it.first as usize * 2).cast(), it.count, base); // s35 look35
            }
            }
            sceGuDisable(GuState::CullFace); // s16 gfx16
            crate::ge36::part(6);
            if SKY_LAST {
                // s35 look35: sky, then water, only where the city left the cleared depth (0): the same picture without
                // filling the whole screen twice under it. Before the actors: their soft edges blend over it.
                tex2x(false);
                sceGuDepthMask(1);
                self.draw_sky27_ex((target - eye).normalize_or_zero(), 60.0, None, true);
                sceGuEnable(GuState::Fog);
                sceGuDepthRange(0, 0);
                self.draw_water(eye, world);
                sceGuDepthRange(65_535, 0);
                Self::city_state();
            }
            crate::box34::mark(3, t_build);
            crate::gfx35::poll(); // s35 look35
            crate::lod36::eye(Some(eye)); // s36 perf36
            crate::ge36::part(7);
            tex2x(false); // s34 light34
            L34_WORLD.store(!L34_OLD && world.l34 && !crate::interior::inside(), core::sync::atomic::Ordering::Relaxed);
            if let Some(p) = player.filter(|_| !body_cut(&planes, game.player, eye)) /* s36 play36 */ {
                actor_shadow(p, player_model, eye); // s31 cs31
                stats.player_tris = draw_skinned(p, player_model); // s18 perf18: breakdown
                stats.tris += stats.player_tris;
            }
            crate::box34::mark(4, t_build);
            crate::ge36::part(8);
            // s7: pedestrians
            if let Some(pd) = peds {
                stats.ped_tris = pd.draw(&planes, eye);
                stats.tris += stats.ped_tris;
            }
            crate::box34::mark(5, t_build);
            crate::ge36::part(9);
            crate::gfx35::poll(); // s35 look35
            // s7: cars (lit like the player)
            if let Some(cs) = cars {
                let sun = SUN.normalize();
                sceGuLight(0, LightType::Directional, LightComponent::DIFFUSE, &ScePspFVector3 { x: sun.x, y: sun.y, z: sun.z });
                // s34 light34: half of the paint has no texture = no 2x mode: the city's sun / shade hues at 1x
                let new = L34_WORLD.load(core::sync::atomic::Ordering::Relaxed);
                sceGuLightColor(0, LightComponent::DIFFUSE, if new { rgb([184, 168, 138]) } else { 0xff73_7373 });
                sceGuAmbient(if new { rgb([126, 132, 142]) } else { 0xff8c_8c8c });
                stats.car_tris = cs.draw(&planes, eye); // s18 perf18: breakdown
                stats.tris += stats.car_tris;
            }
            crate::lod36::eye(None); // s36 perf36
            L34_WORLD.store(false, core::sync::atomic::Ordering::Relaxed); // s34 light34
            sceGuDisable(GuState::AlphaTest);
            sceGuDisable(GuState::Texture2D);

            sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF, self.actors.len() as i32, null(), gpu(&self.actors));
            sceGuDisable(GuState::Fog);

            crate::box34::mark(6, t_build);
            // HUD / menus on top (GE through mode)
            let ui_pak = ui.as_ref().and_then(|u| u.1);
            crate::fxcard::draw(&mut self.fx_cards, eye, target, ui_pak, &self.soft);
            if let Some((d, pak, quads)) = ui {
                d.draw(pak, quads);
            }

            if !crate::gfx35::spilled() {
                crate::watchdog::list_used(sceGuCheckList()); // s15 freeze15: display list use (half of 512 KiB, gfx35.rs)
            }
            sceGuFinish();
            crate::box34::mark(7, t_build);
            let t_ge = sceKernelGetSystemTimeWide();
            stats.build_us = (t_ge - t_build) as u32;
            let shown = self.fb * FB_SIZE;
            crate::watchdog::stage(crate::watchdog::S_GE_WAIT); // s15 freeze15
            if crate::gfx35::OFF {
                sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
                stats.ge_us = (sceKernelGetSystemTimeWide() - t_ge) as u32;
                // show it at the next vblank; the next frame draws into the third buffer
                sceDisplaySetFrameBuf((sceGeEdramGetAddr() as usize + shown) as *const u8, STRIDE as usize, DisplayPixelFormat::Psm5650, DisplaySetBufSync::NextFrame);
                crate::watchdog::shown(); // s15 freeze15
            } else {
                // s35 look35: wait for the frame before (ge_us = that wait), show it, start this one
                stats.ge_us = crate::gfx35::submit(shown as u32);
            }
            crate::watchdog::stage(crate::watchdog::S_DRAW); // s15 freeze15
            self.fb = (self.fb + 1) % 3;
            self.stats = stats;
            shown as u32
        }
    }
}

/// The GE-skinned player (8 bone matrices per batch, GE lighting matching the city's
/// bake) and the weapon in the right hand. Returns the triangles drawn.
pub unsafe fn draw_skinned(p: &Player, player_model: Mat4) -> u32 {
    unsafe { draw_skinned_lit(p, player_model, None) }
}

/// s31 cs31: STILWATER_CS31_OLD build = the old look (one grey light + flat ambient, hard hair edges, no cutscene rig).
pub const CS31_OLD: bool = option_env!("STILWATER_CS31_OLD").is_some();
const MEM32_OLD: bool = crate::highmem::OLD;

/// s31 cs31: the lights of one cutscene actor (cutscene/rig.rs): ambient + up to 3 directional lights, strongest
/// first; 1.0 = the texture as authored, up to 2.0 (GE 2x fragment mode).
pub struct ActorLights {
    pub amb: Vec3,
    pub dir: [Vec3; 3],
    pub col: [Vec3; 3],
    pub n: u8,
    /// close to the camera: 3 lights + sheen; else the 2 strongest
    pub near: bool,
}

/// s31 cs31: the look of a cutscene (cutscene/rig.rs): city colour multiplier, fog, sky multiplier.
#[derive(Clone, Copy)]
pub struct CsMood {
    pub tint: Vec3,
    pub fog: Vec3,
    pub near: f32,
    pub far: f32,
    pub sky: Vec3,
}

/// s31 cs31: contact shadow: a soft dark disc (10 triangles, no texture, no depth write) at `c` (world), radius `r`.
/// Leaves texturing on, blending off, like the actors' state.
pub unsafe fn draw_contact_shadow(c: Vec3, r: f32, dark: f32) {
    const N: usize = 10;
    let o = render_origin();
    let c = c - o;
    let mid = ((dark.clamp(0.0, 1.0) * 255.0) as u32) << 24;
    unsafe {
        sceGuDisable(GuState::Texture2D);
        sceGuDisable(GuState::AlphaTest);
        sceGuEnable(GuState::Blend);
        sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, 0, 0);
        sceGuDepthMask(1);
        sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
        let mem = sceGuGetMemory(((N + 2) * core::mem::size_of::<Vertex>()) as i32) as *mut Vertex;
        mem.write(Vertex::new(c, mid));
        // s32 mem32: unit circle table (was 11 software sin_cos per shadow, ~24 shadows a cutscene frame)
        const RING: [(f32, f32); N + 1] = [(0.0000000, 1.0000000), (0.5877853, 0.8090170), (0.9510565, 0.3090170), (0.9510565, -0.3090170), (0.5877853, -0.8090170), (0.0000000, -1.0000000), (-0.5877853, -0.8090170), (-0.9510565, -0.3090170), (-0.9510565, 0.3090170), (-0.5877853, 0.8090170), (-0.0000000, 1.0000000)];
        for (k, &(s, co)) in RING.iter().enumerate() {
            mem.add(k + 1).write(Vertex::new(c + Vec3::new(s * r, 0.0, co * r), 0));
        }
        sceGuDrawArray(GuPrimitive::TriangleFan, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_3D, (N + 2) as i32, null(), mem as *const c_void);
        sceGuDepthMask(0);
        sceGuDisable(GuState::Blend);
        sceGuEnable(GuState::Texture2D);
    }
}

/// s31 cs31: contact shadow under a posed body (its model matrix stands on the ground), within 22 m of the camera.
pub unsafe fn actor_shadow(p: &Player, model: Mat4, eye: Vec3) {
    let at = model.w_axis.truncate();
    if CS31_OLD || (at - eye).length_squared() > 484.0 {
        return;
    }
    let (f, spread) = p.footprint();
    let w = model.transform_point3(f);
    if f.y > -0.3 && f.y < 0.45 && (w.y - at.y).abs() < 0.5 {
        let k = (1.0 - f.y.max(0.0) / 0.45).clamp(0.2, 1.0);
        unsafe { draw_contact_shadow(Vec3::new(w.x, at.y + 0.025, w.z), (0.32 + spread).clamp(0.4, 0.95), 0.55 * k) };
    }
}

/// s35 look35 (cars floated on flat grey streets): STILWATER_LOOK35_CARS_OLD build = no car shadow, no shine.
pub const CAR35: bool = option_env!("STILWATER_LOOK35_CARS_OLD").is_none();
/// Soft shadow under a car: a rounded rectangle on its wheel plane, dark under the body, fading to nothing outside it.
/// 48 triangles, no texture, no depth write. Leaves lighting off, texturing off, blending off.
pub(crate) unsafe fn car_shadow(model: &Mat4, bmin: Vec3, bmax: Vec3, fade: f32) {
    const N: usize = 16;
    // rounded rectangle, corners cut at 45 degrees (unit half sizes)
    const RIM: [(f32, f32); N] = [(1.0, 0.0), (1.0, 0.45), (0.97, 0.8), (0.82, 0.95), (0.6, 1.0), (0.0, 1.0), (-0.6, 1.0), (-0.82, 0.95), (-0.97, 0.8), (-1.0, 0.45), (-1.0, -0.45), (-0.97, -0.8), (-0.82, -0.95), (-0.6, -1.0), (0.6, -1.0), (0.9, -0.88)];
    let (c, h) = ((bmin + bmax) * 0.5, (bmax - bmin) * 0.5);
    let dark = ((0.62 * fade).clamp(0.0, 1.0) * 255.0) as u32;
    unsafe {
        sceGuDisable(GuState::Lighting);
        sceGuDisable(GuState::Texture2D);
        sceGuDisable(GuState::AlphaTest);
        sceGuEnable(GuState::Blend);
        sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, 0, 0);
        sceGuDepthMask(1);
        sceGuSetMatrix(MatrixMode::Model, &matrix(*model));
        let at = |(x, z): (f32, f32), out: f32, a: u32| Vertex::new(Vec3::new(c.x + x * (h.x * out + (out - 0.8) * 0.6), bmin.y + 0.03, c.z + z * (h.z * out + (out - 0.8) * 0.6)), a << 24);
        // body: a fan; edge: a strip from dark to clear
        let fan = sceGuGetMemory(((N + 2) * core::mem::size_of::<Vertex>()) as i32) as *mut Vertex;
        fan.write(Vertex::new(Vec3::new(c.x, bmin.y + 0.03, c.z), dark << 24));
        for k in 0..=N {
            fan.add(k + 1).write(at(RIM[k % N], 0.8, dark));
        }
        sceGuDrawArray(GuPrimitive::TriangleFan, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_3D, (N + 2) as i32, null(), fan as *const c_void);
        let edge = sceGuGetMemory(((2 * N + 2) * core::mem::size_of::<Vertex>()) as i32) as *mut Vertex;
        for k in 0..=N {
            edge.add(2 * k).write(at(RIM[k % N], 0.8, dark));
            edge.add(2 * k + 1).write(at(RIM[k % N], 1.1, 0));
        }
        sceGuDrawArray(GuPrimitive::TriangleStrip, VertexType::empty(), (2 * N + 2) as i32, null(), edge as *const c_void);
        sceGuDepthMask(0);
        sceGuDisable(GuState::Blend);
    }
}

/// Colour 0..1 -> GE 8888 (opaque).
fn col8(c: Vec3) -> u32 {
    let q = |v: f32| (v * 255.0).clamp(0.0, 255.0) as u8;
    rgb([q(c.x), q(c.y), q(c.z)])
}

pub unsafe fn draw_skinned_lit(p: &Player, player_model: Mat4, rig: Option<&ActorLights>) -> u32 {
    let world34 = rig.is_none() && L34_WORLD.load(core::sync::atomic::Ordering::Relaxed); // s34 light34
    // s36 perf36: in the open world the lightest index list that still looks the same from here
    let lod = if rig.is_none() { p.lod.as_ref().and_then(|l| Some((l, l.pick(player_model.w_axis.truncate())?))) } else { None };
    let mut tris = p.draws.iter().zip(&p.hidden).enumerate().filter(|(_, (_, h))| !**h).map(|(k, (d, _))| lod.map_or(d.idx_count / 3, |(l, n)| l.draw(n, k).2)).sum::<u32>();
    unsafe {
                // GE skinning (8 bone matrices per batch) + GE lighting matching the city's bake
                sceGuSetMatrix(MatrixMode::Model, &model_matrix(player_model)); // s29 cs29
                sceGuTexScale(1.0, 1.0);
                sceGuEnable(GuState::Lighting);
                sceGuEnable(GuState::Light0);
                let sun = SUN.normalize();
                let v3 = |d: Vec3| ScePspFVector3 { x: d.x, y: d.y, z: d.z };
                if let Some(r) = rig {
                    // s31 cs31: 2x fragment mode (light 0..2), the strongest light with a soft sheen added after
                    // the texture (separate specular) so black shirts and dark skin show their shape
                    let sheen = r.near && r.n > 0;
                    let lights = [GuState::Light0, GuState::Light1, GuState::Light2];
                    let n = (r.n as usize).min(if r.near { 3 } else { 2 });
                    let mut amb = r.amb;
                    for k in 0..3 {
                        if k < n {
                            let c = || if k == 0 && sheen { LightComponent::DIFFUSE | LightComponent::SPECULAR } else { LightComponent::DIFFUSE };
                            sceGuEnable(lights[k]);
                            sceGuLight(k as i32, LightType::Directional, c(), &v3(r.dir[k]));
                            sceGuLightColor(k as i32, c(), col8(r.col[k] * 0.5));
                        } else {
                            sceGuDisable(lights[k]);
                            amb += r.col[k] * 0.3;
                        }
                    }
                    if n == 0 {
                        sceGuDisable(GuState::Light0);
                    }
                    if sheen {
                        sceGuLightMode(LightMode::SeparateSpecularColor);
                        sceGuSpecular(9.0);
                    }
                    sceGuAmbient(col8(amb * 0.5));
                    sceGuEnable(GuState::Fragment2X);
                } else {
                    sceGuLight(0, LightType::Directional, LightComponent::DIFFUSE, &v3(sun));
                    if world34 {
                        // s34 light34: the city's sun and shade (one light as before, 2x mode)
                        sceGuLightColor(0, LightComponent::DIFFUSE, col8(L34_SUN * 0.5));
                        sceGuAmbient(col8(L34_AMB * 0.5));
                        sceGuEnable(GuState::Fragment2X);
                    } else {
                    // s31 cs31: warm sun + cooler, lower ambient (same cost: 1 light); was grey 0x73 / 0x8c = flat
                    sceGuLightColor(0, LightComponent::DIFFUSE, if CS31_OLD { 0xff73_7373 } else { rgb([158, 146, 124]) });
                    sceGuAmbient(if CS31_OLD { 0xff8c_8c8c } else { rgb([112, 116, 128]) });
                    }
                }
                sceGuColor(0xffff_ffff);
                if rig.is_some_and(|r| r.near) {
                    sceGuMaterial(LightComponent::SPECULAR, 0xff30_3030);
                }
                // s31 cs31: opaque + cut-out batches first, soft-edged hair last (blended over the skin below it)
                let soft_any = p.draws.iter().any(|d| d.soft);
                let mut slots = [255u8; 8]; // s35 look35: the bone in each GE slot
                for pass in 0..1 + soft_any as usize {
                if pass == 1 {
                    sceGuEnable(GuState::Blend);
                    sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, 0, 0);
                    sceGuAlphaFunc(AlphaFunc::Greater, 0x30, 0xff);
                }
                // s32 mem32: bind / alpha test only on a change (the bone-palette batches of one body share a texture:
                // j32005 vs j32006 the s31 actors cost +30 % list time, mostly re-binding 5-level textures per batch)
                let (mut last_tex, mut last_alpha) = (u16::MAX, None);
                for (k, (d, _)) in p.draws.iter().zip(&p.hidden).enumerate().filter(|(_, (d, h))| !**h && d.soft == (pass == 1)) {
                    let light = lod.map(|(l, n)| (l.draw(n, k), l.indices()));
                    if light.is_some_and(|((_, _, t), _)| t == 0) {
                        continue;
                    }
                    if d.tex != last_tex || MEM32_OLD {
                        last_tex = d.tex;
                        bind(&p.textures[d.tex as usize], |o| p.ptr(o));
                    }
                    if last_alpha != Some(d.alpha) || MEM32_OLD {
                        last_alpha = Some(d.alpha);
                        if d.alpha {
                            sceGuEnable(GuState::AlphaTest);
                        } else {
                            sceGuDisable(GuState::AlphaTest);
                        }
                    }
                    // s35 look35: only the slots in use, and only when the bone in one changes
                    for (k, b) in d.bones.iter().enumerate() {
                        if slots[k] != *b && *b != 255 {
                            slots[k] = *b;
                            sceGuBoneMatrix(k as u32, &p.palette[*b as usize]);
                        }
                    }
                    let (strips, count, idx) = match &light {
                        Some(((first, s, t), i)) => (s, t * 3, i.add(*first as usize)),
                        None => (&d.strips, d.idx_count, p.ptr((p.idx_off + d.idx_first as usize * 2) as u32).cast()),
                    };
                    crate::skin35::draw(
                        strips,
                        VertexType::WEIGHT_8BIT
                            | crate::skin35::weight_type(d.weights)
                            | VertexType::TEXTURE_32BITF
                            | VertexType::NORMAL_8BIT
                            | VertexType::VERTEX_32BITF
                            | VertexType::INDEX_16BIT
                            | VertexType::TRANSFORM_3D,
                        count,
                        idx,
                        p.ptr((p.verts_off + d.vert_first as usize * 32) as u32).cast(),
                    );
                }
                if pass == 1 {
                    sceGuDisable(GuState::Blend);
                    sceGuAlphaFunc(AlphaFunc::Greater, 0x80, 0xff);
                }
                }
                tris += crate::cloth::draw(p); // s17 cloth17: worn clothing pieces (same palette)
                // the equipped weapon, rigid, in the right hand
                if let (Some(w), Some(h)) = (p.equipped.and_then(|i| p.weapons.get(i)), p.hand()) {
                    sceGuSetMatrix(MatrixMode::Model, &model_matrix(player_model * h)); // s29 cs29
                    if (w.tex as usize) < p.textures.len() {
                        bind(&p.textures[w.tex as usize], |o| p.ptr(o));
                        sceGuEnable(GuState::Texture2D);
                    }
                    // weapon textures keep spec masks in alpha: no cut-out (else the gun vanishes)
                    sceGuDisable(GuState::AlphaTest);
                    sceGuDrawArray(
                        GuPrimitive::Triangles,
                        VertexType::TEXTURE_32BITF | VertexType::NORMAL_8BIT | VertexType::VERTEX_32BITF | VertexType::INDEX_16BIT | VertexType::TRANSFORM_3D,
                        w.idx_count as i32,
                        p.ptr(w.idx_off).cast(),
                        p.ptr(w.vert_off).cast(),
                    );
                    tris += w.idx_count / 3;
                }
                sceGuDisable(GuState::Light0);
                sceGuDisable(GuState::Lighting);
                if rig.is_some() {
                    sceGuDisable(GuState::Light1);
                    sceGuDisable(GuState::Light2);
                    sceGuLightMode(LightMode::SingleColor);
                }
                if rig.is_some() || world34 {
                    sceGuDisable(GuState::Fragment2X);
                }
                }
    tris
}

fn frustum(m: Mat4) -> [Vec4; 5] {
    let r = |i| m.row(i);
    [r(3) + r(0), r(3) - r(0), r(3) + r(1), r(3) - r(1), r(3) + r(2)].map(|p| p / p.truncate().length())
}

/// s18 perf18: STILWATER_QA_QUADS_OFF build = whole city records (A/B).
const QUADS_OFF: bool = option_env!("STILWATER_QA_QUADS_OFF").is_some();

fn visible(planes: &[Vec4; 5], c: Vec3, r: f32) -> bool {
    planes.iter().all(|p| p.truncate().dot(c) + p.w > -r)
}

fn draw_player(mesh: &mut Vec<Vertex>, game: &Game) {
    let sway = (game.time * 8.0).sin() * (game.moving / 3.0).min(1.0) * 0.29;
    models::person(mesh, game.player, game.facing, sway, [70, 52, 108]);
}

impl Renderer {
    /// Save the frame buffer at VRAM offset `offset` (16-bit 5650) as a 24-bit BMP.
    /// Copied to RAM with a GE block transfer first (emulators keep frame buffers
    /// on the host GPU and only write them back for a transfer like this).
    pub unsafe fn capture(&mut self, path: &core::ffi::CStr, offset: u32) {
        unsafe {
            crate::gfx35::fence(); // s35 look35
            // s31 cs31: in strips of 34 rows (34 KiB instead of 272 KiB: the cutscene shots were skipped at < 300 KiB
            // largest block); s24 oom24: skip it (log) when the heap has no such block
            const ROWS: i32 = 34;
            if (psp::sys::sceKernelMaxFreeMemSize() as usize) < STRIDE as usize * ROWS as usize * 2 + 32 * 1024 {
                crate::frontend::log(&alloc::format!("capture {:?} skipped: largest free block {} KiB", path, psp::sys::sceKernelMaxFreeMemSize() / 1024));
                return;
            }
            let mut buf = crate::world::blocks(STRIDE as usize * ROWS as usize * 2);
            let fd = sceIoOpen(path.as_ptr().cast(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::TRUNC, 0o666);
            if fd.0 < 0 {
                return;
            }
            let mut header = [0u8; 54];
            header[..2].copy_from_slice(b"BM");
            for (at, val) in [(2, 54 + WIDTH * HEIGHT * 3), (10, 54), (14, 40), (18, WIDTH), (22, -HEIGHT)] {
                header[at..at + 4].copy_from_slice(&val.to_le_bytes());
            }
            header[26] = 1;
            header[28] = 24;
            sceIoWrite(fd, header.as_ptr().cast(), header.len());
            let mut row = [0u8; WIDTH as usize * 3];
            for strip in 0..HEIGHT / ROWS {
                sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
                sceGuCopyImage(
                    DisplayPixelFormat::Psm5650,
                    0,
                    strip * ROWS,
                    WIDTH,
                    ROWS,
                    STRIDE,
                    (sceGeEdramGetAddr() as usize + offset as usize) as *mut c_void,
                    0,
                    0,
                    STRIDE,
                    buf.as_mut_ptr().cast(),
                );
                sceGuTexSync();
                sceGuFinish();
                sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
                sceKernelDcacheInvalidateRange(buf.as_ptr().cast(), (buf.len() * 16) as u32);
                let px = crate::world::bytes(&buf);
                for y in 0..ROWS as usize {
                    for x in 0..WIDTH as usize {
                        let at = (y * STRIDE as usize + x) * 2;
                        let p = u16::from_le_bytes([px[at], px[at + 1]]);
                        let (r, g, b) = ((p & 31) as u8, ((p >> 5) & 63) as u8, (p >> 11) as u8);
                        row[x * 3..x * 3 + 3].copy_from_slice(&[b << 3 | b >> 2, g << 2 | g >> 4, r << 3 | r >> 2]);
                    }
                    sceIoWrite(fd, row.as_ptr().cast(), row.len());
                }
            }
            sceIoClose(fd);
        }
    }
}

// s11 cine11: real-time cutscenes (src/cutscene/rt.rs). A second entry point next to `draw`:
// the city / props / church with a free camera (eye, forward, up, vertical fov), no game player,
// then `actors` draws the cutscene characters inside the open list and `overlay` the 2D layer.
impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub fn draw_cs(
        &mut self,
        eye: Vec3,
        fwd: Vec3,
        up: Vec3,
        fov_deg: f32,
        world: &World,
        props: Option<&World>,
        mood: Option<&CsMood>, // s31 cs31 (None = the old look)
        bar: i32, // s31 cs31: letterbox bar height: nothing is drawn / culled behind it (0 = old)
        actors: &mut dyn FnMut(&[Vec4; 5], Vec3) -> (u32, u32),
        overlay: &mut dyn FnMut(),
    ) -> u32 {
        crate::perf16::mark_other(); // s35 look35
        crate::gfx35::fence(); // s35 look35
        ON_FOOT.store(false, core::sync::atomic::Ordering::Relaxed); // s35 look35
        let far_m = (VIEW_FAR.load(core::sync::atomic::Ordering::Relaxed) as f32).min(FAR);
        let far_m = mood.map_or(far_m, |m| far_m.min(m.far + 6.0)); // s31 cs31: all fog beyond = not drawn
        // GE: the near plane stays at 0.5 m (16-bit depth); cutscene close-ups are > 0.5 m away
        let projection = Mat4::perspective_rh_gl(fov_deg.clamp(5.0, 120.0).to_radians(), WIDTH as f32 / HEIGHT as f32, 0.5, far_m);
        let up = if up.length_squared() > 1e-4 { up } else { Vec3::Y };
        let view = Mat4::look_at_rh(eye, eye + fwd, up);
        // s31 cs31: the frustum of the picture between the letterbox bars
        let pcull = if bar > 0 { Mat4::from_scale(Vec3::new(1.0, HEIGHT as f32 / (HEIGHT - 2 * bar) as f32, 1.0)) * projection } else { projection };
        let planes = frustum(pcull * view); // culling stays in world space
        // s29 cs29: camera-relative drawing (see CS29_OLD): the GE gets a view at the origin
        let origin = if CS29_OLD { Vec3::ZERO } else { eye };
        set_origin(origin);
        let view = Mat4::look_at_rh(eye - origin, eye - origin + fwd, up);
        let gb_vp = projection * view; // s29 cs29: guard band test (origin-relative points)
        let gb_on = GB31 && mood.is_some(); // s31 cs31
        let (mut gb_badn, mut gb_out, mut gb_us, mut gb_tested) = (0u32, 0u32, 0u64, 0u32);
        let mut gb_bad = core::mem::take(&mut self.gb_bad);
        let mut gb_cells = core::mem::take(&mut self.gb_cells);
        gb_bad.clear();
        if gb_on && gb_bad.capacity() == 0 {
            gb_bad = crate::highmem::HighVec::with_capacity(512).unwrap_or_default(); // s32 mem32
        }
        if gb_on && gb_cells.capacity() < GB_CELLS {
            gb_cells.reserve_exact(GB_CELLS); // s32 mem32: once, not per new cell
        }
        let mut stats = Stats::default();
        self.water.clear();
        let (cx, cz) = ((eye.x / 32.0).floor() * 32.0, (eye.z / 32.0).floor() * 32.0);
        for i in -6..6 {
            for j in -6..6 {
                let (x, z) = (cx + i as f32 * 32.0, cz + j as f32 * 32.0);
                let y = world.water_y;
                let o = origin; // s29 cs29: water vertices relative to the origin too
                // s31 cs31: only the tiles in view and in range, like in game (was all 144 quads every frame)
                let c = Vec3::new(x + 16.0, y, z + 16.0);
                if !CS31_OLD && ((c - eye).length() - 23.0 > far_m || !visible(&planes, c, 23.0)) {
                    continue;
                }
                quad(&mut self.water, [Vec3::new(x, y, z) - o, Vec3::new(x + 32.0, y, z) - o, Vec3::new(x + 32.0, y, z + 32.0) - o, Vec3::new(x, y, z + 32.0) - o], rgb(WATER));
            }
        }
        let t_build = unsafe { sceKernelGetSystemTimeWide() };
        unsafe {
            sceGuStart(GuContextType::Direct, self.list.0.as_mut_ptr().cast());
            sceGuDrawBufferList(DisplayPixelFormat::Psm5650, (self.fb * FB_SIZE) as *mut c_void, STRIDE);
            if bar > 0 {
                sceGuScissor(0, bar, WIDTH, HEIGHT - bar); // s31 cs31 (x1, y1 exclusive)
            }
            sky_select(false); // s34 light34: cutscenes keep their sky
            if let (Some(m), true) = (mood, SKY27) {
                // s31 cs31: panorama x the mood's colour instead of colour clear + gradient (one fill less)
                sceGuClear(ClearBuffer::DEPTH_BUFFER_BIT);
                self.draw_sky27_ex(fwd, fov_deg.clamp(5.0, 120.0), Some(col8(m.sky)), false);
            } else {
                sceGuClear(ClearBuffer::COLOR_BUFFER_BIT | ClearBuffer::DEPTH_BUFFER_BIT);
                self.draw_sky();
            }
            sceGuEnable(GuState::DepthTest);
            sceGuEnable(GuState::Fog);
            match mood {
                Some(m) => {
                    sceGuFog(m.near, m.far.min(far_m), col8(m.fog));
                    // the baked vertex colours x `tint`: GE lighting without lights = ambient x ambient material
                    // (taken from the vertex colour); no extra pass, no extra fill
                    sceGuEnable(GuState::Lighting);
                    sceGuColorMaterial(LightComponent::AMBIENT);
                    sceGuAmbient(col8(m.tint));
                }
                None => sceGuFog(FOG_NEAR * far_m / FAR, far_m - 10.0, rgb(HAZE)),
            }
            // s34 light34: relit paks: the GE lighting (ambient + emissive x vertex colour) gives the old light back
            let l34 = [world.l34, props.is_some_and(|p| p.l34)];
            let cs_tint = mood.map_or(Vec3::ONE, |m| m.tint);
            // the church hall: tss_main_story_intro
            let room = eye.x > 745.0 && eye.x < 773.0 && eye.z > 60.0 && eye.z < 88.0 && crate::church::active();
            let cs_lit = mood.is_some() || l34[0];
            if cs_lit && mood.is_none() {
                sceGuEnable(GuState::Lighting);
                sceGuColorMaterial(LightComponent::AMBIENT);
            }
            sceGuSetMatrix(MatrixMode::Projection, &matrix(projection));
            sceGuSetMatrix(MatrixMode::View, &matrix(view));
            sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
            sceGuDepthMask(1);
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::COLOR_8888 | VertexType::VERTEX_32BITF, self.water.len() as i32, null(), gpu(&self.water));
            sceGuDepthMask(0);
            sceGuEnable(GuState::Texture2D);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
            sceGuTexWrap(GuTexWrapMode::Repeat, GuTexWrapMode::Repeat);
            sceGuTexFilter(TextureFilter::LinearMipmapNearest, TextureFilter::Linear);
            sceGuTexLevelMode(TextureLevelMode::Auto, 0.0);
            sceGuTexOffset(0.0, 0.0);
            sceGuClutMode(ClutPixelFormat::Psm8888, 0, 0xff, 0);
            sceGuAlphaFunc(AlphaFunc::Greater, 0x80, 0xff);
            if cs_lit {
                sceGuEnable(GuState::Lighting); // (the water above is untextured: old vertex colour x tint)
            }
            self.vis.clear();
            self.items.clear();
            let layers = [Some(world), props];
            let church_on = crate::church::active();
            let int_on = crate::interior::active(); // s12 int12
            for (layer, w) in layers.iter().enumerate() {
                let Some(w) = w else { continue };
                for &ci in &w.loaded {
                    let cell = &w.cells[ci as usize];
                    let Some(_) = &cell.data else { continue };
                    let d = { let v = cell.center - eye; v.dot(v).sqrt() } - cell.radius; // s18 perf18: hardware sqrt
                    let far = if cell.group != 0 { far_m } else { far_m.min(if layer == 1 && crate::world::coll_far(cell.far) { crate::world::coll_dist(cell.far) /* s22 liq22 */ } else { cell.far * if layer == 1 { prop_far_scale() /* s21 gfx21 G1 */ } else { 1.0 } }) }; // s20 fence20: collider records unscaled
                    if cell.hide || d > far || !visible(&planes, cell.center, cell.radius) || self.vis.len() >= u16::MAX as usize {
                        continue;
                    }
                    if church_on && crate::church::hides(layer, cell.far) {
                        continue;
                    }
                    if int_on && crate::interior::hides(layer, cell.far, cell.center) {
                        continue; // s12 int12
                    }
                    // s22 liq22: beyond the old collider distance only the far forms (gfx21 LOD records) are drawn
                    let xfar = layer == 1 && crate::world::coll_xfar(cell.far, d);
                    if xfar && w.lod_table(cell).is_none() {
                        continue;
                    }
                    stats.cells += 1;
                    let model = Mat4::from_translation(cell.center) * Mat4::from_scale(cell.half / 32767.0 * 32768.0);
                    let vis = self.vis.len() as u16;
                    self.vis.push((layer as u8, ci, model_matrix(model))); // s29 cs29: relative to the render origin
                    let lod = if layer == 1 { w.lod_table(cell) } else { None }; // s21 gfx21: collider near/far LOD
                    let lmask = if lod.is_some() { crate::world::lod_mask(cell, eye) | if xfar { crate::world::LOD_NO_ALWAYS } else { 0 } } else { 0 }; // s22 liq22
                    let boxes = crate::box34::of(w, cell, layer, &planes); // s34 wall34
                    let quads = if layer == 0 && w.strip35 && !crate::ge36::old() { w.quads(cell, |c, r| visible(&planes, c, r)) } else { None }; // s36 perf36
                    for (k, b) in w.batches(cell.first_batch, cell.batch_count).enumerate() {
                        let key = ((layer as u32) << 31) | ((b.alpha as u32) << 30) | b.tex as u32;
                        if boxes.as_ref().is_some_and(|x| !x.any(k)) {
                            continue; // s34 wall34
                        }
                        if w.strip35 && (lod.is_some() || layer == 0) {
                            // s35 look35: one item per group of strips
                            let items = &mut self.items;
                            let mut put = |first: u32, count: u32| items.push(Item { key, vis, uv_scale: b.uv_scale, first, count, segs: 0, tab: null() });
                            if let Some(t) = lod {
                                crate::world::lod_groups(t, k, b.first_index, lmask, put);
                            } else if let Some((mask, _, counts)) = quads {
                                // s36 perf36: only the quadrants (and batch boxes) in view, as in the game
                                let mut first = b.first_index;
                                for q in 0..4 {
                                    let n = *counts.add(k * 4 + q);
                                    if n != 0 && mask & (1 << q) != 0 && boxes.as_ref().is_none_or(|x| x.vis(k, q)) {
                                        put(first, n);
                                    }
                                    first += n;
                                }
                            } else {
                                w.quad_groups(cell, k, &b, &mut put);
                            }
                            continue;
                        }
                        if let Some(t) = lod {
                            let items = &mut self.items;
                            crate::world::lod_runs(t, k, b.first_index, lmask, |first, count| items.push(Item { key, vis, uv_scale: b.uv_scale, first, count, segs: 0, tab: null() }));
                            continue;
                        }
                        self.items.push(Item { key, vis, uv_scale: b.uv_scale, first: b.first_index, count: b.index_count, segs: 0, tab: null() });
                    }
                }
            }
            {
                // s31 bld31: full-detail walls near the eye (walls.pak)
                if cs_lit {
                    cs_light(crate::walls::L34.load(core::sync::atomic::Ordering::Relaxed), cs_tint, room); // s34 light34
                }
                let cs = crate::walls::draw(world, &planes, eye, fov_deg);
                stats.tris += cs.tris;
                stats.wall_tris = cs.tris;
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            if church_on {
                if cs_lit {
                    cs_light(crate::church::l34(), cs_tint, room); // s34 light34
                }
                let cs = crate::church::draw(&planes, eye, far_m);
                stats.tris += cs.tris;
                stats.church_tris = cs.tris; // s18 perf18
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            if int_on {
                // s12 int12: store interior (leaves alpha test off, texture scale 1)
                if cs_lit {
                    cs_light(crate::interior::l34(), cs_tint, room); // s34 light34
                }
                let cs = crate::interior::draw(&planes, eye, far_m);
                stats.tris += cs.tris;
                stats.batches += cs.draws;
                stats.tex_binds += cs.binds;
            }
            // s31 cs31: guard band v3: which long triangles near the camera would the GE drop?
            if gb_on {
                let t0 = sceKernelGetSystemTimeWide();
                self.gb_tick = self.gb_tick.wrapping_add(1);
                for (vi, &(layer, ci, _)) in self.vis.iter().enumerate() {
                    if layer != 0 {
                        continue;
                    }
                    let cell = &world.cells[ci as usize];
                    // wholly more than 12 m in front: nothing in it reaches 8 half-widths beside the picture
                    if (cell.center - eye).dot(fwd) - cell.radius > 12.0 || gb_cell_safe(&gb_vp, cell.center - origin, cell.half) {
                        continue;
                    }
                    let base: *const u8 = cell.data.as_ref().unwrap().as_ptr().cast();
                    let idx = base.add((cell.idx_off - cell.vert_off) as usize).cast::<u16>();
                    let scale = cell.half / 32767.0;
                    let key = (ci, base as usize);
                    let gi = match gb_cells.iter().position(|g| g.key == key) {
                        Some(g) => g,
                        None => {
                            let tris = if gb_cells.len() >= GB_CELLS {
                                // reuse the oldest list (never one of this or the last frame: no thrashing)
                                let o = (0..gb_cells.len()).min_by_key(|&g| gb_cells[g].used).unwrap_or(0);
                                if self.gb_tick.wrapping_sub(gb_cells[o].used) < 2 {
                                    continue;
                                }
                                let g = gb_cells.swap_remove(o);
                                (g.tris, g.chunks)
                            } else if (sceKernelTotalFreeMemSize() as usize) < GB_RESERVE + GB_TRIS * core::mem::size_of::<GbTri>() + 1024 {
                                continue; // s32 mem32: keep the cutscene reserve (j32010 tss_main_story_intro 423 KiB): old look for this cell
                            } else {
                                match (crate::highmem::HighVec::with_capacity(GB_TRIS), crate::highmem::HighVec::with_capacity(GB_TRIS.div_ceil(GB_CHUNK))) {
                                    (Some(v), Some(c)) => (v, c),
                                    _ => continue, // s32 mem32: no RAM: this cell goes unlisted (old look)
                                }
                            };
                            let (mut tris, mut chunks) = tris;
                            chunks.clear();
                            tris.clear();
                            let pv = |i: u16| {
                                let p = base.add(i as usize * 12);
                                let r = |o: usize| core::ptr::read_unaligned(p.add(o).cast::<i16>()) as f32;
                                Vec3::new(r(6), r(8), r(10)) * scale + cell.center
                            };
                            // s35 look35: `pos` = the group's first index + the triangle's number in it (strips: skin35.rs)
                            for (k, b) in world.batches(cell.first_batch, cell.batch_count).enumerate() {
                                world.quad_groups(cell, k, &b, &mut |first, count| crate::skin35::world_tris(world.strip35, idx.add(first as usize), count, |no, ix| {
                                    let t = first + no;
                                    let (p, q, r) = (pv(ix[0]), pv(ix[1]), pv(ix[2]));
                                    let m = (q - p).length_squared().max((r - q).length_squared()).max((p - r).length_squared());
                                    if m > GB_EDGE * GB_EDGE {
                                        let c = (p.min(q).min(r) + p.max(q).max(r)) * 0.5;
                                        let r2 = (p - c).length_squared().max((q - c).length_squared()).max((r - c).length_squared());
                                        if tris.len() >= GB_TRIS {
                                            return;
                                        }
                                        let u = (c - cell.center) / scale.max(Vec3::splat(1e-9));
                                        tris.push(GbTri { pos: t, c: [u.x as i16, u.y as i16, u.z as i16], v: ix, r: (r2.sqrt() * 100.0 + 3.0).min(65000.0) as u16 });
                                    }
                                }));
                            }
                            // s32 mem32: chunk spheres (centre = middle of the box round the triangle centres)
                            for part in tris.chunks(GB_CHUNK) {
                                let ctr = |g: &GbTri| Vec3::new(g.c[0] as f32, g.c[1] as f32, g.c[2] as f32) * scale + cell.center;
                                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                                for g in part {
                                    lo = lo.min(ctr(g));
                                    hi = hi.max(ctr(g));
                                }
                                let c = (lo + hi) * 0.5;
                                let r = part.iter().map(|g| (ctr(g) - c).length() + g.r as f32 * 0.01).fold(0.0f32, f32::max) + 0.01;
                                chunks.push([c.x, c.y, c.z, r]);
                            }
                            gb_cells.push(GbCell { key, used: self.gb_tick, tris, chunks });
                            gb_cells.len() - 1
                        }
                    };
                    gb_cells[gi].used = self.gb_tick;
                    let gcell = &gb_cells[gi];
                    for (ch, part) in gcell.chunks.iter().zip(gcell.tris.chunks(GB_CHUNK)) {
                    let (cc, cr) = (Vec3::new(ch[0], ch[1], ch[2]), ch[3]);
                    let cz = (cc - eye).dot(fwd);
                    if cz < -cr || cz > 1.7 * cr + 0.5 || !visible(&planes, cc, cr) {
                        continue;
                    }
                    for g in part {
                        let (gc, gr) = (Vec3::new(g.c[0] as f32, g.c[1] as f32, g.c[2] as f32) * scale + cell.center, g.r as f32 * 0.01);
                        let z = (gc - eye).dot(fwd);
                        // behind, or so far ahead that even its far end stays inside the band
                        if z < -gr || z > 1.7 * gr + 0.5 || !visible(&planes, gc, gr) {
                            continue;
                        }
                        gb_tested += 1;
                        let v = |k: usize| gb_vert(&gb_vp, base, g.v[k], cell.center - origin, scale, 0.0).c;
                        let tri = [v(0), v(1), v(2)];
                        // (never on screen: the GE may drop it, no need to split the draw for it)
                        if gb_tri_bad(tri) && !gb_tri_off(tri) && gb_bad.len() < 512 {
                            gb_bad.push((vi as u16, g.pos));
                        }
                    }
                    }
                }
                gb_bad.sort_unstable();
                gb_badn = gb_bad.len() as u32;
                gb_us += (sceKernelGetSystemTimeWide() - t0) as u64;
            }
            self.items.sort_unstable_by_key(|i| (i.key, i.vis));
            let (mut bound, mut cur_vis, mut scale, mut alpha_on) = (u32::MAX, u16::MAX, -1.0f32, false);
            if cs_lit {
                cs_light(l34[0], cs_tint, room); // s34 light34
            }
            // s29 cs29: back faces culled like in game (s16 gfx16; desktop tag118: tss_intro shot 3 puts the camera
            // INSIDE the alley wall and retail looks out through its culled back faces). Alpha cut-outs two-sided.
            let cull = if CS29_OLD { 0 } else { CULL.load(core::sync::atomic::Ordering::Relaxed) };
            if cull != 0 {
                sceGuFrontFace(if cull == 1 { FrontFaceDirection::Clockwise } else { FrontFaceDirection::CounterClockwise });
                sceGuEnable(GuState::CullFace);
            }
            // s36 perf36: words without repeats, pieces out of view left out (ge36.rs); None = the s35 loop
            let mut em = (!crate::ge36::old()).then(|| crate::ge36::Emit::new(eye, &planes, cull == 2));
            for it in &self.items {
                let (layer, ci, ref m) = self.vis[it.vis as usize];
                let w = if layer == 0 { world } else { props.unwrap() };
                stats.batches += 1;
                stats.tris += it.count / 3; // s36 perf36: what is drawn (was: all triangles of the record)
                if let Some(e) = em.as_mut() {
                    if it.key != bound {
                        let alpha = it.key & (1 << 30) != 0;
                        let light = bound >> 31 != it.key >> 31 && l34[0] != l34[1] && cs_lit;
                        if light || alpha != alpha_on {
                            e.out();
                            if light {
                                cs_light(l34[(it.key >> 31) as usize], cs_tint, room);
                            }
                            if alpha != alpha_on {
                                alpha_on = alpha;
                                if alpha { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
                                if cull != 0 {
                                    if alpha { sceGuDisable(GuState::CullFace) } else { sceGuEnable(GuState::CullFace) }
                                }
                                e.faces(cull == 2 && !alpha);
                            }
                            e.back();
                        }
                        bound = it.key;
                        stats.tex_binds += 1;
                        w.emit_texture((it.key & 0xffff) as usize, e);
                    }
                    if it.vis != cur_vis {
                        cur_vis = it.vis;
                        let c = &w.cells[ci as usize];
                        e.model(m, c.center, c.half);
                    }
                    if it.uv_scale != scale {
                        scale = it.uv_scale;
                        e.uv(scale);
                    }
                } else {
                if it.key != bound {
                    if bound >> 31 != it.key >> 31 && l34[0] != l34[1] {
                        if cs_lit { cs_light(l34[(it.key >> 31) as usize], cs_tint, room) } // s34 light34
                    }
                    bound = it.key;
                    stats.tex_binds += 1;
                    w.bind_texture((it.key & 0xffff) as usize);
                    let alpha = it.key & (1 << 30) != 0;
                    if alpha != alpha_on {
                        alpha_on = alpha;
                        if alpha { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
                        if cull != 0 {
                            if alpha { sceGuDisable(GuState::CullFace) } else { sceGuEnable(GuState::CullFace) } // s29 cs29
                        }
                    }
                }
                if it.vis != cur_vis {
                    cur_vis = it.vis;
                    sceGuSetMatrix(MatrixMode::Model, m);
                }
                if it.uv_scale != scale {
                    scale = it.uv_scale;
                    sceGuTexScale(scale, scale);
                }
                }
                let cell = &w.cells[ci as usize];
                let base: *const u8 = cell.data.as_ref().unwrap().as_ptr().cast();
                let idx = base.add((cell.idx_off - cell.vert_off) as usize);
                // s31 cs31: guard band v3: draw round this item's dropped triangles, those clipped on the CPU
                let (k0, k1) = (it.first, it.first + it.count);
                let b0 = if gb_bad.is_empty() { 0 } else { gb_bad.partition_point(|&b| b < (it.vis, k0)) };
                if gb_bad.get(b0).is_some_and(|&b| b.0 == it.vis && b.1 < k1) {
                    let gb_t0 = sceKernelGetSystemTimeWide();
                    if let Some(e) = em.as_mut() {
                        e.out(); // s36 perf36
                    }
                    // s35 look35: the group's other triangles as a list of their own (it may be strips), the bad ones clipped
                    let mine = gb_bad[b0..].iter().take_while(|&&(v, p)| v == it.vis && p < k1);
                    let ix = idx.cast::<u16>().add(k0 as usize);
                    let list = sceGuGetMemory(it.count as i32 * 2) as *mut u16;
                    let mut n = 0usize;
                    let mut bad: [[u16; 3]; 64] = [[0; 3]; 64];
                    let mut bn = 0usize;
                    let mut left = mine.clone().peekable();
                    crate::skin35::world_tris(w.strip35, ix, it.count, |no, t| {
                        if left.peek().is_some_and(|b| b.1 == k0 + no) {
                            left.next();
                            if bn < 64 {
                                bad[bn] = t;
                                bn += 1;
                                return;
                            }
                        }
                        for (k, v) in t.iter().enumerate() {
                            list.add(n + k).write(*v);
                        }
                        n += 3;
                    });
                    if n > 0 {
                        crate::skin35::world_draw(false, list, n as u32, base);
                    }
                    sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
                    sceGuTexScale(1.0, 1.0);
                    for t in &bad[..bn] {
                        let g = |k: usize| gb_vert(&gb_vp, base, t[k], cell.center - origin, cell.half / 32767.0, it.uv_scale / 32768.0);
                        let tri = [g(0), g(1), g(2)];
                        if !gb_tri_off([tri[0].c, tri[1].c, tri[2].c]) {
                            gb_out += gb_draw_clipped(tri);
                        }
                    }
                    sceGuSetMatrix(MatrixMode::Model, m);
                    sceGuTexScale(scale, scale);
                    gb_us += (sceKernelGetSystemTimeWide() - gb_t0) as u64;
                    if let Some(e) = em.as_mut() {
                        e.back_drawn(); // s36 perf36
                    }
                    continue;
                }
                if let Some(e) = em.as_mut() {
                    e.draw(w.strip35, idx.add(it.first as usize * 2).cast(), it.count, base); // s36 perf36
                    continue;
                }
                crate::skin35::world_draw(w.strip35, idx.add(it.first as usize * 2).cast(), it.count, base); // s35 look35
            }
            if let Some(e) = em.as_mut() {
                e.out(); // s36 perf36
                stats.tris -= e.cut_tris;
            }
            let gb_nc = gb_cells.len() as u32;
            self.gb_bad = gb_bad; // s31 cs31
            self.gb_cells = gb_cells;
            for (a, v) in GUARD.iter().zip([gb_nc, gb_badn, gb_out, gb_us as u32, gb_tested]) {
                a.store(v, core::sync::atomic::Ordering::Relaxed);
            }
            sceGuDisable(GuState::CullFace); // s16 gfx16
            if cs_lit {
                sceGuDisable(GuState::Lighting);
                sceGuColorMaterial(LightComponent::empty());
                tex2x(false); // s34 light34
                sceGuSendCommandi(GeCommand::MaterialEmissive, 0);
            }
            // the cutscene characters (GE-skinned, lit like the player)
            let (t, d) = actors(&planes, eye);
            stats.tris += t;
            stats.batches += d;
            stats.prop_tris = t;
            sceGuDisable(GuState::AlphaTest);
            sceGuDisable(GuState::Texture2D);
            sceGuDisable(GuState::Fog);
            sceGuDisable(GuState::Lighting);
            sceGuSetMatrix(MatrixMode::Model, &matrix(Mat4::IDENTITY));
            if bar > 0 {
                sceGuScissor(0, 0, WIDTH, HEIGHT);
            }
            overlay();
            sceGuFinish();
            let t_ge = sceKernelGetSystemTimeWide();
            sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
            let t_end = sceKernelGetSystemTimeWide();
            stats.build_us = (t_ge - t_build) as u32;
            stats.ge_us = (t_end - t_ge) as u32;
            let shown = self.fb * FB_SIZE;
            sceDisplaySetFrameBuf((sceGeEdramGetAddr() as usize + shown) as *const u8, STRIDE as usize, DisplayPixelFormat::Psm5650, DisplaySetBufSync::NextFrame);
            crate::watchdog::shown(); // s15 freeze15
            set_origin(Vec3::ZERO); // s29 cs29: game drawing stays world space
            self.fb = (self.fb + 1) % 3;
            self.stats = stats;
            shown as u32
        }
    }
}
