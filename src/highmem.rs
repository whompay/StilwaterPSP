//! s32 mem32: cutscene-only memory from the TOP of user RAM.
//!
//! Every Rust allocation is its own kernel block taken first-fit from the LOW end (vendor/psp alloc_impl.rs). s31 cs31
//! loaded 44 sharper texture levels as 44 separate blocks and grew the guard-band lists frame by frame; long-lived game
//! allocations made meanwhile landed between those pieces, so after the cutscene the free RAM was split: in game the
//! largest block fell 1138 -> 562 KiB (31505 vs 31504) with the same total free. Memory that lives only for one
//! cutscene now comes from here: one kernel block per buffer, taken from the HIGH end, freed on drop, so it never sits
//! between low allocations. Build env STILWATER_MEM32_OLD = the same blocks from the LOW end (old placement).

use core::ops::{Deref, DerefMut};
use psp::sys::*;

pub const OLD: bool = option_env!("STILWATER_MEM32_OLD").is_some();

/// One kernel block from the high end of the user partition, 16-byte aligned, zeroed.
pub struct HighBlock {
    id: SceUid,
    ptr: *mut u8,
    len: usize,
}

impl HighBlock {
    pub fn new(len: usize) -> Option<Self> {
        if len == 0 {
            return None;
        }
        let id = unsafe {
            sceKernelAllocPartitionMemory(SceSysMemPartitionId::SceKernelPrimaryUserPartition, &b"cs_high\0"[0], if OLD { SceSysMemBlockTypes::Low } else { SceSysMemBlockTypes::High }, (len + 16) as u32, core::ptr::null_mut())
        };
        if id.0 < 0 {
            return None;
        }
        let head = unsafe { sceKernelGetBlockHeadAddr(id) }.cast::<u8>();
        let ptr = unsafe { head.add(head.align_offset(16)) };
        unsafe { core::ptr::write_bytes(ptr, 0, len) };
        Some(Self { id, ptr, len })
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn as_ptr(&self) -> *const u8 {
        self.ptr
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for HighBlock {
    fn drop(&mut self) {
        crate::gfx35::fence(); // s35 look35
        unsafe { sceKernelFreePartitionMemory(self.id) };
    }
}

/// A Vec of fixed capacity in one HighBlock (no growth, no reallocation). `push` returns false when full.
pub struct HighVec<T: Copy> {
    mem: Option<HighBlock>,
    len: usize,
    cap: usize,
    _t: core::marker::PhantomData<T>,
}

impl<T: Copy> Default for HighVec<T> {
    fn default() -> Self {
        Self { mem: None, len: 0, cap: 0, _t: core::marker::PhantomData }
    }
}

impl<T: Copy> HighVec<T> {
    /// None = not enough RAM (the caller goes without).
    pub fn with_capacity(cap: usize) -> Option<Self> {
        debug_assert!(core::mem::align_of::<T>() <= 16);
        let mem = HighBlock::new(cap * core::mem::size_of::<T>())?;
        Some(Self { mem: Some(mem), len: 0, cap, _t: core::marker::PhantomData })
    }
    pub fn capacity(&self) -> usize {
        self.cap
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
    pub fn push(&mut self, v: T) -> bool {
        if self.len >= self.cap {
            return false;
        }
        let p = self.mem.as_ref().unwrap().ptr.cast::<T>();
        unsafe { p.add(self.len).write(v) };
        self.len += 1;
        true
    }
}

impl<T: Copy> Deref for HighVec<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match &self.mem {
            Some(m) => unsafe { core::slice::from_raw_parts(m.ptr.cast::<T>(), self.len) },
            None => &[],
        }
    }
}

impl<T: Copy> DerefMut for HighVec<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match &self.mem {
            Some(m) => unsafe { core::slice::from_raw_parts_mut(m.ptr.cast::<T>(), self.len) },
            None => &mut [],
        }
    }
}
