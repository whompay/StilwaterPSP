// SPDX-License-Identifier: Apache-2.0
//! SWP1 video player: low-res pre-rendered movies streamed from the
//! Memory Stick (tools/video/swp.py writes them; the format is described there).
//! 8-bit indexed frames with an RGB565 palette (new palette at every scene cut / ~2 s),
//! each frame = run ops against the previous one (keep / literal / fill), raw-deflated.
//! The decoded index image IS the GE texture (CLUT8): no colour conversion on the CPU.
//! RAM: index image w*h + ops buffer ~w*h + one compressed frame + 11 KB inflater.

use alloc::{boxed::Box, vec, vec::Vec};
use core::ffi::c_void;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};
use miniz_oxide::inflate::TINFLStatus;
use psp::sys::*;

use crate::world::{Block, blocks, bytes};

/// NUL-terminated path for the sce* calls.
fn cpath(path: &str) -> [u8; 160] {
    let mut p = [0u8; 160];
    let n = path.len().min(159);
    p[..n].copy_from_slice(&path.as_bytes()[..n]);
    p
}

/// Whole file into RAM (small files).
pub fn read_all(path: &str) -> Option<Vec<u8>> {
    unsafe {
        let p = cpath(path);
        let fd = sceIoOpen(p.as_ptr(), IoOpenFlags::RD_ONLY, 0);
        if fd.0 < 0 {
            return None;
        }
        let len = sceIoLseek32(fd, 0, IoWhence::End);
        sceIoLseek32(fd, 0, IoWhence::Set);
        let mut v = vec![0u8; len.max(0) as usize];
        let got = sceIoRead(fd, v.as_mut_ptr().cast(), v.len() as u32);
        sceIoClose(fd);
        (got as usize == v.len()).then_some(v)
    }
}

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

#[repr(C, align(16))]
struct Palette([u16; 256]);

/// GE sprite vertex: TEXTURE_16BIT | VERTEX_16BIT | TRANSFORM_2D.
#[repr(C)]
#[derive(Clone, Copy)]
struct SV {
    u: i16,
    v: i16,
    x: i16,
    y: i16,
    z: i16,
}

pub struct Video {
    fd: SceUid,
    pub w: u32,
    pub h: u32,
    pub frame_us: u32,
    pub frames: u32,
    pub looping: bool,
    index: Vec<(u32, u32)>,
    /// Frame currently in `img` (-1 = none yet).
    pub cur: i32,
    img: Vec<Block>,
    pal: Box<Palette>,
    rec: Vec<u8>,
    ops: Vec<u8>,
    inflater: Box<DecompressorOxide>,
    pub bytes_read: u32,
    pub errors: u32,
}

impl Video {
    pub fn open(path: &str) -> Option<Self> {
        Self::open_within(path, usize::MAX)
    }

    /// RAM this video needs once open (index image + ops + largest record + inflater + index).
    fn need(w: u32, h: u32, frames: u32, max_rec: usize) -> usize {
        let n = (w * h) as usize;
        n + (n + n / 16 + 4096) + max_rec + 16 + core::mem::size_of::<DecompressorOxide>() + frames as usize * 8 + 512
    }

    /// s8 (cine8): like `open`, but gives up (None, nothing allocated past the index) when the
    /// biggest free block is smaller than the buffers plus `reserve` bytes (in game RAM is tight:
    /// a failed allocation would abort). `usize::MAX` = no check.
    pub fn open_within(path: &str, reserve: usize) -> Option<Self> {
        unsafe {
            let p = cpath(path);
            let fd = sceIoOpen(p.as_ptr(), IoOpenFlags::RD_ONLY, 0);
            if fd.0 < 0 {
                return None;
            }
            let mut hd = [0u8; 32];
            sceIoRead(fd, hd.as_mut_ptr().cast(), 32);
            if &hd[0..4] != b"SWP1" {
                sceIoClose(fd);
                return None;
            }
            let (w, h) = (u16_at(&hd, 4) as u32, u16_at(&hd, 6) as u32);
            let (frame_us, frames, io, flags) = (u32_at(&hd, 8), u32_at(&hd, 12), u32_at(&hd, 16), u32_at(&hd, 20));
            let mut raw = vec![0u8; frames as usize * 8];
            sceIoLseek32(fd, io as i32, IoWhence::Set);
            sceIoRead(fd, raw.as_mut_ptr().cast(), raw.len() as u32);
            let index: Vec<(u32, u32)> = (0..frames as usize).map(|k| (u32_at(&raw, k * 8), u32_at(&raw, k * 8 + 4))).collect();
            let max_rec = index.iter().map(|i| i.1).max().unwrap_or(0) as usize;
            if reserve != usize::MAX {
                let need = Self::need(w, h, frames, max_rec);
                let free = sceKernelMaxFreeMemSize() as usize;
                if free < need + reserve {
                    sceIoClose(fd);
                    crate::frontend::log(&alloc::format!("video: {path} needs {} KiB, largest free block {} KiB - not played", need / 1024, free / 1024));
                    return None;
                }
            }
            let n = (w * h) as usize;
            let mut img = blocks(n);
            core::ptr::write_bytes(img.as_mut_ptr().cast::<u8>(), 0, n);
            Some(Self {
                fd,
                w,
                h,
                frame_us,
                frames,
                looping: flags & 1 != 0,
                index,
                cur: -1,
                img,
                pal: Box::new(Palette([0; 256])),
                rec: vec![0u8; max_rec + 16],
                ops: vec![0u8; n + n / 16 + 4096],
                inflater: Box::new(DecompressorOxide::new()),
                bytes_read: 0,
                errors: 0,
            })
        }
    }

    pub fn duration_us(&self) -> u64 {
        self.frames as u64 * self.frame_us as u64
    }

    /// Frame for a clock in microseconds (wraps for looping videos, clamps otherwise).
    pub fn frame_at(&self, us: u64) -> u32 {
        let f = (us / self.frame_us.max(1) as u64) as u32;
        if self.looping { f % self.frames.max(1) } else { f.min(self.frames.saturating_sub(1)) }
    }

    /// Decode forward to frame `target` (at most `budget` frames this call; restarts at
    /// frame 0 when a looping video wraps). Returns true if the image changed.
    pub fn seek(&mut self, target: u32, budget: u32) -> bool {
        let target = target.min(self.frames.saturating_sub(1)) as i32;
        if target < self.cur {
            self.cur = -1; // wrapped: frame 0 is a key frame (palette + all literals)
        }
        let mut changed = false;
        let mut n = 0;
        while self.cur < target && n < budget {
            self.decode(self.cur + 1);
            self.cur += 1;
            n += 1;
            changed = true;
        }
        changed
    }

    fn decode(&mut self, k: i32) {
        let (off, size) = self.index[k as usize];
        unsafe {
            sceIoLseek32(self.fd, off as i32, IoWhence::Set);
            let got = sceIoRead(self.fd, self.rec.as_mut_ptr().cast(), size);
            if got != size as i32 {
                self.errors += 1;
                return;
            }
        }
        self.bytes_read += size;
        let r = &self.rec[..size as usize];
        let kind = r[0];
        let len = u32_at(r, 4) as usize;
        let mut p = 8;
        if kind & 1 != 0 {
            for i in 0..256 {
                self.pal.0[i] = u16_at(r, p + i * 2);
            }
            p += 512;
        }
        let body = &r[p..p + len];
        let ops: &[u8] = if kind & 2 != 0 {
            *self.inflater = DecompressorOxide::new();
            let (st, _, out) = decompress(&mut self.inflater, body, &mut self.ops, 0, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
            if st != TINFLStatus::Done {
                self.errors += 1;
                return;
            }
            &self.ops[..out]
        } else {
            body
        };
        let n = (self.w * self.h) as usize;
        let img = unsafe { core::slice::from_raw_parts_mut(self.img.as_mut_ptr().cast::<u8>(), n) };
        let (mut i, mut o) = (0usize, 0usize);
        while i < ops.len() && o < n {
            let c = ops[i];
            i += 1;
            let mut m = (c & 63) as usize + 1;
            if c & 63 == 63 {
                m = u16_at(ops, i) as usize + 64;
                i += 2;
            }
            let m = m.min(n - o);
            match c >> 6 {
                0 => {
                    img[o..o + m].copy_from_slice(&ops[i..i + m]);
                    i += m;
                }
                2 => {
                    img[o..o + m].fill(ops[i]);
                    i += 1;
                }
                _ => {}
            }
            o += m;
        }
        if o != n {
            self.errors += 1;
        }
    }

    /// Draw the current frame at (x, y), `scale` x (inside an open display list, 2D).
    pub unsafe fn draw(&self, x: f32, y: f32, scale: f32, color: u32) {
        if self.cur < 0 {
            return;
        }
        unsafe {
            let img = bytes(&self.img).as_ptr();
            sceKernelDcacheWritebackRange(img.cast(), self.w * self.h);
            sceKernelDcacheWritebackRange(self.pal.0.as_ptr().cast(), 512);
            sceGuDisable(GuState::DepthTest);
            sceGuDisable(GuState::Blend);
            sceGuDisable(GuState::AlphaTest);
            sceGuDisable(GuState::Fog);
            sceGuDisable(GuState::Lighting);
            sceGuEnable(GuState::Texture2D);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgb);
            sceGuColor(color);
            if scale == 1.0 {
                sceGuTexFilter(TextureFilter::Nearest, TextureFilter::Nearest);
            } else {
                sceGuTexFilter(TextureFilter::Linear, TextureFilter::Linear);
            }
            sceGuTexWrap(GuTexWrapMode::Clamp, GuTexWrapMode::Clamp);
            sceGuTexScale(1.0, 1.0);
            sceGuTexOffset(0.0, 0.0);
            sceGuClutMode(ClutPixelFormat::Psm5650, 0, 0xff, 0);
            sceGuClutLoad(256 * 2 / 32, self.pal.0.as_ptr().cast());
            sceGuTexMode(TexturePixelFormat::PsmT8, 0, 0, 0);
            let pot = |v: u32| v.next_power_of_two() as i32;
            sceGuTexImage(MipmapLevel::None, pot(self.w), pot(self.h), self.w as i32, img.cast());
            sceGuTexFlush();
            // 32-texel strips (the GE texture cache likes narrow sprites)
            let strips = self.w.div_ceil(32) as usize;
            let v = sceGuGetMemory((strips * 2 * core::mem::size_of::<SV>()) as i32) as *mut SV;
            for s in 0..strips {
                let u0 = (s * 32) as i16;
                let u1 = ((s + 1) * 32).min(self.w as usize) as i16;
                let sx = |u: i16| (x + u as f32 * scale) as i16;
                *v.add(s * 2) = SV { u: u0, v: 0, x: sx(u0), y: y as i16, z: 0 };
                *v.add(s * 2 + 1) = SV { u: u1, v: self.h as i16, x: sx(u1), y: (y + self.h as f32 * scale) as i16, z: 0 };
            }
            sceGuDrawArray(GuPrimitive::Sprites, VertexType::TEXTURE_16BIT | VertexType::VERTEX_16BIT | VertexType::TRANSFORM_2D, (strips * 2) as i32, core::ptr::null(), v as *const c_void);
            sceGuDisable(GuState::Texture2D);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            sceIoClose(self.fd);
        }
    }
}
