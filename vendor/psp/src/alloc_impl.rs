use crate::sys::{self, SceSysMemBlockTypes, SceSysMemPartitionId, SceUid};
use alloc::alloc::{GlobalAlloc, Layout};
use core::{mem, ptr};

// stilwater-psp (s9, coord9): VENDORED psp 0.3.14 with a pooled allocator.
// The stock allocator made EVERY allocation a kernel partition block (a kernel UID, rounded
// up to 256 bytes), so the game's many small Strings / Vecs cost ~300 bytes each and the
// partition fragmented; and an allocation failure spun forever (= the in-mission freeze).
// Now: allocations up to 2 KiB come from per-size-class free lists carved out of small
// kernel blocks (never given back, reused); bigger ones are kernel blocks as before.
// Out of memory and panics are written to ms0:/PSP/stilwater-log.txt, then the game
// exits to the XMB instead of freezing.

/// An allocator that hooks directly into the PSP OS memory allocator.
struct SystemAlloc;

const CLASSES: usize = 8; // 16 .. 2048 bytes
static mut FREE: [*mut u8; CLASSES] = [ptr::null_mut(); CLASSES];
/// Pool statistics for the game's log: bytes held by the pools, kernel blocks of them.
pub static mut POOL_BYTES: usize = 0;
pub static mut POOL_CHUNKS: usize = 0;
/// s15 freeze15: kernel memory blocks alive now / at most (every non-pooled allocation is one
/// kernel block = one kernel UID: the firmware has a limited kernel heap for them, PPSSPP has none),
/// allocations done, and the kernel error of the last failed allocation.
pub static LIVE_BLOCKS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
pub static PEAK_BLOCKS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
pub static ALLOCS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
pub static LAST_ERR: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);

// s24 oom24: self-identifying OUT OF MEMORY + big-allocation log. The game sets TAG (watchdog stage | detail << 8)
// and FRAME (game-loop frames); every allocation >= BIG_MIN bytes after the game loop started is logged once
// (at most BIG_MAX lines) with the stage and the return addresses found on the stack (MIPS: words in user RAM
// whose instruction 8 bytes earlier is a jal / jalr / bal). The OOM line carries the same. Map the addresses
// with the ELF: offset = addr - ANCHOR + (address of alloc_impl::scan_stack in `nm`).
pub static TAG: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static FRAME: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static BIG_LOGS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const BIG_MIN: usize = 192 * 1024;
const BIG_MAX: u32 = 60;
static BIG_SIZES: [core::sync::atomic::AtomicUsize; 24] = [const { core::sync::atomic::AtomicUsize::new(0) }; 24];
static BIG_SEEN: [core::sync::atomic::AtomicU32; 24] = [const { core::sync::atomic::AtomicU32::new(0) }; 24];

#[inline(never)]
pub fn scan_stack(b: &mut LogBuf, max_hits: usize) {
    use core::fmt::Write;
    let sp: usize;
    unsafe { core::arch::asm!("move {0}, $sp", out(reg) sp) };
    let _ = write!(b, " anchor {:#x} sp {:#x} ra:", scan_stack as usize, sp);
    let mut hits = 0;
    let mut a = sp & !3;
    let end = (sp + 4096).min(0x0A00_0000);
    while a < end && hits < max_hits {
        let w = unsafe { *(a as *const usize) };
        if w & 3 == 0 && w >= 0x0880_0008 && w < 0x0A00_0000 {
            let ins = unsafe { *((w - 8) as *const u32) };
            let op = ins >> 26;
            if op == 3 || (op == 0 && ins & 0x3f == 9) || (op == 1 && (ins >> 16) & 0x1f == 0x11) {
                let _ = write!(b, " {:x}", w);
                hits += 1;
            }
        }
        a += 4;
    }
}

#[inline(never)]
fn log_big(size: usize, align: usize) {
    use core::fmt::Write;
    use core::sync::atomic::Ordering::Relaxed;
    if FRAME.load(Relaxed) == 0 {
        return;
    }
    // at most 3 lines per distinct size (QA screenshots repeat 272 KiB every few frames)
    let mut k = 0;
    while k < BIG_SIZES.len() {
        let v = BIG_SIZES[k].load(Relaxed);
        if v == 0 {
            BIG_SIZES[k].store(size, Relaxed);
            break;
        }
        if v == size {
            break;
        }
        k += 1;
    }
    if k < BIG_SIZES.len() && BIG_SEEN[k].fetch_add(1, Relaxed) >= 3 {
        return;
    }
    if BIG_LOGS.fetch_add(1, Relaxed) >= BIG_MAX {
        return;
    }
    let mut b = LogBuf { buf: [0; 600], len: 0 };
    let t = TAG.load(Relaxed);
    let _ = unsafe {
        write!(b, "BIGALLOC {} bytes (align {}) stage {} d {} frame {} free {} KiB largest {} KiB", size, align, t & 0xff, t >> 8, FRAME.load(Relaxed),
            sys::sceKernelTotalFreeMemSize() / 1024, sys::sceKernelMaxFreeMemSize() / 1024)
    };
    scan_stack(&mut b, 24);
    blackbox(&b.buf[..b.len]);
}

/// s35 look35: called before a 16-byte aligned block (the game's `Block`s = everything the GE reads from the heap) is
/// given back to the kernel.
static mut FREE_HOOK: Option<fn()> = None;
pub unsafe fn set_free_hook(f: fn()) {
    FREE_HOOK = Some(f);
}

/// s10: the pool is OFF by default. USER A/B on a real PSP-1000: the pooled build (A) shows
/// black for ~5 s after the boot video and POWERS THE PSP OFF; the stock per-block allocator
/// (B) boots. Cause not found (fine in PPSSPP). env STILWATER_POOL=1 at build time = pool on.
/// Logging / exit on OOM and panic are kept either way.
pub const POOL: bool = option_env!("STILWATER_POOL").is_some();

fn class_of(layout: &Layout) -> Option<usize> {
    if !POOL {
        return None;
    }
    let n = layout.size().max(layout.align()).max(16);
    if n > 2048 {
        return None;
    }
    Some((usize::BITS - (n - 1).leading_zeros()) as usize - 4)
}

unsafe fn kernel_block(size: usize) -> *mut u8 {
    let id = sys::sceKernelAllocPartitionMemory(
        SceSysMemPartitionId::SceKernelPrimaryUserPartition,
        &b"block\0"[0],
        SceSysMemBlockTypes::Low,
        size as u32,
        ptr::null_mut(),
    );
    if id.0 < 0 {
        return ptr::null_mut();
    }
    sys::sceKernelGetBlockHeadAddr(id).cast()
}

// s10 (real PSP black screen): interrupts are only suspended around the free-list
// pointer updates, never across a kernel call. s9 called sceKernelAllocPartitionMemory
// with interrupts suspended; PPSSPP allows that, real firmware can hang on it.
unsafe fn pool_alloc(c: usize) -> *mut u8 {
    let size = 16usize << c;
    let flags = sys::sceKernelCpuSuspendIntr();
    let head = FREE[c];
    if !head.is_null() {
        FREE[c] = *head.cast::<*mut u8>();
    }
    sys::sceKernelCpuResumeIntr(flags);
    if !head.is_null() {
        return head;
    }
    // new chunk: 8 blocks of the class, at least 4 KiB; kept forever (block UID unused)
    let chunk = (size * 8).max(4096);
    let base = kernel_block(chunk + size);
    if base.is_null() {
        return ptr::null_mut();
    }
    let first = base.add(base.align_offset(size));
    let count = chunk / size;
    let flags = sys::sceKernelCpuSuspendIntr();
    POOL_BYTES += chunk + size;
    POOL_CHUNKS += 1;
    for k in (1..count).rev() {
        let b = first.add(k * size);
        *b.cast::<*mut u8>() = FREE[c];
        FREE[c] = b;
    }
    sys::sceKernelCpuResumeIntr(flags);
    first
}

unsafe impl GlobalAlloc for SystemAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if let Some(c) = class_of(&layout) {
            return pool_alloc(c);
        }
        let size = layout.size()
            // We need to store the memory block ID.
            + mem::size_of::<SceUid>()

            // We also store padding bytes, in case the block returned from the
            // system is not aligned. The count of padding bytes is also stored
            // here, in the last byte.
            + layout.align();

        let id = sys::sceKernelAllocPartitionMemory(
            SceSysMemPartitionId::SceKernelPrimaryUserPartition,
            &b"block\0"[0],
            SceSysMemBlockTypes::Low,
            size as u32,
            ptr::null_mut(),
        );

        if layout.size() >= BIG_MIN {
            log_big(layout.size(), layout.align()); // s24 oom24 (logged before the result: the OOM line follows if it failed)
        }
        if id.0 < 0 {
            LAST_ERR.store(id.0, core::sync::atomic::Ordering::Relaxed); // s15 freeze15
            return ptr::null_mut();
        }
        {
            // s15 freeze15
            use core::sync::atomic::Ordering::Relaxed;
            let n = LIVE_BLOCKS.fetch_add(1, Relaxed) + 1;
            PEAK_BLOCKS.fetch_max(n, Relaxed);
            ALLOCS.fetch_add(1, Relaxed);
        }

        let mut ptr: *mut u8 = sys::sceKernelGetBlockHeadAddr(id).cast();
        *ptr.cast() = id;

        ptr = ptr.add(mem::size_of::<SceUid>());

        // We must add at least one, to store this value.
        let align_padding = 1 + ptr.add(1).align_offset(layout.align());
        *ptr.add(align_padding - 1) = align_padding as u8;
        ptr.add(align_padding)
    }

    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if layout.align() >= 16 {
            if let Some(f) = FREE_HOOK {
                f(); // s35 look35
            }
        }
        if let Some(c) = class_of(&layout) {
            let flags = sys::sceKernelCpuSuspendIntr();
            *ptr.cast::<*mut u8>() = FREE[c];
            FREE[c] = ptr;
            sys::sceKernelCpuResumeIntr(flags);
            return;
        }
        let align_padding = *ptr.sub(1);

        let id = *ptr.sub(align_padding as usize).cast::<SceUid>().offset(-1);

        sys::sceKernelFreePartitionMemory(id);
        LIVE_BLOCKS.fetch_sub(1, core::sync::atomic::Ordering::Relaxed); // s15 freeze15
    }
}

#[global_allocator]
static ALLOC: SystemAlloc = SystemAlloc;

/// Fixed-buffer text for the black box log (no allocation: used when memory is gone).
pub struct LogBuf {
    pub buf: [u8; 600], // s24 oom24: fits OOM line + 24 addresses (~230 + 24 * 9 bytes)
    pub len: usize,
}

impl core::fmt::Write for LogBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let b = s.as_bytes();
        let n = b.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&b[..n]);
        self.len += n;
        Ok(())
    }
}

/// s15 freeze15: a log file kept open from boot (ms0:/PSP/stilwater-log2.txt). If the kernel can
/// no longer open a file (out of kernel memory / UIDs), the black box line still gets written here
/// and the file is closed at once so the line is on the Memory Stick.
static RESERVE_FD: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(-1);

/// s15 freeze15: open the reserve log file (call once at boot).
pub fn blackbox_reserve() {
    unsafe {
        let fd = sys::sceIoOpen(
            b"ms0:/PSP/stilwater-log2.txt\0".as_ptr(),
            sys::IoOpenFlags::WR_ONLY | sys::IoOpenFlags::CREAT | sys::IoOpenFlags::TRUNC,
            0o666,
        );
        RESERVE_FD.store(fd.0, core::sync::atomic::Ordering::Relaxed);
    }
}

/// s35 look35: writes the game's queued log lines (log35.rs) before a black box line.
static mut LOG_FLUSH: Option<fn()> = None;
pub unsafe fn set_log_flush(f: fn()) {
    LOG_FLUSH = Some(f);
}

/// Append one line to ms0:/PSP/stilwater-log.txt (no allocation).
pub fn blackbox(line: &[u8]) {
    unsafe {
        if let Some(f) = LOG_FLUSH {
            f();
        }
    }
    unsafe {
        let fd = sys::sceIoOpen(
            b"ms0:/PSP/stilwater-log.txt\0".as_ptr(),
            sys::IoOpenFlags::WR_ONLY | sys::IoOpenFlags::CREAT | sys::IoOpenFlags::APPEND,
            0o666,
        );
        if fd.0 >= 0 {
            sys::sceIoWrite(fd, line.as_ptr().cast(), line.len());
            sys::sceIoWrite(fd, b"\n".as_ptr().cast(), 1);
            sys::sceIoClose(fd);
        } else {
            // s15 freeze15: the kernel refused the open: use the file kept open since boot (once)
            let r = RESERVE_FD.swap(-1, core::sync::atomic::Ordering::Relaxed);
            if r >= 0 {
                let r = sys::SceUid(r);
                let msg = b"(stilwater-log.txt could not be opened: kernel out of memory/UIDs?) ";
                sys::sceIoWrite(r, msg.as_ptr().cast(), msg.len());
                sys::sceIoWrite(r, line.as_ptr().cast(), line.len());
                sys::sceIoWrite(r, b"\n".as_ptr().cast(), 1);
                sys::sceIoClose(r);
            }
        }
    }
}

#[cfg(not(feature = "std"))]
#[alloc_error_handler]
fn aeh(layout: Layout) -> ! {
    use core::fmt::Write;
    let mut b = LogBuf { buf: [0; 600], len: 0 };
    unsafe {
        let _ = write!(
            b,
            "OUT OF MEMORY: allocating {} bytes (align {}), free {} KiB, largest block {} KiB, pools {} KiB in {} chunks, kernel blocks {} (peak {}), kernel error {:#x} -> exit",
            layout.size(),
            layout.align(),
            sys::sceKernelTotalFreeMemSize() / 1024,
            sys::sceKernelMaxFreeMemSize() / 1024,
            POOL_BYTES / 1024,
            POOL_CHUNKS,
            LIVE_BLOCKS.load(core::sync::atomic::Ordering::Relaxed),
            PEAK_BLOCKS.load(core::sync::atomic::Ordering::Relaxed),
            LAST_ERR.load(core::sync::atomic::Ordering::Relaxed) as u32
        );
        // s24 oom24: who asked (stage / frame / return addresses)
        let t = TAG.load(core::sync::atomic::Ordering::Relaxed);
        let _ = write!(b, " | stage {} d {} frame {}", t & 0xff, t >> 8, FRAME.load(core::sync::atomic::Ordering::Relaxed));
        scan_stack(&mut b, 24);
    }
    blackbox(&b.buf[..b.len]);
    unsafe {
        sys::sceKernelExitGame();
    }
    loop {
        core::hint::spin_loop()
    }
}

// s16 act16: word-at-a-time memset / memcpy / memmove (were byte loops: every Vec clone, big struct
// move, vertex copy and stream-arena compaction ran one byte per iteration). Words are used only
// while BOTH pointers are 4-byte aligned (an unaligned lw/sw traps on a real PSP); volatile
// accesses so LLVM cannot turn these loops back into calls to themselves.
use core::ptr::{read_volatile as rv, write_volatile as wv};

#[inline(always)]
unsafe fn copy_fwd(dst: *mut u8, src: *const u8, n: usize) {
    let mut i = 0usize;
    if (dst as usize & 3) == (src as usize & 3) {
        while i < n && (dst as usize + i) & 3 != 0 {
            wv(dst.add(i), rv(src.add(i)));
            i += 1;
        }
        while i + 16 <= n {
            let a = rv(src.add(i) as *const u32);
            let b = rv(src.add(i + 4) as *const u32);
            let c = rv(src.add(i + 8) as *const u32);
            let d = rv(src.add(i + 12) as *const u32);
            wv(dst.add(i) as *mut u32, a);
            wv(dst.add(i + 4) as *mut u32, b);
            wv(dst.add(i + 8) as *mut u32, c);
            wv(dst.add(i + 12) as *mut u32, d);
            i += 16;
        }
        while i + 4 <= n {
            wv(dst.add(i) as *mut u32, rv(src.add(i) as *const u32));
            i += 4;
        }
    }
    while i < n {
        wv(dst.add(i), rv(src.add(i)));
        i += 1;
    }
}

#[inline(always)]
unsafe fn copy_bwd(dst: *mut u8, src: *const u8, n: usize) {
    // from the end down (dst > src, overlapping)
    let mut i = n;
    if (dst as usize & 3) == (src as usize & 3) {
        while i > 0 && (dst as usize + i) & 3 != 0 {
            i -= 1;
            wv(dst.add(i), rv(src.add(i)));
        }
        while i >= 16 {
            let d = rv(src.add(i - 4) as *const u32);
            let c = rv(src.add(i - 8) as *const u32);
            let b = rv(src.add(i - 12) as *const u32);
            let a = rv(src.add(i - 16) as *const u32);
            wv(dst.add(i - 4) as *mut u32, d);
            wv(dst.add(i - 8) as *mut u32, c);
            wv(dst.add(i - 12) as *mut u32, b);
            wv(dst.add(i - 16) as *mut u32, a);
            i -= 16;
        }
        while i >= 4 {
            i -= 4;
            wv(dst.add(i) as *mut u32, rv(src.add(i) as *const u32));
        }
    }
    while i > 0 {
        i -= 1;
        wv(dst.add(i), rv(src.add(i)));
    }
}

#[no_mangle]
#[cfg(not(feature = "stub-only"))]
unsafe extern "C" fn memset(ptr: *mut u8, value: u32, num: usize) -> *mut u8 {
    let b = value as u8;
    let w = u32::from_ne_bytes([b, b, b, b]);
    let mut i = 0usize;
    while i < num && (ptr as usize + i) & 3 != 0 {
        wv(ptr.add(i), b);
        i += 1;
    }
    while i + 16 <= num {
        wv(ptr.add(i) as *mut u32, w);
        wv(ptr.add(i + 4) as *mut u32, w);
        wv(ptr.add(i + 8) as *mut u32, w);
        wv(ptr.add(i + 12) as *mut u32, w);
        i += 16;
    }
    while i + 4 <= num {
        wv(ptr.add(i) as *mut u32, w);
        i += 4;
    }
    while i < num {
        wv(ptr.add(i), b);
        i += 1;
    }
    ptr
}

#[no_mangle]
#[cfg(not(feature = "stub-only"))]
unsafe extern "C" fn memcpy(dst: *mut u8, src: *const u8, num: isize) -> *mut u8 {
    if num > 0 {
        copy_fwd(dst, src, num as usize);
    }
    dst
}

#[no_mangle]
#[cfg(not(feature = "stub-only"))]
unsafe extern "C" fn memcmp(ptr1: *mut u8, ptr2: *mut u8, num: usize) -> i32 {
    let mut i = 0;

    while i < num {
        let val1 = *((ptr1 as usize + i) as *mut u8);
        let val2 = *((ptr2 as usize + i) as *mut u8);
        let diff = val1 as i32 - val2 as i32;

        if diff != 0 {
            return diff;
        }

        i += 1;
    }

    0
}

#[no_mangle]
#[cfg(not(feature = "stub-only"))]
unsafe extern "C" fn memmove(dst: *mut u8, src: *mut u8, num: isize) -> *mut u8 {
    // s16 act16: word copies (see copy_fwd); forward when dst <= src or no overlap, else backward
    if num > 0 {
        let n = num as usize;
        if (dst as usize) <= (src as usize) || (dst as usize) >= (src as usize) + n {
            copy_fwd(dst, src, n);
        } else {
            copy_bwd(dst, src, n);
        }
    }
    dst
}

#[no_mangle]
#[cfg(not(feature = "stub-only"))]
unsafe extern "C" fn strlen(s: *mut u8) -> usize {
    let mut len = 0;

    while *s.add(len) != 0 {
        len += 1;
    }

    len
}
