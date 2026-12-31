// SPDX-License-Identifier: Apache-2.0
//! `stilwater.pak` (written by tools/psp-pack): the retail city converted for the GE.
//!
//! Resident: textures (front of the file), height map + tables (back of the file).
//! Streamed: each cell's vertices/indices, read from the Memory Stick when the
//! player gets near and dropped when far away.

use alloc::{boxed::Box, vec, vec::Vec};
use glam::Vec3;
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Block([u8; 16]);

/// s11 miss11: a streamed cell record must leave this much of the largest free block.
const STREAM_MARGIN: usize = 160 * 1024;
static STREAM_SKIPS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn blocks(bytes: usize) -> Vec<Block> {
    vec![Block([0; 16]); bytes.div_ceil(16)]
}

pub fn bytes(b: &[Block]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(b.as_ptr().cast(), b.len() * 16) }
}

pub(crate) fn bytes_mut(b: &mut [Block]) -> &mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(b.as_mut_ptr().cast(), b.len() * 16) }
}

// ---------------------------------------------------------------------------------------------
// s12 ram12 (USER: "props missing nearby & buildings as well"; QA: church.pak never loads, free
// ~1.5 MB but largest block ~320 KiB). Every streamed cell used to be its own kernel block
// (1 KiB .. 290 KiB, ~4 MB of them churning) between peds / cars / mission / height / fine
// tiles: the partition fragmented and near cells or church.pak no longer fit anywhere.
// Now the cells of stilwater.pak AND props.pak, church.pak and interior paks share ONE arena
// (one kernel block taken at the first stream call). Inside it: priority = distance (m * 16):
// a wanted cell may make the arena drop loaded ones at least ARENA_HYST farther away (dropped =
// "doomed": the owner frees it at its next stream pass, the memory stays valid until then), and
// when the free bytes are there but split, the arena slides everything down (compaction, GE is
// idle while streaming). Leases (church / interiors) pass a small priority so only far cells
// make room for them. No arena (too little RAM at boot) = the s11 heap path with its margin.
// ---------------------------------------------------------------------------------------------

/// The arena takes the largest free block at its creation minus this (rest of the game's heap)..
const ARENA_KEEP: usize = 1792 * 1024;
/// .. at most this ..
/// (s36 perf36: 3072 -> 3584 KiB from the RAM the tables gave back: in the church yard a near props record never found room)
const ARENA_MAX: usize = if option_env!("STILWATER_PERF36_ARENA_OLD").is_some() { 3072 * 1024 } else { 3584 * 1024 };
/// .. and at least this (else no arena).
const ARENA_MIN: usize = 1024 * 1024;
/// A wanted cell only drops loaded ones at least this much farther away (m * 16).
const ARENA_HYST: u32 = 16 * 16;
/// Cells (and leases) nearer than this count as "near" in the skip counters (m).
pub const NEAR_M: f32 = 60.0;
/// props.pak records are drawn within far * 0.7 (graphics.rs PROP_FAR_SCALE): streamed within
/// that + PROP_MARGIN m (was: all within 110 m = ~1.8 MB for ~0.8 MB drawn).
const PROP_DRAW: f32 = 0.7;
const PROP_MARGIN: f32 = 16.0;
/// s20 fence20: collider records of props.pak (fences, low walls, railings, posts: psp-pack fence.rs)
/// carry a draw distance ending in .25 / .75 m. They are drawn to that distance (graphics.rs, no
/// PROP_FAR_SCALE), streamed within it + COLL_MARGIN, and ask the arena with their distance / COLL_PRIO_DIV
/// so they are never the first props dropped (clutter and far city go first). STILWATER_FENCE20_OLD
/// build = old (treated as clutter).
pub const FENCE20_OLD: bool = option_env!("STILWATER_FENCE20_OLD").is_some();
const COLL_MARGIN: f32 = 8.0;
const COLL_PRIO_DIV: u32 = 2;
/// s22 liq22 (USER: low walls / fences with colliders must be visible at every distance, not only within ~32 m of
/// their 48 m record): collider records are drawn and streamed to COLL_FAR22 m (record far 32.25 / .75 = the old
/// distance); beyond the old distance the gfx21 far forms show (10 m LOD tiles) and the arena gets them with a
/// worse priority than every near record (dist * 16 * COLL_FAR_PRIO), so the RAM fail-soft order is: far walls
/// first. While driving the extra range shrinks with the gfx21 G1 governor level.
/// OFF by default (j22006-22008: the old range already reaches ~45-65 m from a wall, in the haze; the extension cost
/// arena +300-550 KiB (2929/3072 at the spawn) and Memory Stick streaming for walls of a few pixels): build with
/// STILWATER_LIQ22_FAR to turn it on.
pub const LIQ22_OLD: bool = option_env!("STILWATER_LIQ22_FAR").is_none();
pub const COLL_FAR22: f32 = 64.0;
const COLL_FAR_PRIO: u32 = 2;
/// s22 liq22: draw / stream distance of a collider record (`far` = its record distance with the marker).
#[inline]
pub fn coll_dist(far: f32) -> f32 {
    if LIQ22_OLD {
        return far;
    }
    let k = [1.0, 0.75, 0.5, 0.25, 0.0][crate::graphics::drive_lvl().min(4) as usize] /* driving: no far-wall streaming at governor level 4 */;
    far + (COLL_FAR22 - far).max(0.0) * k
}
/// s22 liq22: a collider record beyond its old (record) distance: far forms only (lod_runs without the 'always' segment).
#[inline]
pub fn coll_xfar(far: f32, d: f32) -> bool {
    !LIQ22_OLD && coll_far(far) && d > far
}
/// s22 liq22: lod_runs mask bit: leave out segment 9 (objects without a far form).
pub const LOD_NO_ALWAYS: u32 = 1 << 9;
/// s20 fence20: is this props.pak draw distance a collider record?
#[inline]
pub fn coll_far(far: f32) -> bool {
    !FENCE20_OLD && far > 0.0 && far < 1.0e6 && ((far * 4.0) as i32) % 2 == 1
}
/// s21 gfx21: collider near/far LOD records of props.pak (psp-pack props.rs far_form / pak.rs LOD_SEGS):
/// record `near` > 0 (= the switch distance, group 0) + per batch [u32; LOD_SEGS] index counts after the
/// indices, segments N0..N8 (near form of 16 m tile t), A (always), F8..F0 (far form of tile 18 - s).
/// STILWATER_GFX21_OLD build = near forms everywhere (= fence20 look, for A/B).
pub const LOD_SEGS: usize = 19;
pub const GFX21_OLD: bool = option_env!("STILWATER_GFX21_OLD").is_some();
/// s21 gfx21: QA A/B (console.rs QA_GFX 'x' shots): near forms everywhere while set.
pub static LOD_QA_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// s21 gfx21: bit t = 16 m tile t (3 x 3 over the record box, x fastest) is within `cell.near` of `eye` (xz).
pub fn lod_mask(cell: &Cell, eye: Vec3) -> u32 {
    if GFX21_OLD || LOD_QA_OFF.load(Relaxed) {
        return 0x1ff;
    }
    let (x0, z0) = (cell.center.x - cell.half.x, cell.center.z - cell.half.z);
    let (tx, tz) = (cell.half.x * (2.0 / 3.0), cell.half.z * (2.0 / 3.0));
    let r2 = cell.near * cell.near;
    let mut m = 0;
    for iz in 0..3 {
        let (a, b) = (z0 + iz as f32 * tz, z0 + (iz + 1) as f32 * tz);
        let dz = (a - eye.z).max(eye.z - b).max(0.0);
        for ix in 0..3 {
            let (a, b) = (x0 + ix as f32 * tx, x0 + (ix + 1) as f32 * tx);
            let dx = (a - eye.x).max(eye.x - b).max(0.0);
            if dx * dx + dz * dz < r2 {
                m |= 1 << (ix + 3 * iz);
            }
        }
    }
    m
}
/// s21 gfx21: index runs of batch `k` of a LOD record for the near-tile `mask` (consecutive segments merged).
#[inline]
pub fn lod_runs(table: *const u32, k: usize, first: u32, mask: u32, mut push: impl FnMut(u32, u32)) {
    let c = unsafe { core::ptr::read_unaligned(table.add(k * LOD_SEGS) as *const [u32; LOD_SEGS]) };
    let (mut at, mut run0, mut run_n) = (first, first, 0u32);
    for (s, &n) in c.iter().enumerate() {
        let on = if s < 9 { mask & (1 << s) != 0 } else if s == 9 { mask & LOD_NO_ALWAYS == 0 /* s22 liq22 */ } else { mask & (1 << (18 - s)) == 0 };
        if on || n == 0 {
            if n > 0 {
                if run_n == 0 {
                    run0 = at;
                }
                run_n += n;
            }
        } else if run_n > 0 {
            push(run0, run_n);
            run_n = 0;
        }
        at += n;
    }
    if run_n > 0 {
        push(run0, run_n);
    }
}
/// s35 look35: `lod_runs` for strip paks: every visible segment on its own.
#[inline]
pub fn lod_groups(table: *const u32, k: usize, first: u32, mask: u32, mut push: impl FnMut(u32, u32)) {
    let c = unsafe { core::ptr::read_unaligned(table.add(k * LOD_SEGS) as *const [u32; LOD_SEGS]) };
    let mut at = first;
    for (s, &n) in c.iter().enumerate() {
        let on = if s < 9 { mask & (1 << s) != 0 } else if s == 9 { mask & LOD_NO_ALWAYS == 0 } else { mask & (1 << (18 - s)) == 0 };
        if on && n > 0 {
            push(at, n);
        }
        at += n;
    }
}
/// s36 perf36: `lod_groups` as a mask of table entries (one per record; empty segments are left to the caller).
pub fn lod_segs(mask: u32) -> u32 {
    let mut m = mask & 0x1ff | if mask & LOD_NO_ALWAYS == 0 { 1 << 9 } else { 0 };
    for s in 10..LOD_SEGS {
        m |= (mask >> (18 - s) & 1 ^ 1) << s;
    }
    m
}
/// Loaded-but-hidden coarse city records (their 8 m pieces are all in) go first.
const HIDDEN_PRIO: u32 = 256 * 16;
/// s35 look35: STILWATER_LOOK35_COMPACT_OLD build = always the whole-arena compaction.
const COMPACT35: bool = option_env!("STILWATER_LOOK35_COMPACT_OLD").is_none();
/// s18 perf18: STILWATER_PERF18_OLD build = old full record walk + libm sqrt (BEFORE runs).
pub const PERF18_OLD: bool = option_env!("STILWATER_PERF18_OLD").is_some();
/// s18 perf18: bucket size of the stream grid (World::build_grid).
const GRID_M: f32 = 64.0;

struct Ent {
    off: u32,
    len: u32,
    prio: u32,
    /// 0 unused, 1 live, 2 doomed (owner frees it at its next pass), 3 = s35 look35: freed, but list `list` may still read it
    state: u8,
    list: u32,
    /// church / interior lease (placed at the top, never doomed)
    lease: bool,
}

pub struct ArenaStats {
    pub size: usize,
    pub used: usize,
    pub leased: usize,
    pub compactions: u32,
    pub moved_kib: u32,
    pub dooms: u32,
    pub fails: u32,
    pub compact_us_max: u32,
}

struct ArenaState {
    base: usize,
    size: usize,
    used: usize,
    tried: bool,
    ents: Vec<Ent>,
    compactions: u32,
    moved: usize,
    dooms: u32,
    fails: u32,
    /// bytes being freed for a record at claim_prio (valid claim_ttl more calls)
    claim_len: usize,
    claim_prio: u32,
    claim_ttl: u32,
    calls: u32,
    last_compact: u32,
    compact_us_max: u32,
    /// s35 look35: entries in state 3
    cooling: u32,
}

struct ArenaSlot(core::cell::UnsafeCell<ArenaState>);
// single-threaded game loop
unsafe impl Sync for ArenaSlot {}
static ARENA: ArenaSlot = ArenaSlot(core::cell::UnsafeCell::new(ArenaState { base: 0, size: 0, used: 0, tried: false, ents: Vec::new(), compactions: 0, moved: 0, dooms: 0, fails: 0, claim_len: 0, claim_prio: 0, claim_ttl: 0, calls: 0, last_compact: 0, compact_us_max: 0, cooling: 0 }));

fn arena() -> &'static mut ArenaState {
    unsafe { &mut *ARENA.0.get() }
}

/// Create the arena once (first World::stream). false = none (heap path).
fn arena_init() -> bool {
    let a = arena();
    if a.tried {
        return a.size > 0;
    }
    a.tried = true;
    let (free, largest) = unsafe { (sceKernelTotalFreeMemSize() as usize, sceKernelMaxFreeMemSize() as usize) };
    // s32 mem32: 16 KiB steps (was 64: 1 KiB less code before this point cost the arena 64 KiB, j32004 2880 -> 2816)
    let size = largest.saturating_sub(ARENA_KEEP).min(ARENA_MAX) & !0x3fff;
    if size < ARENA_MIN {
        crate::frontend::log(&alloc::format!("ram12: no stream arena (free {} KiB, largest {} KiB): cells on the heap", free / 1024, largest / 1024));
        return false;
    }
    a.ents.reserve(512);
    let mem: &'static mut [Block] = Box::leak(blocks(size).into_boxed_slice());
    a.base = mem.as_mut_ptr() as usize;
    a.size = size;
    crate::frontend::log(&alloc::format!(
        "ram12: stream arena {} KiB (free {} -> {} KiB, largest {} -> {} KiB, volatile {} KiB left)",
        size / 1024,
        free / 1024,
        unsafe { sceKernelTotalFreeMemSize() } / 1024,
        largest / 1024,
        unsafe { sceKernelMaxFreeMemSize() } / 1024,
        vol_left() / 1024
    ));
    true
}

/// s12 ram12: the stream arena exists (church / interiors lease from it).
pub fn arena_on() -> bool {
    arena_init()
}

/// s12 ram12: one RAM line for the log (QA route points + the heartbeat).
pub fn ram_log(tag: &str, world: &World, props: Option<&World>) {
    let a = arena_stats();
    let (wn, sn, sf) = world.stream_waits();
    let (pwn, psn, psf) = props.map_or((0, 0, 0), |p| p.stream_waits());
    crate::frontend::log(&alloc::format!(
        "ram12 {tag}: free {} KiB, largest {} KiB, arena {}/{} KiB (city {} KiB in {} cells, props {} KiB in {} cells, leases {} KiB), near not loaded city {wn} props {pwn}, waits near {} far {}, compactions {} ({} KiB moved, max {} us), drops {}, height {} KiB, fine {} KiB",
        unsafe { sceKernelTotalFreeMemSize() } / 1024,
        unsafe { sceKernelMaxFreeMemSize() } / 1024,
        a.used / 1024,
        a.size / 1024,
        world.streamed_bytes / 1024,
        world.loaded.len(),
        props.map_or(0, |p| p.streamed_bytes / 1024),
        props.map_or(0, |p| p.loaded.len()),
        a.leased / 1024,
        sn + psn,
        sf + psf,
        a.compactions,
        a.moved_kib,
        a.compact_us_max,
        a.dooms,
        world.height_bytes() / 1024,
        world.fine_stats().0 / 1024
    ));
}

pub fn arena_stats() -> ArenaStats {
    let a = arena();
    let leased = a.ents.iter().filter(|e| e.state != 0 && e.lease).map(|e| e.len as usize).sum();
    ArenaStats { size: a.size, used: a.used, leased, compactions: a.compactions, moved_kib: (a.moved / 1024) as u32, dooms: a.dooms, fails: a.fails, compact_us_max: a.compact_us_max }
}

/// 16-byte aligned forward copy (dst <= src; the vendored memmove copies bytes).
unsafe fn copy_down(dst: usize, src: usize, len: usize) {
    let (mut d, mut s) = (dst as *mut u32, src as *const u32);
    let end = unsafe { s.add(len / 4) };
    while s < end {
        unsafe {
            let (a, b, c, e) = (*s, *s.add(1), *s.add(2), *s.add(3));
            *d = a;
            *d.add(1) = b;
            *d.add(2) = c;
            *d.add(3) = e;
            d = d.add(4);
            s = s.add(4);
        }
    }
}

/// s35 look35: give the pieces back that were freed while a GE list could read them, once that list is done.
/// `wait` = wait for it. Returns whether anything came free.
fn arena_cool(wait: bool) -> bool {
    let a = arena();
    if a.cooling == 0 {
        return false;
    }
    if wait {
        crate::gfx35::WHY[2].fetch_add(1, Relaxed);
        crate::gfx35::fence();
    }
    let mut any = false;
    for e in a.ents.iter_mut() {
        if e.state == 3 && !crate::gfx35::busy(e.list) {
            e.state = 0;
            a.used -= e.len as usize;
            a.cooling -= 1;
            any = true;
        }
    }
    any
}

/// s35 look35 (hitch: a compaction moved the whole arena = 15-31 ms on the real PSP): move only the run of neighbours
/// that opens a hole of `len` bytes with the fewest bytes copied. `max` = give up above that many. Returns done.
fn arena_compact_for(len: u32, max: usize) -> bool {
    let a = arena();
    let mut order: Vec<usize> = (0..a.ents.len()).filter(|&h| a.ents[h].state != 0).collect();
    order.sort_unstable_by_key(|&h| a.ents[h].off);
    let n = order.len();
    // gap k = before entry k (k = n: the rest up to the arena's end); moving entries i..j-1 down joins gaps i..j
    let end_of = |k: usize| if k == 0 { 0 } else { let e = &a.ents[order[k - 1]]; e.off + e.len };
    let gap = |k: usize| if k < n { a.ents[order[k]].off - end_of(k) } else { a.size as u32 - end_of(n) };
    let mut best: Option<(usize, usize, usize)> = None; // (bytes, i, j)
    let (mut j, mut sum, mut bytes) = (0usize, if n > 0 { gap(0) } else { a.size as u32 }, 0usize);
    for i in 0..=n {
        while sum < len && j < n {
            bytes += a.ents[order[j]].len as usize;
            j += 1;
            sum += gap(j);
        }
        if sum < len {
            break;
        }
        if best.is_none_or(|b| bytes < b.0) {
            best = Some((bytes, i, j));
        }
        if i < n {
            sum -= gap(i);
            if j > i {
                bytes -= a.ents[order[i]].len as usize;
            } else {
                j = i + 1;
                sum = gap(j);
                bytes = 0;
            }
        }
    }
    let Some((bytes, i, j)) = best else { return false };
    if bytes > max {
        return false;
    }
    crate::gfx35::WHY[1].fetch_add(1, Relaxed);
    crate::gfx35::fence();
    let t0 = unsafe { sceKernelGetSystemTimeLow() };
    let mut at = end_of(i);
    for &h in &order[i..j] {
        let base = arena().base;
        let e = &mut arena().ents[h];
        if e.off != at {
            unsafe { copy_down(base + at as usize, base + e.off as usize, e.len as usize) };
            e.off = at;
        }
        at += e.len;
    }
    let a = arena();
    a.compactions += 1;
    a.moved += bytes;
    unsafe { sceKernelDcacheWritebackAll() };
    let us = unsafe { sceKernelGetSystemTimeLow() }.wrapping_sub(t0);
    a.compact_us_max = a.compact_us_max.max(us);
    if us > 8000 {
        crate::watchdog::crumb(&alloc::format!("arena compaction #{}: moved {} KiB in {us} us for {} KiB, {n} blocks, {}/{} KiB used", a.compactions, bytes / 1024, len / 1024, a.used / 1024, a.size / 1024));
    }
    true
}

/// Slide every entry down to the start of the arena (one hole at the end).
fn arena_compact() {
    crate::gfx35::fence(); // s35 look35
    let a = arena();
    let mut order: Vec<usize> = (0..a.ents.len()).filter(|&h| a.ents[h].state != 0).collect();
    order.sort_unstable_by_key(|&h| a.ents[h].off);
    let t0 = unsafe { sceKernelGetSystemTimeLow() };
    let moved0 = a.moved; // s16 crash16
    let mut at = 0u32;
    for h in order {
        let e = &mut a.ents[h];
        if e.off != at {
            unsafe { copy_down(a.base + at as usize, a.base + e.off as usize, e.len as usize) };
            a.moved += e.len as usize;
            e.off = at;
        }
        at += e.len;
    }
    a.compactions += 1;
    unsafe { sceKernelDcacheWritebackAll() };
    let us = unsafe { sceKernelGetSystemTimeLow() }.wrapping_sub(t0);
    a.compact_us_max = a.compact_us_max.max(us);
    // s16 crash16: breadcrumb (26 in the s98 real-PSP boot by f1800: rare enough to log each)
    let moved = a.moved - moved0;
    let (n, used, size, c) = (a.ents.iter().filter(|e| e.state != 0).count(), a.used, a.size, a.compactions);
    crate::watchdog::crumb(&alloc::format!("arena compaction #{c}: moved {} KiB in {us} us, {n} blocks, {}/{} KiB used", moved / 1024, used / 1024, size / 1024));
}

/// Offset of a hole of `len` bytes (first fit; `top` = last fit), None = no hole.
fn arena_hole(len: u32, top: bool) -> Option<u32> {
    let a = arena();
    let mut order: Vec<(u32, u32)> = a.ents.iter().filter(|e| e.state != 0).map(|e| (e.off, e.len)).collect();
    order.sort_unstable();
    // cells: best fit (smallest hole that takes it); leases: the highest hole
    let mut best: Option<(u32, u32)> = None;
    let mut at = 0u32;
    for &(off, l) in order.iter().chain(core::iter::once(&(a.size as u32, 0))) {
        if off >= at + len {
            let hole = off - at;
            if top {
                best = Some((0, off - len));
            } else if best.map_or(true, |b| hole < b.0) {
                best = Some((hole, at));
            }
        }
        at = at.max(off + l);
    }
    best.map(|b| b.1)
}

/// Arena memory for `len` bytes at priority `prio` (m * 16; smaller = more important).
/// None = not now: farther entries may have been doomed (their owners free them at their next
/// stream pass), try again then.
fn arena_alloc(len: usize, prio: u32, top: bool) -> Option<Seg> {
    let a = arena();
    let len = len.next_multiple_of(16);
    if a.size == 0 || len > a.size {
        return None;
    }
    arena_cool(false); // s35 look35
    a.calls += 1;
    a.claim_ttl = a.claim_ttl.saturating_sub(1);
    // bytes made free for a nearer record that has not taken them yet are not for farther ones
    // (else the owner of a dropped far cell loads it straight back: endless drop / reload)
    let claimed = if a.claim_ttl > 0 && prio > a.claim_prio { a.claim_len } else { 0 };
    let mut free = (a.size - a.used).saturating_sub(claimed);
    if free < len && a.cooling > 0 && arena_cool(top) {
        free = (a.size - a.used).saturating_sub(claimed); // s35 look35: (cells just try again at their next pass)
    }
    if free < len {
        let pending: usize = a.ents.iter().filter(|e| e.state >= 2 /* s35 look35: + cooling */).map(|e| e.len as usize).sum();
        let mut need = (len - free).saturating_sub(pending);
        let mut ok = need == 0 && pending > 0;
        if need > 0 {
            let mut far: Vec<(u32, usize)> = (0..a.ents.len()).filter(|&h| a.ents[h].state == 1 && a.ents[h].prio > prio.saturating_add(ARENA_HYST)).map(|h| (a.ents[h].prio, h)).collect();
            // only doom when it is enough (else nothing is dropped for a record that cannot fit)
            if far.iter().map(|f| a.ents[f.1].len as usize).sum::<usize>() >= need {
                ok = true;
                far.sort_unstable_by(|x, y| y.cmp(x));
                for (_, h) in far {
                    if need == 0 {
                        break;
                    }
                    a.ents[h].state = 2;
                    a.dooms += 1;
                    need = need.saturating_sub(a.ents[h].len as usize);
                }
            }
        }
        if ok && (a.claim_ttl == 0 || prio <= a.claim_prio) {
            a.claim_len = len;
            a.claim_prio = prio;
            a.claim_ttl = 64;
        }
        a.fails += 1;
        return None;
    }
    let off = match arena_hole(len as u32, top) {
        Some(o) => o,
        None => {
            // compaction moves ~2 MB: for near records / leases any time, for far ones at most
            // every 240 calls (~4 s at 60 fps); a far record waits otherwise
            let a = arena();
            let far = prio >= (NEAR_M * 16.0) as u32 && !top;
            // s35 look35: the cheapest move first (far records: at most 256 KiB = ~3 ms on the PSP)
            if COMPACT35 && !top && arena_compact_for(len as u32, if far { 256 * 1024 } else { usize::MAX }) {
                arena_hole(len as u32, top)?
            } else {
            if far && a.calls.wrapping_sub(a.last_compact) < 240 {
                a.fails += 1;
                return None;
            }
            a.last_compact = a.calls;
            arena_compact();
            arena_hole(len as u32, top)?
            }
        }
    };
    let a = arena();
    if a.claim_ttl > 0 && prio <= a.claim_prio {
        a.claim_ttl = 0;
    }
    let e = Ent { off, len: len as u32, prio: if top { 0 } else { prio }, state: 1, list: 0, lease: top };
    let h = match a.ents.iter().position(|e| e.state == 0) {
        Some(h) => {
            a.ents[h] = e;
            h
        }
        None => {
            a.ents.push(e);
            a.ents.len() - 1
        }
    };
    a.used += len;
    Some(Seg(h as u16))
}

/// A piece of the stream arena (see above). Its address can change at every arena call
/// (compaction): take `as_ptr` / the slice again each frame, never keep it.
pub struct Seg(u16);

impl Seg {
    fn ent(&self) -> &'static mut Ent {
        &mut arena().ents[self.0 as usize]
    }
    pub fn doomed(&self) -> bool {
        self.ent().state == 2
    }
    pub fn set_prio(&self, prio: u32) {
        self.ent().prio = prio;
    }
}

impl Drop for Seg {
    fn drop(&mut self) {
        let a = arena();
        let e = &mut a.ents[self.0 as usize];
        if crate::gfx35::running() {
            // s35 look35: the running list may read it: taken until that list is done (arena_cool)
            e.state = 3;
            e.list = crate::gfx35::cur() - 1;
            a.cooling += 1;
            return;
        }
        a.used -= e.len as usize;
        e.state = 0;
    }
}

/// Streamed / leased memory: a piece of the arena, or (no arena) its own heap block.
pub enum Mem {
    Heap(Box<[Block]>),
    Arena(Seg),
}

impl Mem {
    pub fn doomed(&self) -> bool {
        matches!(self, Mem::Arena(s) if s.doomed())
    }
    pub(crate) fn set_prio(&self, prio: u32) {
        if let Mem::Arena(s) = self {
            s.set_prio(prio);
        }
    }
}

impl core::ops::Deref for Mem {
    type Target = [Block];
    fn deref(&self) -> &[Block] {
        match self {
            Mem::Heap(b) => b,
            Mem::Arena(s) => {
                let e = s.ent();
                unsafe { core::slice::from_raw_parts((arena().base + e.off as usize) as *const Block, e.len as usize / 16) }
            }
        }
    }
}

impl core::ops::DerefMut for Mem {
    fn deref_mut(&mut self) -> &mut [Block] {
        match self {
            Mem::Heap(b) => b,
            Mem::Arena(s) => {
                let e = s.ent();
                unsafe { core::slice::from_raw_parts_mut((arena().base + e.off as usize) as *mut Block, e.len as usize / 16) }
            }
        }
    }
}

/// s12 ram12: memory for a big pak loaded near the player (church.pak, int12 interiors):
/// `bytes` from the stream arena; only cells farther than `prio_m` (+16 m) make room for it.
/// None = not now (try again in a few frames: dropped cells are freed by their next stream
/// pass) or no arena. The block can MOVE between frames: use `as_ptr()` / the slice afresh
/// every frame. Drop it to give the memory back. Interiors: keep `bytes` <= 512 KiB.
pub fn lease(bytes: usize, prio_m: f32) -> Option<Mem> {
    if !arena_init() {
        return None;
    }
    arena_alloc(bytes, (prio_m.max(0.0) * 16.0) as u32, true).map(Mem::Arena)
}

/// s31 bld31: arena memory for a near-wall tile (src/walls.rs) at priority `prio` (m * 16). None = not now.
pub(crate) fn arena_cell(bytes: usize, prio: u32) -> Option<Mem> {
    if !arena_init() {
        return None;
    }
    arena_alloc(bytes, prio, false).map(Mem::Arena)
}
/// s31 bld31: `read_at` for src/walls.rs (counted in the io stats).
pub(crate) unsafe fn read_file(fd: SceUid, at: u32, out: &mut [u8]) -> bool {
    unsafe { read_at(fd, at, out) }
}

/// s32 mem32: w / h u16, levels u8 (was u32 each): 32 B instead of 40 a texture, ~4100 of them in game = -32 KiB.
/// Read them through w() / h() / levels() (u32: no u16 overflow in w * h); write with set_size().
pub struct Texture {
    pub w16: u16,
    pub h16: u16,
    pub lv8: u8,
    pub alpha: bool,
    /// 4-bit indices, 16-entry CLUT (props.pak).
    pub bpp4: bool,
    pub clut: u32,
    pub level_off: [u32; 5],
}

impl Texture {
    #[inline(always)]
    pub fn w(&self) -> u32 {
        self.w16 as u32
    }
    #[inline(always)]
    pub fn h(&self) -> u32 {
        self.h16 as u32
    }
    #[inline(always)]
    pub fn levels(&self) -> u32 {
        self.lv8 as u32
    }
    /// s32 mem32: the u32 values every loader reads from its pak (w, h <= 65535, levels <= 255 in every pak).
    #[allow(clippy::too_many_arguments)]
    pub fn new(w: u32, h: u32, levels: u32, alpha: bool, bpp4: bool, clut: u32, level_off: [u32; 5]) -> Self {
        Self { w16: w.min(65535) as u16, h16: h.min(65535) as u16, lv8: levels.min(255) as u8, alpha, bpp4, clut, level_off }
    }
}

pub struct Cell {
    pub center: Vec3,
    pub half: Vec3,
    pub radius: f32,
    pub vert_off: u32,
    pub idx_off: u32,
    pub end: u32,
    pub first_batch: u32,
    pub batch_count: u32,
    pub tris: u32,
    /// Draw distance (props.pak; f32::MAX for the city).
    pub far: f32,
    /// City LOD: fine records (8 m pieces) have far = FINE range and near = 0, coarse
    /// records near = FINE range; both share `group` (their 64 m grid cell, 0 = none).
    pub near: f32,
    pub group: u32,
    /// Not drawn this frame (decided by `stream` per group).
    pub hide: bool,
    /// Loaded geometry (vertices at 0, indices at idx_off - vert_off). s12 ram12: arena memory
    /// (can move between frames: take `as_ptr()` afresh every frame).
    pub data: Option<Mem>,
    /// s12 ram12: distance to the player at the last stream pass (m * 16).
    pub prio: u32,
}

pub struct Batch {
    pub tex: u16,
    pub alpha: bool,
    pub uv_scale: f32,
    pub first_index: u32,
    pub index_count: u32,
}

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The PSP-1000's extra 4 MB "volatile" partition (sceKernelVolatileMemLock), shared by
/// a bump allocator: props.pak's textures first, then the city texture cache.
static VOL_BASE: AtomicUsize = AtomicUsize::new(0);
static VOL_LEN: AtomicUsize = AtomicUsize::new(0);
static VOL_USED: AtomicUsize = AtomicUsize::new(0);

fn vol_lock() -> bool {
    if VOL_LEN.load(Relaxed) == 0 {
        let (mut p, mut n): (*mut core::ffi::c_void, i32) = (core::ptr::null_mut(), 0);
        if unsafe { sceKernelVolatileMemLock(0, &mut p, &mut n) } != 0 || n <= 0 {
            return false;
        }
        VOL_BASE.store(p as usize, Relaxed);
        VOL_LEN.store(n as usize, Relaxed);
    }
    true
}

fn vol_alloc(n: usize) -> Option<*mut u8> {
    if !vol_lock() {
        return None;
    }
    let base = VOL_BASE.load(Relaxed);
    let at = ((base + VOL_USED.load(Relaxed) + 15) & !15) - base;
    if at + n > VOL_LEN.load(Relaxed) {
        return None;
    }
    VOL_USED.store(at + n, Relaxed);
    Some((base + at) as *mut u8)
}

fn vol_left() -> usize {
    if !vol_lock() {
        return 0;
    }
    VOL_LEN.load(Relaxed).saturating_sub((VOL_USED.load(Relaxed) + 15) & !15)
}

/// Height steps up to this between neighbouring 2 m samples are slopes (stairs, ramps,
/// curbs), bigger ones walls (World::smooth / step_to).
pub const RAMP: f32 = 1.25;

/// Height tiles are streamed within this distance of the player (dropped at 1.5x).
const HEIGHT_RANGE: f32 = 128.0;
/// Full-size texture levels are streamed for cells within this distance.
const TEX_RANGE: f32 = 110.0;

/// Resident texture memory: the normal heap, or the 4 MB volatile partition
/// (sceKernelVolatileMemLock, the extra RAM PSP games may borrow) for props.pak.
enum Front {
    Heap(Vec<Block>),
    Volatile(*mut u8, usize),
}

impl Front {
    fn bytes(&self) -> &[u8] {
        match self {
            Front::Heap(b) => bytes(b),
            Front::Volatile(p, n) => unsafe { core::slice::from_raw_parts(*p, *n) },
        }
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        match self {
            Front::Heap(b) => bytes_mut(b),
            Front::Volatile(p, n) => unsafe { core::slice::from_raw_parts_mut(*p, *n) },
        }
    }
}

pub struct World {
    fd: SceUid,
    front: Front,
    /// Textures live in the volatile partition.
    pub volatile: bool,
    back: Vec<Block>,
    back_at: u32,
    pub textures: Vec<Texture>,
    pub cells: Vec<Cell>,
    /// Batch table, read in place from `back` (no copy: it is over 1 MB for the city).
    batch_at: usize,
    /// s36 perf36: 6 bytes a batch (texture | cut-out << 12 | log2 uv scale << 13, first index, index count), else 16
    batch6: bool,
    pub spawn: Vec3,
    pub water_y: f32,
    /// s34 light34: vertex colours are halved (psp-pack relight): draw in the GE 2x texture mode
    pub l34: bool,
    /// s35 look35: index groups are triangle strips (skin35.rs world_draw)
    pub strip35: bool,
    pub resident_bytes: usize,
    pub streamed_bytes: usize,
    hm_ox: f32,
    hm_oz: f32,
    hm_spacing: f32,
    hm_tx: u32,
    hm_tz: u32,
    hm_n: u32,
    hm_table: u32,
    /// Streamed height tiles (index tz * hm_tx + tx).
    tiles: Vec<Option<Box<[Block]>>>,
    /// s8c: second ("HM2T") tile table: upper layer (freeway / overpass decks); 0 = none.
    hm_table2: u32,
    /// Streamed upper-layer tiles (sparse: tile index, data).
    tiles2: Vec<(u32, Box<[Block]>)>,
    /// s33 walk33: where stream_height last looked at every tile (a teleport left the old place's tiles loaded for good)
    hm_at: (f32, f32),
    /// End of the resident texture region (CLUTs + levels <= 32 px); bigger levels stream.
    res_end: u32,
    /// Texture cache: slot per texture (u16::MAX = small levels only).
    tex_slot: Vec<u16>,
    /// Per slot: (texture or u16::MAX, last frame needed).
    slots: Vec<(u16, u32)>,
    slot_base: usize,
    slot_size: usize,
    slot_heap: Vec<Block>,
    /// s27 gfx27: cache pages (slot_size bytes each: volatile/heap pages, then VRAM pages): (base address, class,
    /// in VRAM); page p holds 1 << class sub-slots of slot_size >> class bytes = `slots[p * 8 + k]`, k < 1 << class.
    pages: Vec<(usize, u8, bool)>,
    /// s27 gfx27: per sub-slot: nearest cell distance (1/16 m) that needed it this frame
    slot_d: Vec<u16>,
    /// s35 look35: per sub-slot: the last display list that bound it (gfx35.rs), and the newest of the slots evicted for
    /// the texture that is loaded now
    slot_list: Vec<core::cell::Cell<u32>>,
    evict_list: u32,
    tex_wait: bool,
    last_list: u32,
    last_budget: usize,
    tex_need: Vec<u32>,
    frame: u32,
    pub tex_loaded: usize,
    /// s27 gfx27: texture cache diagnostics of the last stream_textures: (textures with big levels wanted within
    /// TEX_RANGE, of them NOT cached = drawn at their <= 32 px mip, nearest such cell in m)
    pub tex_diag: (u32, u32, u32),
    /// Indices of cells with geometry loaded (what the renderer looks at).
    pub loaded: Vec<u32>,
    /// s15 freeze15: scratch lists kept between frames (stream / stream_textures made ~200 kernel
    /// allocations per frame with the stock allocator: one kernel block each)
    scratch_want: Vec<(u32, usize)>,
    scratch_tex: Vec<(u32, u16)>,
    scratch_groups: Vec<(u32, (bool, bool))>,
    /// s18 perf18: bucket index of the records (GRID_M buckets by centre; counting-sorted record
    /// indices, bucket b = grid_items[grid_start[b]..grid_start[b + 1]]) so `stream` walks only the
    /// records near the player (was: every record, 4.7k city / 9k props, with a software sqrt each).
    grid_start: Vec<u16>,
    grid_items: Vec<u16>,
    grid_o: (f32, f32),
    grid_n: (u32, u32),
    /// largest record half extent (x/z) and largest fine-record range
    grid_maxh: f32,
    grid_fine: f32,
    scratch_vis: Vec<u32>,
    /// s10 (coll10): fine 0.25 m layered collision for the player (ground.pak); None = 2 m map only.
    pub fine: Option<Fine>,
    /// s12 ram12: props.pak (records stream within their draw distance).
    props: bool,
    /// s12 ram12: near (< NEAR_M) records wanted but not loaded at the last pass; waits for RAM.
    want_near: u32,
    skip_near: u32,
    skip_far: u32,
}

/// s10 (coll10, USER: "gravestones fill way more than they should, something blocks the gate,
/// can't enter the church"): ground.pak (tools/psp-pack fine.rs) = per 0.25 m cell up to 3
/// standable layers (top + ceiling) from the retail collision, only near the player (16 m
/// tiles within FINE_LOAD m, dropped beyond FINE_DROP). The player's movement uses it where a
/// tile is loaded (World::player_step / player_ground); peds, cars and the camera keep the 2 m map.
pub struct Fine {
    fd: SceUid,
    ox: f32,
    oz: f32,
    cell: f32,
    n: u32,
    tx: u32,
    tz: u32,
    /// loaded tiles: (tile index, raw tile)
    tiles: Vec<(u32, Box<[Block]>)>,
    /// tile indices known to have no data (water / outside): no reads for them again
    empty: Vec<u32>,
    pub bytes: usize,
    pub loads: u32,
    /// s36 perf36: pieces of the tile table read last (number, last use, 42 entries): every tile cost a Memory Stick read of 12
    /// bytes besides its own (half of all reads while driving); 42 tiles = 672 m of one row
    rows: Vec<(u32, u32, Box<[u8; ROW36 * 12]>)>,
    rows_t: u32,
}
const ROW36: usize = if option_env!("STILWATER_PERF36_IO_OLD").is_some() { 1 } else { 42 };

const FINE_LOAD: f32 = 7.0;
const FINE_DROP: f32 = 16.0;
/// s33 walk33: above this many bytes only the tiles the body can reach stay (4-deck interchange (283, 1114): 40-90 KiB a
/// tile, 376 KiB within FINE_DROP; the tiles within FINE_LOAD are 4 at most and are never dropped).
const FINE_CAP: usize = 176 * 1024;
const FINE_DROP_FULL: f32 = FINE_LOAD + 1.0;
/// Clearance the player needs above the feet (fine.rs HEAD).
const FINE_HEAD: f32 = 1.5;
/// s33 walk33: layers per cell read (was 3: the 4-level highway stack at (278, 45, 1120) lost its top deck).
const FINE_LAYERS: usize = 4;

impl Fine {
    /// s36 perf36: table entry of tile `i` (offset, packed length, raw length).
    fn entry(&mut self, i: u32) -> Option<[u8; 12]> {
        let (b, k) = (i / ROW36 as u32, i as usize % ROW36 * 12);
        self.rows_t += 1;
        let at = match self.rows.iter().position(|r| r.0 == b) {
            Some(p) => p,
            None => {
                // (the last piece of the table may read a little of the tiles behind it: the file goes on)
                let p = if self.rows.len() < 24 {
                    self.rows.push((u32::MAX, 0, Box::new([0; ROW36 * 12])));
                    self.rows.len() - 1
                } else {
                    (0..self.rows.len()).min_by_key(|&p| self.rows[p].1)?
                };
                self.rows[p].0 = u32::MAX;
                if !unsafe { read_at(self.fd, 32 + b * (ROW36 * 12) as u32, &mut self.rows[p].2[..]) } {
                    return None;
                }
                self.rows[p].0 = b;
                p
            }
        };
        self.rows[at].1 = self.rows_t;
        self.rows[at].2[k..k + 12].try_into().ok()
    }

    fn open() -> Option<Self> {
        let fd = [c"ground.pak", c"ms0:/PSP/GAME/StilwaterPSP/ground.pak"]
            .iter()
            .map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) })
            .find(|fd| fd.0 >= 0)?;
        let mut h = [0u8; 32];
        if !unsafe { read_at(fd, 0, &mut h) } || &h[0..4] != b"SWF1" || u32_at(&h, 4) != 1 {
            unsafe { sceIoClose(fd) };
            return None;
        }
        Some(Self { fd, ox: f32_at(&h, 8), oz: f32_at(&h, 12), cell: f32_at(&h, 16), n: u32_at(&h, 20), tx: u32_at(&h, 24), tz: u32_at(&h, 28), tiles: Vec::new(), empty: Vec::new(), bytes: 0, loads: 0, rows: Vec::with_capacity(24), rows_t: 0 })
    }

    /// Load the tiles within FINE_LOAD of `at` (at most `budget` reads), drop those beyond FINE_DROP.
    pub fn stream(&mut self, at: Vec3, budget: u32) -> u32 {
        let span = self.n as f32 * self.cell;
        let (fox, foz) = (self.ox, self.oz);
        let rect_d = |tx: u32, tz: u32| {
            let (x0, z0) = (fox + tx as f32 * span, foz + tz as f32 * span);
            let dx = (x0 - at.x).max(at.x - x0 - span).max(0.0);
            let dz = (z0 - at.z).max(at.z - z0 - span).max(0.0);
            (dx * dx + dz * dz).sqrt()
        };
        let (n, tx) = (self.n, self.tx);
        let mut freed = 0;
        // s12 int12: a store interior was loaded / dropped: its fine tiles reload (below)
        #[cfg(target_os = "psp")]
        let (int_changed, int_dirty): (bool, fn(u32, u32) -> bool) = (crate::interior::fine_changed(), crate::interior::fine_dirty);
        #[cfg(not(target_os = "psp"))]
        let (int_changed, int_dirty): (bool, fn(u32, u32) -> bool) = (false, |_, _| false);
        let drop = if self.bytes > FINE_CAP && !crate::game::WALK33_OLD { FINE_DROP_FULL } else { FINE_DROP };
        self.tiles.retain(|t| {
            let keep = rect_d(t.0 % tx, t.0 / tx) <= drop && !(int_changed && int_dirty(t.0 % tx, t.0 / tx));
            if !keep {
                freed += t.1.len() * 16;
            }
            keep
        });
        self.bytes -= freed;
        let t0 = |v: f32, o: f32| (((v - FINE_LOAD - o) / span).floor().max(0.0)) as u32;
        let t1 = |v: f32, o: f32, m: u32| ((((v + FINE_LOAD - o) / span).floor()) as i64).clamp(-1, m as i64 - 1);
        let mut done = 0;
        for tz in t0(at.z, self.oz)..=(t1(at.z, self.oz, self.tz).max(0) as u32) {
            for txx in t0(at.x, self.ox)..=(t1(at.x, self.ox, self.tx).max(0) as u32) {
                if txx >= self.tx || tz >= self.tz || rect_d(txx, tz) > FINE_LOAD {
                    continue;
                }
                let i = tz * tx + txx;
                // s12 int12: a loaded store interior's own tile (interiors open inside)
                #[cfg(target_os = "psp")]
                if let Some((p, raw)) = crate::interior::fine_tile(self.ox, self.oz, txx, tz) {
                    if !self.tiles.iter().any(|t| t.0 == i) {
                        let mut t = blocks(raw).into_boxed_slice();
                        if unpack(p, &mut bytes_mut(&mut t)[..raw]) {
                            self.bytes += t.len() * 16;
                            self.loads += 1;
                            self.tiles.push((i, t));
                        }
                    }
                    continue;
                }
                if self.tiles.iter().any(|t| t.0 == i) || self.empty.contains(&i) {
                    continue;
                }
                if done >= budget {
                    return done;
                }
                done += 1;
                let Some(e) = self.entry(i) else { continue }; // s36 perf36
                let (off, plen, raw) = (u32_at(&e, 0), u32_at(&e, 4) as usize, u32_at(&e, 8) as usize);
                if off == 0 || raw < 8 || raw > 8 + (n * n) as usize * 4 + 6 * FINE_LAYERS * (n * n) as usize {
                    self.empty.push(i);
                    if self.empty.len() > 64 {
                        self.empty.remove(0);
                    }
                    continue;
                }
                let mut packed = vec![0u8; plen];
                if !unsafe { read_at(self.fd, off, &mut packed) } {
                    continue;
                }
                let mut t = blocks(raw).into_boxed_slice();
                if unpack(&packed, &mut bytes_mut(&mut t)[..raw]) {
                    self.bytes += t.len() * 16;
                    self.loads += 1;
                    self.tiles.push((i, t));
                }
            }
        }
        done
    }

    /// s33 car33: see World::stream_fine_car.
    fn stream_car(&mut self, at: Vec3, vel: Vec3) -> u32 {
        const CAR_R: f32 = 4.0;
        const CAR_DROP: f32 = 5.0;
        const CAR_AHEAD: f32 = 0.5;
        /// with this much resident no more tiles ahead, only those round the car (sim on the m3 maps: max 202 KiB)
        const CAR_CAP: usize = 96 * 1024;
        let span = self.n as f32 * self.cell;
        let (ox, oz, tx, tz) = (self.ox, self.oz, self.tx, self.tz);
        let rect_d = |i: u32, p: Vec3| {
            let (x0, z0) = (ox + (i % tx) as f32 * span, oz + (i / tx) as f32 * span);
            let dx = (x0 - p.x).max(p.x - x0 - span).max(0.0);
            let dz = (z0 - p.z).max(p.z - z0 - span).max(0.0);
            (dx * dx + dz * dz).sqrt()
        };
        let far = vel * CAR_AHEAD;
        let mut freed = 0;
        self.tiles.retain(|t| {
            let keep = rect_d(t.0, at).min(rect_d(t.0, at + far)) <= CAR_DROP;
            if !keep {
                freed += t.1.len() * 16;
            }
            keep
        });
        self.bytes -= freed;
        // nearest first: points from the car to the look-ahead point, <= 8 m apart
        let steps = 1 + (far.length() / 8.0) as u32;
        for k in 0..=steps {
            let p = at + far * (k as f32 / steps as f32);
            let lo = |v: f32, o: f32| ((v - CAR_R - o) / span).floor().max(0.0) as u32;
            let hi = |v: f32, o: f32, m: u32| (((v + CAR_R - o) / span).floor().max(0.0) as u32).min(m - 1);
            for z in lo(p.z, oz)..=hi(p.z, oz, tz) {
                for x in lo(p.x, ox)..=hi(p.x, ox, tx) {
                    let i = z * tx + x;
                    if rect_d(i, p) > CAR_R || (k > 0 && self.bytes > CAR_CAP && rect_d(i, at) > CAR_R) || self.tiles.iter().any(|t| t.0 == i) || self.empty.contains(&i) {
                        continue;
                    }
                    #[cfg(target_os = "psp")]
                    if crate::interior::fine_tile(ox, oz, x, z).is_some() {
                        continue; // a loaded store interior: Fine::stream takes it when the player gets out
                    }
                    self.load_car(i);
                    return 1;
                }
            }
        }
        0
    }

    /// s33 car33: read tile `i` (as in `stream`).
    fn load_car(&mut self, i: u32) {
        let nn = (self.n * self.n) as usize;
        let Some(e) = self.entry(i) else { return }; // s36 perf36
        let (off, plen, raw) = (u32_at(&e, 0), u32_at(&e, 4) as usize, u32_at(&e, 8) as usize);
        if off == 0 || raw < 8 || raw > 8 + nn * 4 + 6 * FINE_LAYERS * nn {
            self.empty.push(i);
            if self.empty.len() > 64 {
                self.empty.remove(0);
            }
            return;
        }
        let mut packed = vec![0u8; plen];
        if !unsafe { read_at(self.fd, off, &mut packed) } {
            return;
        }
        let mut t = blocks(raw).into_boxed_slice();
        if unpack(&packed, &mut bytes_mut(&mut t)[..raw]) {
            self.bytes += t.len() * 16;
            self.loads += 1;
            self.tiles.push((i, t));
        }
    }

    /// The kept layers (top, ceiling; lowest first) of the cell under (x, z): None = no fine
    /// data here (not loaded / water): use the 2 m map. An empty list = blocked.
    fn cell_layers(&self, x: f32, z: f32, out: &mut [(f32, f32); FINE_LAYERS]) -> Option<usize> {
        let cx = ((x - self.ox) / self.cell).floor();
        let cz = ((z - self.oz) / self.cell).floor();
        if cx < 0.0 || cz < 0.0 {
            return None;
        }
        let (cx, cz) = (cx as u32, cz as u32);
        let (tx, tz) = (cx / self.n, cz / self.n);
        if tx >= self.tx || tz >= self.tz {
            return None;
        }
        let i = tz * self.tx + tx;
        let t = &self.tiles.iter().find(|t| t.0 == i)?.1;
        let b = bytes(t);
        let nn = (self.n * self.n) as usize;
        let k = ((cz % self.n) * self.n + cx % self.n) as usize;
        let base = u16_at(b, 2) as i16 as f32;
        let ne = u16_at(b, 4) as usize;
        let small = u16_at(b, 0) == 1;
        let mut cnt = 0;
        let mut put = |t: Option<f32>, c: Option<f32>| {
            if let Some(t) = t {
                if cnt < FINE_LAYERS {
                    out[cnt] = (t, c.unwrap_or(f32::MAX));
                    cnt += 1;
                }
            }
        };
        if small {
            let h = |v: u8| (base + v as f32 * 2.0) / 16.0;
            let (tv, cv) = (b[8 + k], b[8 + nn + k]);
            put((tv != 255).then(|| h(tv)), (cv != 255).then(|| h(cv)));
            let ex = 8 + 2 * nn;
            let (lo, hi) = Self::extras(b, ex, ne, 4, k);
            for e in lo..hi {
                let a = ex + e * 4;
                let (tv, cv) = (b[a + 2], b[a + 3]);
                put((tv != 255).then(|| h(tv)), (cv != 255).then(|| h(cv)));
            }
        } else {
            let h = |v: i16| v as f32 / 16.0;
            let (tv, cv) = (u16_at(b, 8 + k * 2) as i16, u16_at(b, 8 + nn * 2 + k * 2) as i16);
            put((tv != i16::MIN).then(|| h(tv)), (cv != i16::MAX).then(|| h(cv)));
            let ex = 8 + 4 * nn;
            let (lo, hi) = Self::extras(b, ex, ne, 6, k);
            for e in lo..hi {
                let a = ex + e * 6;
                let (tv, cv) = (u16_at(b, a + 2) as i16, u16_at(b, a + 4) as i16);
                put((tv != i16::MIN).then(|| h(tv)), (cv != i16::MAX).then(|| h(cv)));
            }
        }
        Some(cnt)
    }

    /// Range of extras entries for cell `k` (sorted by cell): binary search.
    fn extras(b: &[u8], at: usize, ne: usize, size: usize, k: usize) -> (usize, usize) {
        let cell = |e: usize| u16_at(b, at + e * size) as usize;
        let (mut lo, mut hi) = (0, ne);
        while lo < hi {
            let m = (lo + hi) / 2;
            if cell(m) < k { lo = m + 1 } else { hi = m }
        }
        let mut e = lo;
        while e < ne && cell(e) == k {
            e += 1;
        }
        (lo, e)
    }

    /// Ground for feet height `feet` at (x, z): the highest layer <= feet + step with room
    /// above. Outer None = no fine data; Some(None) = blocked.
    pub fn pick(&self, x: f32, z: f32, feet: f32, step: f32) -> Option<Option<f32>> {
        let mut l = [(0.0f32, 0.0f32); FINE_LAYERS];
        let n = self.cell_layers(x, z, &mut l)?;
        let mut best: Option<f32> = None;
        for &(t, c) in &l[..n] {
            if t <= feet + step && c >= t.max(feet) + FINE_HEAD && best.is_none_or(|b| t > b) {
                best = Some(t);
            }
        }
        Some(best)
    }

    /// `pick` blended with the 4 nearest cell centres that are within 0.3 m of it (slopes and
    /// stairs without 1/8 m stair-steps under the feet).
    pub fn smooth(&self, x: f32, z: f32, feet: f32, step: f32) -> Option<Option<f32>> {
        let h = self.pick(x, z, feet, step)?;
        let Some(h0) = h else { return Some(None) };
        let (u, v) = ((x - self.ox) / self.cell - 0.5, (z - self.oz) / self.cell - 0.5);
        let (i0, j0) = (u.floor(), v.floor());
        let (tu, tv) = (u - i0, v - j0);
        let at = |di: f32, dj: f32| {
            let (px, pz) = (self.ox + (i0 + di + 0.5) * self.cell, self.oz + (j0 + dj + 0.5) * self.cell);
            self.pick(px, pz, feet, step).flatten().filter(|g| (g - h0).abs() <= 0.3).unwrap_or(h0)
        };
        let a = at(0.0, 0.0) + (at(1.0, 0.0) - at(0.0, 0.0)) * tu;
        let b = at(0.0, 1.0) + (at(1.0, 1.0) - at(0.0, 1.0)) * tu;
        Some(Some(a + (b - a) * tv))
    }
}

/// PackBits (tools/psp-pack fine.rs pack): false if the data does not fill `out` exactly.
fn unpack(src: &[u8], out: &mut [u8]) -> bool {
    let (mut i, mut o) = (0, 0);
    while i < src.len() {
        let c = src[i] as usize;
        i += 1;
        if c < 128 {
            if i + c + 1 > src.len() || o + c + 1 > out.len() {
                return false;
            }
            out[o..o + c + 1].copy_from_slice(&src[i..i + c + 1]);
            i += c + 1;
            o += c + 1;
        } else {
            let r = c - 125;
            if i >= src.len() || o + r > out.len() {
                return false;
            }
            out[o..o + r].fill(src[i]);
            i += 1;
            o += r;
        }
    }
    o == out.len()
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

/// s27 gfx27: STILWATER_GFX27_OLD build = the s26 texture cache (volatile pages only, one texture per page).
pub const GFX27_OLD: bool = option_env!("STILWATER_GFX27_OLD").is_some();

/// s27 gfx27: read into VRAM through a small RAM buffer (the Memory Stick driver writes main RAM only).
/// s30 slow30: Memory Stick reads of the world streamer (count, bytes, time, slowest) since boot - logged by
/// console.rs (heartbeat + slow-frame lines) so a real-PSP log shows whether a slowdown is I/O.
pub static IO_READS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static IO_BYTES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static IO_US: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static IO_MAX_US: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static IO_ERRORS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// s36 perf36: IO_US when this frame's streaming began, and its list number.
static IO_MARK: [core::sync::atomic::AtomicU32; 2] = [const { core::sync::atomic::AtomicU32::new(0) }; 2];
/// s36 perf36 (hitch): one frame could read 2 cells + 6 textures + up to 4 height tiles, each several ms on a Memory Stick.
/// After this much reading in a frame the rest waits for the next one (loading loops read on). STILWATER_PERF36_IO_OLD = off.
const IO_FRAME_US: u32 = if option_env!("STILWATER_PERF36_IO_OLD").is_some() { u32::MAX } else { 12_000 };
fn io_begin() {
    if IO_MARK[1].swap(crate::gfx35::cur(), Relaxed) != crate::gfx35::cur() {
        IO_MARK[0].store(IO_US.load(Relaxed), Relaxed);
    }
}
/// May this frame go on reading?
fn io_ok() -> bool {
    IO_US.load(Relaxed).wrapping_sub(IO_MARK[0].load(Relaxed)) < IO_FRAME_US
}
/// s36 perf36: farther textures (1/16 m) are not read now: a wait for the city after a jump takes the sharp ones round the
/// player along, the rest comes in the next frames as on a walk. u32::MAX = no limit.
pub static TEX_LIMIT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
/// QA: reads as slow as a Memory Stick (GUESSED: 2 ms + 4 MiB/s; the USER's log: 14-16 ms for a radio block, up to 27).
const SLOW_IO: bool = option_env!("STILWATER_QA_SLOWIO36").is_some();
fn io_note(t0: u64, bytes: usize, ok: bool) {
    use core::sync::atomic::Ordering::Relaxed;
    if SLOW_IO {
        unsafe { psp::sys::sceKernelDelayThread(2000 + bytes as u32 / 4) };
    }
    let us = (unsafe { psp::sys::sceKernelGetSystemTimeWide() } as u64).saturating_sub(t0).min(u32::MAX as u64) as u32;
    IO_READS.fetch_add(1, Relaxed);
    IO_BYTES.fetch_add(bytes as u32, Relaxed);
    IO_US.fetch_add(us, Relaxed);
    IO_MAX_US.fetch_max(us, Relaxed);
    if !ok {
        IO_ERRORS.fetch_add(1, Relaxed);
    }
}

unsafe fn read_at_vram(fd: SceUid, at: u32, out: &mut [u8]) -> bool {
    let t0 = unsafe { psp::sys::sceKernelGetSystemTimeWide() } as u64;
    let ok = unsafe { read_at_vram0(fd, at, out) };
    io_note(t0, out.len(), ok);
    ok
}

unsafe fn read_at_vram0(fd: SceUid, at: u32, out: &mut [u8]) -> bool {
    #[repr(C, align(64))]
    struct Bounce([u8; 4096]);
    static mut BOUNCE: Bounce = Bounce([0; 4096]);
    unsafe {
        let buf = &raw mut BOUNCE;
        sceIoLseek(fd, at as i64, IoWhence::Set);
        let mut done = 0;
        while done < out.len() {
            let want = (out.len() - done).min(4096);
            let mut got = 0;
            while got < want {
                let n = sceIoRead(fd, (*buf).0.as_mut_ptr().add(got).cast(), (want - got) as u32);
                if n <= 0 {
                    return false;
                }
                got += n as usize;
            }
            core::ptr::copy_nonoverlapping((*buf).0.as_ptr(), out.as_mut_ptr().add(done), want);
            done += want;
        }
        true
    }
}

unsafe fn read_at(fd: SceUid, at: u32, out: &mut [u8]) -> bool {
    let t0 = unsafe { psp::sys::sceKernelGetSystemTimeWide() } as u64;
    let ok = unsafe { read_at0(fd, at, out) };
    io_note(t0, out.len(), ok);
    ok
}

unsafe fn read_at0(fd: SceUid, at: u32, out: &mut [u8]) -> bool {
    unsafe {
        sceIoLseek(fd, at as i64, IoWhence::Set);
        let mut done = 0;
        while done < out.len() {
            let n = sceIoRead(fd, out.as_mut_ptr().add(done).cast(), (out.len() - done) as u32);
            if n <= 0 {
                return false;
            }
            done += n as usize;
        }
        true
    }
}

/// s36 perf36: STILWATER_PERF36_BACK_OLD build = the 16 byte batch table.
const BACK36_OLD: bool = option_env!("STILWATER_PERF36_BACK_OLD").is_some();

impl World {
    pub fn open() -> Option<Self> {
        Self::open_from(&[c"stilwater.pak", c"ms0:/PSP/GAME/StilwaterPSP/stilwater.pak"], false)
    }

    /// The small objects of the full-detail chunks (tools/psp-pack props.rs).
    pub fn open_props() -> Option<Self> {
        Self::open_from(&[c"props.pak", c"ms0:/PSP/GAME/StilwaterPSP/props.pak"], true)
    }

    fn open_from(paths: &[&core::ffi::CStr], volatile: bool) -> Option<Self> {
        let fd = paths
            .iter()
            .map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) })
            .find(|fd| fd.0 >= 0)?;
        let size = unsafe { sceIoLseek(fd, 0, IoWhence::End) } as u32;
        let mut head = [0u8; 64];
        if !unsafe { read_at(fd, 0, &mut head) } || &head[0..4] != b"SWP1" {
            return None;
        }
        let geo_start = u32_at(&head, 60);
        let res_end = match u32_at(&head, 52) {
            r if r > 0 && r <= geo_start => r,
            _ => geo_start,
        };
        let hm = u32_at(&head, 44);
        let version = u32_at(&head, 4);
        let mut front = None;
        if volatile {
            if let Some(p) = vol_alloc(res_end as usize) {
                front = Some(Front::Volatile(p, res_end as usize));
            }
        }
        let geo_start = res_end;
        let mut front = front.unwrap_or_else(|| Front::Heap(blocks(geo_start as usize)));
        // s36 perf36: the tail of the file (heights, texture / record / batch tables) is only read here; the game keeps the
        // heights and a 6 byte form of the batches (the textures and records were in RAM twice). -2.5 MiB
        let tail = (size - hm) as usize;
        let mut high = crate::highmem::HighBlock::new(tail);
        let mut low = if high.is_none() { blocks(tail) } else { Vec::new() };
        let raw = match high.as_mut() {
            Some(h) => h.bytes_mut(),
            None => &mut bytes_mut(&mut low)[..tail],
        };
        unsafe {
            if !read_at(fd, 0, &mut front.bytes_mut()[..geo_start as usize]) {
                return None;
            }
            if !read_at(fd, hm, raw) {
                return None;
            }
        }
        let b: &[u8] = raw;
        let at = |off: u32| (off - hm) as usize;
        let (tn, to) = (u32_at(&head, 8) as usize, at(u32_at(&head, 12)));
        let (cn, co) = (u32_at(&head, 16) as usize, at(u32_at(&head, 20)));
        let (bn, bo) = (u32_at(&head, 24) as usize, at(u32_at(&head, 28)));
        let mut textures: Vec<Texture> = (0..tn)
            .map(|i| {
                let a = to + i * 32;
                Texture {
                    w16: u16_at(b, a),
                    h16: u16_at(b, a + 2),
                    lv8: b[a + 4],
                    alpha: b[a + 5] & 1 != 0,
                    bpp4: b[a + 5] & 2 != 0,
                    clut: u32_at(b, a + 8),
                    level_off: [0, 1, 2, 3, 4].map(|k| u32_at(b, a + 12 + k * 4)),
                }
            })
            .collect();
        let (back, batch_at, batch6) = {
            // heights = everything in front of the first table
            let heights = to.min(co).min(bo);
            let short = |i: usize| -> Option<[u16; 3]> {
                let w = |k: usize| u32_at(b, bo + i * 16 + k * 4);
                let (t, uv, first, n) = (w(0) & 0xffff, w(1) >> 23, w(2), w(3));
                // uv scale 1, 2 .. 128
                (t < 4096 && w(1) & 0x7f_ffff == 0 && (127..135).contains(&uv) && first <= 0xffff && n <= 0xffff).then(|| [(t | (w(0) >> 16 & 1) << 12 | (uv - 127) << 13) as u16, first as u16, n as u16])
            };
            let six = !BACK36_OLD && (0..bn).all(|i| short(i).is_some());
            let at = heights.next_multiple_of(16);
            let mut back = blocks(at + bn * if six { 6 } else { 16 });
            let o = bytes_mut(&mut back);
            o[..heights].copy_from_slice(&b[..heights]);
            if six {
                for i in 0..bn {
                    for (k, v) in short(i).unwrap_or_default().iter().enumerate() {
                        o[at + i * 6 + k * 2..at + i * 6 + k * 2 + 2].copy_from_slice(&v.to_le_bytes());
                    }
                }
            } else {
                o[at..at + bn * 16].copy_from_slice(&b[bo..bo + bn * 16]);
            }
            crate::frontend::log(&alloc::format!("perf36 tables: {} KiB kept of {} KiB ({} byte batches)", back.len() / 64, tail / 1024, if six { 6 } else { 16 }));
            (back, at, six)
        };
        if !volatile {
            crate::walls::open(&mut textures); // s31 bld31: + the near walls' textures
        }
        let tn = textures.len();
        let batch = |i: usize| {
            let a = bo + i * 16;
            Batch { tex: u16_at(b, a), alpha: u16_at(b, a + 2) & 1 != 0, uv_scale: f32_at(b, a + 4), first_index: u32_at(b, a + 8), index_count: u32_at(b, a + 12) }
        };
        let cells = (0..cn)
            .map(|i| {
                let a = co + i * if version >= 2 { 64 } else { 48 };
                let center = Vec3::new(f32_at(b, a), f32_at(b, a + 4), f32_at(b, a + 8));
                let half = Vec3::new(f32_at(b, a + 12), f32_at(b, a + 16), f32_at(b, a + 20));
                let idx_off = u32_at(b, a + 32);
                let (fb, bc) = (u32_at(b, a + 36), u32_at(b, a + 40));
                let indices: u32 = (fb..fb + bc).map(|x| batch(x as usize).index_count).sum();
                Cell {
                    center,
                    half,
                    radius: half.length(),
                    vert_off: u32_at(b, a + 24),
                    idx_off,
                    // s18 perf18: + the quadrant table (psp-pack pak.rs, record +60 = its length)
                    end: match if version >= 2 { u32_at(b, a + 60) } else { 0 } {
                        0 => idx_off + indices * 2,
                        ql => ((idx_off + indices * 2 + 3) & !3) + ql,
                    },
                    first_batch: fb,
                    batch_count: bc,
                    tris: u32_at(b, a + 44),
                    far: if version >= 2 && f32_at(b, a + 48) > 0.0 { f32_at(b, a + 48) } else { f32::MAX },
                    near: if version >= 2 { f32_at(b, a + 52) } else { 0.0 },
                    group: if version >= 2 { u32_at(b, a + 56) } else { 0 },
                    hide: false,
                    data: None,
                    prio: u32::MAX,
                }
            })
            .collect();
        let hb = at(hm);
        let mut world = Self {
            fd,
            hm_ox: f32_at(b, hb),
            hm_oz: f32_at(b, hb + 4),
            hm_spacing: f32_at(b, hb + 8),
            hm_tx: u32_at(b, hb + 12),
            hm_tz: u32_at(b, hb + 16),
            hm_n: u32_at(b, hb + 20),
            hm_table: (hb + 24) as u32,
            tiles: (0..(u32_at(b, hb + 12) * u32_at(b, hb + 16)) as usize).map(|_| None).collect(),
            hm_table2: {
                let t2 = hb + 24 + (u32_at(b, hb + 12) * u32_at(b, hb + 16)) as usize * 4;
                if b.len() >= t2 + 4 && &b[t2..t2 + 4] == b"HM2T" { (t2 + 4) as u32 } else { 0 }
            },
            tiles2: Vec::new(), hm_at: (0.0, 0.0),
            res_end,
            tex_slot: alloc::vec![u16::MAX; tn],
            slots: Vec::new(),
            slot_base: 0,
            slot_size: 0,
            slot_heap: Vec::new(),
            pages: Vec::new(), // s27 gfx27
            slot_d: Vec::new(),
            slot_list: Vec::new(), // s35 look35
            evict_list: 0,
            tex_wait: false,
            last_list: 0,
            last_budget: 0,
            tex_need: alloc::vec![0; tn],
            frame: 0,
            tex_loaded: 0,
            tex_diag: (0, 0, 0), // s27 gfx27
            loaded: Vec::new(),
            scratch_want: Vec::new(), // s15 freeze15
            scratch_tex: Vec::new(),
            scratch_groups: Vec::new(),
            grid_start: Vec::new(), // s18 perf18
            grid_items: Vec::new(),
            grid_o: (0.0, 0.0),
            grid_n: (0, 0),
            grid_maxh: 0.0,
            grid_fine: 0.0,
            scratch_vis: Vec::new(),
            fine: if volatile { None } else { Fine::open() },
            props: volatile,
            want_near: 0,
            skip_near: 0,
            skip_far: 0,
            textures,
            cells,
            batch_at,
            batch6,
            spawn: Vec3::new(f32_at(&head, 32), f32_at(&head, 36), f32_at(&head, 40)),
            water_y: f32_at(&head, 48),
            l34: matches!(u32_at(&head, 56), crate::graphics::L34_FLAG | crate::skin35::PAK_FLAG),
            strip35: u32_at(&head, 56) == crate::skin35::PAK_FLAG, // s35 look35
            resident_bytes: if matches!(front, Front::Heap(_)) { geo_start as usize } else { 0 } + back.len() * 16,
            volatile: matches!(front, Front::Volatile(..)),
            streamed_bytes: 0,
            back_at: hm,
            front,
            back,
        };
        unsafe { sceKernelDcacheWritebackAll() };
        let spawn = world.spawn;
        world.stream_height(spawn);
        Some(world)
    }

    fn level_bytes(t: &Texture, l: usize) -> usize {
        let n = ((t.w() >> l) * (t.h() >> l)) as usize;
        if t.bpp4 { n / 2 } else { n }
    }

    /// Bytes of a texture's streamed levels (contiguous from level 0), 0 if all resident.
    fn big_len(&self, t: &Texture) -> usize {
        if t.clut & crate::walls::WALL != 0 {
            // s31 bld31: CLUT + every level in one piece
            let l = t.levels() as usize - 1;
            return (t.level_off[l] - (t.clut & !crate::walls::WALL)) as usize + Self::level_bytes(t, l);
        }
        let last = (0..t.levels() as usize).filter(|&l| t.level_off[l] >= self.res_end).last();
        last.map_or(0, |l| (t.level_off[l] - t.level_off[0]) as usize + Self::level_bytes(t, l))
    }

    /// Set up the texture cache: the rest of the volatile partition (after props.pak),
    /// else `heap_bytes` of normal RAM. Call after every pak is open.
    /// s27 gfx27: + the unused VRAM (graphics::vram_cache: ~900 KiB after the 3 colour + depth buffers and the sky)
    /// as more pages, and pages split into 2 / 4 / 8 sub-slots for small textures (GFX27_OLD = the s26 cache).
    pub fn init_texture_cache(&mut self, heap_bytes: usize) {
        // s31 bld31: half a page must hold a near-wall texture (128 px T4 + CLUT = 10816 B)
// s34 wall34: with 256 px facade atlases (43 KiB, psp-pack facade.rs) a quarter page holds it instead
        let part = if self.textures.iter().any(|t| t.clut & crate::walls::WALL == 0 && self.big_len(t) > 24 * 1024) { 4 } else { 2 };
        let size = self.textures.iter().map(|t| self.big_len(t) * if t.clut & crate::walls::WALL != 0 && t.bpp4 && t.h() <= 128 { part } else { 1 }).max().unwrap_or(0).next_multiple_of(128); // s27 gfx27: /8 stays 16-aligned
        if size == 0 {
            return;
        }
        let left = vol_left();
        let (base, bytes) = match (left >= size * 16).then(|| vol_alloc(left)).flatten() {
            Some(p) => (p as usize, left),
            None => {
                self.slot_heap = blocks(heap_bytes);
                (self.slot_heap.as_ptr() as usize, heap_bytes)
            }
        };
        self.slot_base = base;
        self.slot_size = size;
        self.pages = (0..bytes / size).map(|k| (base + k * size, 0u8, false)).collect();
        if !GFX27_OLD {
            if let Some((vb, vn)) = crate::graphics::vram_cache() {
                self.pages.extend((0..vn / size).map(|k| (vb + k * size, 0u8, true)));
            }
        }
        self.slots = alloc::vec![(u16::MAX, 0); self.pages.len() * 8];
        self.slot_d = alloc::vec![u16::MAX; self.pages.len() * 8];
        self.slot_list = alloc::vec![core::cell::Cell::new(0); self.pages.len() * 8]; // s35 look35
    }

    /// s27 gfx27: address of sub-slot `s`.
    fn slot_addr(&self, s: usize) -> usize {
        let (base, class, _) = self.pages[s / 8];
        base + (s % 8) * (self.slot_size >> class)
    }

    /// s27 gfx27: smallest page class whose sub-slot holds `len` bytes.
    fn class_for(&self, len: usize) -> u8 {
        if GFX27_OLD {
            return 0;
        }
        let mut c = 0;
        while c < 3 && (self.slot_size >> (c + 1)) >= len {
            c += 1;
        }
        c
    }

    fn evict_slot(&mut self, s: usize) {
        let old = self.slots[s].0;
        if old != u16::MAX {
            self.tex_slot[old as usize] = u16::MAX;
            self.tex_loaded -= 1;
        }
        self.slots[s] = (u16::MAX, 0);
        self.slot_d[s] = u16::MAX;
        self.evict_list = self.evict_list.max(self.slot_list[s].get()); // s35 look35
    }

    /// s27 gfx27: a sub-slot of class `c` for a texture wanted at distance `dq` (1/16 m): a free one, else the least
    /// recently needed one not needed this frame, else a whole page nothing on it was needed this frame (re-split),
    /// else (not GFX27_OLD) the farthest needed one / page whose textures are all >= 8 m farther than `dq`.
    fn pick_slot(&mut self, c: u8, dq: u32, frame: u32) -> Option<usize> {
        let n = 1usize << c;
        let mut best: Option<(u32, usize)> = None;
        for (p, &(_, pc, _)) in self.pages.iter().enumerate() {
            if pc != c {
                continue;
            }
            for k in 0..n {
                let s = p * 8 + k;
                let sc = if self.slots[s].0 == u16::MAX {
                    if self.slots[s].1 == frame {
                        continue; // s35 look35: emptied for a texture this call, the running list still reads it
                    }
                    0
                } else if self.slots[s].1 != frame { self.slots[s].1 + 1 } else { continue };
                if best.is_none_or(|b| sc < b.0) {
                    best = Some((sc, s));
                }
            }
        }
        if let Some((_, s)) = best {
            self.evict_slot(s);
            return Some(s);
        }
        // a page of another class with nothing needed this frame (least recently needed)
        let mut page: Option<(u32, usize)> = None;
        for (p, &(_, pc, _)) in self.pages.iter().enumerate() {
            let subs = &self.slots[p * 8..p * 8 + (1usize << pc)];
            if subs.iter().any(|x| x.0 != u16::MAX && x.1 == frame) {
                continue;
            }
            let last = subs.iter().map(|x| if x.0 == u16::MAX { 0 } else { x.1 + 1 }).max().unwrap_or(0);
            if page.is_none_or(|b| last < b.0) {
                page = Some((last, p));
            }
        }
        if page.is_none() && !GFX27_OLD {
            // nearer wins: everything is needed this frame -> drop the farthest (>= 8 m farther than this one)
            let lim = dq + 8 * 16;
            let mut far: Option<(u32, usize, bool)> = None; // (distance, slot or page, whole page)
            for (p, &(_, pc, _)) in self.pages.iter().enumerate() {
                let nk = 1usize << pc;
                let near_d = (0..nk).map(|k| if self.slots[p * 8 + k].0 == u16::MAX { u32::MAX } else { self.slot_d[p * 8 + k] as u32 }).min().unwrap_or(u32::MAX);
                if pc == c {
                    for k in 0..nk {
                        let d = self.slot_d[p * 8 + k] as u32;
                        if self.slots[p * 8 + k].0 != u16::MAX && d > lim && far.is_none_or(|f| d > f.0) {
                            far = Some((d, p * 8 + k, false));
                        }
                    }
                } else if near_d != u32::MAX && near_d > lim && far.is_none_or(|f| near_d > f.0) {
                    far = Some((near_d, p, true));
                }
            }
            match far {
                Some((_, s, false)) => {
                    self.evict_slot(s);
                    return Some(s);
                }
                Some((_, p, true)) => page = Some((0, p)),
                None => {}
            }
        }
        let (_, p) = page?;
        for k in 0..8 {
            self.evict_slot(p * 8 + k);
        }
        for k in 0..8 {
            self.slot_list[p * 8 + k].set(self.evict_list); // s35 look35: the new sub-slots lie on the old ones' memory
        }
        self.pages[p].1 = c;
        Some(p * 8)
    }

    /// s27 gfx27 (QA log): textures by streamed bytes: [none, <= 1 KiB, <= 4 KiB, <= 5 KiB, <= 16 KiB, bigger]
    pub fn big_len_hist(&self) -> [u32; 6] {
        let mut h = [0u32; 6];
        for t in &self.textures {
            let n = self.big_len(t);
            h[match n { 0 => 0, 1..=1024 => 1, 1025..=4096 => 2, 4097..=5120 => 3, 5121..=16384 => 4, _ => 5 }] += 1;
        }
        h
    }

    pub fn texture_slots(&self) -> (usize, usize, usize) {
        (self.slots.iter().filter(|s| s.0 != u16::MAX).count(), self.pages.len(), self.slot_size) // s27 gfx27: (used sub-slots, pages, page bytes)
    }

    /// Bind texture `i`: the full mip chain when its big levels are cached, else the
    /// resident small levels (the GE samples them with the same UVs).
    pub unsafe fn bind_texture(&self, i: usize) {
        let t = &self.textures[i];
        let slot = self.tex_slot[i];
        if slot != u16::MAX {
            self.slot_list[slot as usize].set(crate::gfx35::cur()); // s35 look35
        }
        if t.clut & crate::walls::WALL != 0 {
            // s31 bld31: near wall texture, all of it in the cache (walls.rs checks texture_ready)
            if slot == u16::MAX {
                return;
            }
            let (base, off) = (self.slot_addr(slot as usize) as *const u8, t.clut & !crate::walls::WALL);
            const LV: [MipmapLevel; 5] = [MipmapLevel::None, MipmapLevel::Level1, MipmapLevel::Level2, MipmapLevel::Level3, MipmapLevel::Level4];
            unsafe {
                let (fmt, blocks) = if t.bpp4 { (TexturePixelFormat::PsmT4, 2) } else { (TexturePixelFormat::PsmT8, 32) };
                sceGuTexMode(fmt, t.levels() as i32 - 1, 0, 1);
                sceGuClutLoad(blocks, base.cast());
                for l in 0..t.levels() as usize {
                    let (lw, lh) = ((t.w() >> l) as i32, (t.h() >> l) as i32);
                    sceGuTexImage(LV[l], lw, lh, lw, base.add((t.level_off[l] - off) as usize).cast());
                }
            }
            return;
        }
        let front = self.front.bytes().as_ptr();
        let at = |l: usize| -> Option<*const u8> {
            let off = t.level_off[l];
            if off < self.res_end {
                Some(unsafe { front.add(off as usize) })
            } else if slot != u16::MAX {
                Some((self.slot_addr(slot as usize) + (off - t.level_off[0]) as usize) as *const u8) // s27 gfx27
            } else {
                None
            }
        };
        let first = (0..t.levels() as usize).find(|&l| at(l).is_some()).unwrap_or(0);
        unsafe {
            let clut: *const u8 = front.add(t.clut as usize);
            let (fmt, blocks) = if t.bpp4 { (TexturePixelFormat::PsmT4, 2) } else { (TexturePixelFormat::PsmT8, 32) };
            sceGuTexMode(fmt, t.levels() as i32 - first as i32 - 1, 0, 1);
            sceGuClutLoad(blocks, clut.cast());
            const LV: [MipmapLevel; 5] = [MipmapLevel::None, MipmapLevel::Level1, MipmapLevel::Level2, MipmapLevel::Level3, MipmapLevel::Level4];
            for l in first..t.levels() as usize {
                let (lw, lh) = ((t.w() >> l) as i32, (t.h() >> l) as i32);
                if let Some(p) = at(l) {
                    sceGuTexImage(LV[l - first], lw, lh, lw.max(if t.bpp4 { 32 } else { 16 }) /* s34 road34: small levels are stored 16 bytes wide */, p.cast());
                }
            }
        }
    }

    /// s36 perf36: `bind_texture` through ge36.rs (nothing for a near-wall texture that is not in the cache).
    pub unsafe fn emit_texture(&self, i: usize, e: &mut crate::ge36::Emit) {
        let t = &self.textures[i];
        let slot = self.tex_slot[i];
        if slot != u16::MAX {
            self.slot_list[slot as usize].set(crate::gfx35::cur());
        }
        let n = t.levels() as usize;
        unsafe {
            if t.clut & crate::walls::WALL != 0 {
                if slot == u16::MAX {
                    return;
                }
                let (base, off) = (self.slot_addr(slot as usize) as *const u8, t.clut & !crate::walls::WALL);
                e.texture(t.bpp4, n as u32, base);
                for l in 0..n {
                    e.level(t.w() >> l, t.h() >> l, t.w() >> l, base.add((t.level_off[l] - off) as usize));
                }
            } else {
                let front = self.front.bytes().as_ptr();
                // without a slot: from the first resident (small) level on
                let first = if slot != u16::MAX { 0 } else { (0..n).find(|&l| t.level_off[l] < self.res_end).unwrap_or(0) };
                let big = if slot != u16::MAX { self.slot_addr(slot as usize) } else { 0 };
                let wide = if t.bpp4 { 32 } else { 16 };
                e.texture(t.bpp4, (n - first) as u32, front.add(t.clut as usize));
                for l in first..n {
                    let off = t.level_off[l];
                    if off >= self.res_end && big == 0 {
                        continue;
                    }
                    let p = if off < self.res_end { front.add(off as usize) } else { (big + (off - t.level_off[0]) as usize) as *const u8 };
                    e.level(t.w() >> l, t.h() >> l, (t.w() >> l).max(wide), p);
                }
            }
            e.texture_end();
        }
    }

    /// s31 bld31: is this near-wall texture in the cache?
    pub fn texture_ready(&self, i: usize) -> bool {
        self.tex_slot[i] != u16::MAX
    }

    /// Cache the big levels of textures used by cells within TEX_RANGE (nearest first).
    fn stream_textures(&mut self, at: Vec3, budget: usize) -> usize {
        if self.slots.is_empty() {
            return 0;
        }
        self.frame += 1;
        let frame = self.frame;
        let mut want = core::mem::take(&mut self.scratch_tex); // s15 freeze15
        want.clear();
        let b = bytes(&self.back);
        for &ci in &self.loaded {
            let c = &self.cells[ci as usize];
            if c.data.is_none() || c.hide {
                continue;
            }
            let (dx, dz) = (c.center.x - at.x, c.center.z - at.z);
            let d = (dx * dx + dz * dz).sqrt() - c.half.x.max(c.half.z); // s18 perf18: hardware sqrt
            if d > TEX_RANGE {
                continue;
            }
            for i in c.first_batch..c.first_batch + c.batch_count {
                let tex = if self.batch6 { u16_at(b, self.batch_at + i as usize * 6) & 0xfff } else { u16_at(b, self.batch_at + i as usize * 16) };
                let dq = (d.max(0.0) * 16.0) as u32;
                if self.tex_need[tex as usize] != frame {
                    self.tex_need[tex as usize] = frame;
                    let s = self.tex_slot[tex as usize];
                    if s != u16::MAX {
                        self.slots[s as usize].1 = frame;
                        self.slot_d[s as usize] = dq.min(u16::MAX as u32) as u16; // s27 gfx27
                    } else {
                        want.push((dq, tex));
                    }
                } else {
                    let s = self.tex_slot[tex as usize]; // s27 gfx27: nearest cell that needs it
                    if s != u16::MAX && (dq as u16) < self.slot_d[s as usize] {
                        self.slot_d[s as usize] = dq.min(u16::MAX as u32) as u16;
                    }
                }
            }
        }
        // s31 bld31: the near walls' textures (src/walls.rs), by the distance of their tile
        if !self.props {
            let (need, slots, slot_d, tex_slot) = (&mut self.tex_need, &mut self.slots, &mut self.slot_d, &self.tex_slot);
            crate::walls::needed(at, |tex, dq| {
                let s = tex_slot[tex as usize];
                if need[tex as usize] != frame {
                    need[tex as usize] = frame;
                    if s != u16::MAX {
                        slots[s as usize].1 = frame;
                        slot_d[s as usize] = dq.min(u16::MAX as u32) as u16;
                    } else {
                        want.push((dq, tex));
                    }
                } else if s != u16::MAX && (dq as u16) < slot_d[s as usize] {
                    slot_d[s as usize] = dq as u16;
                }
            });
        }
        want.sort_unstable();
        let mut n = 0;
        let mut tries = 0;
        let limit = TEX_LIMIT.load(Relaxed);
        for &(dq, tex) in want.iter() {
            if dq > limit {
                break; // s36 perf36
            }
            if tries >= budget || (tries > 0 && budget < 6 && !io_ok()) {
                break;
            }
            let t = &self.textures[tex as usize];
            let len = self.big_len(t);
            if len == 0 {
                continue;
            }
            tries += 1;
            let (mut off0, c) = (t.level_off[0], self.class_for(len));
            let mut fd = self.fd;
            if t.clut & crate::walls::WALL != 0 {
                off0 = t.clut & !crate::walls::WALL; // s31 bld31
                fd = crate::walls::fd().unwrap_or(fd);
            }
            // s27 gfx27: sub-slot of the right size (GFX27_OLD: whole pages, nothing needed this frame is dropped)
            self.evict_list = 0; // s35 look35
            let Some(s) = self.pick_slot(c, dq, frame) else {
                if GFX27_OLD {
                    break;
                }
                continue;
            };
            if crate::gfx35::busy(self.evict_list) {
                // s35 look35: the running list still samples what was there: the slot is empty from now on and gets its
                // texture at the next call (2 frames later) instead of waiting for the GE here
                self.slots[s] = (u16::MAX, frame);
                self.tex_wait = true;
                continue;
            }
            let (addr, vram) = (self.slot_addr(s), self.pages[s / 8].2);
            let dst = unsafe { core::slice::from_raw_parts_mut(addr as *mut u8, len) };
            if unsafe { if vram { read_at_vram(fd, off0, dst) } else { read_at(fd, off0, dst) } } {
                unsafe { sceKernelDcacheWritebackRange(dst.as_ptr().cast(), len as u32) };
                self.slots[s] = (tex, frame);
                self.slot_d[s] = dq.min(u16::MAX as u32) as u16;
                self.tex_slot[tex as usize] = s as u16;
                self.tex_loaded += 1;
                n += 1;
                if len > 24 * 1024 {
                    break; // s34 wall34: at most one big facade atlas per call (bytes per frame as before)
                }
            } else {
                self.slots[s] = (u16::MAX, 0);
            }
        }
        // s27 gfx27: cache diagnostics (wanted big textures, still uncached, nearest uncached) - QA builds only
        if option_env!("STILWATER_QA_BITMAP").is_some() {
            let (mut wn, mut miss, mut md) = (0u32, 0u32, u32::MAX);
            for &(d, tex) in want.iter() {
                if self.big_len(&self.textures[tex as usize]) == 0 {
                    continue;
                }
                wn += 1;
                if self.tex_slot[tex as usize] == u16::MAX {
                    miss += 1;
                    md = md.min(d / 16);
                }
            }
            let cached_needed = self.slots.iter().filter(|s| s.0 != u16::MAX && s.1 == frame).count() as u32;
            let _ = wn;
            self.tex_diag = (cached_needed + miss, miss, md);
        }
        self.scratch_tex = want; // s15 freeze15
        n
    }

    /// Load height tiles within HEIGHT_RANGE of `at`, drop those beyond 1.5x.
    pub fn stream_height(&mut self, at: Vec3) -> usize {
        let _q = crate::gfx35::Quiet::new(); // s35 look35: height tiles are not GE memory
        let span = self.hm_n as f32 * self.hm_spacing;
        if self.tiles.is_empty() || span <= 0.0 {
            return 0;
        }
        let mut n = 0;
        if (at.x - self.hm_at.0).abs() + (at.z - self.hm_at.1).abs() > 64.0 {
            self.hm_at = (at.x, at.z);
            let (ox, oz, tx) = (self.hm_ox, self.hm_oz, self.hm_tx);
            let gone = |i: u32| {
                let dx = ox + ((i % tx) as f32 + 0.5) * span - at.x;
                let dz = oz + ((i / tx) as f32 + 0.5) * span - at.z;
                let far = HEIGHT_RANGE * 1.5 + span * 0.71;
                dx * dx + dz * dz > far * far
            };
            for (i, t) in self.tiles.iter_mut().enumerate() {
                if t.is_some() && gone(i as u32) {
                    *t = None;
                }
            }
            self.tiles2.retain(|t| !gone(t.0));
        }
        let b = bytes(&self.back);
        let r = HEIGHT_RANGE * 2.0;
        let t0 = |o: f32, v: f32| (((v - r - o) / span).floor().max(0.0)) as u32;
        let t1 = |o: f32, v: f32, n: u32| ((((v + r - o) / span).ceil()) as i64).clamp(0, n as i64) as u32;
        for tz in t0(self.hm_oz, at.z)..t1(self.hm_oz, at.z, self.hm_tz) {
            for tx in t0(self.hm_ox, at.x)..t1(self.hm_ox, at.x, self.hm_tx) {
                let (cx, cz) = (self.hm_ox + (tx as f32 + 0.5) * span, self.hm_oz + (tz as f32 + 0.5) * span);
                let (dx, dz) = (cx - at.x, cz - at.z);
                let d = (dx * dx + dz * dz).sqrt() - span * 0.71;
                let i = (tz * self.hm_tx + tx) as usize;
                if d < HEIGHT_RANGE {
                    if n > 0 && d > 24.0 && !io_ok() && self.last_budget < 8 {
                        continue; // s36 perf36
                    }
                    if self.tiles[i].is_none() {
                        let off = u32_at(b, self.hm_table as usize + i * 4);
                        if off != 0 {
                            let len = 4 + (self.hm_n * self.hm_n * 2) as usize;
                            let mut t = blocks(len).into_boxed_slice();
                            if unsafe { read_at(self.fd, off, &mut bytes_mut(&mut t)[..len]) } {
                                self.tiles[i] = Some(t);
                                n += 1;
                            }
                        }
                    }
                    if self.hm_table2 != 0 && !self.tiles2.iter().any(|t| t.0 == i as u32) {
                        let off = u32_at(b, self.hm_table2 as usize + i * 4);
                        if off != 0 {
                            let len = 4 + (self.hm_n * self.hm_n * 2) as usize;
                            let mut t = blocks(len).into_boxed_slice();
                            if unsafe { read_at(self.fd, off, &mut bytes_mut(&mut t)[..len]) } {
                                self.tiles2.push((i as u32, t));
                                n += 1;
                            }
                        }
                    }
                } else if d > HEIGHT_RANGE * 1.5 {
                    self.tiles[i] = None;
                    self.tiles2.retain(|t| t.0 != i as u32);
                }
            }
        }
        n
    }

    pub fn height_bytes(&self) -> usize {
        self.tiles.iter().flatten().map(|t| t.len() * 16).sum::<usize>() + self.tiles2.iter().map(|t| t.1.len() * 16).sum::<usize>()
    }

    /// Address of resident data at file offset `off` (textures / CLUTs).
    pub fn ptr(&self, off: u32) -> *const u8 {
        unsafe { self.front.bytes().as_ptr().add(off as usize) }
    }

    /// Load cells within `radius` of `at` (nearest first, at most `budget` per call)
    /// and drop cells beyond `radius * 1.25`. Returns cells loaded.
    /// s12 ram12: cells live in the stream arena (see Seg); city records stream within
    /// min(radius, view distance + 32 m), props.pak records within their draw distance + 16 m.
    pub fn stream(&mut self, at: Vec3, radius: f32, budget: usize) -> usize {
        // s35 look35: a loading loop (big budget, or called again without a frame between): nothing may wait for the GE
        if budget >= 8 || self.last_list == crate::gfx35::cur() {
            crate::gfx35::fence();
        }
        self.last_list = crate::gfx35::cur();
        io_begin(); // s36 perf36
        self.last_budget = budget;
        let use_arena = arena_init();
        let radius = radius.min(crate::graphics::VIEW_FAR.load(Relaxed) as f32 + 32.0);
        let fine_k = if crate::church::active() { 1.0 } else { crate::graphics::drive_fine_scale() }; // s21 gfx21 G1 (j21010: next to church.pak the coarse switch left sky gaps)
        let mut want = core::mem::take(&mut self.scratch_want); // s15 freeze15: reused, no per-frame allocation
        want.clear();
        // per group near the player: (all fine records loaded, has fine records); sorted by group
        let mut groups = core::mem::take(&mut self.scratch_groups);
        groups.clear();
        let props = self.props;
        let mut freed = 0;
        // s18 perf18: walk only the records in the grid window round `at`. A record outside the window
        // is farther than radius * 1.25 + 8 m (the largest keep distance) -> loaded ones are dropped
        // here, exactly as the full walk did; everything else is the old per-record logic.
        if self.grid_start.is_empty() && self.grid_n.0 == 0 {
            self.build_grid();
        }
        let mut vis = core::mem::take(&mut self.scratch_vis);
        vis.clear();
        if self.grid_start.is_empty() || PERF18_OLD {
            vis.extend(0..self.cells.len() as u32);
        } else {
            let reach = radius.max(self.grid_fine) * 1.25 + 8.0 + self.grid_maxh + 2.0 + 48.0; // s19 play19: + group span (records of one group lie <= 43 m apart: never split a group by the window)
            let ((gox, goz), (gnx, gnz)) = (self.grid_o, self.grid_n);
            let gb = |v: f32, o: f32, n: u32| (((v - o) / GRID_M) as i32).clamp(0, n as i32 - 1) as u32;
            let (bx0, bx1) = (gb(at.x - reach, gox, gnx), gb(at.x + reach, gox, gnx));
            let (bz0, bz1) = (gb(at.z - reach, goz, gnz), gb(at.z + reach, goz, gnz));
            for &ci in &self.loaded {
                let c = &mut self.cells[ci as usize];
                let (bx, bz) = (gb(c.center.x, gox, gnx), gb(c.center.z, goz, gnz));
                if bx < bx0 || bx > bx1 || bz < bz0 || bz > bz1 {
                    freed += c.data.take().map_or(0, |m| m.len() * 16);
                    c.hide = false;
                }
            }
            for bz in bz0..=bz1 {
                for bx in bx0..=bx1 {
                    let b = (bz * self.grid_n.0 + bx) as usize;
                    vis.extend(self.grid_items[self.grid_start[b] as usize..self.grid_start[b + 1] as usize].iter().map(|&i| i as u32));
                }
            }
        }
        for &vi in &vis {
            let i = vi as usize;
            let c = &mut self.cells[i];
            // dropped by the arena for a nearer record (of this or the other pak, or a lease)
            if c.data.as_ref().is_some_and(|m| m.doomed()) {
                freed += c.data.take().map_or(0, |m| m.len() * 16);
            }
            let (dx, dz) = (c.center.x - at.x, c.center.z - at.z);
            let d = (dx * dx + dz * dz).sqrt() - c.half.x.max(c.half.z); // s18 perf18: hardware sqrt (float.rs)
            // fine records only within their range; props within their draw distance; else `radius`
            let fine = c.group != 0 && c.near == 0.0 && c.far < f32::MAX;
            let coll = props && coll_far(c.far); // s20 fence20
            let r = if fine {
                c.far * fine_k // s21 gfx21 G1: driving LOD (closer fine/coarse switch)
            } else if coll {
                (coll_dist(c.far) + COLL_MARGIN).min(radius) // s20 fence20 // s22 liq22
            } else if props && c.far < f32::MAX {
                (c.far * PROP_DRAW + PROP_MARGIN).min(radius)
            } else {
                radius
            };
            // a coarse record hidden last pass (its 8 m pieces are all in) loads / stays last
            let hidden = c.group != 0 && !fine && c.hide;
            c.prio = if coll && d > c.far + COLL_MARGIN && !LIQ22_OLD { (d * 16.0) as u32 * COLL_FAR_PRIO } else { (d.max(0.0) * 16.0) as u32 / if coll { COLL_PRIO_DIV } else { 1 } }; // s20 fence20 // s22 liq22: far walls go first
            if d < r {
                if c.data.is_none() {
                    want.push((c.prio + if hidden { HIDDEN_PRIO } else { 0 }, i));
                }
            } else if d > r * 1.25 + 8.0 {
                if let Some(old) = c.data.take() {
                    freed += old.len() * 16;
                }
            }
            c.hide = false;
            if fine {
                let k = match groups.binary_search_by_key(&c.group, |g| g.0) {
                    Ok(k) => k,
                    Err(k) => {
                        groups.insert(k, (c.group, (true, false)));
                        k
                    }
                };
                let e = &mut groups[k].1;
                e.0 &= c.data.is_some() && d < c.far * fine_k; // s21 gfx21 G1
                e.1 = true;
            }
        }
        self.streamed_bytes -= freed;
        // a group shows its fine records once they are all in, else its coarse ones
        for &vi in &vis {
            let c = &mut self.cells[vi as usize];
            if c.group != 0 {
                let fine_ready = groups.binary_search_by_key(&c.group, |g| g.0).is_ok_and(|k| groups[k].1 .0 && groups[k].1 .1);
                let is_fine = c.near == 0.0 && c.far < f32::MAX;
                c.hide = if is_fine { !fine_ready } else { fine_ready };
            }
            if let Some(m) = c.data.as_ref() {
                m.set_prio(c.prio + if c.hide { HIDDEN_PRIO } else { 0 });
            }
        }
        want.sort_unstable();
        self.want_near = want.iter().filter(|w| (w.0 as f32) < NEAR_M * 16.0).count() as u32;
        let mut n = 0;
        let mut reaped = false;
        for &(prio, i) in want.iter().take(budget) {
            if n > 0 && budget < 8 && !io_ok() {
                break; // s36 perf36
            }
            let len = (self.cells[i].end - self.cells[i].vert_off) as usize;
            let near = (prio as f32) < NEAR_M * 16.0;
            let data = if use_arena {
                let mut got = arena_alloc(len, prio, false);
                if got.is_none() && !reaped {
                    // free what the arena just dropped of this pak, then try once more
                    reaped = true;
                    let mut freed = 0;
                    for &vi in &vis {
                        let c = &mut self.cells[vi as usize]; // s18 perf18: every loaded record is in vis
                        if c.data.as_ref().is_some_and(|m| m.doomed()) {
                            freed += c.data.take().map_or(0, |m| m.len() * 16);
                        }
                    }
                    self.streamed_bytes -= freed;
                    got = arena_alloc(len, prio, false);
                }
                got.map(Mem::Arena)
            } else {
                // s11 miss11: never let a streamed cell take the last free block (QA jobs 11101 / 11205:
                // 'OUT OF MEMORY: allocating 278528 bytes' near the church -> exit). The cell just waits.
                let largest = unsafe { psp::sys::sceKernelMaxFreeMemSize() } as usize;
                (len + STREAM_MARGIN <= largest).then(|| Mem::Heap(blocks(len).into_boxed_slice()))
            };
            let Some(mut data) = data else {
                let k = STREAM_SKIPS.fetch_add(1, Relaxed);
                if near {
                    self.skip_near += 1;
                } else {
                    self.skip_far += 1;
                }
                if near && self.skip_near % 300 == 1 || k % 600 == 0 {
                    let a = arena_stats();
                    crate::frontend::log(&alloc::format!(
                        "world: {} cell of {} KiB at {} m waits ({} near / {} far waits), arena {}/{} KiB, largest free block {} KiB",
                        if props { "props" } else { "city" },
                        len / 1024,
                        prio / 16,
                        self.skip_near,
                        self.skip_far,
                        a.used / 1024,
                        a.size / 1024,
                        unsafe { psp::sys::sceKernelMaxFreeMemSize() } / 1024
                    ));
                }
                continue;
            };
            let c = &mut self.cells[i];
            if unsafe { read_at(self.fd, c.vert_off, &mut bytes_mut(&mut data)[..len]) } {
                unsafe { sceKernelDcacheWritebackRange(data.as_ptr().cast(), (data.len() * 16) as u32) };
                self.streamed_bytes += data.len() * 16;
                c.data = Some(data);
                n += 1;
            }
        }
        self.scratch_want = want; // s15 freeze15
        self.scratch_groups = groups;
        self.loaded.clear();
        self.loaded.extend(vis.iter().copied().filter(|&i| self.cells[i as usize].data.is_some()));
        self.loaded.sort_unstable(); // s18 perf18: same (record) order as the full walk gave
        self.scratch_vis = vis;
        if !props {
            n += crate::walls::stream(at, n == 0 && (budget >= 8 || io_ok())); // s31 bld31
        }
        // (n > 0 keeps the loading loops of console.rs / rt.rs going while a slot waits)
        self.tex_wait = false;
        // s36 perf36: a frame that read a cell for long takes no texture, but at least one every other call
        let tb = if budget >= 8 || n == 0 || io_ok() { budget.min(6) } else { (self.frame % 2) as usize };
        let t = self.stream_textures(at, tb);
        n + t + (self.tex_wait && crate::gfx35::running()) as usize + self.stream_height(at)
    }

    /// s21 gfx21: LOD table of a loaded props.pak collider record (None = draw whole batches).
    pub fn lod_table(&self, cell: &Cell) -> Option<*const u32> {
        if cell.near <= 0.0 || cell.group != 0 || cell.batch_count == 0 || !self.props {
            return None;
        }
        let data = cell.data.as_ref()?;
        let last = self.batches(cell.first_batch + cell.batch_count - 1, 1).next()?;
        let off = (((cell.idx_off - cell.vert_off) + (last.first_index + last.index_count) * 2 + 3) & !3) as usize;
        let len = (cell.end - cell.vert_off) as usize;
        if len < off + LOD_SEGS * 4 * cell.batch_count as usize || data.len() * 16 < len { // s34 wall34: + batch boxes behind it
            return None;
        }
        let base: *const u8 = data.as_ptr().cast();
        Some(unsafe { base.add(off) } as *const u32)
    }

    /// s18 perf18: quadrant table of a loaded city record: (quadrants in view or empty, quadrants
    /// with triangles, per batch [u32; 4] index counts). None = no table (draw whole batches).
    pub fn quads(&self, cell: &Cell, vis: impl Fn(Vec3, f32) -> bool) -> Option<(u32, u32, *const u32)> {
        let data = cell.data.as_ref()?;
        if cell.batch_count == 0 {
            return None;
        }
        let last = self.batches(cell.first_batch + cell.batch_count - 1, 1).next()?;
        let off = (((cell.idx_off - cell.vert_off) + (last.first_index + last.index_count) * 2 + 3) & !3) as usize;
        let len = (cell.end - cell.vert_off) as usize;
        if len < off + 48 + 16 * cell.batch_count as usize || data.len() * 16 < len {
            return None;
        }
        let base: *const u8 = data.as_ptr().cast();
        let s = cell.half / 32767.0;
        let (mut mask, mut content) = (0u32, 0u32);
        for q in 0..4 {
            let bx = unsafe { core::ptr::read_unaligned(base.add(off + q * 12) as *const [i16; 6]) };
            if bx[0] > bx[3] {
                mask |= 1 << q; // no triangles: joins the runs on both sides
                continue;
            }
            content |= 1 << q;
            let lo = cell.center + Vec3::new(bx[0] as f32, bx[1] as f32, bx[2] as f32) * s;
            let hi = cell.center + Vec3::new(bx[3] as f32, bx[4] as f32, bx[5] as f32) * s;
            let h = (hi - lo) * 0.5;
            if vis(lo + h, h.dot(h).sqrt() + 0.5) {
                mask |= 1 << q;
            }
        }
        Some((mask, content, unsafe { base.add(off + 48) } as *const u32))
    }

    /// s35 look35: the index groups (quadrants; no table or a list pak: the whole batch) of batch `k` of a loaded city record.
    pub fn quad_groups(&self, cell: &Cell, k: usize, b: &Batch, push: &mut dyn FnMut(u32, u32)) {
        match self.quads(cell, |_, _| true).filter(|_| self.strip35) {
            Some((_, _, counts)) => {
                let c = unsafe { core::ptr::read_unaligned(counts.add(k * 4) as *const [u32; 4]) };
                let mut first = b.first_index;
                for n in c {
                    if n > 0 {
                        push(first, n);
                    }
                    first += n;
                }
            }
            None => push(b.first_index, b.index_count),
        }
    }

    /// s18 perf18: build the bucket index once (u16 tables, ~2 bytes per record + 2 per bucket).
    fn build_grid(&mut self) {
        let n = self.cells.len();
        self.grid_n = (1, 1);
        if n == 0 || n >= u16::MAX as usize {
            return; // full walk
        }
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let (mut mh, mut ff) = (0.0f32, 0.0f32);
        for c in &self.cells {
            x0 = x0.min(c.center.x);
            z0 = z0.min(c.center.z);
            x1 = x1.max(c.center.x);
            z1 = z1.max(c.center.z);
            mh = mh.max(c.half.x.max(c.half.z));
            if c.group != 0 && c.near == 0.0 && c.far < f32::MAX {
                ff = ff.max(c.far);
            }
        }
        let nx = ((x1 - x0) / GRID_M) as u32 + 1;
        let nz = ((z1 - z0) / GRID_M) as u32 + 1;
        if nx * nz > 16384 {
            return;
        }
        self.grid_o = (x0, z0);
        self.grid_n = (nx, nz);
        self.grid_maxh = mh;
        self.grid_fine = ff;
        let nb = (nx * nz) as usize;
        let mut start = alloc::vec![0u16; nb + 1];
        for c in &self.cells {
            let b = (self.grid_bucket(c.center.z, 1) * nx + self.grid_bucket(c.center.x, 0)) as usize;
            start[b + 1] += 1;
        }
        for b in 0..nb {
            start[b + 1] += start[b];
        }
        let mut fill = start.clone();
        let mut items = alloc::vec![0u16; n];
        for (i, c) in self.cells.iter().enumerate() {
            let b = (self.grid_bucket(c.center.z, 1) * nx + self.grid_bucket(c.center.x, 0)) as usize;
            items[fill[b] as usize] = i as u16;
            fill[b] += 1;
        }
        drop(fill);
        self.grid_start = start;
        self.grid_items = items;
        crate::frontend::log(&alloc::format!(
            "perf18 grid: {} records in {}x{} buckets of {} m, max half {:.0} m, fine range {:.0} m, {} KiB",
            n, nx, nz, GRID_M as u32, mh, ff, (nb + 1 + n) * 2 / 1024
        ));
    }

    /// s18 perf18: grid bucket of a world coordinate (axis 0 = x, 1 = z), clamped to the grid.
    #[inline]
    fn grid_bucket(&self, v: f32, axis: usize) -> u32 {
        let (o, n) = if axis == 0 { (self.grid_o.0, self.grid_n.0) } else { (self.grid_o.1, self.grid_n.1) };
        (((v - o) / GRID_M) as i32).clamp(0, n as i32 - 1) as u32
    }

    /// s12 ram12: (near cells wanted but not loaded now, near waits, far waits) for the RAM log.
    pub fn stream_waits(&self) -> (u32, u32, u32) {
        (self.want_near, self.skip_near, self.skip_far)
    }

    /// Batches `first..first + count` of a cell, decoded from the resident table.
    pub fn batches(&self, first: u32, count: u32) -> impl Iterator<Item = Batch> + '_ {
        // s35 look35: one range check, then whole words (was 16 checked byte reads a batch, ~1200 batches a frame)
        let b = bytes(&self.back);
        let six = self.batch6;
        let end = self.batch_at + (first + count) as usize * if six { 6 } else { 16 };
        assert!(end <= b.len() && first <= first + count);
        let p = unsafe { b.as_ptr().add(self.batch_at) };
        (first..first + count).map(move |i| {
            if six {
                let w = unsafe { *p.add(i as usize * 6).cast::<[u16; 3]>() }; // (starts on 16 bytes)
                return Batch { tex: w[0] & 0xfff, alpha: w[0] & 0x1000 != 0, uv_scale: f32::from_bits((127 + (w[0] >> 13) as u32) << 23), first_index: w[1] as u32, index_count: w[2] as u32 };
            }
            let w = unsafe { core::ptr::read_unaligned(p.add(i as usize * 16).cast::<[u32; 4]>()) };
            Batch { tex: w[0] as u16, alpha: w[0] & 0x1_0000 != 0, uv_scale: f32::from_bits(w[1]), first_index: w[2], index_count: w[3] }
        })
    }

    /// Ground height at (x, z) on the LOWER layer (street level); None = water / outside.
    /// s8 (coord8, USER: "invisible colliders everywhere"): the 2 m samples are blended
    /// bilinearly with neighbours that differ by at most RAMP m from the sample under
    /// (x, z), so stairs, ramps, sloped sidewalks and curbs become slopes instead of
    /// 0.6-1.2 m steps the 0.55 m step-up refused (most of the city was cut off from
    /// the church). Bigger differences (buildings, walls) stay hard edges.
    /// Things that have a height of their own should call `height_near`.
    pub fn height(&self, x: f32, z: f32) -> Option<f32> {
        self.smooth(x, z, false)
    }

    /// s8c: ground at (x, z) for something at height `y`: of the street layer and the upper
    /// layer (freeway / overpass decks), the highest one at most REACH above `y`; if both are
    /// higher, the lower one (a wall for the caller). On a deck you stay on the deck, under
    /// it you stay on the street.
    pub fn height_near(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        const REACH: f32 = 1.0;
        let lo = self.smooth(x, z, false);
        if self.tiles2.is_empty() {
            return lo;
        }
        let Some(hi) = self.smooth(x, z, true) else { return lo };
        match lo {
            None => Some(hi),
            Some(l) if hi <= y + REACH && hi > l => Some(hi),
            Some(l) if l <= y + REACH => Some(l),
            Some(l) => Some(l.min(hi)),
        }
    }

    /// s9 (coord9): the raw 2 m sample under (x, z) on the layer `height_near` picks for
    /// something at height `y`. Walls are tested on these: `smooth` blends only neighbours
    /// within RAMP of the sample under the point, so its surface JUMPS at sample edges
    /// where a third sample is within RAMP of one side but not the other (0.6-1.2 m
    /// invisible steps all over the city, USER s9: "can barely leave the graveyard").
    pub fn raw_near(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        const REACH: f32 = 1.0;
        let sx = ((x - self.hm_ox) / self.hm_spacing).floor() as i64;
        let sz = ((z - self.hm_oz) / self.hm_spacing).floor() as i64;
        let lo = self.sample(sx, sz);
        let Some(hi) = self.sample2(sx, sz) else { return lo };
        match lo {
            None => Some(hi),
            Some(l) if hi <= y + REACH && hi > l => Some(hi),
            Some(l) if l <= y + REACH => Some(l),
            Some(l) => Some(l.min(hi)),
        }
    }

    /// s9: ground at `to` for something with feet at `feet` standing at `from`, if it can
    /// step there: the smoothed ground is at most `step_up` higher, or the raw sample
    /// there is at most RAMP above the raw sample under `from` (the same rule the
    /// smoothing uses: such steps are slopes, not walls) and the smoothed ground at most
    /// `RAMP + 0.05` higher. None = wall (or no ground).
    pub fn step_to(&self, from: (f32, f32), to: (f32, f32), feet: f32, step_up: f32) -> Option<f32> {
        let h = self.height_near(to.0, to.1, feet)?;
        if h <= feet + step_up {
            return Some(h);
        }
        if h > feet + RAMP + 0.05 {
            return None;
        }
        let base = self.raw_near(from.0, from.1, feet).map_or(feet, |r| r.max(feet));
        self.raw_near(to.0, to.1, feet).filter(|r| *r <= base + RAMP).map(|_| h)
    }

    /// s10: stream the fine collision tiles round the player (call every frame; `on` = false
    /// in a car: nothing new is loaded).
    pub fn stream_fine(&mut self, at: Vec3, on: bool) -> u32 {
        match self.fine.as_mut() {
            Some(f) if on => {
                let _q = crate::gfx35::Quiet::new(); // s35 look35: collision tiles are not GE memory
                f.stream(at, 3)
            }
            _ => 0,
        }
    }

    /// s10: like `step_to`, for the player: the fine map where it is loaded, else the 2 m map.
    pub fn player_step(&self, from: (f32, f32), to: (f32, f32), feet: f32, step_up: f32) -> Option<f32> {
        if let Some(f) = self.fine.as_ref() {
            if let Some(h) = f.smooth(to.0, to.1, feet, step_up) {
                // standing somewhere the fine map calls solid (teleport, jump onto a dropped
                // layer): the 2 m map decides, so the player never gets stuck
                if h.is_some() || f.pick(from.0, from.1, feet, step_up).is_some_and(|g| g.is_some()) {
                    return h;
                }
            }
        }
        self.step_to(from, to, feet, step_up)
    }

    /// s33 car33: fine tiles for the driven car: round it and along `vel` CAR_AHEAD s ahead, one tile (2 reads, ~3 KiB)
    /// a call; tiles further than CAR_DROP from both ends go. (sim: ~3 tiles/s at 30 m/s, <= 202 KiB)
    pub fn stream_fine_car(&mut self, at: Vec3, vel: Vec3) -> u32 {
        let _q = crate::gfx35::Quiet::new(); // s35 look35
        self.fine.as_mut().map_or(0, |f| f.stream_car(at, vel))
    }

    /// s10: `player_step(..).is_some()` without the smoothing (5 cell lookups less): wall tests.
    pub fn player_free(&self, from: (f32, f32), to: (f32, f32), feet: f32, step_up: f32) -> bool {
        if let Some(f) = self.fine.as_ref() {
            if let Some(h) = f.pick(to.0, to.1, feet, step_up) {
                if h.is_some() || f.pick(from.0, from.1, feet, step_up).is_some_and(|g| g.is_some()) {
                    return h.is_some();
                }
            }
        }
        self.step_to(from, to, feet, step_up).is_some()
    }

    /// s10: is the fine map loaded at (x, z)? (game.rs: smaller probe radius there, the cells are exact)
    pub fn fine_at(&self, x: f32, z: f32) -> bool {
        let mut l = [(0.0f32, 0.0f32); FINE_LAYERS];
        self.fine.as_ref().is_some_and(|f| f.cell_layers(x, z, &mut l).is_some())
    }

    // ---- s33 walk33: the player's and followers' movement rules (C twin: s33/walk33/sim/sim_new.h) ----

    /// Can a body moving along the unit direction (ux, uz) stand at (x, z)? Centre + 3 probes on the half circle
    /// ahead. Probes beside / behind the body (the old +-x, +-z cross) only ever stopped it next to walls.
    fn body_free(&self, from: (f32, f32), x: f32, z: f32, ux: f32, uz: f32, feet: f32, step_up: f32) -> bool {
        const HALF: f32 = core::f32::consts::FRAC_1_SQRT_2;
        let r = if self.fine_at(x, z) { 0.25 } else { 0.35 };
        [(0.0, 0.0), (1.0, 0.0), (HALF, HALF), (HALF, -HALF)].iter().all(|&(a, b)| {
            let (a, b) = (a * r, b * r);
            self.player_free(from, (x + ux * a - uz * b, z + uz * a + ux * b), feet, step_up)
        })
    }

    /// Move a body with its feet at `at` by `d` (x/z), sliding along what is in the way: the free direction nearest to
    /// `d` (0, 22.5, 45, 67.5, 80 degrees to either side) at the speed `d` has along it. None = no way on.
    /// (was: x and z on their own = stuck on every diagonal wall end / post: 5x the stops of a real body)
    pub fn slide(&self, at: Vec3, d: Vec3, step_up: f32) -> Option<(f32, f32)> {
        const TURN: [(f32, f32); 9] = [(1.0, 0.0), (0.9239, 0.3827), (0.9239, -0.3827), (0.7071, 0.7071), (0.7071, -0.7071), (0.3827, 0.9239), (0.3827, -0.9239), (0.1736, 0.9848), (0.1736, -0.9848)];
        let l2 = d.x * d.x + d.z * d.z;
        if !(l2 > 1e-10) {
            return None;
        }
        let len = l2.sqrt();
        let (dx, dz) = (d.x / len, d.z / len);
        for (c, s) in TURN {
            let (ux, uz) = (dx * c - dz * s, dx * s + dz * c);
            let (x, z) = (at.x + ux * len * c, at.z + uz * len * c);
            if self.body_free((at.x, at.z), x, z, ux, uz, at.y, step_up) {
                return Some((x, z));
            }
        }
        None
    }

    /// Standing where the loaded fine map has no floor (teleport, mission start, out of a car beside a wall): the
    /// nearest spot within 1.5 m it has one, at most 1.5 m lower. None = fine where it is / no fine map / nothing near.
    pub fn unstick(&self, at: Vec3, step_up: f32) -> Option<Vec3> {
        let f = self.fine.as_ref()?;
        if f.pick(at.x, at.z, at.y, step_up)?.is_some() {
            return None;
        }
        for r in 1..=6 {
            for k in 0..16 {
                let (sn, cs) = (k as f32 * core::f32::consts::FRAC_PI_8).sin_cos();
                let (x, z) = (at.x + cs * r as f32 * 0.25, at.z + sn * r as f32 * 0.25);
                if let Some(Some(h)) = f.pick(x, z, at.y, step_up) {
                    if h > at.y - 1.5 {
                        return Some(Vec3::new(x, h, z));
                    }
                }
            }
        }
        None
    }

    /// The highest floor at most `step_up` above `feet` that a body fits on, however low its ceiling is compared with
    /// `feet` (a jump under a low ceiling): what a falling body lands on. None = nothing below (hold it, never let
    /// it fall through). Without fine data: the 2 m map.
    pub fn floor_below(&self, x: f32, z: f32, feet: f32, step_up: f32) -> Option<f32> {
        let mut l = [(0.0f32, 0.0f32); FINE_LAYERS];
        match self.fine.as_ref().and_then(|f| f.cell_layers(x, z, &mut l)) {
            Some(n) => l[..n].iter().filter(|(t, c)| *t <= feet + step_up && *c >= *t + FINE_HEAD).map(|l| l.0).reduce(f32::max),
            None => self.height_near(x, z, feet).filter(|h| *h <= feet + step_up),
        }
    }

    /// s10: ground under the player at feet height `y` (fine map where loaded, else height_near).
    pub fn player_ground(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        if let Some(f) = self.fine.as_ref() {
            if let Some(h) = f.smooth(x, z, y, 0.55) {
                return h;
            }
        }
        self.height_near(x, z, y)
    }

    /// s10: is the camera eye `p` inside something? The fine map where it has layers here (free =
    /// a layer at least 0.4 m below the eye with its ceiling 0.2 m above it: the church interior,
    /// under awnings), else the 2 m map as before (graphics.rs camera pull-in).
    pub fn camera_solid(&self, p: Vec3) -> bool {
        if let Some(f) = self.fine.as_ref() {
            let mut l = [(0.0f32, 0.0f32); FINE_LAYERS];
            if let Some(n) = f.cell_layers(p.x, p.z, &mut l).filter(|&n| n > 0) {
                return !l[..n].iter().any(|&(t, c)| t <= p.y - 0.4 && c >= p.y + 0.2);
            }
        }
        self.height_near(p.x, p.z, p.y).is_some_and(|h| h > p.y - 0.4)
    }

    /// s10: fine tiles resident (bytes, tiles, loads so far); (0, 0, 0) without ground.pak.
    pub fn fine_stats(&self) -> (usize, usize, u32) {
        self.fine.as_ref().map_or((0, 0, 0), |f| (f.bytes, f.tiles.len(), f.loads))
    }

    fn smooth(&self, x: f32, z: f32, upper: bool) -> Option<f32> {
        let fx = (x - self.hm_ox) / self.hm_spacing;
        let fz = (z - self.hm_oz) / self.hm_spacing;
        let get = |i: i64, j: i64| if upper { self.sample2(i, j) } else { self.sample(i, j) };
        let hn = get(fx.floor() as i64, fz.floor() as i64)?;
        let (u, v) = (fx - 0.5, fz - 0.5);
        let (i0, j0) = (u.floor(), v.floor());
        let (tu, tv) = (u - i0, v - j0);
        let (i0, j0) = (i0 as i64, j0 as i64);
        // upper layer: where a deck ends, blend into the street layer (ramps, deck joints)
        let c = |i: i64, j: i64| {
            let h = if upper { self.sample2(i, j).or_else(|| self.sample(i, j)) } else { self.sample(i, j) };
            h.filter(|h| (h - hn).abs() <= RAMP).unwrap_or(hn)
        };
        let a = c(i0, j0) + (c(i0 + 1, j0) - c(i0, j0)) * tu;
        let b = c(i0, j0 + 1) + (c(i0 + 1, j0 + 1) - c(i0, j0 + 1)) * tu;
        Some(a + (b - a) * tv)
    }

    /// Upper-layer sample (s8c); None = no deck here (or not streamed).
    pub fn sample2(&self, sx: i64, sz: i64) -> Option<f32> {
        if sx < 0 || sz < 0 || self.tiles2.is_empty() {
            return None;
        }
        let (sx, sz) = (sx as u32, sz as u32);
        let n = self.hm_n;
        let (tx, tz) = (sx / n, sz / n);
        if tx >= self.hm_tx || tz >= self.hm_tz {
            return None;
        }
        let i = tz * self.hm_tx + tx;
        let t = &self.tiles2.iter().find(|t| t.0 == i)?.1;
        tile_value(t, ((sz % n) * n + sx % n) as usize)
    }

    /// Highest collision surface stored for 2 m sample (sx, sz); None = water / outside.
    pub fn sample(&self, sx: i64, sz: i64) -> Option<f32> {
        if sx < 0 || sz < 0 {
            return None;
        }
        let (sx, sz) = (sx as u32, sz as u32);
        let n = self.hm_n;
        let (tx, tz) = (sx / n, sz / n);
        if tx >= self.hm_tx || tz >= self.hm_tz {
            return None;
        }
        let Some(t) = &self.tiles[(tz * self.hm_tx + tx) as usize] else { return None };
        tile_value(t, ((sz % n) * n + sx % n) as usize)
    }
}

/// Height of sample `k` of a height tile (kind 1: 8-bit steps, kind 0: raw i16).
fn tile_value(t: &[Block], k: usize) -> Option<f32> {
    let b = bytes(t);
    if u16_at(b, 0) == 1 {
        let v = b[4 + k];
        (v != 255).then(|| (u16_at(b, 2) as i16 as f32 + v as f32 * 2.0) / 16.0)
    } else {
        let v = u16_at(b, 2 + k * 2) as i16;
        (v != i16::MIN).then(|| v as f32 / 16.0)
    }
}
