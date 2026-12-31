// SPDX-License-Identifier: Apache-2.0
//! s17 cloth17: player clothing (retail customization items) for the PSP clothing stores.
//!
//! Data: `cloth.pak` (psp-pack cloth.rs): a text catalog (store entries = item + colour, slot,
//! price, Obscured_VIDs) + one GE blob per entry (skinned on the pc rig, region id per draw) +
//! the pc_body regions creator.pak does not have. While the player wears the retail default
//! outfit nothing is loaded (creator.pak draws it). Once the outfit differs, creator.pak's default
//! outfit parts are hidden and the body regions + every worn item come from cloth.pak; regions a
//! worn item obscures (retail player_cust Obscured_VIDs) are not drawn on the other pieces.
//! Hair parts are hidden when a worn hat obscures one of their regions.
//! Pieces hang off the Player (`Player::cloth`) and are drawn by graphics::draw_skinned with the
//! player's palette, so they show in game, in the store preview and in real-time cutscenes.
//! Morph deltas (body sliders) are streamed from the file at load and applied once with the
//! creator look's weights (not kept). The worn list persists in ms0:/PSP/stilwater-cloth.txt.
//! RAM: only worn pieces (+ the previewed one); every load checks the largest free block and
//! falls back to the default outfit (logged) when short.

use alloc::{format, string::String, vec::Vec};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::player::Player;
use crate::world::{Block, Texture, blocks, bytes};

pub const NSLOT: usize = 12;
/// Free RAM kept for the rest of the game when loading a piece (bytes, largest block).
const MARGIN: usize = 300 * 1024;
const SAVE: &core::ffi::CStr = c"ms0:/PSP/stilwater-cloth.txt";
const BODY: u16 = u16::MAX - 1;

fn log(s: &str) {
    crate::frontend::log(s);
}
fn ram() -> (usize, usize) {
    unsafe { (sceKernelTotalFreeMemSize() as usize / 1024, sceKernelMaxFreeMemSize() as usize / 1024) }
}
fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

pub struct Entry {
    pub slot: u8,
    pub price: i32,
    off: u32,
    res: u32,
    len: u32,
    pub default: bool,
    obscure: Vec<u16>,
    /// region ids of its draws (0 = always drawn); empty = unknown (older pak)
    regions: Vec<u16>,
    pub item: String,
    pub variant: String,
}

struct PDraw {
    vert_first: u32,
    idx_first: u32,
    idx_count: u32,
    tex: u16,
    alpha: bool,
    bones: [u8; 8],
    region: u16,
    hidden: bool,
    strips: crate::skin35::Strips, // s35 look35
    weights: u8,
}

struct Piece {
    entry: u16,
    data: Vec<Block>,
    verts_off: usize,
    idx_off: usize,
    draws: Vec<PDraw>,
    textures: Vec<Texture>,
}

impl Piece {
    fn ptr(&self, off: u32) -> *const u8 {
        unsafe { self.data.as_ptr().cast::<u8>().add(off as usize) }
    }
}

pub struct Wardrobe {
    pub entries: Vec<Entry>,
    pub labels: Vec<String>,
    body: (u32, u32, u32),
    /// body regions in the body blob (not drawn by creator.pak)
    body_regions: Vec<u16>,
    /// body regions creator.pak's body draws
    kept: Vec<u16>,
    /// creator.pak default-outfit draw ranges + head parts with their regions
    outfit: Vec<(usize, usize)>,
    heads: Vec<(usize, usize, Vec<u16>)>,
    /// the look's hidden[] (creator), restored / extended by apply
    base_hidden: Vec<bool>,
    pub worn: [Option<u16>; NSLOT],
    preview: Option<u16>,
    pieces: Vec<Piece>,
    pub custom: bool,
    pub loads: u32,
}

fn open_pak() -> SceUid {
    for p in [c"cloth.pak", c"ms0:/PSP/GAME/StilwaterPSP/cloth.pak"] {
        let fd = unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) };
        if fd.0 >= 0 {
            return fd;
        }
    }
    SceUid(-1)
}

fn read_at(fd: SceUid, off: u32, out: &mut [u8]) -> bool {
    unsafe {
        if sceIoLseek32(fd, off as i32, IoWhence::Set) != off as i32 {
            return false;
        }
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

/// Attach the wardrobe to the in-game player (after the creator). None = no cloth.pak / not a creator body.
pub fn attach(p: &mut Player) {
    if p.crtr == 0 {
        log("cloth17: player is not creator.pak: no clothing");
        return;
    }
    let fd = open_pak();
    if fd.0 < 0 {
        log("cloth17: cloth.pak not found: no clothing");
        return;
    }
    let mut head = [0u8; 8];
    let ok = read_at(fd, 0, &mut head) && &head[0..4] == b"SWK0";
    let tl = u32_at(&head, 4) as usize;
    let mut text = alloc::vec![0u8; if ok { tl } else { 0 }];
    let ok = ok && read_at(fd, 8, &mut text);
    unsafe { sceIoClose(fd) };
    if !ok {
        log("cloth17: cloth.pak invalid");
        return;
    }
    let text = core::str::from_utf8(&text).unwrap_or("");
    // creator.pak parts table (creator_pak.rs: name[32], first draw, draws)
    let d = p.bytes();
    let po = p.crtr + u32_at(d, p.crtr + 8) as usize;
    let np = u32_at(d, po) as usize;
    let parts: Vec<(String, usize, usize)> = (0..np)
        .map(|i| {
            let a = po + 4 + i * 40;
            let end = (0..32).find(|&k| d[a + k] == 0).unwrap_or(32);
            let n = String::from(core::str::from_utf8(&d[a..a + end]).unwrap_or(""));
            let n = String::from(n.split('.').next().unwrap_or("")); // names are cut at 31 chars ("..._nh.cmesh_xbox")
            (n, u32_at(d, a + 32) as usize, u32_at(d, a + 36) as usize)
        })
        .collect();
    let mut w = Wardrobe { entries: Vec::new(), labels: alloc::vec![String::new(); NSLOT], body: (0, 0, 0), body_regions: Vec::new(), kept: Vec::new(), outfit: Vec::new(), heads: Vec::new(), base_hidden: p.hidden.clone(), worn: [None; NSLOT], preview: None, pieces: Vec::new(), custom: false, loads: 0 };
    let nums = |s: &str| -> Vec<u16> { s.split(',').filter_map(|x| x.trim().parse().ok()).collect() };
    for l in text.lines() {
        let (h, tail) = l.split_once('|').unwrap_or((l, ""));
        let t: Vec<&str> = h.split(' ').collect();
        match t.first().copied() {
            Some("L") if t.len() >= 3 => {
                if let Ok(i) = t[1].parse::<usize>() {
                    if i < NSLOT {
                        w.labels[i] = String::from(t[2..].join(" ").trim());
                    }
                }
            }
            Some("B") if t.len() >= 4 => {
                w.body = (t[1].parse().unwrap_or(0), t[2].parse().unwrap_or(0), t[3].parse().unwrap_or(0));
                w.body_regions = t.get(4).map_or(Vec::new(), |s| nums(s));
            }
            Some("K") if t.len() >= 2 => w.kept = nums(t[1]),
            Some("P") if t.len() >= 2 => {
                if let Some((_, f, n)) = parts.iter().find(|(m, _, _)| m.eq_ignore_ascii_case(t[1])) {
                    w.outfit.push((*f, *n));
                }
            }
            Some("V") if t.len() >= 3 => {
                if let Some((_, f, n)) = parts.iter().find(|(m, _, _)| m.eq_ignore_ascii_case(t[1])) {
                    w.heads.push((*f, *n, nums(t[2])));
                }
            }
            Some("E") if t.len() >= 7 => {
                let mut tl = tail.splitn(2, '|');
                let e = Entry {
                    slot: t[1].parse().unwrap_or(0),
                    price: t[2].parse().unwrap_or(0),
                    off: t[3].parse().unwrap_or(0),
                    len: t[4].parse().unwrap_or(0),
                    res: t[5].parse().unwrap_or(0),
                    default: t[6] == "1",
                    obscure: t.get(7).map_or(Vec::new(), |s| nums(s)),
                    regions: t.get(8).map_or(Vec::new(), |s| nums(s)),
                    item: String::from(tl.next().unwrap_or("")),
                    variant: String::from(tl.next().unwrap_or("")),
                };
                if (e.slot as usize) < NSLOT {
                    if e.default {
                        w.worn[e.slot as usize] = Some(w.entries.len() as u16);
                    }
                    w.entries.push(e);
                }
            }
            _ => {}
        }
    }
    let (f, g) = ram();
    log(&format!("cloth17: cloth.pak {} entries, {} outfit parts, {} head parts, body blob {} B, defaults {:?}, free {f} KiB, largest {g} KiB", w.entries.len(), w.outfit.len(), w.heads.len(), w.body.2, w.worn));
    if w.entries.is_empty() || w.body.2 == 0 {
        return;
    }
    // saved outfit
    if let Some(saved) = crate::video::read_all("ms0:/PSP/stilwater-cloth.txt") {
        for l in core::str::from_utf8(&saved).unwrap_or("").lines() {
            let mut it = l.trim_end_matches('\r').splitn(3, '|');
            let (Some(slot), Some(item), Some(var)) = (it.next(), it.next(), it.next()) else { continue };
            let Ok(slot) = slot.parse::<usize>() else { continue };
            if slot >= NSLOT {
                continue;
            }
            if item.is_empty() {
                w.worn[slot] = None;
            } else if let Some(i) = w.entries.iter().position(|e| e.slot as usize == slot && e.item == item && e.variant == var) {
                w.worn[slot] = Some(i as u16);
            }
        }
        log(&format!("cloth17: saved outfit {:?}", w.worn));
    }
    p.cloth = Some(alloc::boxed::Box::new(w));
    apply(p);
}

fn is_default(w: &Wardrobe, set: &[Option<u16>; NSLOT]) -> bool {
    (0..NSLOT).all(|s| {
        let def = w.entries.iter().position(|e| e.slot as usize == s && e.default).map(|i| i as u16);
        set[s] == def
    })
}

/// The set drawn now: worn, the preview in its slot.
fn wanted(w: &Wardrobe) -> [Option<u16>; NSLOT] {
    let mut s = w.worn;
    if let Some(e) = w.preview.and_then(|e| w.entries.get(e as usize).map(|x| (e, x.slot as usize))) {
        s[e.1] = Some(e.0);
    }
    s
}

fn load_piece(entry: u16, off: u32, res: u32, len: u32, weights: &[(u32, f32)], skin: (f32, f32)) -> Option<Piece> {
    let (_, largest) = ram();
    if (res as usize) + MARGIN > largest * 1024 {
        log(&format!("cloth17: piece {entry}: {res} B does not fit (largest {largest} KiB, margin {} KiB)", MARGIN / 1024));
        return None;
    }
    let fd = open_pak();
    if fd.0 < 0 {
        return None;
    }
    let mut data = blocks(res as usize);
    let out = unsafe { core::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), res as usize) };
    if !read_at(fd, off, out) || &out[0..4] != b"SWK1" {
        unsafe { sceIoClose(fd) };
        return None;
    }
    let h = |i: usize| u32_at(out, 4 + i * 4) as usize;
    let (nv, _ni, nd, nt, vo, io, dro, to) = (h(0), h(1), h(2), h(3), h(4), h(5), h(6), h(7));
    let (ntargets, mbytes) = (h(9), h(10));
    // morph section: stream in 4 KiB chunks (8-byte records), apply the look's weights
    let mut moved = 0u32;
    if ntargets > 0 && mbytes > 0 && !weights.is_empty() {
        let mut buf = alloc::vec![0u8; 4096];
        let mut pos = off + res;
        let end = off + res + (mbytes.min((len - res) as usize)) as u32;
        let (mut left, mut k) = (0usize, 0.0f32);
        let mut skip = false;
        while pos < end {
            let n = ((end - pos) as usize).min(4096) & !7;
            if n == 0 || !read_at(fd, pos, &mut buf[..n]) {
                break;
            }
            let mut a = 0;
            while a + 8 <= n {
                if left == 0 {
                    let hash = u32_at(&buf, a);
                    left = u32_at(&buf, a + 4) as usize;
                    let w = weights.iter().find(|(x, _)| *x == hash).map_or(0.0, |(_, w)| *w);
                    skip = w.abs() < 1e-4;
                    k = w / 8192.0;
                } else {
                    if !skip {
                        let g = u16_at(&buf, a) as usize;
                        if g < nv {
                            let va = vo + g * 32 + 20;
                            for c in 0..3 {
                                let d = u16_at(&buf, a + 2 + c * 2) as i16 as f32 * k;
                                let p = f32::from_bits(u32_at(out, va + c * 4)) + d;
                                out[va + c * 4..va + c * 4 + 4].copy_from_slice(&p.to_bits().to_le_bytes());
                            }
                            moved += 1;
                        }
                    }
                    left -= 1;
                }
                a += 8;
            }
            pos += n as u32;
        }
    }
    unsafe { sceIoClose(fd) };
    let draws = (0..nd)
        .map(|i| {
            let a = dro + i * 32;
            let mut bones = [0u8; 8];
            bones.copy_from_slice(&out[a + 20..a + 28]);
            let (ia, ic) = (io + u32_at(out, a + 8) as usize * 2, u32_at(out, a + 12) as usize);
            // s35 look35: strips + fewer weights (the morphs above are done)
            let strips = if ia % 2 == 0 && ia + ic * 2 <= out.len() { crate::skin35::stripify(unsafe { core::slice::from_raw_parts_mut(out.as_mut_ptr().add(ia).cast::<u16>(), ic) }) } else { Default::default() };
            let (va, vn) = (vo + u32_at(out, a) as usize * 32, u32_at(out, a + 4) as usize * 32);
            let shared = (0..nd).any(|k| k != i && { let b = dro + k * 32; u32_at(out, b) < u32_at(out, a) + u32_at(out, a + 4) && u32_at(out, a) < u32_at(out, b) + u32_at(out, b + 4) });
            let weights = if !shared && va + vn <= out.len() { crate::skin35::weights(&mut out[va..va + vn], &mut bones, &[255; 8]) } else { 8 };
            PDraw { strips, weights, vert_first: u32_at(out, a), idx_first: u32_at(out, a + 8), idx_count: u32_at(out, a + 12), tex: u16_at(out, a + 16), alpha: u16_at(out, a + 18) & 1 != 0, bones, region: u16_at(out, a + 28), hidden: false }
        })
        .collect();
    let mut textures = Vec::with_capacity(nt);
    for i in 0..nt {
        let a = to + i * 32;
        let t = Texture { w16: u16_at(out, a), h16: u16_at(out, a + 2), lv8: out[a + 4], alpha: out[a + 5] & 1 != 0, bpp4: false, clut: u32_at(out, a + 8), level_off: [0, 1, 2, 3, 4].map(|k| u32_at(out, a + 12 + k * 4)) };
        // skin palette: creator tone (Player::set_look formula)
        if out[a + 5] & 4 != 0 {
            let c = t.clut as usize;
            for e in 0..256 {
                let [r, g, b, al] = u32_at(out, c + e * 4).to_le_bytes();
                let (r, g, b) = (r as f32, g as f32, b as f32);
                let grey = r * 0.3 + g * 0.59 + b * 0.11;
                let o = [r, g, b].map(|x| ((grey + (x - grey) * skin.0) * skin.1).clamp(0.0, 255.0) as u8);
                out[c + e * 4..c + e * 4 + 4].copy_from_slice(&[o[0], o[1], o[2], al]);
            }
        }
        textures.push(t);
    }
    unsafe { sceKernelDcacheWritebackRange(data.as_ptr().cast(), res) };
    let _ = moved;
    Some(Piece { entry, data, verts_off: vo, idx_off: io, draws, textures })
}

/// Rebuild the drawn set after a change of `worn` / `preview` (blocking: memstick reads).
pub fn apply(p: &mut Player) {
    let Some(mut w) = p.cloth.take() else { return };
    let t0 = unsafe { sceKernelGetSystemTimeWide() };
    let set = wanted(&w);
    let mut ok = true;
    if is_default(&w, &set) {
        w.pieces.clear();
        w.custom = false;
    } else {
        // keep pieces still wanted, free the rest first (RAM), then load the missing ones
        // a piece whose every region is obscured by the other worn items is not loaded (boxers under
        // jeans, socks in shoes, the body regions under a tee): less RAM
        let obs = |me: u16| -> Vec<u16> { set.iter().flatten().filter(|&&e| e != me).flat_map(|&e| w.entries[e as usize].obscure.iter().copied()).collect() };
        let hidden_all = |regs: &[u16], me: u16| -> bool {
            let o = obs(me);
            !regs.is_empty() && regs.iter().all(|r| *r != 0 && o.contains(r))
        };
        let body_needed = w.body_regions.is_empty() || !hidden_all(&w.body_regions, BODY);
        let want_ids: Vec<u16> = (if body_needed { Some(BODY) } else { None }).into_iter().chain(set.iter().flatten().copied().filter(|&e| !hidden_all(&w.entries[e as usize].regions, e))).collect();
        w.pieces.retain(|pc| want_ids.contains(&pc.entry));
        for id in want_ids {
            if w.pieces.iter().any(|pc| pc.entry == id) {
                continue;
            }
            let (off, res, len) = if id == BODY { (w.body.0, w.body.2, w.body.1) } else { let e = &w.entries[id as usize]; (e.off, e.res, e.len) };
            match load_piece(id, off, res, len, &p.morph_w, p.skin) {
                Some(pc) => {
                    for d in &pc.draws {
                        p.mark_skinned(&d.bones);
                    }
                    w.pieces.push(pc);
                    w.loads += 1;
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            // fail soft: back to the default outfit (logged), keep the worn list (next apply retries)
            w.pieces.clear();
            w.custom = false;
            log("cloth17: outfit not loaded (RAM): default outfit drawn");
        } else {
            w.custom = true;
        }
    }
    // hidden flags: creator look state, + default outfit when custom, + hair under hats
    let mut hidden = w.base_hidden.clone();
    // every worn item hides its Obscured_VIDs, loaded or not (a skipped piece still hides)
    let obscured: Vec<(u16, u16)> = if w.custom { set.iter().flatten().flat_map(|&e| w.entries[e as usize].obscure.iter().map(move |&v| (e, v))).collect() } else { Vec::new() };
    if w.custom {
        for &(f, n) in &w.outfit {
            for k in f..(f + n).min(hidden.len()) {
                hidden[k] = true;
            }
        }
        for (f, n, vids) in &w.heads {
            if vids.iter().any(|v| obscured.iter().any(|(_, o)| o == v)) {
                for k in *f..(*f + *n).min(hidden.len()) {
                    hidden[k] = true;
                }
            }
        }
        let kept = w.kept.clone();
        for pc in &mut w.pieces {
            let me = pc.entry;
            for d in &mut pc.draws {
                d.hidden = (me == BODY && kept.contains(&d.region)) || (d.region != 0 && obscured.iter().any(|(e, v)| *e != me && *v == d.region));
            }
        }
    }
    let n = hidden.len().min(p.hidden.len());
    p.hidden[..n].copy_from_slice(&hidden[..n]);
    let (f, g) = ram();
    let kib: usize = w.pieces.iter().map(|pc| pc.data.len() * 16 / 1024).sum();
    log(&format!(
        "cloth17: apply worn {:?} preview {:?}: custom {}, {} pieces {kib} KiB, {} ms, free {f} KiB, largest {g} KiB",
        w.worn,
        w.preview,
        w.custom,
        w.pieces.len(),
        (unsafe { sceKernelGetSystemTimeWide() } - t0) / 1000
    ));
    p.cloth = Some(w);
}

/// Store preview (None = back to the worn outfit).
pub fn preview(p: &mut Player, entry: Option<u16>) {
    let Some(w) = p.cloth.as_mut() else { return };
    if w.preview == entry {
        return;
    }
    w.preview = entry.filter(|&e| (e as usize) < w.entries.len());
    apply(p);
}

/// Bought: wear it (replaces the slot), save the outfit.
pub fn wear(p: &mut Player, entry: u16) {
    let Some(w) = p.cloth.as_mut() else { return };
    let Some(e) = w.entries.get(entry as usize) else { return };
    let slot = e.slot as usize;
    w.worn[slot] = Some(entry);
    w.preview = None;
    log(&format!("cloth17: wear {} / {} (slot {slot})", e.item, e.variant));
    save(w);
    apply(p);
}

pub fn is_worn(p: &Player, entry: u16) -> bool {
    p.cloth.as_ref().is_some_and(|w| w.worn.contains(&Some(entry)))
}

fn save(w: &Wardrobe) {
    let mut s = String::new();
    for (slot, e) in w.worn.iter().enumerate() {
        match e.and_then(|i| w.entries.get(i as usize)) {
            Some(e) => s.push_str(&format!("{slot}|{}|{}\n", e.item, e.variant)),
            None => s.push_str(&format!("{slot}||\n")),
        }
    }
    unsafe {
        let fd = sceIoOpen(SAVE.as_ptr().cast(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::TRUNC, 0o666);
        if fd.0 >= 0 {
            sceIoWrite(fd, s.as_ptr().cast(), s.len());
            sceIoClose(fd);
        }
    }
}

/// graphics::draw_skinned: the clothing pieces with the player's palette (GE state already set
/// up for the player: model matrix, lighting, skinning vertex type). Returns triangles drawn.
pub unsafe fn draw(p: &Player) -> u32 {
    let Some(w) = p.cloth.as_ref() else { return 0 };
    if !w.custom {
        return 0;
    }
    let mut tris = 0;
    unsafe {
        for pc in &w.pieces {
            for d in pc.draws.iter().filter(|d| !d.hidden) {
                if let Some(t) = pc.textures.get(d.tex as usize) {
                    crate::graphics::bind(t, |o| pc.ptr(o));
                }
                if d.alpha {
                    sceGuEnable(GuState::AlphaTest);
                } else {
                    sceGuDisable(GuState::AlphaTest);
                }
                for (k, b) in d.bones.iter().enumerate() {
                    if let Some(m) = p.palette.get(*b as usize) {
                        sceGuBoneMatrix(k as u32, m);
                    }
                }
                crate::skin35::draw(
                    &d.strips, // s35 look35
                    VertexType::WEIGHT_8BIT | crate::skin35::weight_type(d.weights) | VertexType::TEXTURE_32BITF | VertexType::NORMAL_8BIT | VertexType::VERTEX_32BITF | VertexType::INDEX_16BIT | VertexType::TRANSFORM_3D,
                    d.idx_count,
                    pc.ptr((pc.idx_off + d.idx_first as usize * 2) as u32).cast(),
                    pc.ptr((pc.verts_off + d.vert_first as usize * 32) as u32).cast(),
                );
                tris += d.idx_count / 3;
            }
        }
    }
    tris
}

pub fn stats(p: &Player) -> (bool, usize, usize) {
    p.cloth.as_ref().map_or((false, 0, 0), |w| (w.custom, w.pieces.len(), w.pieces.iter().map(|pc| pc.data.len() * 16).sum()))
}

/// Catalog lines for the store menu: (entry, slot, slot label, "item (colour)", price).
pub fn catalog(p: &Player) -> Vec<(u16, u8, String, String, i32)> {
    let Some(w) = p.cloth.as_ref() else { return Vec::new() };
    w.entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let name = if e.variant.is_empty() { e.item.clone() } else { format!("{} ({})", e.item, e.variant) };
            (i as u16, e.slot, w.labels.get(e.slot as usize).cloned().unwrap_or_default(), name, e.price)
        })
        .collect()
}

// ---------------------------------------------------------------- QA (STILWATER_QA_CLOTH builds)
// Frames 100..QA_END: Saint's Row Low Clothing (Sloppy Seconds): walk in through the door, open the
// store at the counter, preview + buy a cap, a tee colour, a jersey and basketball shorts, leave,
// shots in the store and on the street (front camera), RAM logged at every step.

pub const QA_END: u32 = 1700;
const QA_STORE: &str = "Saint's Row Low Clothing";

struct Qa {
    stage: u8,
    timer: u32,
    back: Option<glam::Vec3>,
    buttons: CtrlButtons,
    stick: glam::Vec2,
    shot: Option<&'static core::ffi::CStr>,
    mark: (u32, glam::Vec3),
    way: u8,
}
struct QaSlot(core::cell::UnsafeCell<Qa>);
unsafe impl Sync for QaSlot {}
static QA: QaSlot = QaSlot(core::cell::UnsafeCell::new(Qa { stage: 0, timer: 0, back: None, buttons: CtrlButtons::empty(), stick: glam::Vec2::ZERO, shot: None, mark: (0, glam::Vec3::ZERO), way: 0 }));

pub fn qa_input() -> (CtrlButtons, glam::Vec2) {
    let q = unsafe { &*QA.0.get() };
    (q.buttons, q.stick)
}

/// QA: the shot to save after drawing this frame.
pub fn qa_shot() -> Option<&'static core::ffi::CStr> {
    unsafe { (*QA.0.get()).shot.take() }
}

fn qa_walk(q: &mut Qa, world: &crate::world::World, game: &mut crate::game::Game, to: glam::Vec3, reach: f32) -> bool {
    use glam::{Vec2, Vec3};
    let w = Vec3::new(to.x - game.player.x, 0.0, to.z - game.player.z);
    let left = w.length();
    if left <= reach {
        return true;
    }
    q.mark.0 += 1;
    if q.mark.0 > 60 {
        if q.mark.1.distance(game.player) < 0.3 {
            let y = world.player_ground(to.x, to.z, game.player.y + 0.5).unwrap_or(game.player.y);
            log(&format!("cloth17 QA: stalled at {:?}, {left:.2} m from {to:?}: put there", game.player));
            game.teleport(Vec3::new(to.x, y, to.z), game.facing);
            q.mark = (0, game.player);
            return true;
        }
        q.mark = (0, game.player);
    }
    let w = if left > 1e-3 { w / left } else { Vec3::ZERO } * if left > 1.2 { 1.0 } else { 0.45 };
    let view = crate::sr1::forward(game.camera_yaw);
    q.stick = Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view));
    false
}

/// Front camera on the player (store preview + QA shots): eye ahead of the player, slightly to
/// the left of the look-at so the player stands right of the store panel.
pub fn front_cam(game: &crate::game::Game) -> (glam::Vec3, glam::Vec3) {
    use glam::Vec3;
    let f = crate::sr1::forward(game.facing);
    let r = crate::sr1::right(f);
    let p = game.player;
    (p + f * 2.6 + Vec3::Y * 1.45 + r * 0.9, p + Vec3::Y * 0.95 + r * 0.75)
}

pub fn qa_step(frame: u32, world: &crate::world::World, game: &mut crate::game::Game, shop: Option<&crate::shop::Shops>, player: Option<&Player>) {
    use glam::Vec3;
    let q = unsafe { &mut *QA.0.get() };
    q.buttons = CtrlButtons::empty();
    q.stick = glam::Vec2::ZERO;
    if !(100..QA_END).contains(&frame) || q.stage >= 20 {
        return;
    }
    let Some(di) = crate::interior::DOORS.iter().position(|d| d.name == QA_STORE) else {
        log("cloth17 QA: no door for the store");
        q.stage = 20;
        return;
    };
    let d = &crate::interior::DOORS[di];
    let open = shop.is_some_and(|s| s.is_open());
    q.timer += 1;
    if frame % 60 == 0 {
        let (f, g) = ram();
        log(&format!("cloth17 QA f{frame}: stage {} inside {} menu {open} player {:?} cloth {:?} free {f} KiB, largest {g} KiB", q.stage, crate::interior::inside(), game.player, player.map(stats)));
    }
    let next = |q: &mut Qa, s: u8| {
        q.stage = s;
        q.timer = 0;
        q.way = 0;
        q.mark = (0, Vec3::splat(1.0e6));
    };
    match q.stage {
        0 => {
            q.back = Some(game.player);
            game.cash = 9000;
            // 2 m out from the door on the door table's ground (the street there is not streamed yet)
            let o = Vec3::from_array(d.out);
            let od = Vec3::new(d.out_dir[0], 0.0, d.out_dir[1]);
            let at = o + od * 2.0;
            game.teleport(at, (od.x).atan2(od.z)); // facing the door
            log(&format!("cloth17 QA f{frame}: at the door of {} -> {at:?}, outfit {:?}", d.name, player.map(stats)));
            next(q, 1);
        }
        1 => {
            if q.timer == 30 {
                if let Some(y) = world.player_ground(game.player.x, game.player.z, game.player.y + 1.0) {
                    game.player.y = y;
                }
            }
            if (60..=64).contains(&q.timer) {
                game.debug_cam = Some(front_cam(game));
            }
            if q.timer == 64 {
                q.shot = Some(c"ms0:/PSP/stilwater-qa-cloth01.bmp"); // street, before
            }
            if q.timer == 66 {
                game.debug_cam = None;
            }
            if q.timer > 90 {
                next(q, 2);
            }
        }
        2 => {
            if qa_walk(q, world, game, Vec3::from_array(d.out), 0.4) || q.timer > 400 {
                log(&format!("cloth17 QA f{frame}: at the door {:?} prompt {:?}", game.player, crate::interior::prompt()));
                next(q, 3);
            }
        }
        3 => {
            if q.timer % 30 == 3 && !crate::interior::inside() && !crate::interior::busy() {
                q.buttons = CtrlButtons::TRIANGLE;
                log(&format!("cloth17 QA f{frame}: Triangle at {:?}, prompt {:?}", game.player, crate::interior::prompt()));
            }
            if crate::interior::inside() && !crate::interior::busy() && q.timer > 30 {
                log(&format!("cloth17 QA f{frame}: INSIDE {:?}", game.player));
                next(q, 4);
            } else if q.timer > 600 {
                log("cloth17 QA: FAIL not inside");
                next(q, 20);
            }
        }
        4 => {
            // to the counter (QA shortcut: teleport next to it)
            if q.timer == 5 {
                if let Some(st) = shop.and_then(|s| s.stores.iter().find(|s| s.name == QA_STORE)) {
                    let c = st.counter;
                    let y = world.player_ground(c.x, c.z, c.y + 0.5).unwrap_or(c.y);
                    let inw = Vec3::new(d.inward[0], 0.0, d.inward[1]);
                    game.teleport(Vec3::new(c.x, y, c.z), (inw.x).atan2(inw.z));
                    log(&format!("cloth17 QA f{frame}: at the counter {c:?}"));
                }
            }
            if q.timer == 20 {
                q.buttons = CtrlButtons::TRIANGLE;
            }
            if q.timer > 40 {
                log(&format!("cloth17 QA f{frame}: menu open {open}"));
                next(q, 5);
            }
        }
        5 => {
            // the store: tabs HATS, GLASSES, SHIRTS, JERSEYS, JACKETS, PANTS, ...
            let t = q.timer;
            q.buttons = match t {
                30 => CtrlButtons::DOWN,                       // 2nd cap colour
                60 | 70 => CtrlButtons::CROSS,                 // buy (confirm yes)
                90 => CtrlButtons::RTRIGGER,                   // -> GLASSES
                100 | 110 => CtrlButtons::CROSS,               // sunglasses
                120 => CtrlButtons::RTRIGGER,                  // -> SHIRTS
                130 => CtrlButtons::DOWN,                      // tee colour 2
                160 | 170 => CtrlButtons::CROSS,
                190 => CtrlButtons::RTRIGGER,                  // -> JERSEYS
                220 | 230 => CtrlButtons::CROSS,               // basketball jersey
                250 | 260 => CtrlButtons::RTRIGGER,            // -> PANTS
                270 => CtrlButtons::UP,                        // last row = basketball shorts
                300 | 310 => CtrlButtons::CROSS,
                350 => CtrlButtons::CIRCLE,                    // leave
                _ => CtrlButtons::empty(),
            };
            q.shot = match t {
                25 => Some(c"ms0:/PSP/stilwater-qa-cloth02.bmp"),
                55 => Some(c"ms0:/PSP/stilwater-qa-cloth03.bmp"),
                155 => Some(c"ms0:/PSP/stilwater-qa-cloth04.bmp"),
                215 => Some(c"ms0:/PSP/stilwater-qa-cloth05.bmp"),
                295 => Some(c"ms0:/PSP/stilwater-qa-cloth06.bmp"),
                340 => Some(c"ms0:/PSP/stilwater-qa-cloth07.bmp"),
                _ => None,
            };
            if t > 380 {
                if open {
                    q.buttons = if t % 20 == 0 { CtrlButtons::CIRCLE } else if t % 20 == 10 { CtrlButtons::CROSS } else { CtrlButtons::empty() };
                } else {
                    log(&format!("cloth17 QA f{frame}: left the store menu, outfit {:?}, cash {}", player.and_then(|p| p.cloth.as_ref()).map(|w| w.worn), game.cash));
                    next(q, 6);
                }
            }
        }
        6 => {
            let inw = Vec3::new(d.inward[0], 0.0, d.inward[1]);
            let sp = Vec3::from_array(d.spawn);
            if (2..=6).contains(&q.timer) {
                game.debug_cam = Some(front_cam(game));
            }
            if q.timer == 6 {
                q.shot = Some(c"ms0:/PSP/stilwater-qa-cloth08.bmp"); // in the store, front
            }
            if q.timer == 8 {
                game.debug_cam = None;
            }
            if q.timer > 10 {
                let to = match q.way {
                    0 => sp + inw * 1.0,
                    _ => sp - inw * 3.0,
                };
                if crate::interior::inside() || crate::interior::busy() {
                    if !crate::interior::busy() && qa_walk(q, world, game, to, 0.4) {
                        q.way = (q.way + 1).min(1);
                    }
                } else {
                    next(q, 7);
                }
                if q.timer > 700 {
                    log("cloth17 QA: FAIL still inside");
                    next(q, 20);
                }
            }
        }
        7 => {
            if q.timer == 40 {
                // face away from the door, front camera
                let od = Vec3::new(d.out_dir[0], 0.0, d.out_dir[1]);
                game.facing = (od.x).atan2(od.z) + core::f32::consts::PI;
            }
            if (40..=46).contains(&q.timer) {
                game.debug_cam = Some(front_cam(game));
            }
            if q.timer == 46 {
                q.shot = Some(c"ms0:/PSP/stilwater-qa-cloth09.bmp"); // street, after
                let (f, g) = ram();
                log(&format!("cloth17 QA f{frame}: OUTSIDE {:?} outfit {:?} cloth {:?}, free {f} KiB, largest {g} KiB", game.player, player.and_then(|p| p.cloth.as_ref()).map(|w| w.worn), player.map(stats)));
            }
            if q.timer == 50 {
                game.debug_cam = None;
            }
            if q.timer > 60 {
                if let Some(b) = q.back.take() {
                    game.teleport(b, game.facing);
                }
                log(&format!("cloth17 QA f{frame}: done"));
                next(q, 20);
            }
        }
        _ => {}
    }
}

/// Worn entries (store OWNED marks).
pub fn worn_list(p: &Player) -> Vec<u16> {
    p.cloth.as_ref().map_or(Vec::new(), |w| w.worn.iter().flatten().copied().collect())
}
