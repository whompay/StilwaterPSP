// SPDX-License-Identifier: Apache-2.0
//! s10 church10: the Saints' church in full retail detail (`church.pak`, written by
//! tools/psp-pack church.rs; SWP1 like props.pak, every texture level resident).
//!
//! Loaded (read in 64 KiB steps over a few frames, one allocation) when the player
//! is within LOAD_R of the church and the largest free block leaves MARGIN after it;
//! freed beyond FREE_R or when free RAM drops under LOW. While it is drawn, the
//! renderer skips the stilwater.pak / props.pak records psp-pack marked as church
//! (draw distance ending in .5 m: main.rs / props.rs, tools/psp-pack church.rs HIDE).

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use glam::{Mat4, Vec3, Vec4};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::world::{Batch, Mem, Texture, World, blocks};

/// Church rectangle (engine x0, z0, x1, z1), only for the load distance
/// (tools/psp-pack church.rs HIDE decides what is in church.pak).
pub const HIDE: [f32; 4] = [724.0, 53.0, 780.0, 104.5];
const LOAD_R: f32 = 80.0;
const FREE_R: f32 = 100.0;
/// Largest free block that must remain after the church is loaded (bytes).
const MARGIN: usize = 600 * 1024;
/// A loaded church is dropped again when free RAM / the largest free block fall under these.
const LOW: usize = 500 * 1024;
const LOW_BLOCK: usize = 360 * 1024;
const STEP: usize = 64 * 1024;
/// s12 ram12: church.pak is leased from the stream arena (world.rs lease): city / props cells
/// farther than this (+16 m) make room for it; the lease needs no heap margin.
const LEASE_M: f32 = 40.0;
/// s35 build35: LEASE_M, or less while [`hurry`] is on (the player already stands at the church).
static LEASE_NOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(LEASE_M as u32);
static LEASE_WAITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Frames until the next try after "not enough RAM".
static RETRY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

struct Rec {
    center: Vec3,
    half: Vec3,
    radius: f32,
    vert_off: u32,
    idx_off: u32,
    first_batch: u32,
    batch_count: u32,
    tris: u32,
    /// 1 building, 2 props (drawn once props.pak shows marked cells), 3 interior variant
    group: u32,
}

pub struct Church {
    fd: SceUid,
    size: usize,
    done: usize,
    /// s12 ram12: arena lease (moves between frames: base pointer taken afresh) or heap block
    data: Mem,
    textures: Vec<Texture>,
    recs: Vec<Rec>,
    batches: Vec<Batch>,
    items: Vec<(u16, u16, u16)>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub tris: u32,
    pub draws: u32,
    pub binds: u32,
}

struct Slot {
    church: UnsafeCell<Option<Church>>,
    /// 0 = not checked, 1 = stilwater.pak has church records, 2 = it has none (old pak: never load)
    split: UnsafeCell<u8>,
    /// No church.pak (or it is invalid): don't try again.
    absent: UnsafeCell<bool>,
    /// QA: false = draw the `_al` church (before / after shots).
    show: UnsafeCell<bool>,
    stats: UnsafeCell<Stats>,
    /// props.pak has marked church cells (new props.pak): church.pak draws its props part.
    props_marked: UnsafeCell<bool>,
}
// single-threaded game loop
unsafe impl Sync for Slot {}
static SLOT: Slot = Slot { church: UnsafeCell::new(None), split: UnsafeCell::new(0), absent: UnsafeCell::new(false), show: UnsafeCell::new(true), stats: UnsafeCell::new(Stats { tris: 0, draws: 0, binds: 0 }), props_marked: UnsafeCell::new(false) };

fn slot() -> &'static mut Option<Church> {
    unsafe { &mut *SLOT.church.get() }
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

fn log(s: &str) {
    crate::frontend::log(s);
}

fn centre() -> Vec3 {
    Vec3::new((HIDE[0] + HIDE[2]) * 0.5, 0.0, (HIDE[1] + HIDE[3]) * 0.5)
}

/// A church record of stilwater.pak / props.pak: draw distance ending in .5 m
/// (psp-pack church.rs mark(); city records use 56 / unlimited, props 50 / 90).
fn marked(far: f32) -> bool {
    far < 1.0e6 && far > 0.0 && ((far * 2.0) as i32) % 2 == 1
}

impl Church {
    /// Err(true) = no church.pak, Err(false) = not enough RAM now.
    fn open() -> Result<Self, bool> {
        let fd = [c"church.pak", c"ms0:/PSP/GAME/StilwaterPSP/church.pak"].iter().map(|p| unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) }).find(|fd| fd.0 >= 0).ok_or(true)?;
        let size = unsafe { sceIoLseek(fd, 0, IoWhence::End) } as usize;
        // s12 ram12: from the stream arena first (far cells make room within a few frames)
        if size >= 64 && crate::world::arena_on() {
            unsafe { sceIoLseek(fd, 0, IoWhence::Set) };
            if let Some(data) = crate::world::lease(size, LEASE_NOW.load(core::sync::atomic::Ordering::Relaxed) as f32) {
                return Ok(Self { fd, size, done: 0, data, textures: Vec::new(), recs: Vec::new(), batches: Vec::new(), items: Vec::new() });
            }
            unsafe { sceIoClose(fd) };
            let k = LEASE_WAITS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            if k % 60 == 0 {
                let a = crate::world::arena_stats();
                log(&alloc::format!("church: waiting for {} KiB of the stream arena ({}/{} KiB used, {} waits)", size / 1024, a.used / 1024, a.size / 1024, k + 1));
            }
            return Err(false);
        }
        let largest = unsafe { sceKernelMaxFreeMemSize() } as usize;
        if size < 64 || largest < size + MARGIN {
            unsafe { sceIoClose(fd) };
            if size >= 64 {
                log(&alloc::format!("church: not loaded, largest free block {} KiB < {} KiB + margin {} KiB", largest / 1024, size / 1024, MARGIN / 1024));
            }
            return Err(size < 64);
        }
        unsafe { sceIoLseek(fd, 0, IoWhence::Set) };
        Ok(Self { fd, size, done: 0, data: Mem::Heap(blocks(size).into_boxed_slice()), textures: Vec::new(), recs: Vec::new(), batches: Vec::new(), items: Vec::new() })
    }

    fn ready(&self) -> bool {
        self.done >= self.size && !self.recs.is_empty()
    }

    /// Read the next STEP bytes; parse the tables once all is in. false = failed.
    fn step(&mut self) -> bool {
        if self.done >= self.size {
            return true;
        }
        let n = STEP.min(self.size - self.done);
        let buf = unsafe { core::slice::from_raw_parts_mut((self.data.as_mut_ptr() as *mut u8).add(self.done), n) };
        let mut got = 0;
        while got < n {
            let r = unsafe { sceIoRead(self.fd, buf.as_mut_ptr().add(got).cast(), (n - got) as u32) };
            if r <= 0 {
                return false;
            }
            got += r as usize;
        }
        self.done += n;
        if self.done < self.size {
            return true;
        }
        unsafe { sceIoClose(self.fd) };
        self.fd = SceUid(-1);
        self.parse()
    }

    fn parse(&mut self) -> bool {
        let b = crate::world::bytes(&self.data);
        if &b[0..4] != b"SWP1" {
            return false;
        }
        let version = u32_at(b, 4);
        let (tn, to) = (u32_at(b, 8) as usize, u32_at(b, 12) as usize);
        let (cn, co) = (u32_at(b, 16) as usize, u32_at(b, 20) as usize);
        let (bn, bo) = (u32_at(b, 24) as usize, u32_at(b, 28) as usize);
        self.textures = (0..tn)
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
        self.batches = (0..bn)
            .map(|i| {
                let a = bo + i * 16;
                Batch { tex: u16_at(b, a), alpha: u16_at(b, a + 2) & 1 != 0, uv_scale: f32_at(b, a + 4), first_index: u32_at(b, a + 8), index_count: u32_at(b, a + 12) }
            })
            .collect();
        let stride = if version >= 2 { 64 } else { 48 };
        self.recs = (0..cn)
            .map(|i| {
                let a = co + i * stride;
                let center = Vec3::new(f32_at(b, a), f32_at(b, a + 4), f32_at(b, a + 8));
                let half = Vec3::new(f32_at(b, a + 12), f32_at(b, a + 16), f32_at(b, a + 20));
                Rec {
                    center,
                    half,
                    radius: half.length(),
                    vert_off: u32_at(b, a + 24),
                    idx_off: u32_at(b, a + 32),
                    first_batch: u32_at(b, a + 36),
                    batch_count: u32_at(b, a + 40),
                    tris: u32_at(b, a + 44),
                    group: if version >= 2 { u32_at(b, a + 56) } else { 1 },
                }
            })
            .collect();
        self.items = Vec::with_capacity(self.batches.len());
        unsafe { sceKernelDcacheWritebackAll() };
        !self.recs.is_empty()
    }
}

impl Drop for Church {
    fn drop(&mut self) {
        if self.fd.0 >= 0 {
            unsafe { sceIoClose(self.fd) };
        }
    }
}

/// Once per frame (game loop): load / free the church around `at` (the player).
pub fn update(at: Vec3, world: &World) {
    let split = unsafe { &mut *SLOT.split.get() };
    if *split == 0 {
        let n = world.cells.iter().filter(|c| marked(c.far)).count();
        *split = if n > 0 { 1 } else { 2 };
        log(&alloc::format!("church: stilwater.pak has {n} church records{}", if n == 0 { " (old pak: church.pak not used)" } else { "" }));
    }
    if *split != 1 || unsafe { *SLOT.absent.get() } {
        return;
    }
    let d = (Vec3::new(at.x, 0.0, at.z) - centre()).length();
    let s = slot();
    let free = unsafe { sceKernelTotalFreeMemSize() } as usize;
    let largest = unsafe { sceKernelMaxFreeMemSize() } as usize;
    match s {
        None if d < LOAD_R && RETRY.load(core::sync::atomic::Ordering::Relaxed) > 0 => {
            RETRY.fetch_sub(1, core::sync::atomic::Ordering::Relaxed);
        }
        None if d < LOAD_R => {
            match Church::open() {
                Ok(c) => {
                    log(&alloc::format!("church: loading {} KiB at {d:.0} m, free {} KiB (largest {} KiB)", c.size / 1024, free / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    *s = Some(c);
                }
                Err(true) => {
                    unsafe { *SLOT.absent.get() = true };
                    log("church: church.pak not found or invalid");
                }
                // not enough RAM now: try again in ~4 s (s12 ram12: arena lease: in a few frames)
                Err(false) => RETRY.store(if crate::world::arena_on() { 4 } else { 240 }, core::sync::atomic::Ordering::Relaxed),
            }
        }
        // s12 ram12: a leased church does not use the heap: only distance frees it
        Some(c) if d > FREE_R || (matches!(c.data, Mem::Heap(_)) && (free < LOW || largest < LOW_BLOCK)) => {
            log(&alloc::format!("church: freed at {d:.0} m (free {} KiB, largest {} KiB, {} KiB in use)", free / 1024, largest / 1024, c.size / 1024));
            *s = None;
            // short of RAM: wait a while before trying again
            if d <= FREE_R {
                RETRY.store(240, core::sync::atomic::Ordering::Relaxed);
            }
        }
        Some(c) if !c.ready() => {
            if !c.step() {
                log("church: read / parse failed, church.pak ignored");
                *s = None;
                unsafe { *SLOT.absent.get() = true };
            } else if c.ready() {
                log(&alloc::format!("church: ready ({} textures, {} records, {} batches), free {} KiB (largest {} KiB)", c.textures.len(), c.recs.len(), c.batches.len(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        _ => {}
    }
}

/// The church is drawn this frame (and the city records inside HIDE are not).
/// s35 look35 (the street round the church and the spawn = the USER's slowest place): church.pak (7.3k triangles) only near;
/// farther away the city's own `_al` church (the same building, broken spires and boards missing, ~1k triangles) as before
/// s10. Switches at 28 / 25 m from the church's rectangle. STILWATER_LOOK35_CHURCH_OLD build = always church.pak.
pub fn near(eye: Vec3) -> bool {
    use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static ON: AtomicBool = AtomicBool::new(true);
    if option_env!("STILWATER_LOOK35_CHURCH_OLD").is_some() {
        return true;
    }
    let (dx, dz) = ((HIDE[0] - eye.x).max(eye.x - HIDE[2]).max(0.0), (HIDE[1] - eye.z).max(eye.z - HIDE[3]).max(0.0));
    let lim = if ON.load(Relaxed) { 28.0f32 } else { 25.0 };
    let on = dx * dx + dz * dz < lim * lim;
    ON.store(on, Relaxed);
    on
}

/// s35 build35 (USER: "make sure the buildings don't look fucked up .. like the interior doesn't load correctly"): there is a
/// church.pak for this city, so the city's own furniture records of the church are only ever drawn by it (they stuck out of the
/// closed far church while church.pak was still being read).
pub fn expected() -> bool {
    unsafe { *SLOT.split.get() == 1 && !*SLOT.absent.get() }
}

/// s35 build35: the player is at (or in) the church and church.pak is not ready: the caller holds the picture (console.rs
/// `church_wait35`) instead of showing the closed far church round him.
pub fn missing(at: Vec3) -> bool {
    let (dx, dz) = ((HIDE[0] - at.x).max(at.x - HIDE[2]).max(0.0), (HIDE[1] - at.z).max(at.z - HIDE[3]).max(0.0));
    expected() && dx * dx + dz * dz < 30.0 * 30.0 && !slot().as_ref().is_some_and(|c| c.ready())
}

/// s35 build35: no pause between two tries, and `k` = 0.. asks for memory of ever nearer cells (they come back by themselves).
pub fn hurry(k: Option<u32>) {
    use core::sync::atomic::Ordering::Relaxed;
    LEASE_NOW.store(k.map_or(LEASE_M as u32, |k| [LEASE_M as u32, 24, 12, 4][(k as usize / 12).min(3)]), Relaxed);
    if k.is_some() {
        RETRY.store(0, Relaxed);
    }
}

pub fn active() -> bool {
    let show = unsafe { *SLOT.show.get() };
    show && slot().as_ref().is_some_and(|c| c.ready())
}

/// s34 light34: the loaded pak is relit (halved colours, GE 2x mode).
pub fn l34() -> bool {
    slot().as_ref().is_some_and(|c| c.ready() && matches!(u32_at(crate::world::bytes(&c.data), 56), crate::graphics::L34_FLAG | crate::skin35::PAK_FLAG /* s35 look35 */))
}

/// Renderer (church drawn): skip this record of layer 0 (stilwater.pak) / 1 (props.pak)?
pub fn hides(layer: usize, far: f32) -> bool {
    let m = marked(far);
    if m && layer == 1 {
        unsafe { *SLOT.props_marked.get() = true };
    }
    m
}

/// QA: draw the church (true) or the old `_al` church (false).
pub fn set_show(on: bool) {
    unsafe { *SLOT.show.get() = on };
    if !on {
        unsafe { *SLOT.stats.get() = Stats::default() };
    }
}

pub fn stats() -> Stats {
    unsafe { *SLOT.stats.get() }
}

/// Bind a church.pak texture: every level resident, 8-bit (256-entry CLUT) or 4-bit (16).
unsafe fn bind(t: &Texture, base: *const u8) {
    const LV: [MipmapLevel; 5] = [MipmapLevel::None, MipmapLevel::Level1, MipmapLevel::Level2, MipmapLevel::Level3, MipmapLevel::Level4];
    unsafe {
        let (fmt, blocks) = if t.bpp4 { (TexturePixelFormat::PsmT4, 2) } else { (TexturePixelFormat::PsmT8, 32) };
        sceGuTexMode(fmt, t.levels() as i32 - 1, 0, 1);
        sceGuClutLoad(blocks, base.add(t.clut as usize).cast());
        for l in 0..(t.levels() as usize).min(5) {
            let (lw, lh) = ((t.w() >> l) as i32, (t.h() >> l) as i32);
            sceGuTexImage(LV[l], lw, lh, lw, base.add(t.level_off[l] as usize).cast());
        }
    }
}

/// Draw the loaded church (call inside the renderer's open display list, textures on).
/// Leaves alpha test off; sets its own model matrices and texture scale.
pub unsafe fn draw(planes: &[Vec4; 5], eye: Vec3, far: f32) -> Stats {
    let mut st = Stats::default();
    let Some(c) = slot().as_mut().filter(|c| c.ready()) else {
        unsafe { *SLOT.stats.get() = st };
        return st;
    };
    let base: *const u8 = c.data.as_ptr().cast();
    let strips = u32_at(crate::world::bytes(&c.data), 56) == crate::skin35::PAK_FLAG; // s35 look35
    c.items.clear();
    for (ri, r) in c.recs.iter().enumerate() {
        if (r.center - eye).length() - r.radius > far || !planes.iter().all(|p| p.truncate().dot(r.center) + p.w > -r.radius) {
            continue;
        }
        // props part only with a props.pak that hides its own church cells (else doubled)
        if r.group == 2 && !unsafe { *SLOT.props_marked.get() } {
            continue;
        }
        // props and the interior variant: not from far away (props.pak draws props to 63 m)
        if r.group >= 2 && (r.center - eye).length() - r.radius > 60.0 {
            continue;
        }
        st.tris += r.tris;
        for bi in r.first_batch..r.first_batch + r.batch_count {
            c.items.push((c.batches[bi as usize].tex, ri as u16, bi as u16));
        }
    }
    c.items.sort_unstable();
    let (mut bound, mut cur, mut scale, mut alpha_on) = (u16::MAX, u16::MAX, -1.0f32, false);
    unsafe {
        sceGuDisable(GuState::AlphaTest);
        // s36 perf36: the loop below without repeated state (ge36.rs)
        if !crate::ge36::old() {
            let mut e = crate::ge36::Emit::new(eye, planes, false); // (both sides are drawn here)
            for &(tex, ri, bi) in &c.items {
                let b = &c.batches[bi as usize];
                let r = &c.recs[ri as usize];
                if tex != bound {
                    bound = tex;
                    st.binds += 1;
                    let t = &c.textures[tex as usize];
                    let n = t.levels().min(5);
                    e.texture(t.bpp4, n, base.add(t.clut as usize));
                    for l in 0..n as usize {
                        e.level(t.w() >> l, t.h() >> l, t.w() >> l, base.add(t.level_off[l] as usize));
                    }
                    e.texture_end();
                }
                if b.alpha != alpha_on {
                    alpha_on = b.alpha;
                    e.out();
                    if alpha_on { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
                    e.back();
                }
                if ri != cur {
                    cur = ri;
                    let model = Mat4::from_translation(r.center) * Mat4::from_scale(r.half / 32767.0 * 32768.0);
                    e.model(&crate::graphics::model_matrix(model), r.center, r.half);
                }
                if b.uv_scale != scale {
                    scale = b.uv_scale;
                    e.uv(scale);
                }
                st.draws += 1;
                e.draw(strips, base.add(r.idx_off as usize + b.first_index as usize * 2).cast(), b.index_count, base.add(r.vert_off as usize));
            }
            e.out();
            st.tris -= e.cut_tris;
        } else {
        for &(tex, ri, bi) in &c.items {
            let b = &c.batches[bi as usize];
            let r = &c.recs[ri as usize];
            if tex != bound {
                bound = tex;
                st.binds += 1;
                bind(&c.textures[tex as usize], base);
            }
            if b.alpha != alpha_on {
                alpha_on = b.alpha;
                if alpha_on { sceGuEnable(GuState::AlphaTest) } else { sceGuDisable(GuState::AlphaTest) }
            }
            if ri != cur {
                cur = ri;
                let model = Mat4::from_translation(r.center) * Mat4::from_scale(r.half / 32767.0 * 32768.0);
                sceGuSetMatrix(MatrixMode::Model, &crate::graphics::model_matrix(model)); // s29 cs29: relative to the render origin (ZERO in game)
            }
            if b.uv_scale != scale {
                scale = b.uv_scale;
                sceGuTexScale(scale, scale);
            }
            st.draws += 1;
            let verts = base.add(r.vert_off as usize);
            let idx = base.add(r.idx_off as usize + b.first_index as usize * 2);
            crate::skin35::world_draw(strips, idx.cast(), b.index_count, verts); // s35 look35
        }
        }
        sceGuDisable(GuState::AlphaTest);
        *SLOT.stats.get() = st;
    }
    st
}

/// QA cameras (eye, target): each is shot twice, `_al` church first, then church.pak.
const QA_CAMS: [([f32; 3], [f32; 3]); 3] = [
    // the front (west) door from the street, the whole church from the north-west, the nave inside the door
    ([712.0, 0.5, 74.0], [740.0, 3.0, 74.0]),
    ([706.0, 14.0, 118.0], [752.0, 4.0, 80.0]),
    ([742.0, -0.2, 74.8], [760.0, 0.8, 83.4]),
];
const QA_FIRST: u32 = 6;
const QA_EACH: u32 = 3;

/// QA route frames QA_FIRST.. : Some(camera) to use this frame (Some(None) = back to the
/// normal camera after the last shot); also switches the church on / off for the pair.
pub fn qa_cam(frame: u32) -> Option<Option<(Vec3, Vec3)>> {
    // s35 build35: only on request. This s10 pair showed the closed far church with the camera INSIDE it in frames 6..24 of every
    // test run (the 'church on LOAD' picture of coord35, and what anybody watching the emulator window saw).
    if frame < QA_FIRST || option_env!("STILWATER_QA_CHURCH10").is_none() {
        return None;
    }
    let k = (frame - QA_FIRST) / QA_EACH;
    if k as usize >= QA_CAMS.len() * 2 {
        return if k as usize == QA_CAMS.len() * 2 && (frame - QA_FIRST) % QA_EACH == 0 {
            set_show(true);
            Some(None)
        } else {
            None
        };
    }
    set_show(k % 2 == 1);
    let (e, t) = QA_CAMS[k as usize / 2];
    Some(Some((Vec3::from_array(e), Vec3::from_array(t))))
}

/// QA: the shot to save after drawing this frame.
pub fn qa_shot(frame: u32) -> Option<&'static core::ffi::CStr> {
    const P: [&core::ffi::CStr; 6] = [
        c"ms0:/PSP/stilwater-church-a0.bmp",
        c"ms0:/PSP/stilwater-church-a1.bmp",
        c"ms0:/PSP/stilwater-church-b0.bmp",
        c"ms0:/PSP/stilwater-church-b1.bmp",
        c"ms0:/PSP/stilwater-church-c0.bmp",
        c"ms0:/PSP/stilwater-church-c1.bmp",
    ];
    if frame < QA_FIRST || (frame - QA_FIRST) % QA_EACH != QA_EACH - 1 || option_env!("STILWATER_QA_CHURCH10").is_none() {
        return None;
    }
    P.get(((frame - QA_FIRST) / QA_EACH) as usize).copied()
}
