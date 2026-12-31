// SPDX-License-Identifier: Apache-2.0
//! s36 perf36: lighter index lists for bodies (lod.pak, tools/psp-pack lod36.rs has the format): the same vertices, fewer of
//! them. Skinned triangles are the dearest on the real PSP and the player alone has 4.7k. Used in the open world only, from the
//! distance on at which the list's error is under ERROR_PX of a pixel; menus, creator, stores' previews and cutscenes draw the
//! full bodies. No lod.pak, other counts than the body's, or STILWATER_PERF36_LOD_OLD build = full bodies.

use crate::skin35::Strips;
use crate::world::{Block, blocks, bytes};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use glam::Vec3;
use psp::sys::*;

const OFF: bool = option_env!("STILWATER_PERF36_LOD_OLD").is_some();
const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// QA A/B: full bodies while set.
pub static QA_FULL: AtomicBool = AtomicBool::new(false);
/// Largest error on the screen (pixels) and pixels a radian (272 lines, 60 degrees).
const ERROR_PX: f32 = 0.45;
const PX: f32 = 235.0;

pub struct Lod {
    data: Vec<Block>,
    levels: usize,
    draws: usize,
    /// index part, bytes from the start
    idx: usize,
}

struct Table(UnsafeCell<Vec<u8>>);
// main thread only
unsafe impl Sync for Table {}
static TABLE: Table = Table(UnsafeCell::new(Vec::new()));

struct Eye(UnsafeCell<Option<Vec3>>);
// main thread only
unsafe impl Sync for Eye {}
static EYE: Eye = Eye(UnsafeCell::new(None));
/// graphics.rs draw: the camera while the world's bodies are drawn, None after.
pub fn eye(at: Option<Vec3>) {
    unsafe { *EYE.0.get() = at };
}

fn u32_at(d: &[u8], a: usize) -> u32 {
    u32::from_le_bytes([d[a], d[a + 1], d[a + 2], d[a + 3]])
}

impl Lod {
    /// The lists for the body pak `name` with these (vertices, indices, draws).
    pub fn open(name: &str, counts: [u32; 3]) -> Option<Self> {
        if OFF {
            return None;
        }
        let table = unsafe { &*TABLE.0.get() };
        if !table.is_empty() && !table.chunks_exact(64).any(|e| e.starts_with(name.as_bytes()) && (name.len() == 32 || e[name.len()] == 0)) {
            return None; // (no list for it: no file opened)
        }
        let fd = [c"lod.pak", c"ms0:/PSP/GAME/StilwaterPSP/lod.pak"].iter().map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) }).find(|fd| fd.0 >= 0)?;
        let r = Self::read(fd, name, counts);
        unsafe { sceIoClose(fd) };
        r
    }
    fn read(fd: SceUid, name: &str, counts: [u32; 3]) -> Option<Self> {
        // the table once (64 bytes a body: one read for each would cost more than the lists)
        let table = unsafe { &mut *TABLE.0.get() };
        if table.is_empty() {
            let mut h = [0u8; 8];
            if !unsafe { crate::world::read_file(fd, 0, &mut h) } || &h[..4] != b"SWL1" {
                return None;
            }
            let mut t = alloc::vec![0u8; u32_at(&h, 4).min(256) as usize * 64];
            if !unsafe { crate::world::read_file(fd, 8, &mut t) } {
                return None;
            }
            *table = t;
        }
        for e in table.chunks_exact(64) {
            let n = e[..32].iter().position(|c| *c == 0).unwrap_or(32);
            if &e[..n] != name.as_bytes() {
                continue;
            }
            let v = |k: usize| u32_at(e, 32 + k * 4);
            let (size, levels, draws) = (v(1) as usize, v(5) as usize, v(4) as usize);
            if [v(2), v(3), v(4)] != counts || levels == 0 || levels > 4 || size > 512 * 1024 {
                crate::frontend::log(&alloc::format!("lod36 {name}: made for another body, full body used"));
                return None;
            }
            let idx = (levels * 4 + levels * draws * 12).next_multiple_of(16);
            let mut data = blocks(size);
            if idx >= size || !unsafe { crate::world::read_file(fd, v(0), &mut crate::world::bytes_mut(&mut data)[..size]) } {
                return None;
            }
            let me = Self { data, levels, draws, idx };
            for l in 0..levels {
                for k in 0..draws {
                    let (first, s, _) = me.draw(l, k);
                    if idx + (first as usize + s.strips as usize + s.strip_idx as usize + s.tail as usize) * 2 > size {
                        return None;
                    }
                }
            }
            unsafe { sceKernelDcacheWritebackRange(me.data.as_ptr().cast(), size as u32) };
            return Some(me);
        }
        None
    }
    /// The lightest list good enough at `at` (None = the full body).
    pub fn pick(&self, at: Vec3) -> Option<usize> {
        self.pick_px(at, ERROR_PX)
    }
    fn pick_px(&self, at: Vec3, px: f32) -> Option<usize> {
        let eye = unsafe { *EYE.0.get() }?;
        if QA && QA_FULL.load(Relaxed) {
            return None;
        }
        // the body's nearest point, about
        let d = (at + Vec3::Y - eye).length() - 0.6;
        (0..self.levels).rev().find(|&l| u32_at(bytes(&self.data), l * 4) as f32 * 1.0e-6 * PX < px * d)
    }
    /// Draw `k` of level `l`: (first index, strips, triangles).
    #[inline]
    pub fn draw(&self, l: usize, k: usize) -> (u32, Strips, u32) {
        let a = self.levels * 4 + (l * self.draws + k) * 12;
        let b = bytes(&self.data);
        let s = |o: usize| u16::from_le_bytes([b[a + o], b[a + o + 1]]);
        (u32_at(b, a), Strips { strips: s(4), strip_idx: s(6), tail: s(8) }, s(10) as u32)
    }
    pub fn indices(&self) -> *const u16 {
        unsafe { self.data.as_ptr().cast::<u8>().add(self.idx).cast() }
    }
}
