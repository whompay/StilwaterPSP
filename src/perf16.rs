// SPDX-License-Identifier: Apache-2.0
//! s16 act16: per-frame CPU time + kernel allocation meter for the main loop. console.rs calls
//! `lap(slot)` after each part of the frame and `frame(stats)` once per frame; every 150 frames
//! (QA builds) / 900 frames (normal builds, ~1 line per 15-60 s on a PSP) one log line gives the
//! average ms and kernel allocations per frame of each part, so a real-PSP log says where the
//! frame goes. Costs two clock reads + one atomic load per lap, allocates nothing per frame.

use core::sync::atomic::Ordering::Relaxed;
use psp::sys::sceKernelGetSystemTimeWide;

pub const GAME: usize = 0; // input, pause, player / car control, mission, peds, cars, radio
pub const STREAM: usize = 1; // world + props streaming, fine tiles, fx
pub const POSE: usize = 2; // player pose
pub const HUD: usize = 3; // HUD / overlay quads
pub const CHURCH: usize = 4; // church / interior updates
pub const DRAW: usize = 5; // renderer.draw (list build + GE wait)
pub const END: usize = 6; // QA shots, logs, frame end
const N: usize = 7;
const NAMES: [&str; N] = ["game", "strm", "pose", "hud", "church", "draw", "end"];
const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
const EVERY: u32 = if QA { 150 } else { 900 };

struct Acc {
    last_t: u64,
    last_a: usize,
    us: [u64; N],
    allocs: [u64; N],
    cur_us: [u64; N],
    cur_allocs: [u64; N],
    skipped: u32,
    frames: u32,
    frame_t: u64,
    worst_us: u64,
    build_us: u64,
    ge_us: u64,
    tris: u64,
    draws: u64,
    peds_us: u64,
    /// s30 slow30: the last finished frame (per slot us, whole frame us) for the slow-frame log line
    last_cur: [u64; N],
    last_dt: u64,
}

struct Cell(core::cell::UnsafeCell<Acc>);
unsafe impl Sync for Cell {}

// ---- s35 look35 (USER: the averages in the log were not what he saw): one line per KIND of frame every 900 frames,
// nothing left out: street on foot / driving / inside a store; 1 frame = the time from one picture to the next.
// Frames over 100 / 250 / 1000 ms are counted AND in the average. A frame with a cutscene or menu in it is 'other'.
const KINDS: [&str; 4] = ["STREET", "DRIVING", "INDOORS", "OTHER(cutscene/load)"];
#[derive(Clone, Copy)]
struct Kind {
    n: u32,
    us: u64,
    worst: u64,
    over: [u32; 3],
    slots: [u64; N],
    list: u64,
    wait: u64,
    marks: [u64; 8],
    tris: u64,
    draws: u64,
    /// frame time histogram, 5 ms steps (last = 160 ms and more), for the median and the slowest 5 %
    hist: [u16; 33],
}
const KIND0: Kind = Kind { n: 0, us: 0, worst: 0, over: [0; 3], slots: [0; N], list: 0, wait: 0, marks: [0; 8], tris: 0, draws: 0, hist: [0; 33] };
struct P35 {
    kinds: [Kind; 4],
    total: u32,
    mode: usize,
    other: bool,
}
struct Cell35(core::cell::UnsafeCell<P35>);
unsafe impl Sync for Cell35 {}
static P: Cell35 = Cell35(core::cell::UnsafeCell::new(P35 { kinds: [KIND0; 4], total: 0, mode: 0, other: false }));
/// Build id on every perf35 line (build.rs: UTC time of the build).
pub const BUILD: &str = env!("SW_BUILD_ID");

pub fn set_mode(in_car: bool, inside: bool) {
    let p = unsafe { &mut *P.0.get() };
    p.mode = if inside { 2 } else if in_car { 1 } else { 0 };
}
/// A cutscene / menu / load ran inside this frame.
pub fn mark_other() {
    unsafe { (*P.0.get()).other = true };
}
fn frame35(dt: u64, a: &Acc, build_us: u32, ge_us: u32, tris: u32, draws: u32) {
    use core::fmt::Write;
    let p = unsafe { &mut *P.0.get() };
    if dt == 0 {
        return;
    }
    let k = &mut p.kinds[if p.other { 3 } else { p.mode }];
    p.other = false;
    k.n += 1;
    k.us += dt;
    k.worst = k.worst.max(dt);
    for (o, lim) in k.over.iter_mut().zip([100_000, 250_000, 1_000_000]) {
        *o += (dt > lim) as u32;
    }
    k.hist[(dt / 5000).min(32) as usize] += 1;
    for (s, v) in k.slots.iter_mut().zip(a.cur_us) {
        *s += v;
    }
    k.list += build_us as u64;
    k.wait += ge_us as u64;
    let t = crate::box34::times();
    let mut was = 0;
    for (m, v) in k.marks.iter_mut().zip(t) {
        *m += v.saturating_sub(was) as u64;
        was = v;
    }
    k.tris += tris as u64;
    k.draws += draws as u64;
    p.total += 1;
    if p.total < if QA { 300 } else { 900 } {
        return;
    }
    p.total = 0;
    let (lists, ge, fences, fence_us, spills, bad) = crate::gfx35::take_stats();
    for (i, k) in p.kinds.iter_mut().enumerate() {
        if k.n == 0 {
            continue;
        }
        let n = k.n as u64;
        let ms = |v: u64| v as f32 / n as f32 / 1000.0;
        let at = |share: u32| {
            let (mut left, mut b) = (k.n * share / 100, 0);
            while b < 32 && left >= k.hist[b] as u32 {
                left -= k.hist[b] as u32;
                b += 1;
            }
            b as u32 * 5 + 5
        };
        let mut l = alloc::string::String::with_capacity(520);
        let _ = write!(l, "perf35 [{BUILD}] {} {} frames: avg {:.1} ms = {:.1} fps, median < {} ms, slowest 5 % > {} ms, worst {:.0} ms; over 100 ms {}, 250 ms {}, 1 s {} |", KINDS[i], k.n, ms(k.us), 1000.0 / ms(k.us).max(0.01), at(50), at(95).saturating_sub(5), k.worst as f32 / 1000.0, k.over[0], k.over[1], k.over[2]);
        for (nm, v) in NAMES.iter().zip(k.slots) {
            let _ = write!(l, " {nm} {:.1}", ms(v));
        }
        let _ = write!(l, " | list {:.1} (", ms(k.list));
        for (nm, v) in ["cells", "walls", "sort", "city", "player", "peds", "cars", "hud"].iter().zip(k.marks) {
            let _ = write!(l, "{nm} {:.1} ", ms(v));
        }
        let _ = write!(l, ") wait {:.1} | {:.1}k tris {} draws", ms(k.wait), k.tris as f32 / n as f32 / 1000.0, k.draws / n);
        crate::frontend::log(&l);
        *k = KIND0;
    }
    crate::frontend::log(&alloc::format!("perf35 GE: busy {:.1} ms a list ({lists} lists), overlap {}, waits for shared memory {fences} ({} ms; since boot freed {} compact {} lease {}), list spills {spills}, bad {bad}", ge as f32 / lists.max(1) as f32 / 1000.0, if crate::gfx35::OFF { "OFF" } else { "on" }, fence_us / 1000, crate::gfx35::WHY[0].load(Relaxed), crate::gfx35::WHY[1].load(Relaxed), crate::gfx35::WHY[2].load(Relaxed)));
}
static ACC: Cell = Cell(core::cell::UnsafeCell::new(Acc { last_t: 0, last_a: 0, us: [0; N], allocs: [0; N], cur_us: [0; N], cur_allocs: [0; N], skipped: 0, frames: 0, frame_t: 0, worst_us: 0, build_us: 0, ge_us: 0, tris: 0, draws: 0, peds_us: 0, last_cur: [0; N], last_dt: 0 }));

fn acc() -> &'static mut Acc {
    // main thread only
    unsafe { &mut *ACC.0.get() }
}

fn now() -> u64 {
    unsafe { sceKernelGetSystemTimeWide() as u64 }
}

/// Kernel allocations so far (stock allocator: one kernel call each).
pub fn allocs() -> usize {
    psp::alloc_impl::ALLOCS.load(Relaxed)
}

/// Charge the time + allocations since the previous lap to `slot`.
#[inline(always)]
pub fn lap(slot: usize) {
    let a = acc();
    let (t, n) = (now(), allocs());
    if a.last_t != 0 {
        a.cur_us[slot] += t.saturating_sub(a.last_t);
        a.cur_allocs[slot] += n.wrapping_sub(a.last_a) as u64;
    }
    a.last_t = t;
    a.last_a = n;
}

/// Extra: time spent in the street / mission ped pose+draw (graphics.rs peds draw, if measured).
pub fn add_peds_us(us: u64) {
    acc().peds_us += us;
}

/// Once per frame, after the draw (END is charged at the next frame's first lap).
pub fn frame(frame_no: u32, build_us: u32, ge_us: u32, tris: u32, draws: u32) {
    let a = acc();
    let t = now();
    let dt = if a.frame_t != 0 { t - a.frame_t } else { 0 };
    a.frame_t = t;
    a.last_cur = a.cur_us; // s30 slow30
    a.last_dt = dt;
    frame35(dt, a, build_us, ge_us, tris, draws); // s35 look35
    // a frame with a blocking cutscene / load inside (> 1 s) is not averaged (rt.rs logs cutscenes itself)
    if dt > 1_000_000 {
        a.skipped += 1;
        a.cur_us = [0; N];
        a.cur_allocs = [0; N];
        return;
    }
    a.worst_us = a.worst_us.max(dt);
    for i in 0..N {
        a.us[i] += a.cur_us[i];
        a.allocs[i] += a.cur_allocs[i];
    }
    a.cur_us = [0; N];
    a.cur_allocs = [0; N];
    a.frames += 1;
    a.build_us += build_us as u64;
    a.ge_us += ge_us as u64;
    a.tris += tris as u64;
    a.draws += draws as u64;
    if a.frames >= EVERY && frame_no > 0 {
        let n = a.frames as u64;
        let total: u64 = a.us.iter().sum();
        let mut line = alloc::string::String::with_capacity(400);
        use core::fmt::Write;
        let _ = write!(line, "perf16 f{frame_no} ({n} frames, {} skipped): frame {:.1} ms (worst {:.0})", a.skipped, total as f32 / n as f32 / 1000.0, a.worst_us as f32 / 1000.0);
        for i in 0..N {
            let _ = write!(line, ", {} {:.2}", NAMES[i], a.us[i] as f32 / n as f32 / 1000.0);
        }
        let _ = write!(line, " ms (list {:.2} GE {:.2} ped-pose {:.2}) | allocs/frame", a.build_us as f32 / n as f32 / 1000.0, a.ge_us as f32 / n as f32 / 1000.0, a.peds_us as f32 / n as f32 / 1000.0);
        let mut at = 0u64;
        for i in 0..N {
            let _ = write!(line, " {} {:.1}", NAMES[i], a.allocs[i] as f32 / n as f32);
            at += a.allocs[i];
        }
        let _ = write!(line, " = {:.1} | {}k tris {} draws", at as f32 / n as f32, a.tris / n / 1000, a.draws / n);
        crate::frontend::log(&line);
        let keep = (a.last_t, a.last_a, a.frame_t);
        *a = Acc { last_t: keep.0, last_a: keep.1, us: [0; N], allocs: [0; N], cur_us: [0; N], cur_allocs: [0; N], skipped: 0, frames: 0, frame_t: keep.2, worst_us: 0, build_us: 0, ge_us: 0, tris: 0, draws: 0, peds_us: 0, last_cur: a.last_cur, last_dt: a.last_dt };
        // the log line itself (open/write/close on the Memory Stick) is charged to END of this frame
    }
}

/// s30 slow30: the last finished frame: (whole frame us, per-slot us game strm pose hud church draw end).
pub fn last_frame() -> (u64, [u64; N]) {
    let a = acc();
    (a.last_dt, a.last_cur)
}

/// Reset the lap clock (after a blocking cutscene / load, so it is not charged to one slot).
pub fn resync() {
    let a = acc();
    a.last_t = now();
    a.last_a = allocs();
    a.frame_t = a.last_t;
}
