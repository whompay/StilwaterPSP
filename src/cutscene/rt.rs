// SPDX-License-Identifier: Apache-2.0
//! s11 cine11: REAL-TIME cutscenes. Plays `cs/<name>.pak` (psp-pack `cutscene`, see
//! tools/psp-pack/src/cutscene.rs for the layout) in the loaded city: the retail camera track,
//! the retail actors (`cs/<name>_l<n>.pak` looks; #PLAYER# = the in-game created player) posed
//! from a frame stream read from the Memory Stick one frame at a time (15 fps, interpolated),
//! letterbox, subtitles, fades; `fe/<name>.pcm` is the clock. Everything is freed on return.

use alloc::{format, string::String, vec::Vec};
use glam::{Mat4, Quat, Vec3, Vec4};
use psp::sys::*;

use super::{Scene, QA, buttons, free_kib, now_us};
use crate::float::FloatExt as _;
use crate::frontend::log;
use crate::graphics::Renderer;
use crate::player::Player;
use crate::sr_ui::{self, Align, UiQuad};
use crate::ui::UiDraw;

// s31 cs31: light rig + mood (cs/<name>_r.txt)
#[path = "rig.rs"]
mod rig;
/// s31 cs31: env STILWATER_QA_CS31AB at build = every QA shot is taken twice at the same scene time: the new look, then
/// the old one (no rig / mood / letterbox culling) as `..-<n>_old.bmp`, with both frames' numbers in the log.
/// s36 perf36: the second picture of a pair = the same moment with the s35 city loop (every triangle), same lights.
const QA_AB36: bool = option_env!("STILWATER_QA_CSAB36").is_some();
const QA_AB: bool = option_env!("STILWATER_QA_CS31AB").is_some() || QA_AB36;

/// RAM that must stay free after the looks + stream buffers are loaded (GE list, audio, game).
/// 11205: 384 KiB left 632 KiB after loading and the QA capture (272 KiB) ran out of memory.
/// s15 cine15: 600 -> 450 KiB (scene02 needs ~1.5 MiB of looks right after the fight; per frame the player only
/// allocates the subtitle quads; the QA BMP capture is skipped below 300 KiB largest).
const RESERVE: usize = 450 * 1024;
/// 11207: each loaded look costs ~30 KiB more than its file (Player tables, palette, CLUT copies, block rounding).
const PER_LOOK: usize = 32 * 1024;
const LETTERBOX: f32 = 0.11;
const SUB_PX: f32 = 12.0;
const FONT: &str = "px_thin.vf3_xbox2";
/// QA builds: shots at these scene times (s); the scene is skipped after the last one.
const QA_SHOTS: [f32; 5] = [3.0, 8.5, 15.0, 22.0, 30.0];
/// s15 cine15: env STILWATER_QA_CSFULL at build = QA plays every cutscene to the end, 8 shots spread over it.
const QA_FULL: bool = option_env!("STILWATER_QA_CSFULL").is_some();
const QA_FULL_SHOTS: usize = 8;
/// s29 cs29: env STILWATER_QA_CS29 at build = QA shots at fixed times per scene (tss_intro alley wall / watch
/// seller, tss01_scene01 close-ups) + BURSTS: 6 frames 2 ms of scene time apart, each captured (the picture should
/// barely change; GE matrix rounding makes it jump). Skipped after the last shot like plain QA.
const QA_CS29: bool = option_env!("STILWATER_QA_CS29").is_some();
fn qa_cs29_times(name: &str) -> (&'static [f32], &'static [f32]) {
    match name {
        "tss_intro" => if QA_AB { (&[2.0, 4.5, 8.0, 12.0, 15.5, 18.5, 22.6, 26.0, 31.0, 34.0, 38.5, 41.0, 45.0, 49.0, 60.0, 70.0, 80.0, 92.0, 100.0, 108.0, 114.0, 120.0, 127.0], &[]) } else { (&[2.0, 4.5, 8.0, 12.0, 15.5, 18.5, 20.8, 22.6, 24.0, 26.0, 31.0, 34.0], &[5.0, 21.5]) },
        "tss01_scene02" if QA_AB => (&[3.0, 6.0, 10.0, 15.0, 20.0, 25.0, 31.0], &[]), // s31 cs31
        "tss01_scene03" if QA_AB => (&[3.0, 8.5, 12.0, 15.0, 19.0, 22.0, 26.0, 30.0, 35.0], &[]),
        "tss_main_story_intro" => (&[6.0, 12.0, 18.0, 24.0, 36.0, 42.0, 48.0, 54.0, 60.0, 66.0, 78.0, 84.0], &[]),
        "tss01_scene01" => (&[3.0, 6.5, 10.0, 16.5, 19.5, 23.0, 27.0, 31.5], if QA_AB { &[] } else { &[6.0, 16.0] }),
        _ => (&QA_SHOTS, &[]),
    }
}
const BURST_N: u32 = 6;
const BURST_DT: f32 = 0.002;
/// s15 cine15: cells streamed per frame round the camera (and again round the next shot's camera before a cut).
const STREAM_BUDGET: usize = 2;
/// s15 cine15: start streaming the next shot's surroundings this long before the cut (s).
const LOOKAHEAD_S: f32 = 2.5;

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(d, at))
}
fn i16_at(d: &[u8], at: usize) -> f32 {
    i16::from_le_bytes([d[at], d[at + 1]]) as f32
}

struct File(SceUid);
impl File {
    fn open(rel: &str) -> Option<Self> {
        for p in [format!("{rel}\0"), format!("ms0:/PSP/GAME/StilwaterPSP/{rel}\0")] {
            let fd = unsafe { sceIoOpen(p.as_ptr(), IoOpenFlags::RD_ONLY, 0) };
            if fd.0 >= 0 {
                return Some(Self(fd));
            }
        }
        None
    }
    fn size(&self) -> usize {
        unsafe {
            let s = sceIoLseek(self.0, 0, IoWhence::End);
            sceIoLseek(self.0, 0, IoWhence::Set);
            s.max(0) as usize
        }
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> bool {
        unsafe {
            if sceIoLseek(self.0, at as i64, IoWhence::Set) != at as i64 {
                return false;
            }
            let mut done = 0;
            while done < out.len() {
                let n = sceIoRead(self.0, out.as_mut_ptr().add(done).cast(), (out.len() - done) as u32);
                if n <= 0 {
                    return false;
                }
                done += n as usize;
            }
            true
        }
    }
}
impl Drop for File {
    fn drop(&mut self) {
        unsafe { sceIoClose(self.0) };
    }
}

struct Actor {
    name: String,
    look: i32,
    bones: usize,
    moving: Vec<u16>,
    /// s16 act16: per bone: index into `moving` (u16::MAX = constant bone) - was a linear search per bone
    slot: Vec<u16>,
    rec: usize,
    consts: Vec<Vec3>,
    height: f32,
}

/// Interpolated per-frame state of one actor.
struct Pose {
    visible: bool,
    pos: Vec3,
    yaw: f32,
}

/// Frame cache: two frames (the pair the clock is between).
struct Stream {
    file: File,
    off: usize,
    stride: usize,
    frames: usize,
    buf: [Vec<u8>; 2],
    idx: [i64; 2],
    reads: u32,
    read_us_max: u64,
    errors: u32,
}

impl Stream {
    /// Slot holding frame `f` (read now if needed, never evicting `keep`).
    fn get(&mut self, f: usize, keep: usize) -> usize {
        let f = f.min(self.frames - 1);
        if let Some(s) = (0..2).find(|&s| self.idx[s] == f as i64) {
            return s;
        }
        let s = if self.idx[0] == keep as i64 { 1 } else { 0 };
        let t0 = now_us();
        let ok = self.file.read_at(self.off + f * self.stride, &mut self.buf[s]);
        self.read_us_max = self.read_us_max.max(now_us() - t0);
        self.reads += 1;
        if !ok {
            self.errors += 1;
        }
        self.idx[s] = f as i64;
        s
    }
}

fn st_file_read(f: &File, at: usize, out: &mut [u8]) -> bool {
    f.read_at(at, out)
}

/// s15 cine15: stream city (+ props) cells round `at` (mutable scene only); returns cells loaded.
fn stream_at(scene: &Scene, at: Vec3, budget: usize) -> usize {
    // s16 act16: bit test, not float compares (a NaN operand can trap on a real PSP: see crash16)
    let finite = |v: f32| v.to_bits() & 0x7f80_0000 != 0x7f80_0000;
    if scene.stream_r <= 0.0 || !(finite(at.x) && finite(at.y) && finite(at.z)) {
        return 0;
    }
    // SAFETY: set_scene_mut handed the city / props over mutably for the whole play(); no other reference to them
    // is alive here (the draw references are taken afresh after this call every frame)
    let w = unsafe { &mut *(scene.world as *mut crate::world::World) };
    let mut n = w.stream(at, scene.stream_r, budget);
    if !scene.props.is_null() {
        let p = unsafe { &mut *(scene.props as *mut crate::world::World) };
        n += p.stream(at, scene.prop_r, budget);
    }
    n
}

/// s16 act16: rotation as stored (i16 x 32767), not rescaled (Player::fk is scale-free).
#[inline(always)]
fn quat_raw(d: &[u8], at: usize) -> Quat {
    if at + 8 > d.len() {
        return Quat::IDENTITY;
    }
    // SAFETY: bounds checked above (one check instead of eight)
    let r = |o: usize| unsafe { core::ptr::read_unaligned(d.as_ptr().add(at + o).cast::<i16>()) } as f32;
    Quat::from_xyzw(r(0), r(2), r(4), r(6))
}

#[allow(dead_code)]
fn quat(d: &[u8], at: usize) -> Quat {
    Quat::from_xyzw(i16_at(d, at), i16_at(d, at + 2), i16_at(d, at + 4), i16_at(d, at + 6)) / 32767.0
}

/// s29 cs29: cutscene-authored decals (cs/<name>_d.pak, psp-pack cs_decal.rs = desktop tag118: the tss_intro
/// ROLLERZ graffiti on the alley wall; USER HW test: 'the grafitti isn't visible at all').
struct Decal {
    corners: [[f32; 5]; 4],
    n: Vec3,
    tex: crate::world::Texture,
}
struct Decals {
    /// the whole file, 16-byte aligned (GE textures; job 29001: Vec<u128> is only 8-aligned on the Allegrex = the
    /// texture + CLUT read 8 bytes off = scrambled, opaque tag)
    data: Vec<crate::world::Block>,
    list: Vec<Decal>,
}
/// GUESSED: decal tint (no lighting; city walls are baked ~0.8 grey at the scene's hour).
const DECAL_RGB: u32 = 0xffcc_cccc;
/// s32 mem32: time spent drawing the actors in the last frame (us), for the QA shot line.
static ACT_US: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// s31 cs31: RAM left free after the sharper texture levels (KiB): total, largest block. The levels are loaded in order
/// of the screen area they sharpen (psp-pack) and simply stop here; everything else is drawn at 64 px.
/// s32 mem32: largest 96 -> 256 KiB (one block per scene now fits more levels: j32009 left a 212 KiB largest block in
/// tss01 scenes; s31 left ~600). STILWATER_MEM32_OLD keeps 96.
const HI_FREE: (usize, usize) = (600, if crate::highmem::OLD { 96 } else { 256 });
/// cs/<name>_h.pak -> the looks' textures; returns the blocks (must outlive the looks' use).
/// s32 mem32: all the sharper levels in ONE block from the top of RAM (s31 = one low block per level, which split the
/// game's free RAM after the cutscene: in game largest block 1138 -> 562 KiB). Same order, same RAM limits.
/// STILWATER_MEM32_OLD = load_hi_old.
fn load_hi(name: &str, looks: &mut [Option<Player>], later: usize) -> (Vec<Vec<crate::world::Block>>, Option<crate::highmem::HighBlock>) {
    if crate::highmem::OLD {
        return (load_hi_old(name, looks, later), None);
    }
    let Some(f) = File::open(&format!("cs/{name}_h.pak")) else { return (Vec::new(), None) };
    let mut head = [0u8; 16];
    if f.size() < 16 || !f.read_at(0, &mut head) || &head[0..4] != b"SWCH" || u32_at(&head, 4) != 1 {
        log(&format!("rtcs {name}: cs/{name}_h.pak invalid - 64 px textures"));
        return (Vec::new(), None);
    }
    let n = (u32_at(&head, 8) as usize).min(512);
    let mut tab = alloc::vec![0u8; n * 16];
    if !f.read_at(16, &mut tab) {
        return (Vec::new(), None);
    }
    let e = |i: usize| {
        let r = i * 16;
        let h = |o: usize| u16::from_le_bytes([tab[r + o], tab[r + o + 1]]) as usize;
        (h(0), h(2), h(4), h(6), u32_at(&tab, r + 8) as usize, u32_at(&tab, r + 12) as usize)
    };
    // pass 1: how many fit (the same limits as before, counted against the free RAM at the start)
    let (fr0, lg0) = free_kib();
    let (mut count, mut total) = (0usize, 0usize);
    for i in 0..n {
        let (look, _, w, hh, _, size) = e(i);
        if size != w * hh || size == 0 || size > 256 * 256 || look >= looks.len() {
            break;
        }
        let t = total + size.next_multiple_of(16);
        if fr0 < HI_FREE.0 + (t + later) / 1024 || lg0 < HI_FREE.1 + t / 1024 {
            break;
        }
        count = i + 1;
        total = t;
    }
    if count == 0 {
        log(&format!("rtcs {name}: 0 of {n} bigger texture levels (RAM: free {fr0} KiB, largest {lg0} KiB) - 64 px textures (s32 mem32)"));
        return (Vec::new(), None);
    }
    let Some(mut mem) = crate::highmem::HighBlock::new(total) else {
        log(&format!("rtcs {name}: no block of {} KiB for the bigger texture levels - 64 px textures", total / 1024));
        return (Vec::new(), None);
    };
    let base = mem.as_ptr();
    let (mut at, mut bytes, mut used) = (0usize, 0usize, 0usize);
    for i in 0..count {
        let (look, ti, w, hh, off, size) = e(i);
        let Some(l) = looks[look].as_mut() else { at += size.next_multiple_of(16); continue };
        if !f.read_at(off, &mut mem.bytes_mut()[at..at + size]) {
            break;
        }
        if l.add_level(ti, w as u32, hh as u32, unsafe { base.add(at) }) {
            bytes += size;
            used += 1;
        }
        at += size.next_multiple_of(16);
    }
    unsafe { sceKernelDcacheWritebackRange(base.cast(), mem.len() as u32) };
    let (fr, lg) = free_kib();
    log(&format!("rtcs {name}: {used} of {n} bigger texture levels loaded ({} KiB in one top block of {} KiB, s32 mem32), free {fr} KiB (largest {lg} KiB)", bytes / 1024, total / 1024));
    (Vec::new(), Some(mem))
}

fn load_hi_old(name: &str, looks: &mut [Option<Player>], later: usize) -> Vec<Vec<crate::world::Block>> {
    let mut out = Vec::new();
    let Some(f) = File::open(&format!("cs/{name}_h.pak")) else { return out };
    let mut head = [0u8; 16];
    if f.size() < 16 || !f.read_at(0, &mut head) || &head[0..4] != b"SWCH" || u32_at(&head, 4) != 1 {
        log(&format!("rtcs {name}: cs/{name}_h.pak invalid - 64 px textures"));
        return out;
    }
    let n = (u32_at(&head, 8) as usize).min(512);
    let mut tab = alloc::vec![0u8; n * 16];
    if !f.read_at(16, &mut tab) {
        return out;
    }
    out.reserve(n);
    let (mut bytes, mut used) = (0usize, 0usize);
    for i in 0..n {
        let r = i * 16;
        let h = |o: usize| u16::from_le_bytes([tab[r + o], tab[r + o + 1]]) as usize;
        let (look, ti, w, hh, off, size) = (h(0), h(2), h(4), h(6), u32_at(&tab, r + 8) as usize, u32_at(&tab, r + 12) as usize);
        if size != w * hh || size == 0 || size > 256 * 256 || look >= looks.len() {
            break;
        }
        let (fr, lg) = free_kib();
        if fr < HI_FREE.0 + (size + later) / 1024 || lg < HI_FREE.1 + size / 1024 {
            break;
        }
        let Some(l) = looks[look].as_mut() else { continue };
        let mut b = crate::world::blocks(size);
        // SAFETY: 16-byte blocks viewed as bytes (size <= 16 * len)
        let d = unsafe { core::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<u8>(), size) };
        if !f.read_at(off, d) {
            break;
        }
        unsafe { sceKernelDcacheWritebackRange(b.as_ptr().cast(), (b.len() * 16) as u32) };
        if l.add_level(ti, w as u32, hh as u32, b.as_ptr().cast()) {
            bytes += size;
            used += 1;
            out.push(b);
        }
    }
    let (fr, lg) = free_kib();
    log(&format!("rtcs {name}: {used} of {n} bigger texture levels loaded ({} KiB), free {fr} KiB (largest {lg} KiB)", bytes / 1024));
    out
}

fn load_decals(name: &str) -> Option<Decals> {
    let file = File::open(&format!("cs/{name}_d.pak"))?;
    let size = file.size();
    if !(16..=512 * 1024).contains(&size) {
        return None;
    }
    let mut data = crate::world::blocks(size);
    // SAFETY: 16-byte blocks viewed as bytes (len = size <= 16 * data.len())
    let bytes = unsafe { core::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), size) };
    if data.as_ptr() as usize % 16 != 0 {
        return None;
    }
    if !file.read_at(0, bytes) || &bytes[0..4] != b"SWCD" || u32_at(bytes, 4) != 1 {
        log(&format!("rtcs {name}: cs/{name}_d.pak invalid - no decals"));
        return None;
    }
    let n = u32_at(bytes, 8) as usize;
    if n == 0 || n > 16 || 16 + n * 96 > size {
        return None;
    }
    let mut list = Vec::with_capacity(n);
    for i in 0..n {
        let r = 16 + i * 96;
        let mut corners = [[0f32; 5]; 4];
        for (c, cs) in corners.iter_mut().enumerate() {
            for (k, v) in cs.iter_mut().enumerate() {
                *v = f32_at(bytes, r + c * 20 + k * 4);
            }
        }
        let nrm = Vec3::new(f32_at(bytes, r + 80), f32_at(bytes, r + 84), f32_at(bytes, r + 88));
        let to = u32_at(bytes, r + 92) as usize;
        if to % 16 != 0 || to + 16 + 1024 > size {
            return None;
        }
        let u16_at = |a: usize| u16::from_le_bytes([bytes[a], bytes[a + 1]]) as u32;
        let (w, h, levels, flags) = (u16_at(to), u16_at(to + 2), u16_at(to + 4), u16_at(to + 6));
        if !(8..=512).contains(&w) || !(8..=512).contains(&h) || !(1..=4).contains(&levels) {
            return None;
        }
        let mut level_off = [0u32; 5];
        let mut at = to + 16 + 1024;
        for l in 0..levels as usize {
            at = at.div_ceil(16) * 16;
            level_off[l] = at as u32;
            at += ((w >> l) * (h >> l)) as usize;
        }
        if at > size || !corners.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        list.push(Decal { corners, n: nrm, tex: crate::world::Texture { w16: w as u16, h16: h as u16, lv8: levels as u8, alpha: flags & 1 != 0, bpp4: false, clut: (to + 16) as u32, level_off } });
    }
    unsafe { sceKernelDcacheWritebackRange(data.as_ptr().cast(), (data.len() * 16) as u32) };
    log(&format!("rtcs {name}: {n} decal(s) loaded ({} KiB)", size / 1024));
    Some(Decals { data, list })
}

/// Draw the decals (after the city, depth tested; one-sided like desktop tag118 visible(): only from the front).
/// Vertices are made relative to the render origin on the CPU (no world translation through the GE's 24-bit matrices).
unsafe fn draw_decals(d: &Decals, cam: Vec3, rgb: u32) -> u32 {
    let o = crate::graphics::render_origin();
    let base = d.data.as_ptr().cast::<u8>();
    let mut tris = 0;
    unsafe {
        sceGuSetMatrix(MatrixMode::Model, &crate::graphics::matrix(Mat4::IDENTITY));
        sceGuDisable(GuState::Lighting);
        sceGuEnable(GuState::Texture2D);
        sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
        sceGuTexScale(1.0, 1.0);
        sceGuTexOffset(0.0, 0.0);
        sceGuTexWrap(GuTexWrapMode::Clamp, GuTexWrapMode::Clamp);
        sceGuEnable(GuState::AlphaTest);
        sceGuColor(rgb);
        for q in &d.list {
            let p0 = Vec3::new(q.corners[0][0], q.corners[0][1], q.corners[0][2]);
            if (cam - p0).dot(q.n) <= 0.0 {
                continue;
            }
            crate::graphics::bind(&q.tex, |off| base.add(off as usize));
            let mem = sceGuGetMemory(6 * 20) as *mut f32;
            for (k, &ci) in [0usize, 1, 2, 2, 1, 3].iter().enumerate() {
                let c = q.corners[ci];
                let v = [c[3], c[4], c[0] - o.x, c[1] - o.y, c[2] - o.z];
                core::ptr::copy_nonoverlapping(v.as_ptr(), mem.add(k * 5), 5);
            }
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::TEXTURE_32BITF | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_3D, 6, core::ptr::null(), mem as *const core::ffi::c_void);
            tris += 2;
        }
        sceGuTexWrap(GuTexWrapMode::Repeat, GuTexWrapMode::Repeat);
        sceGuDisable(GuState::AlphaTest);
        sceGuColor(0xffff_ffff);
    }
    tris
}

/// s15 cine15: where the scene plays (mean of the camera eye and the visible actors over 16 sampled
/// frames), so the caller can stream the city there first. None = no / bad pak.
pub fn centre(name: &str) -> Option<Vec3> {
    let file = File::open(&format!("cs/{name}.pak"))?;
    let size = file.size();
    let mut head = [0u8; 64];
    if size < 64 || !file.read_at(0, &mut head) || &head[0..4] != b"SWCS" || u32_at(&head, 4) != 2 {
        return None;
    }
    let (na, frames, stride, off, actors_off) = (u32_at(&head, 8) as usize, u32_at(&head, 12) as usize, u32_at(&head, 24) as usize, u32_at(&head, 28) as usize, u32_at(&head, 32) as usize);
    if frames < 2 || stride < 48 || stride > 64 * 1024 || na == 0 || na > 32 || off > 512 * 1024 || frames.checked_mul(stride).and_then(|x| x.checked_add(off)).is_none_or(|e| e > size) || actors_off.checked_add(na * 64).is_none_or(|e| e > off) {
        return None;
    }
    let mut recs = alloc::vec![0u8; na * 64];
    if !file.read_at(actors_off, &mut recs) {
        return None;
    }
    let mut buf = alloc::vec![0u8; stride];
    let (mut sum, mut n) = (Vec3::ZERO, 0.0f32);
    for k in 0..16 {
        let f = (frames - 1) * k / 15;
        if !file.read_at(off + f * stride, &mut buf) {
            return None;
        }
        sum += Vec3::new(f32_at(&buf, 0), f32_at(&buf, 4), f32_at(&buf, 8));
        n += 1.0;
        for i in 0..na {
            let rec = u32_at(&recs, i * 64 + 36) as usize;
            if rec + 20 <= stride && u32_at(&buf, rec + 16) & 1 != 0 {
                sum += Vec3::new(f32_at(&buf, rec), f32_at(&buf, rec + 4), f32_at(&buf, rec + 8));
                n += 1.0;
            }
        }
    }
    let c = sum / n.max(1.0);
    c.is_finite().then_some(c)
}

/// Play `cs/<name>.pak`. None = not available here (no pak, no RAM, ...): the caller falls back
/// to the video. Some(true) = played (to the end or skipped).
pub fn play(renderer: &mut Renderer, name: &str, scene: &Scene) -> Option<bool> {
    let (f0, m0) = free_kib();
    let file = File::open(&format!("cs/{name}.pak"))?;
    let size = file.size();
    let mut head = alloc::vec![0u8; 64];
    if size < 64 || !file.read_at(0, &mut head) || &head[0..4] != b"SWCS" || u32_at(&head, 4) != 2 {
        log(&format!("rtcs {name}: cs/{name}.pak invalid or old version (need SWCS v2) - video instead"));
        return None;
    }
    // s11 cine11 (USER crash 'rt.rs:184 index out of bounds'): every header read is bounds-checked;
    // a bad / stale pak logs one line and returns None (the caller plays the .swp video).
    let bad = |why: &str| -> Option<bool> {
        log(&format!("rtcs {name}: cs/{name}.pak rejected ({why}) - video instead"));
        None
    };
    let (na, frames, fps, duration) = (u32_at(&head, 8) as usize, u32_at(&head, 12) as usize, f32_at(&head, 16), f32_at(&head, 20));
    let (stride, stream_off, actors_off, subs_off, nsubs, nlooks, nshots, shot_off) =
        (u32_at(&head, 24) as usize, u32_at(&head, 28) as usize, u32_at(&head, 32) as usize, u32_at(&head, 36) as usize, u32_at(&head, 40) as usize, u32_at(&head, 44) as usize, u32_at(&head, 48) as usize, u32_at(&head, 52) as usize);
    if frames < 2 || stride < 48 || stride > 64 * 1024 || stream_off < 64 || stream_off > 512 * 1024 || frames.checked_mul(stride).and_then(|x| x.checked_add(stream_off)).is_none_or(|e| e > size) || na == 0 || na > 32 || nlooks > 16 || nshots > 512 || nsubs > 1024 || !(fps > 1.0 && fps < 120.0) || !(duration > 0.0 && duration < 3600.0) {
        return bad(&format!("header: frames {frames}, stride {stride}, head {stream_off}, size {size}, actors {na}"));
    }
    // s15 cine15: moving-bone position scale (header 60; older paks 0 = 1024)
    let pscale = Some(f32_at(&head, 60)).filter(|v| *v > 1.0 && *v < 70000.0).unwrap_or(1024.0);
    let inv_pscale = 1.0 / pscale; // s16 act16
    let fits = |off: usize, len: usize| off.checked_add(len).is_some_and(|e| e <= stream_off);
    if !fits(actors_off, na * 64) || !fits(shot_off, nshots * 4) || !fits(subs_off, nsubs * 16) {
        return bad("table offsets");
    }
    // RAM check before anything big: looks + head + 2 frames + reserve
    let mut look_sizes = Vec::new();
    for n in 0..nlooks {
        let s = File::open(&format!("cs/{name}_l{n}.pak")).map_or(0, |f| f.size());
        if s == 0 {
            log(&format!("rtcs {name}: cs/{name}_l{n}.pak missing"));
            return None;
        }
        look_sizes.push(s);
    }
    let decal_size = File::open(&format!("cs/{name}_d.pak")).map_or(0, |f| f.size()); // s29 cs29
    let need = look_sizes.iter().sum::<usize>() + nlooks * PER_LOOK + stream_off + 2 * stride + RESERVE + decal_size;
    let biggest = look_sizes.iter().copied().max().unwrap_or(0).max(stream_off);
    let (free, largest) = unsafe { (sceKernelTotalFreeMemSize() as usize, sceKernelMaxFreeMemSize() as usize) };
    if free < need || largest < biggest + 64 * 1024 {
        log(&format!("rtcs {name}: not enough RAM (free {} KiB, largest {} KiB, need {} KiB, biggest {} KiB) - video instead", free / 1024, largest / 1024, need / 1024, biggest / 1024));
        return None;
    }
    let mut hd = alloc::vec![0u8; stream_off];
    if !file.read_at(0, &mut hd) {
        return bad("read");
    }
    let shots: Vec<f32> = (0..nshots).map(|i| f32_at(&hd, shot_off + i * 4)).collect();
    let mut actors = Vec::with_capacity(na);
    for i in 0..na {
        let a = actors_off + i * 64;
        let end = (0..24).find(|&k| hd[a + k] == 0).unwrap_or(24);
        let bones = u32_at(&hd, a + 28) as usize;
        let nm = u32_at(&hd, a + 32) as usize;
        let rec = u32_at(&hd, a + 36) as usize;
        let (co, mo) = (u32_at(&hd, a + 44) as usize, u32_at(&hd, a + 48) as usize);
        let look = u32_at(&hd, a + 24) as i32;
        if bones == 0 || bones > 256 || nm > bones || !fits(co, bones * 12) || !fits(mo, nm * 2) || rec.checked_add(32 + bones * 8 + nm * 8).is_none_or(|e| e > stride) || rec < 48 || look < -2 || look >= nlooks as i32 {
            return bad(&format!("actor {i}: bones {bones} moving {nm} rec {rec} consts {co} list {mo} look {look}"));
        }
        let moving: Vec<u16> = (0..nm).map(|k| u16::from_le_bytes([hd[mo + k * 2], hd[mo + k * 2 + 1]])).collect();
        if moving.iter().any(|&m| m as usize >= bones) {
            return bad(&format!("actor {i}: moving bone out of range"));
        }
        let mut slot = alloc::vec![u16::MAX; bones];
        for (j, &m) in moving.iter().enumerate() {
            if slot[m as usize] == u16::MAX {
                slot[m as usize] = j as u16;
            }
        }
        actors.push(Actor {
            name: String::from(core::str::from_utf8(&hd[a..a + end]).unwrap_or("")),
            look,
            bones,
            moving,
            slot,
            rec,
            consts: (0..bones).map(|b| Vec3::new(f32_at(&hd, co + b * 12), f32_at(&hd, co + b * 12 + 4), f32_at(&hd, co + b * 12 + 8))).collect(),
            height: f32_at(&hd, a + 52),
        });
    }
    let subs: Vec<(f32, f32, String)> = (0..nsubs)
        .map(|i| {
            let a = subs_off + i * 16;
            let (to, tl) = (u32_at(&hd, a + 8) as usize, u32_at(&hd, a + 12) as usize);
            (f32_at(&hd, a), f32_at(&hd, a + 4), String::from(hd.get(to..to.saturating_add(tl)).and_then(|x| core::str::from_utf8(x).ok()).unwrap_or("")))
        })
        .collect();
    drop(hd);
    // looks
    let mut looks: Vec<Option<Player>> = (0..nlooks).map(|_| None).collect();
    // s31 cs31: the biggest files first (they need the biggest free blocks), and no look that does not fit (an
    // allocation failure is an EXIT: job 31002 died here with 1312 KiB free in pieces <= 259 KiB) -> video instead
    let mut order: Vec<usize> = (0..nlooks).collect();
    order.sort_unstable_by_key(|&n| core::cmp::Reverse(look_sizes[n]));
    for &n in &order {
        if free_kib().1 * 1024 < look_sizes[n] + 24 * 1024 {
            log(&format!("rtcs {name}: no block for look {n} ({} KiB, largest {} KiB, free {} KiB) - video instead", look_sizes[n] / 1024, free_kib().1, free_kib().0));
            return None;
        }
        let l = Player::open_file(&format!("cs/{name}_l{n}.pak"));
        if l.is_none() {
            log(&format!("rtcs {name}: look {n} failed to load"));
        }
        looks[n] = l;
    }
    let hi_tex = if crate::graphics::CS31_OLD { (Vec::new(), None) } else { load_hi(name, &mut looks, stream_off + 2 * stride + decal_size) }; // s31 cs31
    let decals = if crate::graphics::CS29_OLD { None } else { load_decals(name) }; // s29 cs29
    let rig = if crate::graphics::CS31_OLD { None } else { rig::Rig::load(name) }; // s31 cs31
    let mut ab: Option<f32> = None; // s31 cs31: QA_AB: the frozen scene time of the old-look frame
    let player: Option<&mut Player> = if scene.player.is_null() { None } else { Some(unsafe { &mut *scene.player }) };
    let player_ok = player.as_ref().map(|p| p.bone_count());
    // s15 cine15: camera eye at the start of every shot (stream targets ahead of the cuts)
    let mut shot_eyes: Vec<Vec3> = Vec::with_capacity(nshots);
    {
        let mut cam = [0u8; 12];
        for &s0 in &shots {
            let f = ((s0 * fps).ceil() as usize + 1).min(frames - 1);
            let e = if st_file_read(&file, stream_off + f * stride, &mut cam) { Vec3::new(f32_at(&cam, 0), f32_at(&cam, 4), f32_at(&cam, 8)) } else { Vec3::splat(f32::INFINITY) }; // s16 act16: no NaN sentinel (sNaN on the Allegrex)
            shot_eyes.push(e);
        }
    }
    let streams = scene.stream_r > 0.0;
    let mut stream_cells = 0usize;
    let mut stream_us_max = 0u64;
    let ui = if scene.ui.is_null() { None } else { Some(unsafe { &*scene.ui }) };
    let font = ui.and_then(|u| u.font(FONT));
    for a in &actors {
        let lb = if a.look >= 0 { looks.get(a.look as usize).and_then(|l| l.as_ref()).map(|l| l.bone_count()) } else { player_ok };
        if lb != Some(a.bones) {
            log(&format!("rtcs {name}: actor {} look {} bones {} vs body {:?}: not drawn", a.name, a.look, a.bones, lb));
        }
    }
    let mut player = player;
    let equipped = player.as_ref().and_then(|p| p.equipped);
    if let Some(p) = player.as_mut() {
        p.equipped = None;
    }
    let mut st = Stream { file, off: stream_off, stride, frames, buf: [alloc::vec![0u8; stride], alloc::vec![0u8; stride]], idx: [-1, -1], reads: 0, read_us_max: 0, errors: 0 };
    let (f1, m1) = free_kib();
    log(&format!(
        "rtcs {name}: {na} actors, {nlooks} looks, {frames} frames @ {fps} fps, {duration:.2} s, stride {stride} B, {nsubs} subtitles, {nshots} shots; free {f1} KiB (largest {m1} KiB), was {f0} / {m0}"
    ));

    let resume = crate::audio::current_stream();
    let audio_ok = crate::audio::init();
    crate::audio::set_stream_volume(1.0);
    crate::audio::play_stream(&format!("fe/{name}.pcm"), false);
    let mut ui_draw = UiDraw::with_capacity(1536);
    let mut quads: Vec<UiQuad> = Vec::with_capacity(256); // s16 act16: reused (was growing from 0)
    let mut sub_lines: (usize, Vec<(String, f32)>) = (usize::MAX, Vec::new()); // s16 act16: wrapped subtitle cache
    let mut poses: Vec<Pose> = (0..na).map(|_| Pose { visible: false, pos: Vec3::ZERO, yaw: 0.0 }).collect();
    let t0 = now_us();
    let mut prev = buttons();
    let (mut shown_frames, mut qa_shot, mut pose_us_max, mut tris_max, mut draws_max) = (0u32, 0usize, 0u64, 0u32, 0u32);
    let dur_us = (duration * 1e6) as u64;
    // s15 cine15: QA shot times (fixed 5 in the first 30 s, or QA_FULL: spread over the whole scene)
    let qa_times: Vec<f32> = if QA_CS29 { qa_cs29_times(name).0.to_vec() } else if QA_FULL { (0..QA_FULL_SHOTS).map(|i| duration * (i as f32 + 0.5) / QA_FULL_SHOTS as f32).collect() } else { QA_SHOTS.to_vec() };
    let qa_last = qa_times.last().copied().unwrap_or(30.0); // s29 cs29
    let bursts: &[f32] = if QA_CS29 { qa_cs29_times(name).1 } else { &[] };
    let (mut burst_i, mut burst_j) = (0usize, 0u32);
    // s29 cs29: clock evidence (scene time must never step back; biggest step per display frame)
    let (mut t_prev, mut t_back, mut t_step_max) = (-1.0f32, 0u32, 0.0f32);
    let (mut gb_sum, mut gb_max, mut gb_tris_max) = (0u64, 0u32, 0u32); // s29 cs29: guard-band CPU path per frame
    // s15 cine15: preload round the first shot's camera before the clock starts (the scene opens on a fade)
    if streams {
        let tp = now_us();
        let mut n = 0;
        loop {
            let k = stream_at(scene, shot_eyes.first().copied().unwrap_or(Vec3::splat(f32::INFINITY)), 64);
            n += k;
            if k == 0 || now_us() - tp > 3_000_000 {
                break;
            }
        }
        let (f, m) = free_kib();
        log(&format!("rtcs {name}: preloaded {n} cells round shot 1 in {} ms, free {f} KiB (largest {m} KiB)", (now_us() - tp) / 1000));
    } else {
        log(&format!("rtcs {name}: immutable scene - no streaming (the loaded city round the player is drawn)"));
    }
    let (mut frame_us_max, mut last_frame) = (0u64, now_us());
    // s16 act16: per-frame averages for the summary line (pose / list build / GE wait / stream / kernel allocs)
    let (mut sum_pose, mut sum_build, mut sum_ge, mut sum_strm, mut sum_tris) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let allocs0 = crate::perf16::allocs();
    let t_loop0 = now_us();
    loop {
        let held = if QA { CtrlButtons::empty() } else { buttons() };
        let pressed = held & !prev;
        prev = held;
        let wall = now_us() - t0;
        let samples = crate::audio::stream_samples() as u64;
        let audio = samples * 1_000_000 / crate::audio::RATE as u64;
        let clock = if samples > 0 || (audio_ok && wall < 1_000_000 && !crate::audio::stream_finished()) { audio.max(wall.saturating_sub(1_500_000)) } else { wall };
        let skip = (pressed.contains(CtrlButtons::START) || pressed.contains(CtrlButtons::CROSS)) && wall > 500_000;
        let mut t = clock as f32 / 1e6;
        if t_prev >= 0.0 {
            if t < t_prev {
                t_back += 1;
            }
            t_step_max = t_step_max.max(t - t_prev);
        }
        t_prev = t;
        // s29 cs29: QA burst = scene time frozen to b0 + j * 2 ms for BURST_N captured frames
        let in_burst = bursts.get(burst_i).is_some_and(|&b0| t >= b0);
        if in_burst {
            t = bursts[burst_i] + burst_j as f32 * BURST_DT;
        }
        if let Some(ft) = ab {
            t = ft;
        }
        let rig = if ab.is_some() && !QA_AB36 { None } else { rig.as_ref() };
        if QA_AB36 {
            crate::ge36::QA_OLD.store(ab.is_some(), core::sync::atomic::Ordering::Relaxed);
            crate::graphics::SKY_DRIFT.store(777, core::sync::atomic::Ordering::Relaxed);
        }
        if skip || (QA && (!QA_FULL || QA_CS29) && t > qa_last + 0.5) {
            log(&format!("rtcs {name}: skipped at {t:.2} s"));
            break;
        }
        if clock >= dur_us || wall > dur_us + 3_000_000 || (crate::audio::stream_finished() && wall > dur_us + 2_000_000) {
            log(&format!("rtcs {name}: ended at {t:.2} s"));
            break;
        }
        // the two stream frames around t
        let ft = (t * fps).max(0.0);
        let fa = (ft.floor() as usize).min(frames - 1);
        let fb = (fa + 1).min(frames - 1);
        let mut k = ft - fa as f32;
        let sa = st.get(fa, fb);
        let sb = st.get(fb, fa);
        let (ba, bb) = (&st.buf[sa], &st.buf[sb]);
        let (shot_a, shot_b) = (u32_at(ba, 44), u32_at(bb, 44));
        if shot_a != shot_b {
            // a camera cut between the two frames: no blending across it
            k = if t >= shots.get(shot_b as usize).copied().unwrap_or(f32::MAX) { 1.0 } else { 0.0 };
        }
        let v3 = |d: &[u8], at: usize| Vec3::new(f32_at(d, at), f32_at(d, at + 4), f32_at(d, at + 8));
        let eye = v3(ba, 0).lerp(v3(bb, 0), k);
        let fwd = v3(ba, 12).lerp(v3(bb, 12), k).normalize_or_zero();
        let up = v3(ba, 24).lerp(v3(bb, 24), k).normalize_or_zero();
        let fov = f32_at(ba, 36) + (f32_at(bb, 36) - f32_at(ba, 36)) * k;
        let fade = f32_at(ba, 40) + (f32_at(bb, 40) - f32_at(ba, 40)) * k;
        for (a, p) in actors.iter().zip(poses.iter_mut()) {
            let (ra, rb) = (a.rec, a.rec);
            let va = u32_at(ba, ra + 16) & 1 != 0;
            let vb = u32_at(bb, rb + 16) & 1 != 0;
            p.visible = if k < 0.5 { va } else { vb };
            let pa = v3(ba, ra);
            let pb = v3(bb, rb);
            // a teleport between the frames (> 1.5 m): no sliding
            let kk = if (pb - pa).length() > 1.5 { if k < 0.5 { 0.0 } else { 1.0 } } else { k };
            p.pos = pa.lerp(pb, kk);
            let (ya, yb) = (f32_at(ba, ra + 12), f32_at(bb, rb + 12));
            p.yaw = ya + (yb - ya) * kk;
        }
        // subtitle + overlay
        quads.clear();
        let h = 272.0f32;
        let bar = (h * LETTERBOX).round();
        quads.push(UiQuad::solid(0.0, 0.0, 480.0, bar, [0.0, 0.0, 0.0, 1.0]));
        quads.push(UiQuad::solid(0.0, h - bar, 480.0, bar, [0.0, 0.0, 0.0, 1.0]));
        if let (Some(f), Some(si)) = (font.as_ref(), subs.iter().position(|s| t >= s.0 && t < s.1)) {
            let s = &subs[si];
            let mw = |x: &str| f.font.measure(x) * SUB_PX / f.font.height().max(1) as f32;
            // s16 act16: word wrap once per subtitle (was a String per word every frame)
            if sub_lines.0 != si {
                sub_lines.0 = si;
                sub_lines.1.clear();
                let lines = &mut sub_lines.1;
                for word in s.2.split_whitespace() {
                    match lines.last_mut() {
                        Some((l, w)) if mw(&format!("{l} {word}")) <= 480.0 * 0.86 => {
                            l.push(' ');
                            l.push_str(word);
                            *w = mw(l);
                        }
                        _ => lines.push((String::from(word), mw(word))),
                    }
                }
            }
            let lines = &sub_lines.1;
            let n = lines.len() as f32;
            for (i, (l, tw)) in lines.iter().enumerate() {
                let tw = *tw;
                // in the lower bar (PSP: the bar is the only place small text stays readable)
                let y = h - bar + 2.0 + SUB_PX * 1.1 * i as f32 - if n > 2.0 { SUB_PX * 0.6 } else { 0.0 };
                sr_ui::text(&mut quads, f, l, (480.0 - tw) * 0.5 + 1.0, y + 1.0, SUB_PX, [0.0, 0.0, 0.0, 0.9], Align::Left);
                sr_ui::text(&mut quads, f, l, (480.0 - tw) * 0.5, y, SUB_PX, [1.0, 1.0, 1.0, 1.0], Align::Left);
            }
        }
        if QA {
            if let Some(f) = font.as_ref() {
                sr_ui::text(&mut quads, f, "TEST BUILD - real-time cutscene", 4.0, 2.0, 9.0, [1.0, 0.3, 0.3, 1.0], Align::Left);
            }
        }
        if fade > 0.004 {
            quads.push(UiQuad::solid(0.0, 0.0, 480.0, h, [0.0, 0.0, 0.0, fade.clamp(0.0, 1.0)]));
        }
        // s15 cine15: stream round the camera now, and round the next shot's camera ahead of the cut
        if streams && shown_frames % 3 == 0 {
            // every 3rd frame (job 14520: streaming every frame halved the PPSSPP frame rate)
            let ts = now_us();
            let cur = u32_at(ba, 44) as usize;
            stream_cells += stream_at(scene, eye, STREAM_BUDGET);
            if let (Some(&s1), Some(&e1)) = (shots.get(cur + 1), shot_eyes.get(cur + 1)) {
                if s1 - t < LOOKAHEAD_S {
                    stream_cells += stream_at(scene, e1, STREAM_BUDGET);
                }
            }
            stream_us_max = stream_us_max.max(now_us() - ts);
            sum_strm += now_us() - ts; // s16 act16
        }
        let world = unsafe { &*scene.world };
        let props = if scene.props.is_null() { None } else { Some(unsafe { &*scene.props }) };
        let t_pose = now_us();
        let mut pose_us = 0u64;
        let (mut tris, mut draws) = (0u32, 0u32);
        let shown = {
            let looks = &mut looks;
            let player = &mut player;
            let actors = &actors;
            let poses = &poses;
            let cur_shot = if k < 0.5 { shot_a } else { shot_b } as usize; // s31 cs31
            // s16 act16: screen height of 1 m at 1 m (vertical fov), to skip actors under ~3 px tall
            let px_per_m = 272.0 / (2.0 * (fov.clamp(5.0, 120.0).to_radians() * 0.5).tan()).max(1e-3);
            let mut draw_actors = |planes: &[Vec4; 5], cam: Vec3| -> (u32, u32) {
                let t_act = now_us(); // s32 mem32: actors' share of the list build (QA shot line)
                let (mut t, mut d) = (0u32, 0u32);
                if let Some(dc) = decals.as_ref() {
                    // s31 cs31: the wall's tint
                    let rgb = rig.map_or(DECAL_RGB, |r| {
                        let q = |v: f32| (v * 204.0).clamp(0.0, 255.0) as u32;
                        0xff00_0000 | q(r.mood.tint.z) << 16 | q(r.mood.tint.y) << 8 | q(r.mood.tint.x)
                    });
                    t += unsafe { draw_decals(dc, cam, rgb) }; // s29 cs29
                }
                for (ai, (a, p)) in actors.iter().zip(poses.iter()).enumerate() {
                    if !p.visible {
                        continue;
                    }
                    let c = p.pos + Vec3::Y * (a.height * 0.5);
                    let r = a.height.max(1.0) * 0.75;
                    if !planes.iter().all(|pl| pl.truncate().dot(c) + pl.w > -r) {
                        continue;
                    }
                    // s16 act16: too small to see (< 3 px tall): no pose, no GE skinning
                    let dc = c - cam;
                    if a.height.max(0.5) * px_per_m < 3.0 * dc.length() {
                        continue;
                    }
                    let body: Option<&mut Player> = if a.look >= 0 { looks.get_mut(a.look as usize).and_then(|l| l.as_mut()) } else { player.as_deref_mut() };
                    let Some(body) = body else { continue };
                    if body.bone_count() != a.bones {
                        continue;
                    }
                    let tp = now_us();
                    let (ra, rb) = (a.rec, a.rec);
                    let qa = ra + 32;
                    let qb = rb + 32;
                    let ma = qa + a.bones * 8;
                    let kq = if (v3(bb, rb) - v3(ba, ra)).length() > 1.5 { if k < 0.5 { 0.0 } else { 1.0 } } else { k };
                    // s16 act16: raw i16 rotations blended without normalising (Player::fk is scale-free),
                    // moving bones by table, 1/pscale folded into the lerp weights
                    let (j0, j1) = (1.0 - kq, kq);
                    let (p0k, p1k) = (j0 * inv_pscale, j1 * inv_pscale);
                    body.pose_locals(|b| {
                        let q0 = quat_raw(ba, qa + b * 8);
                        let q1 = quat_raw(bb, qb + b * 8);
                        let s1 = if q0.dot(q1) < 0.0 { -j1 } else { j1 };
                        let q = Quat::from_xyzw(q0.x * j0 + q1.x * s1, q0.y * j0 + q1.y * s1, q0.z * j0 + q1.z * s1, q0.w * j0 + q1.w * s1);
                        let j = a.slot[b];
                        let pos = if j != u16::MAX {
                            let at = ma + j as usize * 8;
                            Vec3::new(
                                i16_at(ba, at) * p0k + i16_at(bb, at) * p1k,
                                i16_at(ba, at + 2) * p0k + i16_at(bb, at + 2) * p1k,
                                i16_at(ba, at + 4) * p0k + i16_at(bb, at + 4) * p1k,
                            )
                        } else {
                            a.consts[b]
                        };
                        (q, pos)
                    });
                    pose_us += now_us() - tp;
                    let model = Mat4::from_translation(p.pos) * Mat4::from_rotation_y(p.yaw);
                    // s15 cine15: held item (rec+20 = index + 1 into the body's weapons; 0 = none)
                    let it = u32_at(if k < 0.5 { ba } else { bb }, a.rec + 20) as usize;
                    let keep = body.equipped;
                    body.equipped = (it > 0 && it <= body.weapons.len()).then(|| it - 1);
                    // s31 cs31: the scene's lights at the actor's chest
                    let lights = rig.map(|r| r.actor(cur_shot, ai, a.look == -1, p.pos + Vec3::Y * (a.height * 0.78), cam, fwd));
                    if rig.is_some() && a.bones >= 40 && (c - cam).length_squared() < 900.0 {
                        // contact shadow on the ground the actor stands on (not while it is lifted off it)
                        let (f, spread) = body.footprint();
                        let w = model.transform_point3(f);
                        if f.y > -0.3 && f.y < 0.45 {
                            let k = (1.0 - f.y.max(0.0) / 0.45).clamp(0.2, 1.0);
                            unsafe { crate::graphics::draw_contact_shadow(Vec3::new(w.x, p.pos.y + 0.025, w.z), (0.32 + spread).clamp(0.4, 0.95), 0.62 * k) };
                            t += 10;
                        }
                    }
                    t += unsafe { crate::graphics::draw_skinned_lit(body, model, lights.as_ref()) };
                    body.equipped = keep;
                    d += body.draws.len() as u32;
                }
                ACT_US.store((now_us() - t_act) as u32, core::sync::atomic::Ordering::Relaxed);
                (t, d)
            };
            let mut overlay = || unsafe { ui_draw.draw(ui, &quads) };
            let bar_px = if rig.is_some() { bar as i32 } else { 0 };
            renderer.draw_cs(eye, fwd, up, fov, world, props, rig.map(|r| &r.mood), bar_px, &mut draw_actors, &mut overlay)
        };
        let _ = t_pose;
        tris = tris.max(renderer.stats.prop_tris);
        draws = draws.max(renderer.stats.batches);
        pose_us_max = pose_us_max.max(pose_us);
        sum_pose += pose_us; // s16 act16
        sum_build += renderer.stats.build_us as u64;
        {
            let g = &crate::graphics::GUARD;
            let us = g[3].load(core::sync::atomic::Ordering::Relaxed);
            gb_sum += us as u64;
            gb_max = gb_max.max(us);
            gb_tris_max = gb_tris_max.max(g[1].load(core::sync::atomic::Ordering::Relaxed));
        }
        sum_ge += renderer.stats.ge_us as u64;
        sum_tris += renderer.stats.tris as u64;
        tris_max = tris_max.max(tris);
        draws_max = draws_max.max(draws);
        shown_frames += 1;
        let tf = now_us();
        if shown_frames > 2 {
            frame_us_max = frame_us_max.max(tf - last_frame);
        }
        last_frame = tf;
        if in_burst {
            // s29 cs29: burst capture (QA only; bursts is empty otherwise)
            let (f, m) = free_kib();
            log(&format!("rtcs {name}: QA burst {} frame {burst_j} at t {t:.3} s (frame pair {fa}/{fb} k {k:.4}) eye {eye:?} free {f} KiB (largest {m} KiB)", burst_i + 1));
            let path = format!("ms0:/PSP/stilwater-qa-rtcs-{name}-b{}_{burst_j}.bmp\0", burst_i + 1);
            if m >= 80 {
                if let Ok(c) = core::ffi::CStr::from_bytes_with_nul(path.as_bytes()) {
                    unsafe { renderer.capture(c, shown) };
                }
            }
            burst_j += 1;
            if burst_j >= BURST_N {
                burst_i += 1;
                burst_j = 0;
            }
        } else if let (true, Some(_)) = (QA_AB, ab) {
            // s31 cs31: the old look of the QA shot just taken
            let s = &renderer.stats;
            log(&format!("rtcs {name}: AB shot {qa_shot} OLD at {t:.2} s: tris {} (actors {}) draws {} binds {} cells {}, build {} us", s.tris, s.prop_tris, s.batches, s.tex_binds, s.cells, s.build_us));
            if free_kib().1 >= 80 {
                if let Ok(c) = core::ffi::CStr::from_bytes_with_nul(format!("ms0:/PSP/stilwater-qa-rtcs-{name}-{qa_shot}_old.bmp\0").as_bytes()) {
                    unsafe { renderer.capture(c, shown) };
                }
            }
            ab = None;
        } else if QA && qa_shot < qa_times.len() && t >= qa_times[qa_shot] {
            let (f, m) = free_kib();
            let s = &renderer.stats;
            log(&format!(
                "rtcs {name}: QA shot {} at {t:.2} s: shot {} eye {eye:?} fov {fov:.1}, tris {} (actors {}) draws {} binds {} cells {}, build {} us ge {} us, pose {pose_us} us, reads {} (max {} us, errors {}), free {f} KiB (largest {m} KiB), actors {} us (s32)",
                qa_shot + 1, u32_at(&st.buf[sa], 44) + 1, s.tris, s.prop_tris, s.batches, s.tex_binds, s.cells, s.build_us, s.ge_us, st.reads, st.read_us_max, st.errors, ACT_US.load(core::sync::atomic::Ordering::Relaxed)
            ));
            if streams {
                crate::world::ram_log(&format!("rtcs {name} shot {}", qa_shot + 1), unsafe { &*scene.world }, if scene.props.is_null() { None } else { Some(unsafe { &*scene.props }) });
            }
            // s29 cs29: city texture cache state (wanted big textures, of them uncached, nearest uncached m; slots)
            let g = &crate::graphics::GUARD;
            let gl = |i: usize| g[i].load(core::sync::atomic::Ordering::Relaxed);
            log(&format!("rtcs {name}: QA shot {} guard band v3: listed cells {} (tested tris {}), bad tris {}, clipped tris drawn {}, {} us (s31 cs31)", qa_shot + 1, gl(0), gl(4), gl(1), gl(2), gl(3)));
            log(&format!("rtcs {name}: QA shot {} gfx27 tex {:?} slots {:?} props tex {:?}", qa_shot + 1, unsafe { &*scene.world }.tex_diag, unsafe { &*scene.world }.texture_slots(), if scene.props.is_null() { None } else { Some(unsafe { &*scene.props }.tex_diag) }));
            let path = format!("ms0:/PSP/stilwater-qa-rtcs-{name}-{}.bmp\0", qa_shot + 1);
            // the capture needs a 272 KiB buffer: skip it (QA only) rather than run out of memory
            if m < 80 {
                log(&format!("rtcs {name}: QA shot {} skipped (largest {m} KiB < 80)", qa_shot + 1));
            } else if let Ok(c) = core::ffi::CStr::from_bytes_with_nul(path.as_bytes()) {
                unsafe { renderer.capture(c, shown) };
            }
            qa_shot += 1;
            if QA_AB {
                ab = Some(t);
            }
        }
    }
    crate::audio::stop_stream();
    renderer.gb_free(); // s31 cs31
    log(&format!("rtcs {name}: streamed {stream_cells} cells while playing (max {stream_us_max} us per frame)")); // s15 cine15
    log(&format!("rtcs {name}: clock stepped back {t_back} times, biggest step {:.1} ms (s29 cs29; QA bursts freeze it on purpose)", t_step_max * 1000.0));
    log(&format!("rtcs {name}: guard band CPU path avg {:.2} ms max {:.2} ms per frame, max {gb_tris_max} clipped source tris in a frame (s29 cs29)", gb_sum as f32 / shown_frames.max(1) as f32 / 1000.0, gb_max as f32 / 1000.0));
    let secs = (now_us() - t0) as f32 / 1e6;
    log(&format!(
        "rtcs {name}: {shown_frames} frames in {secs:.1} s ({:.1} fps, worst frame {} ms), max tris {tris_max} draws {draws_max} pose {pose_us_max} us, reads {} (max {} us, errors {})",
        shown_frames as f32 / secs.max(0.01), frame_us_max / 1000, st.reads, st.read_us_max, st.errors
    ));
    {
        // s16 act16: where the cutscene frame goes (averages over the played frames)
        let n = shown_frames.max(1) as u64;
        let ms = |v: u64| v as f32 / n as f32 / 1000.0;
        log(&format!(
            "perf16 rtcs {name}: avg frame {:.1} ms, pose {:.2} ms, list {:.2} ms, GE wait {:.2} ms, stream {:.2} ms, other {:.2} ms, {}k tris, kernel allocs/frame {:.1}",
            ms(now_us() - t_loop0), ms(sum_pose), ms(sum_build), ms(sum_ge), ms(sum_strm),
            ms((now_us() - t_loop0).saturating_sub(sum_build + sum_ge + sum_strm)), sum_tris / n / 1000,
            (crate::perf16::allocs() - allocs0) as f32 / n as f32
        ));
    }
    if let Some(p) = player.as_mut() {
        p.equipped = equipped;
    }
    drop(st);
    drop(looks);
    drop(hi_tex); // s31 cs31
    if let Some((path, true)) = resume {
        crate::audio::play_stream(&path, true);
    }
    Some(true)
}
