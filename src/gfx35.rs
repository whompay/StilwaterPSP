// SPDX-License-Identifier: Apache-2.0
//! s35 look35: the CPU builds frame N + 1 while the GE draws frame N (was: build, then wait for the GE, every frame).
//!
//! `Renderer::draw` builds its list without starting it (gu.rs `sce_gu_defer`), then `submit`: wait for the list of
//! the frame before (usually done), show it, start this one. So at most ONE list is running, always the last submitted
//! one, and never while its memory changes hands without `fence`:
//! - list memory: two halves of the old 512 KiB buffer, one per frame (no extra RAM). A list that outgrows its half
//!   waits for the running one and goes on in the other half (`more`); the next frame then starts with a fence.
//! - water / shot vertices: two Vecs, one per frame. HUD, sky, fx, shadows, matrices, bones: copied into the list.
//! - stream arena: a dropped piece stays taken until the list that may read it is done (world.rs Ent.state 3);
//!   compaction fences first.
//! - city textures: every bind stamps its cache slot with the frame; overwriting a slot of the running list fences.
//! - models, clothes, hud.pak, store paks (all `Block`s, 16-byte aligned): the allocator calls `freed` before it gives
//!   16-byte aligned memory back; in-place recolour / morphs (player.rs), the sky panorama and cutscene blocks fence.
//! - menus, creator, cutscenes, videos, blank frames, screenshots: fence at their first line, then work as before.
//! Three colour buffers stay enough: a list starts only after the one before it was shown, so its target is the buffer
//! that left the screen at the last vblank (as before).
//! STILWATER_LOOK35_SYNC build = no overlap. STILWATER_LOOK35_CHECK build (QA) = every list is hashed with all vertices,
//! indices, textures and palettes it names when it is submitted and again when it is retired (as late as possible).

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use psp::sys::*;

pub const OFF: bool = option_env!("STILWATER_LOOK35_SYNC").is_some();
const CHECK: bool = option_env!("STILWATER_LOOK35_CHECK").is_some();
/// STILWATER_LOOK35_CHECK=break: the fences for streamed memory are left out: the checker MUST find changed lists.
/// STILWATER_LOOK35_CHECK=late: only from list 1700 on (fast through the route up to the mission start and its cutscene).
const LATE: bool = matches!(option_env!("STILWATER_LOOK35_CHECK"), Some(v) if v.len() == 4);
const BREAK: bool = matches!(option_env!("STILWATER_LOOK35_CHECK"), Some(v) if v.len() == 5);

struct State {
    running: bool,
    /// number of the last submitted list
    n: u32,
    fb: u32,
    base: usize,
    half: usize,
    spilled: bool,
    t0: u32,
    hash: u64,
    /// since the last `take_stats`: fences that had to wait: (count, us), lists, spills, GE busy us
    fences: u32,
    fence_us: u32,
    spills: u32,
    ge_us: u32,
    lists: u32,
    bad: u32,
}
struct Slot(UnsafeCell<State>);
// main thread only (the GE interrupt touches the atomics below)
unsafe impl Sync for Slot {}
static ST: Slot = Slot(UnsafeCell::new(State { running: false, n: 0, fb: 0, base: 0, half: 0, spilled: false, t0: 0, hash: 0, fences: 0, fence_us: 0, spills: 0, ge_us: 0, lists: 0, bad: 0 }));
/// The GE's FINISH interrupt: 1 = seen for the running list, and when.
static FIN: AtomicU32 = AtomicU32::new(0);
static FIN_T: AtomicU32 = AtomicU32::new(0);

fn st() -> &'static mut State {
    unsafe { &mut *ST.0.get() }
}
fn now() -> u32 {
    unsafe { sceKernelGetSystemTimeLow() }
}
extern "C" fn on_finish(_id: i32, _arg: *mut core::ffi::c_void) {
    FIN_T.store(unsafe { sceKernelGetSystemTimeLow() }, Relaxed);
    FIN.store(1, Relaxed);
}

/// Once, after sceGuInit: `list` = the display list buffer (bytes).
pub unsafe fn init(list: usize, bytes: usize) {
    let s = st();
    s.base = list;
    s.half = bytes / 2;
    if !OFF {
        unsafe { sceGuSetCallback(GuCallbackId::Finish, Some(on_finish)) };
        unsafe { psp::alloc_impl::set_free_hook(freed) };
    }
}

/// Number of the list being built now (stamp of the textures it binds).
#[inline(always)]
pub fn cur() -> u32 {
    st().n + 1
}
/// May the GE still read something last used by list `n`?
#[inline(always)]
pub fn busy(n: u32) -> bool {
    let s = st();
    !BREAK && s.running && n >= s.n
}
pub fn running() -> bool {
    st().running
}
/// The list being built outgrew its half.
pub fn spilled() -> bool {
    st().spilled
}

/// The running list is done: show its frame.
fn retire() {
    let s = st();
    unsafe {
        sceGuSync(GuSyncMode::Finish, GuSyncBehavior::Wait);
        let end = if FIN.load(Relaxed) != 0 { FIN_T.load(Relaxed) } else { now() };
        s.ge_us = s.ge_us.wrapping_add(end.wrapping_sub(s.t0));
        s.lists += 1;
        s.running = false;
        if CHECK && !s.spilled && s.hash != 0 {
            let h = hash_list(s.base + if s.n & 1 == 1 { 0 } else { s.half });
            if h != s.hash {
                s.bad += 1;
                if s.bad <= 20 {
                    crate::frontend::log(&alloc::format!("look35 CHECK: list {} CHANGED while it was running ({:x} -> {:x}), tag {}", s.n, s.hash, h, psp::alloc_impl::TAG.load(Relaxed)));
                }
            }
        }
        sceDisplaySetFrameBuf((sceGeEdramGetAddr() as usize + s.fb as usize) as *const u8, 512, DisplayPixelFormat::Psm5650, DisplaySetBufSync::NextFrame);
    }
    crate::watchdog::shown();
}

/// Show the running list's frame early if the GE is done (called now and then while a list is built).
#[inline]
pub fn poll() {
    if (!CHECK || st().hash == 0) && FIN.load(Relaxed) != 0 && st().running {
        retire();
    }
}

/// Wait until the GE reads nothing any more (and show that frame). Cheap when no list runs.
#[inline]
pub fn fence() {
    if st().running && !(BREAK && psp::alloc_impl::TAG.load(Relaxed) & 0xff == crate::watchdog::S_STREAM) {
        fence_slow();
    }
}
#[inline(never)]
fn fence_slow() {
    let t = now();
    let late = FIN.load(Relaxed) == 0;
    retire();
    let s = st();
    if late {
        s.fences += 1;
        s.fence_us += now().wrapping_sub(t);
    }
}
/// Allocator hook: 16-byte aligned memory is given back.
fn freed() {
    if QUIET.load(Relaxed) == 0 && st().running {
        WHY[0].fetch_add(1, Relaxed);
        fence();
    }
}
static QUIET: AtomicU32 = AtomicU32::new(0);
/// While it lives, freed blocks are known not to be GE memory (collision / height tiles).
pub struct Quiet;
impl Quiet {
    pub fn new() -> Self {
        QUIET.fetch_add(1, Relaxed);
        Quiet
    }
}
impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.fetch_sub(1, Relaxed);
    }
}
/// Fences by reason since boot (log): freed blocks, arena compaction, arena lease.
pub static WHY: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// Start building list N (nothing goes to the GE yet). Returns the list memory for sceGuStart.
pub unsafe fn begin() -> *mut core::ffi::c_void {
    let s = st();
    if s.spilled {
        fence(); // the list before used both halves
        s.spilled = false;
    }
    unsafe { sce_gu_defer(true) };
    (s.base + if (s.n + 1) & 1 == 1 { 0 } else { s.half }) as *mut _
}
/// Right after sceGuStart: the list ends before its half does.
pub unsafe fn limit() {
    let s = st();
    let end = s.base + if (s.n + 1) & 1 == 1 { s.half } else { 2 * s.half };
    unsafe { sce_gu_list_limit((end | 0x4000_0000) - 6 * 1024, more) };
}
unsafe fn more() -> *mut u32 {
    fence();
    let s = st();
    s.spilled = true;
    s.spills += 1;
    (s.base + if (s.n + 1) & 1 == 1 { s.half } else { 0 }) as *mut u32
}
/// After sceGuFinish: start the list; it draws into the colour buffer at VRAM offset `fb`. Returns the us waited for the
/// list before.
pub unsafe fn submit(fb: u32) -> u32 {
    let t = now();
    if st().running {
        retire();
    }
    let s = st();
    let wait = now().wrapping_sub(t);
    s.n += 1;
    s.fb = fb;
    s.hash = 0;
    if CHECK && !s.spilled && (!LATE || s.n > 1700) {
        unsafe { sceKernelDcacheWritebackAll() };
        s.hash = unsafe { hash_list(s.base + if s.n & 1 == 1 { 0 } else { s.half }) };
    }
    FIN.store(0, Relaxed);
    s.running = true;
    s.t0 = now();
    unsafe {
        sce_gu_submit();
        sce_gu_defer(false);
    }
    wait
}

/// QA (ge36.rs census): start of the last submitted list.
pub fn last_list() -> usize {
    let s = st();
    s.base + if s.n & 1 == 1 { 0 } else { s.half }
}

/// (lists, GE busy us, fences that waited, us, spills, lists that changed while running) since the last call.
pub fn take_stats() -> (u32, u32, u32, u32, u32, u32) {
    let s = st();
    let r = (s.lists, s.ge_us, s.fences, s.fence_us, s.spills, s.bad);
    (s.lists, s.ge_us, s.fences, s.fence_us, s.spills) = (0, 0, 0, 0, 0);
    r
}

// ---------------------------------------------------------------- QA: STILWATER_LOOK35_CHECK
fn mix(h: u64, w: u32) -> u64 {
    (h ^ w as u64).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(5)
}
unsafe fn mem(h: u64, at: usize, len: usize) -> u64 {
    // VRAM and RAM alike, 32-bit words, only addresses that exist
    let a = at & 0x0fff_fffc;
    let ok = (0x0400_0000..0x0420_0000).contains(&a) || (0x0840_0000..0x0a00_0000).contains(&a) || (0x0880_0000..0x0a00_0000).contains(&a);
    if !ok || len > 4 << 20 {
        return mix(h, 0xbad0_0000 ^ a as u32);
    }
    let base = if a < 0x0800_0000 { a | 0x4000_0000 } else { a };
    // big ranges: every 7th word (whole pieces get overwritten or moved, never single words)
    let step = if len > 1024 { 28 } else { 4 };
    let (mut h, mut i) = (h, 0);
    while i < len {
        h = mix(h, unsafe { core::ptr::read_volatile((base + i) as *const u32) });
        i += step;
    }
    h
}
/// Walk a finished list like the GE does: hash of its commands and of all memory it names.
unsafe fn hash_list(start: usize) -> u64 {
    let mut pc = start & 0x0fff_ffff;
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let (mut base, mut va, mut ia, mut vt) = (0u32, 0usize, 0usize, 0u32);
    let (mut ta, mut tw, mut ts) = ([0u32; 8], [0u32; 8], [0u32; 8]);
    let (mut fmt, mut mips, mut clut) = (0u32, 0u32, 0u32);
    let mut texed = false;
    let mut tdirty = true;
    for _ in 0..400_000 {
        let w = unsafe { core::ptr::read_volatile((pc | 0x4000_0000) as *const u32) };
        pc += 4;
        h = mix(h, w);
        let (c, v) = (w >> 24, w & 0xff_ffff);
        match c {
            0x01 => va = (((base & 0xff_0000) << 8) | v) as usize,
            0x02 => ia = (((base & 0xff_0000) << 8) | v) as usize,
            0x10 => base = v,
            0x08 => pc = (((base & 0xff_0000) << 8) | v) as usize,
            0x12 => vt = v,
            0x1e => texed = v & 1 != 0,
            0xa0..=0xa7 => {
                ta[c as usize - 0xa0] = v;
                tdirty = true;
            }
            0xa8..=0xaf => tw[c as usize - 0xa8] = v,
            0xb8..=0xbf => ts[c as usize - 0xb8] = v,
            0xb0 => clut = (clut & 0xff00_0000) | v,
            0xb1 => clut = (clut & 0x00ff_ffff) | ((v & 0xff_0000) << 8),
            0xc4 => h = unsafe { self::mem(h, clut as usize, (v as usize & 0x3f) * 32) },
            0xc2 => mips = (v >> 16) & 7,
            0xc3 => fmt = v & 15,
            0x04 => {
                let n = (v & 0xffff) as usize;
                // vertex size: weights, uv, colour, normal, position (each aligned to its own size)
                let (tc, col, nr, po, wt, id, wn) = (vt & 3, (vt >> 2) & 7, (vt >> 5) & 3, (vt >> 7) & 3, (vt >> 9) & 3, (vt >> 11) & 3, ((vt >> 14) & 7) + 1);
                let sz = [0usize, 1, 2, 4];
                let (mut o, mut al) = (0usize, 1usize);
                let mut add = |s: usize, k: usize| {
                    if s > 0 {
                        o = o.next_multiple_of(s) + s * k;
                        al = al.max(s);
                    }
                };
                add(sz[wt as usize], wn as usize);
                add(sz[tc as usize], 2);
                add(match col { 0 => 0, 7 => 4, _ => 2 }, 1);
                add(sz[nr as usize], 3);
                add(sz[po as usize], 3);
                let size = o.next_multiple_of(al);
                if id == 2 {
                    let mut top = 0usize;
                    let mut low = usize::MAX;
                    let p = ia & 0x0fff_ffff;
                    for k in 0..n {
                        let i = unsafe { core::ptr::read_volatile((p + k * 2) as *const u16) } as usize;
                        h = mix(h, i as u32);
                        top = top.max(i);
                        low = low.min(i);
                    }
                    if n > 0 {
                        h = unsafe { self::mem(h, va + low * size, (top - low + 1) * size) };
                    }
                } else {
                    h = unsafe { self::mem(h, va, n * size) };
                }
                if id == 2 { ia += n * 2 } else { va += n * size } // the GE walks on
                if texed && tdirty {
                    tdirty = false;
                    let bits = match fmt { 4 => 4, 5 => 8, 3 => 32, _ => 16 };
                    for l in 0..=mips as usize {
                        let a = (ta[l] | ((tw[l] & 0x0f_0000) << 8)) as usize;
                        let bytes = ((tw[l] & 0x7ff) as usize * bits / 8) << ((ts[l] >> 8) & 15);
                        h = unsafe { self::mem(h, a, bytes) };
                    }
                }
            }
            0x0c => return h, // END
            _ => {}
        }
    }
    h
}
