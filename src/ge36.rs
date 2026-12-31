// SPDX-License-Identifier: Apache-2.0
//! s36 perf36: fewer GE commands for the city, near walls, church and store loops, the same primitives and vertices.
//!
//! The strip paks (s35) draw every quadrant / LOD segment on its own (467 -> 755 draws). A 'draw' there was VTYPE, BASE, IADDR,
//! BASE, VADDR and its PRIMs, although most neighbours are parts of ONE batch. `Emit` writes the words itself and leaves out what
//! the GE already holds: vertex type and base once, VADDR once per record, IADDR only where the indices are not simply the next
//! ones; plain groups that follow each other in memory become one PRIM. A texture bind sends only the registers that differ and
//! one texture flush (sceGuTexMode / sceGuTexImage: one each, up to 6 a bind).
//! Paks that went through psp-pack chunk36.rs: big groups are drawn piece by piece, without the pieces that lie outside the view
//! or face away (half of the triangles of a view did). STILWATER_PERF36_CUT_OLD build = every piece.
//! STILWATER_PERF36_LIST_OLD build = the s35 loops. QA_OLD = the same at run time (pairs of one frame in one run).

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use glam::{Vec3, Vec4};
use psp::sys::*;

const OFF: bool = option_env!("STILWATER_PERF36_LIST_OLD").is_some();
const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// QA A/B: the old loops while set.
pub static QA_OLD: AtomicBool = AtomicBool::new(false);
pub fn old() -> bool {
    OFF || (QA && QA_OLD.load(Relaxed))
}

const VTYPE: u32 = 0x12 << 24;
const BASE: u32 = 0x10 << 24;
const PRIM: u32 = 0x04 << 24;

/// Writes the display list directly. Lives inside one loop: whatever other code sent before is unknown to it.
pub struct Emit {
    p: *mut u32,
    vt: bool,
    base: u32,
    va: u32,
    /// where the GE's index pointer stands
    ia: u32,
    /// index count of the last word written, if that is a PRIM of plain triangles (0 = it is not)
    tri: u32,
    mode: u32,
    clut: u32,
    lv: u32,
    /// the list is not running yet: the last PRIM may still grow (cutscenes run theirs while it is written)
    join: bool,
    cut: Cut,
    /// triangles of pieces left out (chunk36 paks)
    pub cut_tris: u32,
}

/// The view, for the pieces of psp-pack chunk36.rs (strips inside a group with a box and a facing of their own).
struct Cut {
    eye: Vec3,
    planes: *const [Vec4; 5],
    /// facing away counts (the GE culls back faces now)
    faces: bool,
    /// the record the numbers below are for
    centre: Vec3,
    half: Vec3,
    ready: bool,
    /// eye from the record's centre in 1/64 m (e64: / 127, for the facing axis), half size / 127 in 1/64 m; planes the
    /// record sticks out of, in box units (1/127 of its half size), and which corner of a box lies farthest inside each
    e64: Vec3,
    r64: Vec3,
    h64: Vec3,
    p: [[f32; 4]; 5],
    pick: [[u32; 3]; 5],
    n: usize,
}
const CUT_OFF: bool = option_env!("STILWATER_PERF36_CUT_OLD").is_some();
/// QA A/B: every piece drawn while set.
pub static QA_NOCUT: AtomicBool = AtomicBool::new(false);

impl Cut {
    #[inline(never)]
    unsafe fn prepare(&mut self) {
        self.ready = true;
        self.r64 = (self.eye - self.centre) * 64.0;
        self.e64 = self.r64 * (1.0 / 127.0);
        self.h64 = self.half * (64.0 / 127.0);
        self.n = 0;
        let (c, h) = (self.centre, self.half);
        let s = h * (1.0 / 127.0);
        for p in unsafe { &*self.planes } {
            let d = p.x * c.x + p.y * c.y + p.z * c.z + p.w;
            if d > p.x.abs() * h.x + p.y.abs() * h.y + p.z.abs() * h.z {
                continue;
            }
            self.p[self.n] = [p.x * s.x, p.y * s.y, p.z * s.z, d];
            self.pick[self.n] = [if p.x > 0.0 { 3 } else { 0 }, if p.y > 0.0 { 4 } else { 1 }, if p.z > 0.0 { 5 } else { 2 }];
            self.n += 1;
        }
    }
    /// Does any of piece `t` (16 bytes, see chunk36.rs) reach the picture?
    #[inline(always)]
    unsafe fn sees(&self, t: *const u8) -> bool {
        unsafe {
            let b = |k: usize| *t.add(k).cast::<i8>() as i32 as f32;
            // facing: only pieces the eye is behind
            let d = if self.faces { *t.add(14).cast::<i16>() as i32 as f32 - (b(10) * self.e64.x + b(11) * self.e64.y + b(12) * self.e64.z) } else { 0.0 };
            if d <= 1.0 && self.n == 0 {
                return true;
            }
            let x: [f32; 6] = [b(4), b(5), b(6), b(7), b(8), b(9)];
            if d > 1.0 {
                // largest distance eye .. box, per axis
                let far = |lo: f32, hi: f32, h: f32, e: f32| {
                    let (a, b) = (hi * h - e, e - lo * h);
                    if a > b { a } else { b }
                };
                let (u, v, w) = (far(x[0], x[3], self.h64.x, self.r64.x), far(x[1], x[4], self.h64.y, self.r64.y), far(x[2], x[5], self.h64.z, self.r64.z));
                // + 2: also nothing the GE could round to the front (a wall seen exactly from its edge)
                let s = (*t.add(13) as i32 + 2) as f32 * (1.0 / 255.0);
                // d > s * |(u, v, w)|, both sides positive
                if d * d > s * s * (u * u + v * v + w * w) {
                    return false;
                }
            }
            for k in 0..self.n {
                let p = self.p.get_unchecked(k);
                let c = self.pick.get_unchecked(k);
                if p[0] * *x.get_unchecked(c[0] as usize) + p[1] * *x.get_unchecked(c[1] as usize) + p[2] * *x.get_unchecked(c[2] as usize) + p[3] < 0.0 {
                    return false;
                }
            }
            true
        }
    }
}

impl Emit {
    /// `faces`: back faces are culled by the GE at the start of the loop (`faces` below on a change).
    pub unsafe fn new(eye: Vec3, planes: &[Vec4; 5], faces: bool) -> Self {
        let cut = Cut { eye, planes, faces, centre: Vec3::ZERO, half: Vec3::ZERO, ready: false, e64: Vec3::ZERO, r64: Vec3::ZERO, h64: Vec3::ZERO, p: [[0.0; 4]; 5], pick: [[0; 3]; 5], n: 0 };
        Self { cut, cut_tris: 0, join: unsafe { sce_gu_deferred() }, p: unsafe { sce_gu_cursor() }, vt: false, base: u32::MAX, va: u32::MAX, ia: u32::MAX, tri: 0, mode: u32::MAX, clut: 0, lv: 0 }
    }
    #[inline(always)]
    unsafe fn put(&mut self, w: u32) {
        unsafe {
            self.p.write_volatile(w);
            self.p = self.p.add(1);
        }
    }
    /// Give the list back to the sceGu functions; `back` after them.
    pub unsafe fn out(&mut self) {
        unsafe { sce_gu_advance(self.p) };
        self.tri = 0;
    }
    /// `back` after code that drew something: vertex type and pointers are not known any more.
    pub unsafe fn back_drawn(&mut self) {
        (self.vt, self.va, self.ia) = (false, u32::MAX, u32::MAX);
        unsafe { self.back() };
    }
    pub unsafe fn back(&mut self) {
        self.p = unsafe { sce_gu_cursor() };
        self.base = u32::MAX;
    }
    /// A texture: `texture`, one `level` per mip level (biggest first), `texture_end` (one flush).
    #[inline]
    pub unsafe fn texture(&mut self, bpp4: bool, levels: u32, clut: *const u8) {
        self.tri = 0;
        self.lv = 0;
        unsafe {
            let mode = (levels - 1) << 17 | bpp4 as u32;
            if mode != self.mode {
                self.mode = mode;
                self.put(0xc2 << 24 | (levels - 1) << 16 | 1);
                self.put(0xc3 << 24 | if bpp4 { TexturePixelFormat::PsmT4 } else { TexturePixelFormat::PsmT8 } as u32);
            }
            // (the same texture solid and cut-out: its colour table is still loaded)
            if self.clut != clut as u32 | bpp4 as u32 {
                self.clut = clut as u32 | bpp4 as u32;
                self.put(0xb0 << 24 | clut as u32 & 0xff_ffff);
                self.put(0xb1 << 24 | (clut as u32 >> 8) & 0xf_0000);
                self.put(0xc4 << 24 | if bpp4 { 2 } else { 32 });
            }
        }
    }
    #[inline]
    pub unsafe fn level(&mut self, w: u32, h: u32, bw: u32, at: *const u8) {
        let l = self.lv << 24;
        self.lv += 1;
        unsafe {
            self.put((0xa0 << 24) + l | at as u32 & 0xff_ffff);
            self.put((0xa8 << 24) + l | (at as u32 >> 8) & 0xf_0000 | bw);
            self.put((0xb8 << 24) + l | (31 - h.leading_zeros()) << 8 | (31 - w.leading_zeros()));
        }
    }
    #[inline]
    pub unsafe fn texture_end(&mut self) {
        unsafe { self.put(0xcb << 24) };
    }
    pub fn faces(&mut self, on: bool) {
        self.cut.faces = on;
    }
    pub unsafe fn model(&mut self, m: &ScePspFMatrix4, centre: Vec3, half: Vec3) {
        self.tri = 0;
        (self.cut.centre, self.cut.half, self.cut.ready) = (centre, half, false);
        unsafe {
            self.put(0x3a << 24);
            let f = m as *const _ as *const u32;
            for i in 0..4 {
                for j in 0..3 {
                    self.put(0x3b << 24 | *f.add(i * 4 + j) >> 8);
                }
            }
        }
    }
    pub unsafe fn uv(&mut self, s: f32) {
        self.tri = 0;
        unsafe {
            self.put(0x48 << 24 | s.to_bits() >> 8);
            self.put(0x49 << 24 | s.to_bits() >> 8);
        }
    }
    #[inline(always)]
    unsafe fn set_base(&mut self, a: u32) {
        let b = (a >> 8) & 0xf_0000;
        if b != self.base {
            self.base = b;
            unsafe { self.put(BASE | b) };
        }
    }
    /// The GE's index pointer to `at`.
    #[inline(always)]
    unsafe fn goto(&mut self, at: u32) {
        if self.ia != at {
            self.tri = 0;
            unsafe {
                self.set_base(at);
                self.put(0x02 << 24 | at & 0xff_ffff);
            }
        }
    }
    /// One index group (skin35.rs `world_draw`).
    pub unsafe fn draw(&mut self, strips: bool, idx: *const u16, count: u32, verts: *const u8) {
        const VT: VertexType = VertexType::TEXTURE_16BIT.union(VertexType::COLOR_5650).union(VertexType::VERTEX_16BIT).union(VertexType::INDEX_16BIT);
        unsafe {
            if !self.vt {
                self.vt = true;
                self.put(VTYPE | VT.bits() as u32);
            }
            if self.va != verts as u32 {
                self.va = verts as u32;
                self.tri = 0;
                self.set_base(verts as u32);
                self.put(0x01 << 24 | verts as u32 & 0xff_ffff);
            }
            let last = if strips { *idx.add(count as usize - 1) } else { 0 };
            if last < 0xf000 {
                self.goto(idx as u32);
                if self.tri != 0 && self.join && self.tri + count < 0xffff {
                    self.tri += count;
                    self.p.sub(1).write_volatile(PRIM | 3 << 16 | self.tri);
                } else {
                    self.tri = count;
                    self.put(PRIM | 3 << 16 | count);
                }
                self.ia = idx as u32 + count * 2;
            } else {
                let mut w = idx.add(count as usize - 1 - (last & 0xfff) as usize);
                let mark = *w.sub(1);
                if mark >= 0xf000 && !CUT_OFF && !(QA && QA_NOCUT.load(Relaxed)) {
                    return self.pieces(idx, w, (mark & 0xfff) as usize);
                }
                self.goto(idx as u32);
                self.tri = 0;
                let end = idx.add(count as usize - 1);
                let (mut p, mut at) = (self.p, 0);
                while w < end {
                    let v = *w as u32;
                    w = w.add(1);
                    // a strip, or (0x8000) the single triangles
                    p.write_volatile(if v & 0x8000 == 0 { PRIM | 4 << 16 | v } else { PRIM | (3 << 16) - 0x8000 + v });
                    p = p.add(1);
                    at += v & 0x7fff;
                }
                self.p = p;
                let at = idx as u32 + at * 2;
                self.ia = at;
            }
            let p = sce_gu_advance(self.p);
            if p != self.p {
                (self.p, self.tri, self.base) = (p, 0, u32::MAX); // the list goes on in the other half
            }
        }
    }
}

impl Emit {
    /// The pieces of a group that reach the picture (the GE's index pointer stands at `idx`, `w` = the group's PRIM words).
    unsafe fn pieces(&mut self, idx: *const u16, mut w: *const u16, n: usize) {
        unsafe {
            if !self.cut.ready {
                self.cut.prepare();
            }
            self.tri = 0;
            let mut t = w.sub(1 + n * 8).cast::<u8>();
            let mut at = idx as u32;
            for _ in 0..n {
                let (prims, len) = (*t as usize, *t.add(2).cast::<u16>() as u32 * 2);
                if self.cut.sees(t) || (CENSUS && find::keep(self.cut.centre, t)) {
                    if self.ia != at {
                        self.set_base(at);
                        self.put(0x02 << 24 | at & 0xff_ffff);
                    }
                    let mut p = self.p;
                    for k in 0..prims {
                        let v = *w.add(k) as u32;
                        p.write_volatile(if v & 0x8000 == 0 { PRIM | 4 << 16 | v } else { PRIM | (3 << 16) - 0x8000 + v });
                        p = p.add(1);
                    }
                    self.p = p;
                    self.ia = at + len;
                } else {
                    self.cut_tris += *t.add(1) as u32;
                }
                at += len;
                w = w.add(prims);
                t = t.add(16);
            }
            let p = sce_gu_advance(self.p);
            if p != self.p {
                (self.p, self.tri, self.base) = (p, 0, u32::MAX);
            }
        }
    }
    /// The visible groups (`segs`: bit s = group s) of a batch: `tab` = its index counts per group, `first` = its first index.
    #[inline]
    pub unsafe fn groups(&mut self, strips: bool, idx: *const u16, mut segs: u32, tab: *const u32, verts: *const u8) {
        unsafe {
            let (mut i, mut t) = (idx, tab);
            while segs != 0 {
                let n = *t;
                if segs & 1 != 0 {
                    self.draw(strips, i, n, verts);
                }
                i = i.add(n as usize);
                t = t.add(1);
                segs >>= 1;
            }
        }
    }
}

/// QA (census builds): which left-out piece changes a picture: only the pieces whose running number has digit `D` at place `P`
/// (hexadecimal) are left out (console.rs, view gfx212).
pub mod find {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    pub static P: AtomicU32 = AtomicU32::new(u32::MAX);
    pub static D: AtomicU32 = AtomicU32::new(0);
    pub static N: AtomicU32 = AtomicU32::new(0);
    /// 1 = log every piece left out
    pub static SAY: AtomicU32 = AtomicU32::new(0);
    pub unsafe fn keep(c: glam::Vec3, t: *const u8) -> bool {
        let n = N.fetch_add(1, Relaxed);
        if SAY.load(Relaxed) != 0 {
            let b = unsafe { core::slice::from_raw_parts(t, 16) };
            crate::frontend::log(&alloc::format!("find36 {n:x}: record {c:?} piece {b:02x?}"));
        }
        let p = P.load(Relaxed);
        p != u32::MAX && (n >> (p * 4)) & 15 != D.load(Relaxed)
    }
}

// ---------------------------------------------------------------- QA: STILWATER_QA_CENSUS36
/// What a finished list makes the GE do, per part of the picture (parts divided by NOP words, only in these builds).
pub const CENSUS: bool = QA && option_env!("STILWATER_QA_CENSUS36").is_some();
const PARTS: [&str; 10] = ["start", "walls", "church", "store", "city", "props", "sky+water", "player", "peds", "cars+hud"];

#[inline(always)]
pub unsafe fn part(k: i32) {
    if CENSUS {
        unsafe { sceGuSendCommandi(GeCommand::Nop, 0x360000 | k) };
    }
}

#[derive(Clone, Copy, Default)]
struct Part {
    cmds: u32,
    prims: u32,
    lists: u32,
    verts: u32,
    tris: u32,
    /// geometry pointers / vertex types, matrix words, texture registers, colour table loads, texture flushes, other
    geo: u32,
    mats: u32,
    texs: u32,
    cluts: u32,
    flush: u32,
    other: u32,
    /// words that set a register to the value it has
    same: u32,
    /// world triangles: facing away, wholly outside the picture, under half a pixel; pixels covered by the rest
    back: u32,
    out: u32,
    tiny: u32,
    px: f32,
    pxb: f32,
}

/// Walk the list at `start` like the GE (as gfx35.rs hash_list) and log one line per part.
pub unsafe fn census(name: &str, start: usize) {
    use glam::Mat4;
    if !CENSUS {
        return;
    }
    let mut ps = [Part::default(); PARTS.len()];
    let mut k = 0;
    let mut pc = start & 0x0fff_ffff;
    let mut have: alloc::vec::Vec<u32> = alloc::vec![u32::MAX; 256];
    let (mut base, mut va, mut ia, mut vt) = (0u32, 0usize, 0usize, 0u32);
    let (mut world, mut view, mut proj) = ([0f32; 12], [0f32; 12], [0f32; 16]);
    let (mut wn, mut vn, mut pn) = (0usize, 0usize, 0usize);
    let (mut cull, mut front) = (false, 0u32);
    let mut sent: alloc::vec::Vec<Vec4> = alloc::vec::Vec::with_capacity(4096);
    for _ in 0..400_000 {
        let w = unsafe { core::ptr::read_volatile((pc | 0x4000_0000) as *const u32) };
        pc += 4;
        let (c, v) = ((w >> 24) as usize, w & 0xff_ffff);
        if c == 0 && v >> 16 == 0x36 {
            k = (v & 0xff) as usize % PARTS.len();
            continue;
        }
        let p = &mut ps[k];
        p.cmds += 1;
        match c {
            0x01 | 0x02 | 0x10 | 0x12 => p.geo += 1,
            0x04 => p.prims += 1,
            0x2a..=0x41 => p.mats += 1,
            0xc4 => p.cluts += 1,
            0xcb => p.flush += 1,
            0x48 | 0x49 | 0xa0..=0xca => p.texs += 1,
            _ => p.other += 1,
        }
        if !matches!(c, 0x01 | 0x02 | 0x04 | 0x08 | 0x0a | 0x0b | 0x0c | 0x0f | 0x2a..=0x41 | 0xc4 | 0xcb) && have[c] == v {
            p.same += 1;
        }
        have[c] = v;
        let f = f32::from_bits(v << 8);
        match c {
            0x01 => va = (((base & 0xff_0000) << 8) | v) as usize,
            0x02 => ia = (((base & 0xff_0000) << 8) | v) as usize,
            0x10 => base = v,
            0x08 => pc = (((base & 0xff_0000) << 8) | v) as usize,
            0x12 => vt = v,
            0x1d => cull = v & 1 != 0,
            0x9b => front = v & 1,
            0x3a => wn = v as usize & 15,
            0x3c => vn = v as usize & 15,
            0x3e => pn = v as usize & 15,
            0x3b => {
                if wn < 12 { world[wn] = f }
                wn += 1;
            }
            0x3d => {
                if vn < 12 { view[vn] = f }
                vn += 1;
            }
            0x3f => {
                if pn < 16 { proj[pn] = f }
                pn += 1;
            }
            0x04 => {
                let (n, kind) = ((v & 0xffff) as usize, (v >> 16) & 7);
                p.verts += n as u32;
                p.lists += (kind == 3) as u32;
                let tris = match kind { 3 => n / 3, 4 | 5 => n.saturating_sub(2), 6 => n, _ => 0 };
                p.tris += tris as u32;
                let (tc, col, nr, po, wt, id, wc) = (vt & 3, (vt >> 2) & 7, (vt >> 5) & 3, (vt >> 7) & 3, (vt >> 9) & 3, (vt >> 11) & 3, ((vt >> 14) & 7) + 1);
                let sz = [0usize, 1, 2, 4];
                let (mut o, mut al) = (0usize, 1usize);
                let mut add = |s: usize, k: usize| {
                    if s > 0 {
                        o = o.next_multiple_of(s) + s * k;
                        al = al.max(s);
                    }
                };
                add(sz[wt as usize], wc as usize);
                add(sz[tc as usize], 2);
                add(match col { 0 => 0, 7 => 4, _ => 2 }, 1);
                add(sz[nr as usize], 3);
                add(sz[po as usize], 3);
                let size = o.next_multiple_of(al);
                let at = size - sz[po as usize] * 3;
                // world space geometry without bones: projected size
                if wt == 0 && po >= 2 && vt & (1 << 23) == 0 && matches!(kind, 3 | 4) && id != 1 {
                    let m34 = |m: &[f32; 12]| Mat4::from_cols(Vec4::new(m[0], m[1], m[2], 0.0), Vec4::new(m[3], m[4], m[5], 0.0), Vec4::new(m[6], m[7], m[8], 0.0), Vec4::new(m[9], m[10], m[11], 1.0));
                    let mvp = Mat4::from_cols_array(&proj) * m34(&view) * m34(&world);
                    sent.clear();
                    for i in 0..n {
                        let j = if id == 2 { unsafe { core::ptr::read_volatile((ia + i * 2) as *const u16) as usize } } else { i };
                        let q = va + j * size + at;
                        let g = |e: usize| unsafe { if po == 2 { core::ptr::read_volatile((q + e * 2) as *const i16) as f32 / 32768.0 } else { core::ptr::read_volatile((q + e * 4) as *const f32) } };
                        sent.push(mvp * Vec3::new(g(0), g(1), g(2)).extend(1.0));
                    }
                    for t in 0..tris {
                        let (a, b, c) = if kind == 3 { (sent[t * 3], sent[t * 3 + 1], sent[t * 3 + 2]) } else if t % 2 == 0 { (sent[t], sent[t + 1], sent[t + 2]) } else { (sent[t + 1], sent[t], sent[t + 2]) };
                        let off = |f: &dyn Fn(&Vec4) -> bool| f(&a) && f(&b) && f(&c);
                        if off(&|p| p.x > p.w) || off(&|p| p.x < -p.w) || off(&|p| p.y > p.w) || off(&|p| p.y < -p.w) || off(&|p| p.w < 0.05) {
                            p.out += 1;
                            continue;
                        }
                        // clip against w = 0.1 and the picture's edges, area of what is left
                        let mut poly = [Vec4::ZERO; 12];
                        let mut tmp = [Vec4::ZERO; 12];
                        poly[..3].copy_from_slice(&[a, b, c]);
                        let mut m = 3;
                        for e in 0..5 {
                            let d = |p: &Vec4| match e { 0 => p.w - 0.1, 1 => p.w - p.x, 2 => p.w + p.x, 3 => p.w - p.y, _ => p.w + p.y };
                            let mut o = 0;
                            for i in 0..m {
                                let (s, t) = (poly[i], poly[(i + 1) % m]);
                                let (ds, dt) = (d(&s), d(&t));
                                if ds >= 0.0 && o < 12 {
                                    tmp[o] = s;
                                    o += 1;
                                }
                                if (ds >= 0.0) != (dt >= 0.0) && o < 12 {
                                    tmp[o] = s + (t - s) * (ds / (ds - dt));
                                    o += 1;
                                }
                            }
                            core::mem::swap(&mut poly, &mut tmp);
                            m = o;
                        }
                        let sc = |p: &Vec4| (p.x / p.w * 240.0, -p.y / p.w * 136.0);
                        let mut area = 0.0;
                        for i in 1..m.max(2) - 1 {
                            let (a, b, c) = (sc(&poly[0]), sc(&poly[i]), sc(&poly[i + 1]));
                            area += ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)) * 0.5;
                        }
                        // 0x9b: 0 = counter-clockwise is the front (y down: clockwise = positive area here)
                        let is_back = cull && (if front == 0 { area > 0.0 } else { area < 0.0 });
                        if is_back {
                            p.back += 1;
                            p.pxb += area.abs();
                        } else {
                            p.px += area.abs();
                            p.tiny += (area.abs() < 0.5) as u32;
                        }
                    }
                }
                if id == 2 { ia += n * 2 } else { va += n * size }
            }
            0x0c => break,
            _ => {}
        }
    }
    let mut all = Part::default();
    for (n, p) in PARTS.iter().zip(&ps).chain(core::iter::once((&"ALL", &Part::default()))) {
        let p = if *n == "ALL" { &all } else { p };
        if p.cmds > 0 {
            crate::frontend::log(&alloc::format!("census36 {name} {n}: cmds {} prims {} (lists {}) verts {} tris {} | geo {} matrix {} tex {} clut {} flush {} other {} same {} | back {} out {} tiny {} px {:.0} (facing away {:.0})", p.cmds, p.prims, p.lists, p.verts, p.tris, p.geo, p.mats, p.texs, p.cluts, p.flush, p.other, p.same, p.back, p.out, p.tiny, p.px, p.pxb));
        }
        let q = *p;
        all = Part { cmds: all.cmds + q.cmds, prims: all.prims + q.prims, lists: all.lists + q.lists, verts: all.verts + q.verts, tris: all.tris + q.tris, geo: all.geo + q.geo, mats: all.mats + q.mats, texs: all.texs + q.texs, cluts: all.cluts + q.cluts, flush: all.flush + q.flush, other: all.other + q.other, same: all.same + q.same, back: all.back + q.back, out: all.out + q.out, tiny: all.tiny + q.tiny, px: all.px + q.px, pxb: all.pxb + q.pxb };
    }
}
