// SPDX-License-Identifier: Apache-2.0
//! s34 wall34: a small box per batch (city records: per batch and quadrant) at the end of every record of
//! stilwater.pak / props.pak (psp-pack pak.rs), tested against the view before the batch becomes a draw. Records are
//! 32..64 m wide, most of their batches a few triangles in one corner: a third of all draws put nothing on the screen.
//! Same picture, fewer draws / binds / vertices. Old paks (no boxes) and STILWATER_WALL34_NOBOX builds = every batch.

use crate::world::{Cell, LOD_SEGS, World};
use glam::{Vec3, Vec4};

const OFF: bool = option_env!("STILWATER_WALL34_NOBOX").is_some();
/// QA A/B: no boxes while set.
pub static QA_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Quadrants culled between two visible ones are drawn along up to this many indices (cheaper than a second draw).
pub const BRIDGE: u32 = 24;

pub struct Boxes {
    at: *const i8,
    /// boxes per batch (4 = quadrants, 1)
    per: usize,
    /// planes in box units; `pick` = the box corner farthest along the plane normal
    planes: [[f32; 4]; 5],
    pick: [[u8; 3]; 5],
    n: usize,
}

/// Boxes of a loaded record of layer `layer` (0 city, 1 props), None = nothing to test (no table, or wholly in view).
pub fn of(w: &World, cell: &Cell, layer: usize, planes: &[Vec4; 5]) -> Option<Boxes> {
    if OFF || QA_OFF.load(core::sync::atomic::Ordering::Relaxed) || cell.batch_count == 0 {
        return None;
    }
    let data = cell.data.as_ref()?;
    let last = w.batches(cell.first_batch + cell.batch_count - 1, 1).next()?;
    let off = (((cell.idx_off - cell.vert_off) + (last.first_index + last.index_count) * 2 + 3) & !3) as usize;
    let len = (cell.end - cell.vert_off) as usize;
    let bc = cell.batch_count as usize;
    let (old, per) = if layer == 0 { (48 + 16 * bc, 4) } else if cell.near > 0.0 { (LOD_SEGS * 4 * bc, 1) } else { (0, 1) };
    if len != off + ((old + 6 * per * bc + 3) & !3) || data.len() * 16 < len {
        return None;
    }
    // box unit = 1/127 of the record's half size
    let s = cell.half * (1.0 / 127.0);
    let mut b = Boxes { at: unsafe { data.as_ptr().cast::<i8>().add(off + old) }, per, planes: [[0.0; 4]; 5], pick: [[0; 3]; 5], n: 0 };
    for p in planes {
        let d = p.x * cell.center.x + p.y * cell.center.y + p.z * cell.center.z + p.w;
        let e = p.x.abs() * cell.half.x + p.y.abs() * cell.half.y + p.z.abs() * cell.half.z;
        if d > e {
            continue; // the whole record is inside this plane
        }
        let n = Vec3::new(p.x * s.x, p.y * s.y, p.z * s.z);
        b.planes[b.n] = [n.x, n.y, n.z, d];
        b.pick[b.n] = [if n.x > 0.0 { 3 } else { 0 }, if n.y > 0.0 { 4 } else { 1 }, if n.z > 0.0 { 5 } else { 2 }];
        b.n += 1;
    }
    (b.n > 0).then_some(b)
}

impl Boxes {
    /// Is box `q` of batch `k` in view?
    #[inline]
    pub fn vis(&self, k: usize, q: usize) -> bool {
        let b = unsafe { self.at.add((k * self.per + q) * 6) };
        for i in 0..self.n {
            let (p, c) = (&self.planes[i], &self.pick[i]);
            let v = |j: usize| unsafe { *b.add(c[j] as usize) as i32 as f32 };
            if p[0] * v(0) + p[1] * v(1) + p[2] * v(2) + p[3] < 0.0 {
                return false;
            }
        }
        true
    }

    /// Any part of batch `k` in view?
    pub fn any(&self, k: usize) -> bool {
        (0..self.per).any(|q| self.vis(k, q))
    }
}

/// QA builds: time marks of Renderer::draw (us from the list start): cells walked, near walls + church + interior,
/// sorted, city + props, player, peds, cars, end.
pub static T: [core::sync::atomic::AtomicU32; 8] = [const { core::sync::atomic::AtomicU32::new(0) }; 8];
#[inline]
pub fn mark(k: usize, t0: i64) {
    {
        // s35 look35: in every build (9 clock reads a frame): the real-PSP log needs the split of 'list'
        T[k].store((unsafe { psp::sys::sceKernelGetSystemTimeWide() } - t0) as u32, core::sync::atomic::Ordering::Relaxed);
    }
}
pub fn times() -> [u32; 8] {
    core::array::from_fn(|k| T[k].load(core::sync::atomic::Ordering::Relaxed))
}

/// Draw order of `keys` (key = layer | alpha | texture, items of one key keep their order) without sorting the items:
/// chained per key in a small hash table, only the distinct keys (~160 of ~500) are sorted.
pub struct Order {
    /// (key, first item, last item)
    table: [(u32, u16, u16); 1024],
    /// per item: the next one of its key
    next: alloc::vec::Vec<u16>,
    keys: alloc::vec::Vec<(u32, u16)>,
    pub list: alloc::vec::Vec<u16>,
}

impl Order {
    pub fn new() -> alloc::boxed::Box<Self> {
        alloc::boxed::Box::new(Self { table: [(u32::MAX, 0, 0); 1024], next: alloc::vec::Vec::with_capacity(1024), keys: alloc::vec::Vec::with_capacity(512), list: alloc::vec::Vec::with_capacity(1024) })
    }
    /// Fills `list`; false = too many keys / items (sort the items instead).
    pub fn build(&mut self, n: usize, key: impl Fn(usize) -> u32) -> bool {
        self.list.clear();
        if n >= 0xffff {
            return false;
        }
        self.table.fill((u32::MAX, 0, 0));
        self.next.clear();
        self.next.resize(n, 0xffff);
        self.keys.clear();
        let mut last = (u32::MAX, 0usize);
        for i in 0..n {
            let k = key(i);
            let mut h = if k == last.0 { last.1 } else { (k.wrapping_mul(0x9e37_79b1) >> 22) as usize };
            loop {
                let e = &mut self.table[h & 1023];
                if e.0 == k {
                    self.next[e.2 as usize] = i as u16;
                    e.2 = i as u16;
                    break;
                }
                if e.0 == u32::MAX {
                    if self.keys.len() >= 900 {
                        return false;
                    }
                    *e = (k, i as u16, i as u16);
                    self.keys.push((k, i as u16));
                    break;
                }
                h += 1;
            }
            last = (k, h);
        }
        self.keys.sort_unstable();
        for &(_, first) in &self.keys {
            let mut i = first;
            while i != 0xffff {
                self.list.push(i);
                i = self.next[i as usize];
            }
        }
        true
    }
}
