// SPDX-License-Identifier: Apache-2.0
//! PSP sound output: one sceAudio channel fed by a mixer thread.
//!
//! Sources are raw PCM made on the PC by `tools/psp-pack fe-audio` / `tools/video/*.py`:
//! mono, signed 16-bit little endian, 22050 Hz, no header.
//! * one *stream* (music, cutscene soundtrack) read from the Memory Stick in 8 KB
//!   pieces into a 64 KB ring by the mixer thread (only ~70 KB of RAM whatever the length);
//!   optional loop; `stream_samples()` is the playback clock (cutscene / logo sync);
//! * up to `SFX_SLOTS` one-shot sounds from RAM (`play_sfx`, data must stay alive: `&'static`).
//! Output: 44.1 kHz mono hardware channel, 1024-sample blocks (23 ms), the 22050 Hz sources
//! upsampled x2 (linear). The thread starts on the first `init()` and keeps running, so the
//! game can use `play_sfx` later.

use core::ffi::c_void;
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, AtomicUsize, Ordering::*};
use psp::sys::*;

pub const RATE: u32 = 22050;
const BLOCK: usize = 1024; // output samples per block (44.1 kHz)
const SRC: usize = BLOCK / 2; // source samples per block (22050 Hz)
const RING: usize = 32 * 1024; // stream ring, samples (64 KB)
const READ: usize = 4096; // samples per Memory Stick read (8 KB)
pub const SFX_SLOTS: usize = 8; // s7: in-game sounds overlap (gunfire, steps, impacts)

static STARTED: AtomicU32 = AtomicU32::new(0);
/// 0 idle, 1 open requested, 2 stop requested (set by the main thread).
static REQ: AtomicU32 = AtomicU32::new(0);
/// 0 idle, 1 playing, 2 finished (set by the mixer thread).
static STATE: AtomicU32 = AtomicU32::new(0);
static LOOPING: AtomicU32 = AtomicU32::new(0);
static SAMPLES: AtomicU32 = AtomicU32::new(0);
/// Volumes 0..=0x8000.
static STREAM_VOL: AtomicI32 = AtomicI32::new(0x8000);
static SFX_VOL: AtomicI32 = AtomicI32::new(0x8000);
static SFX_PTR: [AtomicPtr<i16>; SFX_SLOTS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; SFX_SLOTS];
static SFX_LEN: [AtomicUsize; SFX_SLOTS] = [const { AtomicUsize::new(0) }; SFX_SLOTS];
static SFX_POS: [AtomicUsize; SFX_SLOTS] = [const { AtomicUsize::new(0) }; SFX_SLOTS];
static SFX_NEXT: AtomicUsize = AtomicUsize::new(0);

/// Stream file descriptor handed from `play_stream` to the mixer thread.
static FD: AtomicI32 = AtomicI32::new(-1);

/// Start the mixer thread (idempotent). Returns false if no channel could be reserved.
pub fn init() -> bool {
    if STARTED.swap(1, AcqRel) != 0 {
        return true;
    }
    unsafe {
        // priority 0x12: above the main thread (0x20) so Memory Stick reads of the video never starve it
        let id = sceKernelCreateThread(c"fe_audio".as_ptr().cast(), mixer, 0x12, 0x4000, ThreadAttributes::USER, core::ptr::null_mut());
        if id.0 < 0 {
            STARTED.store(0, Release);
            return false;
        }
        sceKernelStartThread(id, 0, core::ptr::null_mut());
    }
    true
}

/// s8 (cine8): the last `play_stream` (path, looping), so a cutscene can resume the ambience.
struct Last(core::cell::UnsafeCell<Option<(alloc::string::String, bool)>>);
// SAFETY: play_stream / current_stream are only called from the main thread.
unsafe impl Sync for Last {}
static LAST: Last = Last(core::cell::UnsafeCell::new(None));

/// The stream playing now (path, looping), if any (s8: cutscene.rs restores it afterwards).
pub fn current_stream() -> Option<(alloc::string::String, bool)> {
    if STATE.load(Acquire) != 1 {
        return None;
    }
    unsafe { (*LAST.0.get()).clone() }
}

/// Stream a PCM file (absolute or EBOOT-relative path), replacing the current stream.
pub fn play_stream(path: &str, looping: bool) {
    stop_stream();
    unsafe { *LAST.0.get() = Some((alloc::string::String::from(path), looping)) };
    while REQ.load(Acquire) != 0 && STARTED.load(Acquire) != 0 {
        unsafe { sceKernelDelayThread(1000) };
    }
    // opened here (relative paths resolve against the EBOOT folder on the main thread only),
    // the mixer thread reads / closes the descriptor
    let fd = unsafe {
        let mut p = [0u8; 160];
        let n = path.len().min(159);
        p[..n].copy_from_slice(&path.as_bytes()[..n]);
        sceIoOpen(p.as_ptr(), IoOpenFlags::RD_ONLY, 0)
    };
    FD.store(fd.0, Release);
    LOOPING.store(looping as u32, Release);
    SAMPLES.store(0, Release);
    STATE.store(1, Release);
    REQ.store(1, Release);
}

pub fn stop_stream() {
    if STATE.load(Acquire) != 0 {
        REQ.store(2, Release);
        let mut n = 0;
        while REQ.load(Acquire) != 0 && n < 200 {
            unsafe { sceKernelDelayThread(1000) };
            n += 1;
        }
    }
}

/// Source samples (22050 Hz) of the stream handed to the hardware so far.
pub fn stream_samples() -> u32 {
    SAMPLES.load(Acquire)
}
pub fn stream_seconds() -> f32 {
    stream_samples() as f32 / RATE as f32
}
/// The stream reached its end (non-looping) or failed to open.
pub fn stream_finished() -> bool {
    STATE.load(Acquire) == 2
}
pub fn set_stream_volume(v: f32) {
    STREAM_VOL.store((v.clamp(0.0, 1.0) * 32768.0) as i32, Release);
}
pub fn set_sfx_volume(v: f32) {
    SFX_VOL.store((v.clamp(0.0, 1.0) * 32768.0) as i32, Release);
}

/// One-shot sound (22050 Hz mono). Reuses the oldest slot when all are busy.
pub fn play_sfx(pcm: &'static [i16]) {
    if pcm.is_empty() {
        return;
    }
    let k = SFX_NEXT.fetch_add(1, AcqRel) % SFX_SLOTS;
    SFX_LEN[k].store(0, Release);
    SFX_SVOL[k].store(0x8000, Release); // s14 radio14
    SFX_PTR[k].store(pcm.as_ptr() as *mut i16, Release);
    SFX_POS[k].store(0, Release);
    SFX_LEN[k].store(pcm.len(), Release);
}

/// Read a whole raw PCM file into RAM (for `play_sfx`; leaked = lives forever, small files only).
pub fn load_sfx(path: &str) -> &'static [i16] {
    let Some(v) = crate::video::read_all(path) else { return &[] };
    let n = v.len() / 2;
    let mut out = alloc::vec::Vec::with_capacity(n);
    for i in 0..n {
        out.push(i16::from_le_bytes([v[2 * i], v[2 * i + 1]]));
    }
    alloc::boxed::Box::leak(out.into_boxed_slice())
}

#[repr(C, align(64))]
struct Buffers {
    ring: [i16; RING],
    out: [i16; BLOCK],
    src: [i32; SRC + 1],
    m14: Mix14, // s14 radio14
}

unsafe extern "C" fn mixer(_args: usize, _argp: *mut c_void) -> i32 {
    crate::watchdog::fpu_safe(); // s16 crash16: FPU traps off in this thread
    unsafe {
        let ch = sceAudioChReserve(-1, BLOCK as i32, AudioFormat::Mono);
        if ch < 0 {
            STARTED.store(0, Release);
            return 0;
        }
        let b = alloc::boxed::Box::leak(alloc::boxed::Box::<Buffers>::new_zeroed().assume_init());
        b.m14 = Mix14::new(); // s14 radio14
        let mut fd = SceUid(-1);
        let (mut rd, mut wr, mut eof) = (0usize, 0usize, true); // ring read / write counters (samples)
        let mut last = 0i32; // last source sample (interpolation across blocks)
        loop {
            // ---- requests from the main thread ----
            match REQ.load(Acquire) {
                1 => {
                    if fd.0 >= 0 {
                        sceIoClose(fd);
                    }
                    fd = SceUid(FD.swap(-1, AcqRel));
                    rd = 0;
                    wr = 0;
                    eof = fd.0 < 0;
                    if eof {
                        STATE.store(2, Release);
                    }
                    REQ.store(0, Release);
                }
                2 => {
                    if fd.0 >= 0 {
                        sceIoClose(fd);
                    }
                    fd = SceUid(-1);
                    rd = 0;
                    wr = 0;
                    eof = true;
                    STATE.store(0, Release);
                    REQ.store(0, Release);
                }
                _ => {}
            }
            // ---- keep the ring full (one 8 KB read per block at most) ----
            if !eof && RING - (wr - rd) >= READ {
                let at = wr % RING;
                let n = READ.min(RING - at);
                let got = sceIoRead(fd, b.ring.as_mut_ptr().add(at).cast(), (n * 2) as u32);
                if got > 0 {
                    wr += got as usize / 2;
                } else if LOOPING.load(Acquire) != 0 {
                    sceIoLseek32(fd, 0, IoWhence::Set);
                } else {
                    eof = true;
                }
            }
            // ---- mix SRC source samples ----
            let svol = STREAM_VOL.load(Acquire);
            let fvol = SFX_VOL.load(Acquire);
            let playing = STATE.load(Acquire) == 1;
            let avail = wr - rd;
            let take = if playing { avail.min(SRC) } else { 0 };
            for i in 0..SRC {
                b.src[i + 1] = if i < take { (b.ring[(rd + i) % RING] as i32 * svol) >> 15 } else { 0 };
            }
            rd += take;
            if playing {
                SAMPLES.fetch_add(take as u32, AcqRel);
                if take < SRC && eof && wr == rd {
                    STATE.store(2, Release);
                }
            }
            for k in 0..SFX_SLOTS {
                let len = SFX_LEN[k].load(Acquire);
                let pos = SFX_POS[k].load(Acquire);
                if len == 0 || pos >= len {
                    continue;
                }
                let p = SFX_PTR[k].load(Acquire);
                let n = (len - pos).min(SRC);
                let fv = (fvol * SFX_SVOL[k].load(Acquire)) >> 15; // s14 radio14: per-sound volume
                for i in 0..n {
                    b.src[i + 1] += (*p.add(pos + i) as i32 * fv) >> 15;
                }
                SFX_POS[k].store(pos + n, Release);
            }
            b.m14.mix(&mut b.src, SRC); // s14 radio14: car radio + engine / skid / horn voices
            // ---- x2 upsample (linear) to the 44.1 kHz block ----
            b.src[0] = last;
            for i in 0..SRC {
                let (a, c) = (b.src[i], b.src[i + 1]);
                b.out[2 * i] = ((a + c) >> 1).clamp(-32768, 32767) as i16;
                b.out[2 * i + 1] = c.clamp(-32768, 32767) as i16;
            }
            last = b.src[SRC];
            MIXER_LOOPS.fetch_add(1, Relaxed); // s15 freeze15: watchdog sees a stuck mixer
            sceAudioOutputBlocking(ch, 0x8000, b.out.as_mut_ptr().cast());
        }
    }
}

// s15 freeze15: counters for the freeze watchdog (watchdog.rs)
static MIXER_LOOPS: AtomicU32 = AtomicU32::new(0);
pub fn mixer_loops() -> u32 {
    MIXER_LOOPS.load(Relaxed)
}
/// (radio reads done, radio ring read position)
pub fn reader_counters() -> (u32, usize) {
    (R_READS.load(Relaxed), R_RD.load(Relaxed))
}

// ======================= s14 radio14: car radio stream + pitched loop voices =======================
// Radio: IMA ADPCM blocks (psp-pack `radio`, 1024 bytes = 4-byte header + 2040 samples, 22050 Hz mono)
// read from the Memory Stick by a reader thread (`radio_rd`, 16 KiB reads into a 64 KiB ring) and
// decoded block by block in the mixer. Ring handover is lock-free: the main thread bumps R_GEN with
// a new fd / file range; the reader acknowledges (R_ACK) with the ring position the new data starts
// at (R_START); the mixer skips to it. Segments queue gaplessly through R_NEXT_*.
// Voices: VOICES pitched loops / one-shots from RAM (engine layers, skid, horn, traffic engine),
// 16.16 fixed-point position, linear interpolation, volume ramped over a block.

pub const RBLOCK: usize = 1024;
pub const RBLOCK_SAMPLES: usize = (RBLOCK - 4) * 2;
const RRING: usize = 64 * 1024;
const RCHUNK: usize = 16 * 1024;
pub const VOICES: usize = 8; // engine x3, skid, horn, traffic, 2 one-shots
const NO_LOOP: u32 = u32::MAX;

static R_RING: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static R_THREAD: AtomicU32 = AtomicU32::new(0);
static R_GEN: AtomicU32 = AtomicU32::new(0);
static R_ACK: AtomicU32 = AtomicU32::new(0);
static R_START: AtomicUsize = AtomicUsize::new(0);
static R_WR: AtomicUsize = AtomicUsize::new(0);
static R_RD: AtomicUsize = AtomicUsize::new(0);
static R_FD_NEW: AtomicI32 = AtomicI32::new(-1);
static R_OFF_NEW: AtomicU32 = AtomicU32::new(0);
static R_BLK_NEW: AtomicU32 = AtomicU32::new(0);
static R_NEXT_OFF: AtomicU32 = AtomicU32::new(0);
static R_NEXT_BLK: AtomicU32 = AtomicU32::new(0);
static R_SEGS: AtomicU32 = AtomicU32::new(0);
static R_PAUSE: AtomicU32 = AtomicU32::new(0);
static R_VOL: AtomicI32 = AtomicI32::new(0x6000);
// stats
static R_UNDERRUNS: AtomicU32 = AtomicU32::new(0);
static R_DEC_US: AtomicU32 = AtomicU32::new(0);
static R_DEC_BLOCKS: AtomicU32 = AtomicU32::new(0);
static R_READS: AtomicU32 = AtomicU32::new(0);
static R_READ_US: AtomicU32 = AtomicU32::new(0);
static R_READ_MAX_US: AtomicU32 = AtomicU32::new(0);
static R_PLAYED: AtomicU32 = AtomicU32::new(0);
static MIX_US: AtomicU32 = AtomicU32::new(0);
static MIX_BLOCKS: AtomicU32 = AtomicU32::new(0);

static V_PTR: [AtomicPtr<i16>; VOICES] = [const { AtomicPtr::new(core::ptr::null_mut()) }; VOICES];
static V_LEN: [AtomicU32; VOICES] = [const { AtomicU32::new(0) }; VOICES];
static V_LOOP: [AtomicU32; VOICES] = [const { AtomicU32::new(NO_LOOP) }; VOICES];
static V_STEP: [AtomicU32; VOICES] = [const { AtomicU32::new(1 << 16) }; VOICES];
static V_VOL: [AtomicI32; VOICES] = [const { AtomicI32::new(0) }; VOICES];
static V_GEN: [AtomicU32; VOICES] = [const { AtomicU32::new(0) }; VOICES];
static V_DONE: [AtomicU32; VOICES] = [const { AtomicU32::new(1) }; VOICES];
static SFX_SVOL: [AtomicI32; SFX_SLOTS] = [const { AtomicI32::new(0x8000) }; SFX_SLOTS];

/// One-shot sound at a volume 0..1 (s14 radio14: crash / horn-free car sounds).
pub fn play_sfx_vol(pcm: &'static [i16], vol: f32) {
    if pcm.is_empty() {
        return;
    }
    let k = SFX_NEXT.fetch_add(1, AcqRel) % SFX_SLOTS;
    SFX_LEN[k].store(0, Release);
    SFX_SVOL[k].store((vol.clamp(0.0, 1.0) * 32768.0) as i32, Release);
    SFX_PTR[k].store(pcm.as_ptr() as *mut i16, Release);
    SFX_POS[k].store(0, Release);
    SFX_LEN[k].store(pcm.len(), Release);
}

/// Start voice `k` on `pcm` (22050 Hz mono), looping from `loop_start` (None = one-shot).
pub fn voice_play(k: usize, pcm: &'static [i16], loop_start: Option<usize>, rate: f32, vol: f32) {
    if k >= VOICES || pcm.len() < 2 {
        return;
    }
    V_LEN[k].store(0, Release);
    V_PTR[k].store(pcm.as_ptr() as *mut i16, Release);
    V_LOOP[k].store(loop_start.map_or(NO_LOOP, |l| l.min(pcm.len() - 2) as u32), Release);
    voice_set(k, rate, vol);
    V_DONE[k].store(0, Release);
    V_GEN[k].fetch_add(1, AcqRel);
    V_LEN[k].store(pcm.len().min(65535) as u32, Release);
}
/// Pitch (1.0 = as recorded) and volume 0..1 of voice `k`.
pub fn voice_set(k: usize, rate: f32, vol: f32) {
    if k >= VOICES {
        return;
    }
    V_STEP[k].store((rate.clamp(0.1, 4.0) * 65536.0) as u32, Release);
    V_VOL[k].store((vol.clamp(0.0, 1.0) * 32768.0) as i32, Release);
}
pub fn voice_stop(k: usize) {
    if k < VOICES {
        V_LEN[k].store(0, Release);
        V_DONE[k].store(1, Release);
    }
}
pub fn voice_playing(k: usize) -> bool {
    k < VOICES && V_LEN[k].load(Acquire) != 0 && V_DONE[k].load(Acquire) == 0
}
/// Silence every voice now (pause / cutscene); the game sets them again when it runs.
pub fn voices_mute() {
    for k in 0..VOICES {
        V_VOL[k].store(0, Release);
    }
}

/// Radio ring + reader thread (once). False = no RAM / no thread (radio off, fail soft).
pub fn radio_init() -> bool {
    if !init() {
        return false;
    }
    if R_THREAD.load(Acquire) == 1 {
        return true;
    }
    if R_THREAD.load(Acquire) == 2 {
        return false;
    }
    let mut v: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    if v.try_reserve_exact(RRING).is_err() {
        R_THREAD.store(2, Release);
        return false;
    }
    v.resize(RRING, 0);
    R_RING.store(alloc::boxed::Box::leak(v.into_boxed_slice()).as_mut_ptr(), Release);
    unsafe {
        // above the main thread (0x20) so a read is issued as soon as there is room; it sleeps while blocked on IO
        let id = sceKernelCreateThread(c"radio_rd".as_ptr().cast(), radio_reader, 0x18, 0x2000, ThreadAttributes::USER, core::ptr::null_mut());
        if id.0 < 0 {
            R_THREAD.store(2, Release);
            return false;
        }
        sceKernelStartThread(id, 0, core::ptr::null_mut());
    }
    R_THREAD.store(1, Release);
    true
}

/// Play `blocks` ADPCM blocks of the open file `fd` from byte `off` (fd = -1: stop). The reader closes
/// the previous descriptor. Replaces whatever played.
pub fn radio_open(fd: i32, off: u32, blocks: u32) {
    R_NEXT_BLK.store(0, Release);
    R_FD_NEW.store(fd, Release);
    R_OFF_NEW.store(off, Release);
    R_BLK_NEW.store(blocks, Release);
    R_GEN.fetch_add(1, AcqRel);
}
/// Queue the next segment of the same file (gapless). False = one is still queued.
pub fn radio_queue(off: u32, blocks: u32) -> bool {
    if R_NEXT_BLK.load(Acquire) != 0 {
        return false;
    }
    R_NEXT_OFF.store(off, Release);
    R_NEXT_BLK.store(blocks, Release);
    true
}
/// Segments the reader has started since the last `radio_open` (the opened one = 1).
pub fn radio_segments() -> u32 {
    R_SEGS.load(Acquire)
}
pub fn radio_pause(p: bool) {
    R_PAUSE.store(p as u32, Release);
}
pub fn set_radio_volume(v: f32) {
    R_VOL.store((v.clamp(0.0, 1.0) * 32768.0) as i32, Release);
}
/// (underruns, decode us total, blocks decoded, reads, read us total, max read us, ring bytes buffered,
/// blocks played, mixer us total, mixer blocks)
pub fn radio_stats() -> [u32; 10] {
    let fill = R_WR.load(Acquire).wrapping_sub(R_RD.load(Acquire)) as u32;
    [
        R_UNDERRUNS.load(Acquire),
        R_DEC_US.load(Acquire),
        R_DEC_BLOCKS.load(Acquire),
        R_READS.load(Acquire),
        R_READ_US.load(Acquire),
        R_READ_MAX_US.load(Acquire),
        if R_ACK.load(Acquire) == R_GEN.load(Acquire) { fill.min(RRING as u32) } else { 0 },
        R_PLAYED.load(Acquire),
        MIX_US.load(Acquire),
        MIX_BLOCKS.load(Acquire),
    ]
}

unsafe extern "C" fn radio_reader(_args: usize, _argp: *mut c_void) -> i32 {
    crate::watchdog::fpu_safe(); // s16 crash16: FPU traps off in this thread
    unsafe {
        let ring = R_RING.load(Acquire);
        let mut fd = SceUid(-1);
        let mut rgen = R_GEN.load(Acquire);
        let mut wr = 0usize;
        let mut left = 0u32; // blocks left in the segment
        R_ACK.store(rgen, Release);
        loop {
            let g = R_GEN.load(Acquire);
            if g != rgen {
                if fd.0 >= 0 {
                    sceIoClose(fd);
                }
                fd = SceUid(R_FD_NEW.swap(-1, AcqRel));
                let off = R_OFF_NEW.load(Acquire);
                left = R_BLK_NEW.load(Acquire);
                if fd.0 >= 0 {
                    sceIoLseek32(fd, off as i32, IoWhence::Set);
                } else {
                    left = 0;
                }
                rgen = g;
                R_SEGS.store(1, Release);
                R_START.store(wr, Release);
                R_ACK.store(rgen, Release);
            }
            if fd.0 >= 0 && left == 0 {
                let nb = R_NEXT_BLK.load(Acquire);
                if nb != 0 {
                    let off = R_NEXT_OFF.load(Acquire);
                    R_NEXT_BLK.store(0, Release);
                    sceIoLseek32(fd, off as i32, IoWhence::Set);
                    left = nb;
                    R_SEGS.fetch_add(1, AcqRel);
                }
            }
            if fd.0 >= 0 && left > 0 {
                let rd = R_RD.load(Acquire);
                let free = RRING - wr.wrapping_sub(rd).min(RRING);
                let at = wr % RRING;
                let n = RCHUNK.min(RRING - at).min(left as usize * RBLOCK);
                if free >= n {
                    let t = sceKernelGetSystemTimeLow();
                    let got = sceIoRead(fd, ring.add(at).cast(), n as u32);
                    let us = sceKernelGetSystemTimeLow().wrapping_sub(t);
                    R_READS.fetch_add(1, AcqRel);
                    R_READ_US.fetch_add(us, AcqRel);
                    R_READ_MAX_US.fetch_max(us, AcqRel);
                    if got >= RBLOCK as i32 && R_GEN.load(Acquire) == rgen {
                        let b = got as usize / RBLOCK;
                        wr += b * RBLOCK;
                        left -= (b as u32).min(left);
                        R_WR.store(wr, Release);
                    } else if got < RBLOCK as i32 {
                        left = 0;
                    }
                    sceKernelDelayThread(2000);
                    continue;
                }
            }
            sceKernelDelayThread(15_000);
        }
    }
}

fn adpcm_block(b: &[u8], out: &mut [i16; RBLOCK_SAMPLES]) {
    const STEP: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
    ];
    const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
    let mut pred = i16::from_le_bytes([b[0], b[1]]) as i32;
    let mut idx = (b[2] as i32).clamp(0, 88);
    let mut o = 0;
    for &byte in &b[4..RBLOCK] {
        let mut code = byte;
        for _ in 0..2 {
            let c = code & 15;
            code >>= 4;
            let step = STEP[idx as usize];
            let mut d = step >> 3;
            if c & 4 != 0 {
                d += step;
            }
            if c & 2 != 0 {
                d += step >> 1;
            }
            if c & 1 != 0 {
                d += step >> 2;
            }
            pred = if c & 8 != 0 { pred - d } else { pred + d };
            pred = pred.clamp(-32768, 32767);
            idx = (idx + INDEX[(c & 7) as usize]).clamp(0, 88);
            out[o] = pred as i16;
            o += 1;
        }
    }
}

/// Mixer-thread state of the radio + voices.
struct Mix14 {
    rgen: u32,
    rd: usize,
    dec: [i16; RBLOCK_SAMPLES],
    dec_pos: usize,
    primed: bool,
    vpos: [u32; VOICES],
    vgen: [u32; VOICES],
    vvol: [i32; VOICES],
}

impl Mix14 {
    fn new() -> Self {
        Self { rgen: u32::MAX, rd: 0, dec: [0; RBLOCK_SAMPLES], dec_pos: RBLOCK_SAMPLES, primed: false, vpos: [0; VOICES], vgen: [0; VOICES], vvol: [0; VOICES] }
    }

    /// Add the radio + voices to `src[1..=n]`.
    unsafe fn mix(&mut self, src: &mut [i32], n: usize) {
        unsafe {
            let t0 = sceKernelGetSystemTimeLow();
            // ---- radio ----
            let ack = R_ACK.load(Acquire);
            if ack != self.rgen {
                self.rgen = ack;
                self.rd = R_START.load(Acquire);
                R_RD.store(self.rd, Release);
                self.dec_pos = RBLOCK_SAMPLES;
                self.primed = false;
            }
            let ring = R_RING.load(Acquire);
            if !ring.is_null() && ack == R_GEN.load(Acquire) && R_PAUSE.load(Acquire) == 0 {
                let vol = R_VOL.load(Acquire);
                let mut i = 0;
                while i < n {
                    if self.dec_pos >= RBLOCK_SAMPLES {
                        if R_WR.load(Acquire).wrapping_sub(self.rd) >= RBLOCK {
                            let t = sceKernelGetSystemTimeLow();
                            let at = self.rd % RRING;
                            adpcm_block(core::slice::from_raw_parts(ring.add(at), RBLOCK), &mut self.dec);
                            self.rd += RBLOCK;
                            R_RD.store(self.rd, Release);
                            R_DEC_US.fetch_add(sceKernelGetSystemTimeLow().wrapping_sub(t), AcqRel);
                            R_DEC_BLOCKS.fetch_add(1, AcqRel);
                            R_PLAYED.fetch_add(1, AcqRel);
                            self.dec_pos = 0;
                            self.primed = true;
                        } else {
                            if self.primed {
                                R_UNDERRUNS.fetch_add(1, AcqRel);
                                self.primed = false;
                            }
                            break;
                        }
                    }
                    let m = (n - i).min(RBLOCK_SAMPLES - self.dec_pos);
                    for j in 0..m {
                        src[1 + i + j] += (self.dec[self.dec_pos + j] as i32 * vol) >> 15;
                    }
                    i += m;
                    self.dec_pos += m;
                }
            }
            // ---- voices ----
            for k in 0..VOICES {
                // read order vs voice_play (LEN=0, PTR, LOOP, GEN++, LEN): rgen, ptr, len, loop, rgen again
                let g = V_GEN[k].load(Acquire);
                let p = V_PTR[k].load(Acquire);
                let len = V_LEN[k].load(Acquire) as usize;
                let lp = V_LOOP[k].load(Acquire);
                if len < 2 || p.is_null() || V_GEN[k].load(Acquire) != g {
                    self.vvol[k] = 0;
                    continue;
                }
                if g != self.vgen[k] {
                    self.vgen[k] = g;
                    self.vpos[k] = 0;
                }
                if V_DONE[k].load(Acquire) != 0 {
                    continue;
                }
                let lp = if lp == NO_LOOP { NO_LOOP } else { lp.min(len as u32 - 2) };
                let step = V_STEP[k].load(Acquire);
                let target = V_VOL[k].load(Acquire);
                let mut v = self.vvol[k] << 8;
                let dv = ((target - self.vvol[k]) << 8) / n as i32;
                let mut pos = self.vpos[k];
                let last = ((len - 1) as u32) << 16;
                let mut ended = false;
                for j in 0..n {
                    while pos >= last {
                        if lp == NO_LOOP {
                            ended = true;
                            break;
                        }
                        pos -= last - (lp << 16);
                    }
                    if ended {
                        break;
                    }
                    let ix = (pos >> 16) as usize;
                    let a = *p.add(ix) as i32;
                    let b = *p.add(ix + 1) as i32;
                    let s = a + (((b - a) * ((pos & 0xffff) as i32 >> 1)) >> 15);
                    v += dv;
                    src[1 + j] += (s * (v >> 8)) >> 15;
                    pos = pos.wrapping_add(step);
                }
                self.vpos[k] = pos;
                self.vvol[k] = target;
                if ended {
                    V_DONE[k].store(1, Release);
                }
            }
            MIX_US.fetch_add(sceKernelGetSystemTimeLow().wrapping_sub(t0), AcqRel);
            MIX_BLOCKS.fetch_add(1, AcqRel);
        }
    }
}
