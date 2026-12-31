// SPDX-License-Identifier: Apache-2.0
//! s15 freeze15: freeze watchdog. A small high-priority thread checks twice a second that
//! frames are still being shown. When none was shown for 3 s it writes ONE line to
//! ms0:/PSP/stilwater-log.txt (no allocation) with the place the main thread last reported
//! (`stage`), the frame counters, the audio threads' counters and free RAM; again at 10 s and
//! 30 s. If the game loop (not a load / boot step) shows nothing for 45 s, the game exits to the
//! XMB after logging, so a hang on the user's PSP is never silent and never needs a power-off.
//! Cost: two atomic stores per stage change on the main thread, nothing else.

use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use psp::sys::*;

/// Where the main thread is (one of the `S_*` codes), and a free detail number (ped index ...).
static STAGE: AtomicU32 = AtomicU32::new(0);
static DETAIL: AtomicU32 = AtomicU32::new(0);
/// Frames shown (graphics.rs present) and game-loop frames (console.rs).
static SHOWN: AtomicU32 = AtomicU32::new(0);
static LOOP: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicU32 = AtomicU32::new(0);
/// Mission state code (console.rs sets it: 0 none, 1 ready, 2 fight, 3 done) + fight frames.
static MISSION: AtomicU32 = AtomicU32::new(0);
/// Last frame time (us) the main loop measured.
static DT_US: AtomicU32 = AtomicU32::new(0);

pub const S_BOOT: u32 = 0;
pub const S_INPUT: u32 = 1;
pub const S_PAUSE: u32 = 2;
pub const S_PLAYER: u32 = 3;
pub const S_MISSION_START: u32 = 4; // marker reached: scene01 cutscene + mission looks
pub const S_FIGHT: u32 = 5;
pub const S_MISSION_END: u32 = 6; // scene02/03 cutscene + reward
pub const S_CARS: u32 = 7;
pub const S_PEDS: u32 = 8;
pub const S_RADIO: u32 = 9;
pub const S_STREAM: u32 = 10;
pub const S_POSE: u32 = 11;
pub const S_HUD: u32 = 12;
pub const S_CHURCH: u32 = 13;
pub const S_DRAW: u32 = 14;
pub const S_GE_WAIT: u32 = 15;
pub const S_LOOP_END: u32 = 16;
pub const S_MISSION: u32 = 17; // mission marker / street release checks
pub const S_LOAD: u32 = 18; // in-game load (street peds / cars back, teleports)
pub const S_FIGHT_PEDS: u32 = 19; // peds.fight inside the mission fight
pub const S_FIGHT_MELEE: u32 = 20; // player melee vs the thugs
pub const S_CUTSCENE: u32 = 21;
pub const S_SHOTS: u32 = 22;

fn stage_name(s: u32) -> &'static str {
    match s {
        S_BOOT => "boot/load",
        S_INPUT => "input",
        S_PAUSE => "pause menu",
        S_PLAYER => "player/car control",
        S_MISSION_START => "mission start (scene01 cutscene, mission looks)",
        S_FIGHT => "mission fight",
        S_MISSION_END => "mission end (scene02/03 cutscene, reward)",
        S_CARS => "cars/traffic",
        S_PEDS => "street peds",
        S_RADIO => "radio/car sound",
        S_STREAM => "world streaming",
        S_POSE => "player/ped pose",
        S_HUD => "hud",
        S_CHURCH => "church/interior",
        S_DRAW => "render build",
        S_GE_WAIT => "GE wait (sceGuSync)",
        S_LOOP_END => "frame end (log/shots)",
        S_MISSION => "mission checks",
        S_LOAD => "in-game load",
        S_FIGHT_PEDS => "fight: thugs (peds.fight)",
        S_FIGHT_MELEE => "fight: player melee",
        S_CUTSCENE => "cutscene",
        S_SHOTS => "QA shots",
        _ => "?",
    }
}

const PROFILE: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// QA builds: kernel allocations made in each stage (main thread only).
static PROF: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
static PROF_LAST: AtomicU32 = AtomicU32::new(0);

#[inline(always)]
fn prof(next: u32) {
    if PROFILE {
        let a = psp::alloc_impl::ALLOCS.load(Relaxed) as u32;
        let cur = STAGE.load(Relaxed) as usize & 31;
        PROF[cur].fetch_add(a.wrapping_sub(PROF_LAST.swap(a, Relaxed)), Relaxed);
        let _ = next;
    }
}
/// QA: the per-stage allocation counts since the last call (and reset them), as text.
pub fn take_profile() -> alloc::string::String {
    let mut out = alloc::string::String::new();
    for (i, c) in PROF.iter().enumerate() {
        let n = c.swap(0, Relaxed);
        if n > 0 {
            out.push_str(&alloc::format!("{}:{} ", stage_name(i as u32), n));
        }
    }
    out
}

#[inline(always)]
pub fn stage(s: u32) {
    prof(s);
    STAGE.store(s, Relaxed);
    psp::alloc_impl::TAG.store(s, Relaxed); // s24 oom24: OOM / BIGALLOC lines name the stage
}
#[inline(always)]
pub fn stage_d(s: u32, d: u32) {
    prof(s);
    DETAIL.store(d, Relaxed);
    STAGE.store(s, Relaxed);
    psp::alloc_impl::TAG.store(s | d << 8, Relaxed); // s24 oom24
}
/// A frame was put on screen (graphics.rs).
#[inline(always)]
pub fn shown() {
    SHOWN.fetch_add(1, Relaxed);
}
static LIST_PEAK: AtomicU32 = AtomicU32::new(0);
/// Bytes of the in-game display list used this frame (graphics.rs, before sceGuFinish).
#[inline(always)]
pub fn list_used(n: i32) {
    LIST_PEAK.fetch_max(n.max(0) as u32, Relaxed);
}
/// Largest display list so far (bytes).
pub fn list_peak() -> u32 {
    LIST_PEAK.load(Relaxed)
}
/// One game-loop frame done (console.rs): its frame time and the mission state.
#[inline(always)]
pub fn frame(dt_us: u32, mission: u32) {
    DT_US.store(dt_us, Relaxed);
    MISSION.store(mission, Relaxed);
    LOOP.fetch_add(1, Relaxed);
    psp::alloc_impl::FRAME.fetch_add(1, Relaxed); // s24 oom24
}

/// Start the watchdog thread (idempotent; call once after boot).
pub fn start() {
    if STARTED.swap(1, Relaxed) != 0 {
        return;
    }
    unsafe {
        // priority 0x10: above the main thread (0x20) and the audio threads (0x12 / 0x18), so a
        // thread stuck in a busy loop cannot starve it; it sleeps 500 ms between checks
        let id = sceKernelCreateThread(c"sw_watchdog".as_ptr().cast(), watch, 0x10, 0x4000, ThreadAttributes::USER | ThreadAttributes::VFPU, core::ptr::null_mut());
        if id.0 >= 0 {
            sceKernelStartThread(id, 0, core::ptr::null_mut());
        }
    }
}

unsafe extern "C" fn watch(_args: usize, _argp: *mut c_void) -> i32 {
    fpu_safe(); // s16 crash16
    use core::fmt::Write;
    let mut last_shown = SHOWN.load(Relaxed);
    let mut since = unsafe { sceKernelGetSystemTimeWide() };
    let mut reported = 0u32; // 0 none, 1 = 3 s, 2 = 10 s, 3 = 30 s, 4 = exit
    let mut mix0 = crate::audio::mixer_loops();
    let mut blocks_logged = 0usize;
    // s30 slow30: 'slow but not frozen' windows of 5 s (USER HW: ~0.1 fps, frames still came -> no 3 s line)
    let mut win_t = since;
    let mut win_shown = last_shown;
    let mut win_hist = [0u8; 32];
    let mut slow_last = 0i64;
    let mut slow_lines = 0u32;
    let mut was_slow = false;
    let mut io0 = (0u32, 0u32, 0u32);
    loop {
        unsafe { sceKernelDelayThread(500_000) };
        let now = unsafe { sceKernelGetSystemTimeWide() };
        {
            let st = STAGE.load(Relaxed) as usize;
            win_hist[st.min(31)] = win_hist[st.min(31)].saturating_add(1);
            if now - win_t >= 5_000_000 {
                let shown = SHOWN.load(Relaxed);
                let n = shown.wrapping_sub(win_shown);
                let secs = (now - win_t) as f32 / 1e6;
                let loading = win_hist[S_BOOT as usize] as u32 + win_hist[S_LOAD as usize] as u32 + win_hist[S_CUTSCENE as usize] as u32 + win_hist[S_PAUSE as usize] as u32;
                let ticks: u32 = win_hist.iter().map(|&x| x as u32).sum();
                let io = (crate::world::IO_READS.load(Relaxed), crate::world::IO_BYTES.load(Relaxed), crate::world::IO_US.load(Relaxed));
                let slow = n > 0 && (n as f32) < 2.0 * secs && LOOP.load(Relaxed) > 0 && loading * 2 < ticks;
                if slow && slow_lines < 30 && (!was_slow || now - slow_last >= 30_000_000) {
                    slow_lines += 1;
                    slow_last = now;
                    let mut b = psp::alloc_impl::LogBuf { buf: [0; 600], len: 0 };
                    let _ = write!(b, "WATCHDOG: SLOW {} frames in {:.1} s ({:.2} fps), last dt {} us, main thread seen at:", n, secs, n as f32 / secs, DT_US.load(Relaxed));
                    for (i, &c) in win_hist.iter().enumerate() {
                        if c > 0 {
                            let _ = write!(b, " {} x{}", stage_name(i as u32), c);
                        }
                    }
                    let _ = write!(b, " | io +{} reads +{} KiB +{} ms | list peak {} KiB | free {} KiB largest {} KiB | fpu seen {:02x}",
                        io.0.wrapping_sub(io0.0), io.1.wrapping_sub(io0.1) / 1024, io.2.wrapping_sub(io0.2) / 1000,
                        LIST_PEAK.load(Relaxed) / 1024, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024,
                        FPU_SEEN.load(Relaxed));
                    psp::alloc_impl::blackbox(&b.buf[..b.len]);
                }
                was_slow = slow;
                io0 = io;
                win_t = now;
                win_shown = shown;
                win_hist = [0; 32];
            }
        }
        // kernel memory blocks (each one a kernel UID): log every new high above 2048, in steps of 128
        let peak = psp::alloc_impl::PEAK_BLOCKS.load(Relaxed);
        if peak >= 2048 && peak >= blocks_logged + 128 {
            blocks_logged = peak - peak % 128;
            let mut b = psp::alloc_impl::LogBuf { buf: [0; 600], len: 0 };
            let _ = write!(b, "WATCHDOG: kernel memory blocks peak {} (now {}), stage {} '{}', free {} KiB, largest {} KiB", peak, psp::alloc_impl::LIVE_BLOCKS.load(Relaxed), STAGE.load(Relaxed), stage_name(STAGE.load(Relaxed)), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024);
            psp::alloc_impl::blackbox(&b.buf[..b.len]);
        }
        let s = SHOWN.load(Relaxed);
        if s != last_shown {
            if reported > 0 {
                let mut b = psp::alloc_impl::LogBuf { buf: [0; 600], len: 0 };
                let _ = write!(b, "WATCHDOG: frames again after {:.1} s (stage {})", (now - since) as f32 / 1e6, stage_name(STAGE.load(Relaxed)));
                psp::alloc_impl::blackbox(&b.buf[..b.len]);
            }
            last_shown = s;
            since = now;
            reported = 0;
            mix0 = crate::audio::mixer_loops();
            continue;
        }
        let stall = (now - since) as f32 / 1e6;
        let st = STAGE.load(Relaxed);
        let level = if stall >= 45.0 { 4 } else if stall >= 30.0 { 3 } else if stall >= 10.0 { 2 } else if stall >= 3.0 { 1 } else { 0 };
        if level <= reported {
            continue;
        }
        reported = level;
        let mut b = psp::alloc_impl::LogBuf { buf: [0; 600], len: 0 };
        let mix = crate::audio::mixer_loops();
        let (rr, rd) = crate::audio::reader_counters();
        let _ = write!(
            b,
            "WATCHDOG: no frame shown for {:.1} s: main thread at stage {} '{}' detail {}, loop frames {}, shown {}, last dt {} us, mission {} (fight frame {}), mixer loops +{} (total {}), radio reads {} rd {}, list peak {} KiB, kernel blocks {} (peak {}), free {} KiB, largest {} KiB",
            stall,
            st,
            stage_name(st),
            DETAIL.load(Relaxed),
            LOOP.load(Relaxed),
            s,
            DT_US.load(Relaxed),
            MISSION.load(Relaxed) & 0xff,
            MISSION.load(Relaxed) >> 8,
            mix.wrapping_sub(mix0),
            mix,
            rr,
            rd,
            LIST_PEAK.load(Relaxed) / 1024,
            psp::alloc_impl::LIVE_BLOCKS.load(Relaxed),
            psp::alloc_impl::PEAK_BLOCKS.load(Relaxed),
            unsafe { sceKernelTotalFreeMemSize() } / 1024,
            unsafe { sceKernelMaxFreeMemSize() } / 1024,
        );
        psp::alloc_impl::blackbox(&b.buf[..b.len]);
        // a hang in the game loop (not a boot / load step): leave to the XMB instead of a frozen screen
        if level == 4 && st != S_BOOT && st != S_LOAD {
            psp::alloc_impl::blackbox(b"WATCHDOG: game loop hung for 45 s -> exit to XMB");
            unsafe { sceKernelExitGame() };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// s16 crash16: FPU traps off. A PSP thread starts with FCR31 = 0x00000E00 (PPSSPP's thread reset
// value: the Overflow, Divide-by-zero and Invalid-operation TRAPS are enabled). PPSSPP never
// raises them, a real PSP does: one 1/0 (glam normalize_or_zero / normalize_or of a zero vector
// computes 1/length), 0/0, inf-inf or arithmetic on f32::NAN (a SIGNALING NaN on the legacy-MIPS
// Allegrex) is a CPU exception that stops the whole PSP (no PANIC / WATCHDOG line; frozen screen,
// then power off). Every thread calls `fpu_safe()` first: FS = 1 (denormals flushed to zero, no
// 'unimplemented operation' trap), round to nearest, no traps. The sticky flag bits still record
// what happened (heartbeat 'fpu' field, `fpu_take_flags`) so the real-PSP log shows whether such
// an operation occurred.
// ---------------------------------------------------------------------------------------------

/// FS (bit 24) only: flush denormals, round to nearest, all trap enables 0, flags clear.
pub const FCR31_SAFE: u32 = 0x0100_0000;
/// FCR31 of the main thread before `fpu_safe` (logged at boot).
static FCR31_BOOT: AtomicU32 = AtomicU32::new(u32::MAX);
/// Sticky FPU flags (V Z O U I, bits 4..0) seen by `fpu_take_flags` since boot.
static FPU_SEEN: AtomicU32 = AtomicU32::new(0);

#[inline(always)]
fn fcr31_get() -> u32 {
    let v: u32;
    unsafe { core::arch::asm!(".set push", ".set noreorder", "cfc1 {0}, $31", "nop", ".set pop", out(reg) v, options(nomem, nostack)) };
    v
}
#[inline(always)]
fn fcr31_set(v: u32) {
    unsafe { core::arch::asm!(".set push", ".set noreorder", "ctc1 {0}, $31", "nop", ".set pop", in(reg) v, options(nomem, nostack)) };
}

/// Turn the FPU traps off for the CALLING thread (call first thing in every thread). Returns the
/// thread's FCR31 before.
pub fn fpu_safe() -> u32 {
    let old = fcr31_get();
    fcr31_set(FCR31_SAFE);
    old
}
/// Main thread, first thing in psp_main: traps off + remember the boot value for the log.
pub fn fpu_safe_main() {
    FCR31_BOOT.store(fpu_safe(), Relaxed);
}
/// The main thread's FCR31 at boot (u32::MAX = not read) and now.
pub fn fpu_state() -> (u32, u32) {
    (FCR31_BOOT.load(Relaxed), fcr31_get())
}
/// The sticky flags of the calling thread (bit 4 V invalid, 3 Z div-by-zero, 2 O overflow,
/// 1 U underflow, 0 I inexact) since the last call; clears them (and re-asserts no traps).
pub fn fpu_take_flags() -> u32 {
    let v = fcr31_get();
    let f = (v >> 2) & 0x1f;
    // keep rounding mode / FS, clear flags (2..6), enables (7..11) and cause (12..17)
    fcr31_set((v & !0x0003_fffc) | FCR31_SAFE);
    FPU_SEEN.fetch_or(f, Relaxed);
    f
}
/// Flags as text ("V Z O" ..), for the log.
pub fn fpu_flag_text(f: u32) -> alloc::string::String {
    let mut s = alloc::string::String::new();
    for (bit, name) in [(4, "V(invalid)"), (3, "Z(div0)"), (2, "O(overflow)")] {
        if f & (1 << bit) != 0 {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(name);
        }
    }
    if s.is_empty() {
        s.push('-');
    }
    s
}

/// s16 crash16: a breadcrumb line in the real-PSP log (frame, stage, text). For rare events only
/// (car hits, enter / exit, arena compactions): every line is a Memory Stick open/write/close.
pub fn crumb(text: &str) {
    let st = STAGE.load(Relaxed);
    crate::frontend::log(&alloc::format!("crumb f{} [{}]: {}", LOOP.load(Relaxed), stage_name(st), text));
}
/// s16 crash16: all FPU flags `fpu_take_flags` has seen since boot.
pub fn fpu_seen() -> u32 {
    FPU_SEEN.load(Relaxed)
}
