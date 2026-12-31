// SPDX-License-Identifier: Apache-2.0
//! s35 look35 (real-PSP hitches): every log line opened, appended to and closed ms0:/PSP/stilwater-log.txt on the main
//! thread. The USER's log shows what that costs: the frames with the periodic lines (every 900, in a car every 150) took
//! 100-150 ms, some 300-500 ms, all of it in the 'end' slot. In the game loop the lines now go to a small ring that a
//! helper thread writes (one open / close for all of them, 10 x a second). Boot, menus and STILWATER_LOOK35_LOG_OLD
//! builds write at once as before; a panic, OUT OF MEMORY, or watchdog line writes the ring first.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering::*};
use psp::sys::*;

const SIZE: usize = 8192;
struct Ring(UnsafeCell<[u8; SIZE]>);
unsafe impl Sync for Ring {}
static RING: Ring = Ring(UnsafeCell::new([0; SIZE]));
/// bytes written / read since boot
static HEAD: AtomicU32 = AtomicU32::new(0);
static TAIL: AtomicU32 = AtomicU32::new(0);
static BUSY: AtomicU32 = AtomicU32::new(0);
static ON: AtomicU32 = AtomicU32::new(0);
static LOST: AtomicU32 = AtomicU32::new(0);

/// Start the writer (first game-loop frame).
pub fn start() {
    if option_env!("STILWATER_LOOK35_LOG_OLD").is_some() || ON.load(Relaxed) != 0 {
        return;
    }
    unsafe {
        let id = sceKernelCreateThread(c"sw_log".as_ptr().cast(), writer, 0x19, 0x2000, ThreadAttributes::USER, core::ptr::null_mut());
        if id.0 >= 0 && sceKernelStartThread(id, 0, core::ptr::null_mut()) >= 0 {
            psp::alloc_impl::set_log_flush(flush);
            ON.store(1, Release);
        }
    }
}

/// Take the line (main thread); false = the caller writes it itself.
pub fn push(text: &str) -> bool {
    if ON.load(Acquire) == 0 {
        return false;
    }
    let b = text.as_bytes();
    let (h, t) = (HEAD.load(Relaxed), TAIL.load(Acquire));
    if b.len() + 1 > SIZE - h.wrapping_sub(t) as usize {
        flush();
        if b.len() + 1 > SIZE - HEAD.load(Relaxed).wrapping_sub(TAIL.load(Acquire)) as usize {
            LOST.fetch_add(1, Relaxed);
            return true;
        }
    }
    let p = RING.0.get().cast::<u8>();
    for (k, &c) in b.iter().chain(core::iter::once(&b'\n')).enumerate() {
        unsafe { p.add((h as usize + k) % SIZE).write_volatile(c) };
    }
    HEAD.store(h.wrapping_add(b.len() as u32 + 1), Release);
    true
}

/// Write what is in the ring (any thread; skipped while another one does it).
pub fn flush() {
    if HEAD.load(Acquire) == TAIL.load(Relaxed) || BUSY.swap(1, Acquire) != 0 {
        return;
    }
    unsafe {
        let fd = sceIoOpen(c"ms0:/PSP/stilwater-log.txt".as_ptr().cast(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::APPEND, 0o666);
        if fd.0 >= 0 {
            loop {
                let (h, t) = (HEAD.load(Acquire), TAIL.load(Relaxed));
                let n = h.wrapping_sub(t) as usize;
                if n == 0 {
                    break;
                }
                let at = t as usize % SIZE;
                let run = n.min(SIZE - at);
                sceIoWrite(fd, RING.0.get().cast::<u8>().add(at).cast(), run);
                TAIL.store(t.wrapping_add(run as u32), Release);
            }
            sceIoClose(fd);
        }
    }
    BUSY.store(0, Release);
}

unsafe extern "C" fn writer(_n: usize, _p: *mut core::ffi::c_void) -> i32 {
    crate::watchdog::fpu_safe();
    loop {
        unsafe { sceKernelDelayThread(100_000) };
        flush();
    }
}
