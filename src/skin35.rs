// SPDX-License-Identifier: Apache-2.0
//! s35 look35: skinned bodies cost the GE most per triangle (USER's real-PSP log: +3k ped triangles = +7 ms a frame, about
//! 2.2 us each, a city triangle 0.7-0.8). They were indexed triangle lists (3 vertices fetched, skinned with 8 weights and
//! lit per triangle; no vertex cache is known for the GE). Done once when a body is loaded, in place, no new files:
//! - strips: 1.5-1.7 vertices per triangle instead of 3 (one PRIM command per strip, the GE walks on through the indices);
//! - weights: a draw's used bones first, so the GE blends 5-8 weights instead of always 8, and a bone that stays in its slot
//!   from one draw to the next is not sent again.
//! Same triangles, same pictures. STILWATER_LOOK35_SKIN_OLD build = off.

use alloc::vec::Vec;
use psp::sys::*;

pub const OFF: bool = option_env!("STILWATER_LOOK35_SKIN_OLD").is_some();

/// How a draw's index range is used: strip indices, then single triangles, then the strip lengths. (0, 0) = plain list.
#[derive(Clone, Copy, Default)]
pub struct Strips {
    pub strips: u16,
    pub strip_idx: u16,
    pub tail: u16,
}

/// Turn a triangle list into strips in place. `None` fields (default) = left as it was.
pub fn stripify(idx: &mut [u16]) -> Strips {
    let nt = idx.len() / 3;
    if OFF || nt < 2 || nt > 8000 || idx.len() > 0xfff0 {
        return Strips::default();
    }
    let tris: Vec<[u16; 3]> = idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
    // directed edges, sorted
    let mut ed: Vec<(u32, u16)> = Vec::with_capacity(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            ed.push(((t[k] as u32) << 16 | t[(k + 1) % 3] as u32, i as u16));
        }
    }
    ed.sort_unstable();
    let mut used = alloc::vec![false; tris.len()];
    let mut seen = alloc::vec![0u16; tris.len()];
    let mut stamp = 0u16;
    // the free triangle with the directed edge a -> b: (triangle, its third corner)
    let next = |a: u16, b: u16, used: &[bool], seen: &[u16], stamp: u16| -> Option<(u16, u16)> {
        let key = (a as u32) << 16 | b as u32;
        let mut k = ed.partition_point(|e| e.0 < key);
        while k < ed.len() && ed[k].0 == key {
            let i = ed[k].1 as usize;
            if !used[i] && seen[i] != stamp {
                let t = &tris[i];
                let c = if t[0] == a && t[1] == b { t[2] } else if t[1] == a && t[2] == b { t[0] } else { t[1] };
                return Some((i as u16, c));
            }
            k += 1;
        }
        None
    };
    let nb: Vec<u8> = tris.iter().map(|t| (0..3).filter(|&k| next(t[(k + 1) % 3], t[k], &used, &seen, 1).is_some()).count() as u8).collect();
    let mut order: Vec<u16> = (0..tris.len() as u16).collect();
    order.sort_by_key(|&i| nb[i as usize]);
    let (mut out, mut lens, mut tail): (Vec<u16>, Vec<u16>, Vec<u16>) = (Vec::with_capacity(idx.len()), Vec::new(), Vec::new());
    let (mut cur, mut best): (Vec<u16>, Vec<u16>) = (Vec::new(), Vec::new());
    for &i in &order {
        if used[i as usize] {
            continue;
        }
        let t = tris[i as usize];
        best.clear();
        let mut rot = 0;
        for r in 0..4 {
            // r = 3: walk the best start again and take its triangles
            let k = if r < 3 { r } else { rot };
            stamp = stamp.wrapping_add(1);
            if stamp == 0 {
                seen.fill(0);
                stamp = 1;
            }
            cur.clear();
            cur.extend([t[k], t[(k + 1) % 3], t[(k + 2) % 3]]);
            seen[i as usize] = stamp;
            loop {
                let n = cur.len();
                let (a, b) = if n % 2 == 0 { (cur[n - 2], cur[n - 1]) } else { (cur[n - 1], cur[n - 2]) };
                let Some((j, c)) = next(a, b, &used, &seen, stamp) else { break };
                seen[j as usize] = stamp;
                cur.push(c);
            }
            if r < 3 && cur.len() > best.len() {
                core::mem::swap(&mut cur, &mut best);
                rot = k;
            }
        }
        for (u, &s) in used.iter_mut().zip(&seen) {
            *u |= s == stamp;
        }
        if cur.len() == 3 {
            tail.extend_from_slice(&cur);
        } else {
            lens.push(cur.len() as u16);
            out.extend_from_slice(&cur);
        }
    }
    if out.is_empty() || out.len() + tail.len() + lens.len() > idx.len() {
        return Strips::default();
    }
    if option_env!("STILWATER_QA_BITMAP").is_some() && !same(&tris, &out, &lens, &tail) {
        crate::frontend::log("skin35: STRIPS DIFFER FROM THE LIST");
        return Strips::default();
    }
    let r = Strips { strips: lens.len() as u16, strip_idx: out.len() as u16, tail: tail.len() as u16 };
    for (d, s) in idx.iter_mut().zip(out.iter().chain(&tail).chain(&lens)) {
        *d = *s;
    }
    r
}

/// QA: the strips hold exactly the list's triangles, same winding (order-free sum of hashes of the rotated triangles).
fn same(tris: &[[u16; 3]], out: &[u16], lens: &[u16], tail: &[u16]) -> bool {
    let h = |a: u16, b: u16, c: u16| {
        let (a, b, c) = if a < b && a < c { (a, b, c) } else if b < c { (b, c, a) } else { (c, a, b) };
        ((a as u64) << 32 | (b as u64) << 16 | c as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23).wrapping_mul(0xd6e8_feb8_6659_fd93)
    };
    let want = tris.iter().fold(0u64, |s, t| s.wrapping_add(h(t[0], t[1], t[2])));
    let (mut got, mut n, mut at) = (0u64, 0, 0);
    for &l in lens {
        for k in 0..l as usize - 2 {
            let s = &out[at + k..at + k + 3];
            got = got.wrapping_add(if k % 2 == 0 { h(s[0], s[1], s[2]) } else { h(s[1], s[0], s[2]) });
            n += 1;
        }
        at += l as usize;
    }
    for t in tail.chunks_exact(3) {
        got = got.wrapping_add(h(t[0], t[1], t[2]));
        n += 1;
    }
    n == tris.len() && got == want
}

/// Used weight columns first (32-byte vertices, weights at 0..8), slots kept from the draw before where possible.
/// Returns the number of weights the GE has to blend; unused slots get bone 255.
pub fn weights(verts: &mut [u8], bones: &mut [u8; 8], prev: &[u8; 8]) -> u8 {
    if OFF {
        return 8;
    }
    let mut mask = 0u8;
    for v in verts.chunks_exact(32) {
        for (k, w) in v[..8].iter().enumerate() {
            mask |= ((*w != 0) as u8) << k;
        }
    }
    let n = (mask.count_ones() as usize).max(5); // (1..4 weights would need another vertex layout)
    let mut from = [255u8; 8]; // new slot -> old column
    let mut left = mask;
    for k in 0..n {
        if let Some(c) = (0..8).find(|&c| left & (1 << c) != 0 && bones[c] == prev[k]) {
            from[k] = c as u8;
            left &= !(1 << c);
        }
    }
    for k in 0..n {
        if from[k] == 255 && left != 0 {
            let c = left.trailing_zeros();
            from[k] = c as u8;
            left &= left - 1;
        }
    }
    let old = *bones;
    *bones = from.map(|c| if c == 255 { 255 } else { old[c as usize] });
    for v in verts.chunks_exact_mut(32) {
        let w: [u8; 8] = [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]];
        for (d, c) in v[..8].iter_mut().zip(from) {
            *d = if c == 255 { 0 } else { w[c as usize] };
        }
    }
    n as u8
}

pub fn weight_type(n: u8) -> VertexType {
    match n {
        5 => VertexType::WEIGHTS5,
        6 => VertexType::WEIGHTS6,
        7 => VertexType::WEIGHTS7,
        _ => VertexType::WEIGHTS8,
    }
}

/// Draw a range prepared by `stripify` (`count` = its original length).
pub unsafe fn draw(s: &Strips, vt: VertexType, count: u32, idx: *const u16, verts: *const core::ffi::c_void) {
    unsafe {
        if s.strips == 0 {
            sceGuDrawArray(GuPrimitive::Triangles, vt, count as i32, idx.cast(), verts);
            return;
        }
        let lens = idx.add(s.strip_idx as usize + s.tail as usize);
        // the GE goes on through the index list from one PRIM to the next
        for k in 1..s.strips as usize {
            if k == 1 {
                sceGuSendCommandi(GeCommand::VertexType, vt.bits());
                sceGuSendCommandi(GeCommand::Base, (idx as u32 >> 8) as i32 & 0xf0000);
                sceGuSendCommandi(GeCommand::Iaddr, idx as i32 & 0xff_ffff);
                sceGuSendCommandi(GeCommand::Base, (verts as u32 >> 8) as i32 & 0xf0000);
                sceGuSendCommandi(GeCommand::Vaddr, verts as i32 & 0xff_ffff);
            }
            sceGuSendCommandi(GeCommand::Prim, (GuPrimitive::TriangleStrip as i32) << 16 | *lens.add(k - 1) as i32);
        }
        let last = *lens.add(s.strips as usize - 1) as i32;
        let end = s.strip_idx as usize - last as usize;
        sceGuDrawArray(GuPrimitive::TriangleStrip, vt, last, idx.add(end).cast(), verts);
        if s.tail > 0 {
            sceGuDrawArray(GuPrimitive::Triangles, VertexType::empty() /* unchanged */, s.tail as i32, idx.add(s.strip_idx as usize).cast(), verts);
        }
    }
}

// ---- world paks (psp-pack strip35.rs): a group of indices = plain triangle list, or
// [strip indices][single triangles] .. [PRIM words: strip length | 0x8000 + index count of the singles][0xF000 | words]

/// Pak header flag: relit (as graphics.rs L34_FLAG) + strips.
pub const PAK_FLAG: u32 = 0x3533_4c31;
const MARK: u16 = 0xf000;

/// Draw one group (`idx` = its first index, `count` as in the pak's tables). `strips` = the pak has the flag.
#[inline]
pub unsafe fn world_draw(strips: bool, idx: *const u16, count: u32, verts: *const u8) {
    const VT: VertexType = VertexType::TEXTURE_16BIT.union(VertexType::COLOR_5650).union(VertexType::VERTEX_16BIT).union(VertexType::INDEX_16BIT);
    unsafe {
        let last = if strips { *idx.add(count as usize - 1) } else { 0 };
        if last < MARK {
            sceGuDrawArray(GuPrimitive::Triangles, VT, count as i32, idx.cast(), verts.cast());
            return;
        }
        let n = (last & 0xfff) as usize;
        let mut w = idx.add(count as usize - 1 - n);
        sceGuSendCommandi(GeCommand::VertexType, VT.bits());
        sceGuSendCommandi(GeCommand::Base, (idx as u32 >> 8) as i32 & 0xf0000);
        sceGuSendCommandi(GeCommand::Iaddr, idx as i32 & 0xff_ffff);
        sceGuSendCommandi(GeCommand::Base, (verts as u32 >> 8) as i32 & 0xf0000);
        sceGuSendCommandi(GeCommand::Vaddr, verts as i32 & 0xff_ffff);
        // the GE goes on through the index list from one PRIM to the next
        for _ in 1..n {
            let v = *w as i32;
            sceGuSendCommandi(GeCommand::Prim, if v & 0x8000 == 0 { (GuPrimitive::TriangleStrip as i32) << 16 | v } else { (GuPrimitive::Triangles as i32) << 16 | (v & 0x7fff) });
            w = w.add(1);
        }
        let v = *w as i32;
        sceGuDrawArray(if v & 0x8000 == 0 { GuPrimitive::TriangleStrip } else { GuPrimitive::Triangles }, VertexType::empty(), v & 0x7fff, core::ptr::null(), core::ptr::null());
    }
}

/// The triangles of a group: f(number inside the group, corners in the list's winding).
pub unsafe fn world_tris(strips: bool, idx: *const u16, count: u32, mut f: impl FnMut(u32, [u16; 3])) {
    unsafe {
        let last = if strips && count >= 3 { *idx.add(count as usize - 1) } else { 0 };
        let g = |k: usize| *idx.add(k);
        let mut no = 0;
        if last < MARK {
            for t in 0..count as usize / 3 {
                f(t as u32, [g(t * 3), g(t * 3 + 1), g(t * 3 + 2)]);
            }
            return;
        }
        let n = (last & 0xfff) as usize;
        let mut at = 0;
        for k in 0..n {
            let v = g(count as usize - 1 - n + k);
            let c = (v & 0x7fff) as usize;
            if v & 0x8000 != 0 {
                for t in 0..c / 3 {
                    f(no, [g(at + t * 3), g(at + t * 3 + 1), g(at + t * 3 + 2)]);
                    no += 1;
                }
            } else {
                for t in at..at + c - 2 {
                    f(no, if (t - at) % 2 == 0 { [g(t), g(t + 1), g(t + 2)] } else { [g(t + 1), g(t), g(t + 2)] });
                    no += 1;
                }
            }
            at += c;
        }
    }
}
