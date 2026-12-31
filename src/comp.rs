// SPDX-License-Identifier: Apache-2.0
//! s17 comp17 (SR1_ISSUES #11): the retail MISSION COMPLETED splash and the UNLOCKED screens after it,
//! ported from the desktop (stilwater mission/comp110.rs, s110) to 480x272.
//!
//! VERIFIED retail data (see comp110.rs): layout = user_interface.xtbl 'SG Success' (+ 'Cash Cluster') and
//! 'Unlockables' clusters in 1280x720, animation = mission_success_script.xtbl / unlockable_interface_script.xtbl,
//! art = hud_sheet_09/10 ui_comp_gang_* banners + hud_sheet_15 ui_comp_ornate_1/3/4/5/6 + starburst (all already
//! in hud.pak), giant gold px_giantvar2 / silver px_giantvar over px_giantout, px_thin body text (hud.pak);
//! unlock pictures lock-<name>.peg_xbox2 + strings + unlockables table = comp.pak (psp-pack 'comp').
//! GUESSED (as desktop): which ornament fills which slot, text sizes, faint streak background (retail grunge
//! texture not found), linear cash count-up; PSP only: body text x1.35 (readable at 480x272), D-pad glyph.
//!
//! `show` is BLOCKING (like cutscene::play): full black screen, the city is not drawn; each screen waits for
//! Cross / Start once its continue prompt is up. RAM while open: comp.pak text + table (~15 KiB) + ONE 128x128
//! picture (~18 KiB) + vertex buffers (~50 KiB); everything is freed before it returns. Fails soft (false,
//! nothing drawn) without hud.pak fonts / comp.pak / RAM; the caller then shows its old text.

use alloc::{format, string::String, vec::Vec};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::frontend::log;
use crate::graphics::Renderer;
use crate::sr_ui::{self, Align, FontAtlas, UiQuad, rect_uv, sprites};
use crate::ui::{UiDraw, UiPak};
use crate::world::{Block, blocks, bytes};

const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// QA builds: shots of each screen; Cross pressed by itself this long after the prompt.
const QA_PRESS_AFTER: f32 = 1.0;
/// Free RAM needed to open (largest block): text + one picture + vertex buffers + margin.
const NEED_LARGEST: usize = 160 * 1024;

/// What a finished mission shows. `unlocks` = retail unlockable_unlock names in lua order.
pub struct Done<'a> {
    pub mission: &'a str,
    pub cash: i32,
    /// 0 = the 'Cash Only' variant (tss01).
    pub respect: i32,
    pub unlocks: &'a [&'a str],
}

struct UiSlot(core::cell::UnsafeCell<*const UiPak>);
unsafe impl Sync for UiSlot {}
static UI: UiSlot = UiSlot(core::cell::UnsafeCell::new(core::ptr::null()));

/// Register hud.pak (lives for the whole game in console.rs) for `show`.
pub fn set_ui(ui: Option<&UiPak>) {
    unsafe { *UI.0.get() = ui.map_or(core::ptr::null(), |u| u as *const _) };
}

fn free_kib() -> (usize, usize) {
    unsafe { (sceKernelTotalFreeMemSize() / 1024, sceKernelMaxFreeMemSize() / 1024) }
}

fn now_us() -> u64 {
    unsafe { sceKernelGetSystemTimeWide() as u64 }
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

// ---------------------------------------------------------------- comp.pak

struct File(SceUid);
impl Drop for File {
    fn drop(&mut self) {
        unsafe { sceIoClose(self.0) };
    }
}

fn open_pak() -> Option<File> {
    for p in [c"comp.pak", c"ms0:/PSP/GAME/StilwaterPSP/comp.pak"] {
        let fd = unsafe { sceIoOpen(p.as_ptr().cast(), IoOpenFlags::RD_ONLY, 0) };
        if fd.0 >= 0 {
            return Some(File(fd));
        }
    }
    None
}

fn read_at(f: &File, off: u32, len: u32) -> Option<Vec<Block>> {
    let mut b = blocks(len as usize);
    unsafe {
        if sceIoLseek32(f.0, off as i32, IoWhence::Set) != off as i32 {
            return None;
        }
        let got = sceIoRead(f.0, b.as_mut_ptr().cast(), len);
        (got as u32 == len).then_some(b)
    }
}

struct Pak {
    file: File,
    /// picture table + text, as read
    meta: Vec<Block>,
    pics: usize,
    text_at: usize,
    text_len: usize,
}

impl Pak {
    fn open() -> Option<Self> {
        let file = open_pak()?;
        let head = read_at(&file, 0, 32)?;
        let h = bytes(&head);
        if &h[0..4] != b"SWC1" || u32_at(h, 4) != 1 {
            log("comp: comp.pak bad header");
            return None;
        }
        let (pics, table, text_off, text_len) = (u32_at(h, 8) as usize, u32_at(h, 12), u32_at(h, 16), u32_at(h, 20) as usize);
        let meta = read_at(&file, table, (text_off - table) + text_len as u32)?;
        Some(Self { file, meta, pics, text_at: (text_off - table) as usize, text_len })
    }
    fn text(&self) -> &str {
        let d = bytes(&self.meta);
        core::str::from_utf8(&d[self.text_at..self.text_at + self.text_len]).unwrap_or("")
    }
    fn string(&self, key: &str) -> Option<&str> {
        self.text().lines().find_map(|l| {
            let mut t = l.split('\t');
            (t.next() == Some("s") && t.next().is_some_and(|k| k.eq_ignore_ascii_case(key))).then(|| t.next().unwrap_or(""))
        })
    }
    /// (display, desc, picture) of a retail unlockable.
    fn unlockable(&self, name: &str) -> Option<(&str, &str, &str)> {
        self.text().lines().find_map(|l| {
            let mut t = l.split('\t');
            (t.next() == Some("u") && t.next().is_some_and(|k| k.eq_ignore_ascii_case(name))).then(|| (t.next().unwrap_or(""), t.next().unwrap_or(""), t.next().unwrap_or("")))
        })
    }
    fn picture(&self, name: &str) -> Option<UiPak> {
        let d = bytes(&self.meta);
        let i = (0..self.pics).find(|&i| {
            let a = i * 48;
            let end = (0..32).find(|&k| d[a + k] == 0).unwrap_or(32);
            core::str::from_utf8(&d[a..a + end]).is_ok_and(|n| n.eq_ignore_ascii_case(name))
        })?;
        let (off, len) = (u32_at(d, i * 48 + 32), u32_at(d, i * 48 + 36));
        UiPak::from_blocks(read_at(&self.file, off, len)?)
    }
}

// ---------------------------------------------------------------- screens

enum Screen {
    Complete { gang: [f32; 4], gang_sheet: (&'static str, f32, f32), name: String, title: String, cash_label: String, respect_label: String, cash: i32, respect: i32 },
    Unlock { title: String, name: String, desc: String, picture: String },
    /// s18 miss18: retail 'SG Failure' (mission name gold, MISSION FAILED silver, the reason as help text)
    Failed { gang: [f32; 4], gang_sheet: (&'static str, f32, f32), name: String, title: String },
}

fn continue_at(s: &Screen) -> f32 {
    match s {
        Screen::Complete { respect, .. } if *respect != 0 => 4.5,
        Screen::Complete { .. } => 2.8,
        Screen::Unlock { .. } => 1.6,
        Screen::Failed { .. } => 2.0, // mission_failure_script 'continue text' at 2000 ms
    }
}

const S09: (&str, f32, f32) = ("hud_sheet_09.tga", 512.0, 512.0);
const S10: (&str, f32, f32) = ("hud_sheet_10.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const ORNATE_1: [f32; 4] = [0.0, 152.0, 230.0, 81.0];
const ORNATE_3: [f32; 4] = [515.0, 152.0, 180.0, 58.0];
const ORNATE_4: [f32; 4] = [212.0, 232.0, 249.0, 123.0];
const ORNATE_5: [f32; 4] = [0.0, 233.0, 212.0, 150.0];
const ORNATE_6: [f32; 4] = [230.0, 152.0, 285.0, 78.0];
const STARBURST: [f32; 4] = [463.0, 232.0, 208.0, 208.0];
/// PSP: px_thin body text boost (8.7 px at layout scale is unreadable on the PSP screen).
const BODY_BOOST: f32 = 1.35;

fn gang_cell(mission: &str) -> ((&'static str, f32, f32), [f32; 4]) {
    let m = mission.to_ascii_lowercase();
    if m.starts_with("lc") {
        (S09, [0.0, 432.0, 288.0, 48.0])
    } else if m.starts_with("vk") {
        (S10, [0.0, 416.0, 221.0, 48.0])
    } else if m.starts_with("wr") {
        (S10, [0.0, 464.0, 353.0, 48.0])
    } else {
        (S09, [0.0, 384.0, 384.0, 48.0])
    }
}

fn ramp(t: f32, start: f32, dur: f32) -> f32 {
    if t < start {
        0.0
    } else if dur <= 0.0 {
        1.0
    } else {
        ((t - start) / dur).min(1.0)
    }
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// Retail 'Jitter' (size px): a shake that dies out over the action (GUESSED shape, desktop).
fn jitter(t: f32, start: f32, dur: f32, size: f32, seed: f32) -> (f32, f32) {
    if t < start || t > start + dur {
        return (0.0, 0.0);
    }
    let k = 1.0 - ramp(t, start, dur);
    let n = (t * 0.06).floor() + seed * 17.0;
    let h = |x: f32| fract((x * 12.9898).sin() * 43_758.547) * 2.0 - 1.0;
    (h(n) * size * 0.5 * k, h(n + 7.3) * size * 0.5 * k)
}

#[allow(clippy::too_many_arguments)]
fn cell(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], cx: f32, cy: f32, w: f32, h: f32, clip_l: f32, clip_r: f32, flip_x: bool, flip_y: bool, a: f32) {
    let (l, rr) = (clip_l.clamp(0.0, 1.0), clip_r.clamp(0.0, 1.0));
    if a <= 0.001 || l + rr >= 1.0 || w <= 0.0 || h <= 0.0 {
        return;
    }
    let (u0, v0, u1, v1) = (r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2);
    let (u0, u1) = if flip_x { (u1, u0) } else { (u0, u1) };
    let (v0, v1) = if flip_y { (v1, v0) } else { (v0, v1) };
    let x0 = cx - w * 0.5;
    let mut s = UiQuad::solid(x0 + w * l, cy - h * 0.5, w * (1.0 - l - rr), h, [1.0, 1.0, 1.0, a]);
    s.texture = Some(sheet.0.into());
    s.uv = rect_uv([lerp(u0, u1, l), v0, lerp(u0, u1, 1.0 - rr), v1]);
    q.push(s);
}

#[allow(clippy::too_many_arguments)]
fn pair(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], cx: f32, dx: f32, cy: f32, scale: f32, reveal: f32, a: f32) {
    let (w, h) = (r[2] * scale, r[3] * scale);
    let hide = 1.0 - reveal;
    cell(q, sheet, r, cx - dx, cy, w, h, hide, 0.0, false, false, a);
    cell(q, sheet, r, cx + dx, cy, w, h, 0.0, hide, true, false, a);
}

struct Fonts<'a> {
    thin: &'a FontAtlas,
    gold: &'a FontAtlas,
    silver: &'a FontAtlas,
    outline: Option<&'a FontAtlas>,
}

fn font<'a>(ui: &'a UiPak, n: &str) -> Option<&'a FontAtlas> {
    ui.fonts.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, f)| f)
}

/// Retail giant caps (gold / silver over the outline face), centred; `cap` = capital height in px.
#[allow(clippy::too_many_arguments)]
fn giant(q: &mut Vec<UiQuad>, f: &Fonts, t: &str, gold: bool, cx: f32, cy: f32, cap: f32, a: f32) {
    if a <= 0.001 || cap <= 0.5 {
        return;
    }
    let g = if gold { f.gold } else { f.silver };
    let gc = g.font.height().max(1) as f32;
    let px = cap / 0.62;
    let tw = g.font.measure(t) * px / gc;
    let (x, y) = (cx - tw * 0.5, cy - px * 0.52);
    if let Some(o) = f.outline {
        sr_ui::text(q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9 * a], Align::Left);
    }
    sr_ui::text(q, g, t, x, y, px, [1.0, 1.0, 1.0, a], Align::Left);
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Cross,
    DPad,
}

enum Tok {
    Word(String),
    Glyph(Glyph),
}

/// Body text laid out once per screen: lines of tokens with their widths (px_thin, `px` high).
struct Body {
    lines: Vec<(Vec<(Tok, f32)>, f32)>,
    px: f32,
}

impl Body {
    fn new(f: &FontAtlas, text: &str, px: f32, max_w: f32) -> Self {
        let mut toks: Vec<Tok> = Vec::new();
        let mut rest = text.replace("\\n", " ");
        while let Some(i) = rest.find("<img") {
            let j = rest[i..].find('>').map(|j| i + j + 1).unwrap_or(rest.len());
            rest.replace_range(i..j, "");
        }
        let rest = rest.replace("<btn ", "<btn_");
        for w in rest.split_whitespace() {
            let mut w = String::from(w);
            loop {
                let (pos, len, g) = if let Some(i) = w.find("%s") {
                    (i, 2, Glyph::Cross)
                } else if let Some(i) = w.find("<btn") {
                    let j = w[i..].find('>').map(|j| j + 1).unwrap_or(w.len() - i);
                    let name = w[i + 4..i + j].trim_end_matches('>').trim_start_matches('_').to_ascii_lowercase();
                    (i, j, if name == "recruit" { Glyph::DPad } else { Glyph::Cross })
                } else {
                    break;
                };
                if pos > 0 {
                    toks.push(Tok::Word(String::from(&w[..pos])));
                }
                toks.push(Tok::Glyph(g));
                w = String::from(&w[pos + len..]);
            }
            if !w.is_empty() {
                toks.push(Tok::Word(w));
            }
            toks.push(Tok::Word(String::from(" ")));
        }
        let gh = px * 1.15;
        let width = |t: &Tok| match t {
            Tok::Word(s) => f.font.measure(s) * px / f.font.height().max(1) as f32,
            Tok::Glyph(_) => gh + px * 0.1,
        };
        let is_space = |t: &Tok| matches!(t, Tok::Word(s) if s == " ");
        let mut lines: Vec<(Vec<(Tok, f32)>, f32)> = Vec::new();
        let mut cur: Vec<(Tok, f32)> = Vec::new();
        let mut lw = 0.0;
        let flush = |cur: &mut Vec<(Tok, f32)>, lines: &mut Vec<(Vec<(Tok, f32)>, f32)>| {
            while cur.last().is_some_and(|(t, _)| is_space(t)) {
                cur.pop();
            }
            if !cur.is_empty() {
                let w = cur.iter().map(|(_, w)| *w).sum();
                lines.push((core::mem::take(cur), w));
            }
        };
        for t in toks {
            let w = width(&t);
            let space = is_space(&t);
            if !space && lw + w > max_w && !cur.is_empty() {
                flush(&mut cur, &mut lines);
                lw = 0.0;
            }
            if space && cur.is_empty() {
                continue;
            }
            cur.push((t, w));
            lw += w;
        }
        flush(&mut cur, &mut lines);
        Self { lines, px }
    }

    /// Draw centred lines from `cy` down; returns the centre of the last line.
    fn draw(&self, q: &mut Vec<UiQuad>, f: &FontAtlas, cx: f32, cy: f32, line_h: f32, a: f32) -> f32 {
        let px = self.px;
        let mut last = cy;
        for (i, (l, total)) in self.lines.iter().enumerate() {
            let y = cy + line_h * i as f32;
            last = y;
            if a <= 0.001 {
                continue;
            }
            let mut x = cx - total * 0.5;
            for (t, w) in l {
                match t {
                    Tok::Word(s) => {
                        let top = y - px * 0.5;
                        sr_ui::text(q, f, s, x + 1.0, top + 1.0, px, [0.0, 0.0, 0.0, 0.7 * a], Align::Left);
                        sr_ui::text(q, f, s, x, top, px, [1.0, 1.0, 1.0, a], Align::Left);
                    }
                    Tok::Glyph(g) => glyph(q, *g, x + px * 0.05 + px * 0.575, y, px * 1.15, a),
                }
                x += w;
            }
        }
        last
    }
}

/// PSP button glyph (shop.rs / menu.rs style): Cross = dark disc + blue X, DPad = grey plus.
fn glyph(q: &mut Vec<UiQuad>, g: Glyph, cx: f32, cy: f32, d: f32, a: f32) {
    match g {
        Glyph::Cross => {
            q.push(UiQuad::sprite_centered(&sprites::DISC, cx, cy, d, d, [0.12, 0.12, 0.14, 0.95 * a]));
            for r in [core::f32::consts::FRAC_PI_4, -core::f32::consts::FRAC_PI_4] {
                q.push(UiQuad::solid(cx - d * 0.3, cy - d * 0.05, d * 0.6, d * 0.1, [0.49, 0.65, 1.0, a]).rotated(r));
            }
        }
        Glyph::DPad => {
            let (l, t) = (d * 0.9, d * 0.32);
            let c = [0.7, 0.7, 0.72, a];
            q.push(UiQuad::solid(cx - l * 0.5, cy - t * 0.5, l, t, c));
            q.push(UiQuad::solid(cx - t * 0.5, cy - l * 0.5, t, l, c));
        }
    }
}

fn money(v: i32) -> String {
    let s = format!("{}", v.unsigned_abs());
    let mut out = String::new();
    if v < 0 {
        out.push('-');
    }
    out.push('$');
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Faint vertical streaks over black (retail 'grunge' backdrop; texture not found - GUESSED look).
fn backdrop(q: &mut Vec<UiQuad>, a: f32) {
    q.push(UiQuad::solid(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, a]));
    let mut x = 0.0f32;
    let mut k = 1u32;
    while x < 480.0 {
        k = k.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let w = 2.0 + ((k >> 16) % 14) as f32;
        let g = ((k >> 8) % 9) as f32 * 0.004 + 0.035;
        let al = (((k >> 20) % 5) as f32 * 0.06 + 0.25) * a; // j17500 LOOKED: a bit strong -> 0.25-0.49
        q.push(UiQuad::solid(x, 0.0, w, 272.0, [g, g, g * 1.05, al]));
        x += w + ((k >> 4) % 18) as f32;
    }
}

/// Lay out one frame of `s` at time `t` (s): `bg` = ornaments (under the picture), `pic` = the picture
/// quad (comp pak), `fg` = text + banner (over everything).
#[allow(clippy::too_many_arguments)]
fn build(s: &Screen, t: f32, f: &Fonts, body: Option<&Body>, cont: &Body, bg: &mut Vec<UiQuad>, pic: &mut Vec<UiQuad>, fg: &mut Vec<UiQuad>) {
    let sc = 272.0 / 720.0;
    let cx = 240.0;
    let t = t * 1000.0;
    backdrop(bg, ramp(t, 0.0, 350.0));
    match s {
        Screen::Complete { gang, gang_sheet, name, title, cash_label, respect_label, cash, respect } => {
            let both = *respect != 0;
            let cy = 360.0 - 160.0 + 75.0;
            let y = |dy: f32| (cy + dy) * sc;
            let x = |dx: f32| cx + dx * sc;
            let k = ramp(t, 250.0, 750.0);
            if t >= 250.0 {
                cell(bg, S15, ORNATE_1, x(0.0), y(-80.0), ORNATE_1[2] * sc * 1.12, ORNATE_1[3] * sc * 1.12, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            if t >= 1000.0 {
                pair(bg, S15, ORNATE_5, x(0.0), 185.0 * sc, y(-20.0), sc, ramp(t, 1000.0, 400.0), 1.0);
                let k = ramp(t, 1000.0, 300.0);
                cell(bg, S15, ORNATE_6, x(0.0), y(14.0), ORNATE_6[2] * sc, ORNATE_6[3] * sc, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            let ts = lerp(3.0, if both { 1.1 } else { 1.0 }, ramp(t, 0.0, 250.0)) * 0.94;
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 1.0);
            cell(fg, *gang_sheet, *gang, x(0.0) + jx * sc, y(-60.0) + jy * sc, gang[2] * ts * sc, gang[3] * ts * sc, 0.0, 0.0, false, false, ramp(t, 0.0, 250.0));
            let end = if both { 1.1 } else { 1.25 };
            let ms = lerp(3.0, end, ramp(t, 500.0, 250.0));
            let (jx, jy) = jitter(t, 750.0, 250.0, 8.0, 2.0);
            giant(fg, f, name, true, x(0.0) + jx * sc, y(-20.0) + jy * sc, 24.8 * ms * sc, ramp(t, 500.0, 250.0));
            let ss = lerp(3.0, end, ramp(t, 1000.0, 250.0));
            let (jx, jy) = jitter(t, 1250.0, 250.0, 8.0, 3.0);
            giant(fg, f, title, false, x(0.0) + jx * sc, y(18.0) + jy * sc, 28.8 * ss * sc, ramp(t, 1000.0, 250.0));
            let count = |v: i32, start: f32| (v as f32 * ramp(t, start, 1000.0)).round() as i32;
            if both {
                giant(fg, f, cash_label, false, x(-100.0), y(80.0), 24.0 * 0.75 * sc, ramp(t, 1750.0, 250.0));
                if t >= 2000.0 {
                    giant(fg, f, &money(count(*cash, 2000.0)), false, x(-100.0), y(110.0), 24.0 * sc, 1.0);
                }
                giant(fg, f, respect_label, false, x(85.0), y(80.0), 24.0 * 0.75 * sc, ramp(t, 3000.0, 250.0));
                if t >= 3250.0 {
                    giant(fg, f, &format!("{}", count(*respect, 3250.0)), false, x(85.0), y(110.0), 24.0 * sc, 1.0);
                }
                if t >= 4000.0 {
                    pair(bg, S15, ORNATE_5, x(0.0), 150.0 * sc, y(93.0), 0.5 * sc, ramp(t, 4000.0, 250.0), 1.0);
                }
            } else if *cash != 0 {
                // s21 story21: no cash cluster when the mission pays nothing (tss02 / vk01: retail cash 0, respect 0;
                // was 'CASH $0'; GUESSED that retail hides it, as it hides respect when 0)
                giant(fg, f, cash_label, false, x(0.0), y(78.0), 24.0 * 0.75 * sc, ramp(t, 1750.0, 250.0));
                if t >= 2000.0 {
                    giant(fg, f, &money(count(*cash, 2000.0)), false, x(0.0), y(108.0), 24.0 * sc, 1.0);
                    let k = ramp(t, 2000.0, 250.0);
                    cell(bg, S15, ORNATE_1, x(0.0), y(120.0), ORNATE_1[2] * 0.5 * sc, ORNATE_1[3] * 0.5 * sc, 0.0, 1.0 - k, false, true, 1.0);
                    pair(bg, S15, ORNATE_5, x(0.0), 55.0 * sc, y(95.0), 0.5 * sc, k, 1.0);
                }
            }
            let c0 = if both { 4500.0 } else { 2800.0 };
            cont.draw(fg, f.thin, x(0.0), y(181.0), 28.0 * sc, ramp(t, c0, 250.0));
            let k = ramp(t, c0 + 100.0, 250.0);
            if t >= c0 + 100.0 {
                cell(bg, S15, ORNATE_3, x(0.0), y(195.0), ORNATE_3[2] * sc, ORNATE_3[3] * sc, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
        }
        // s18 miss18: user_interface.xtbl 'SG Failure' (cluster y-100: centre 260 at 720p; Team 0, Main Center BG -20,
        // Main Left BG -200/35, Main Text 40, Main Bottom BG 69, Sub Text 78, Help Text 135, Continue Text Solo 180),
        // timing = mission_failure_script.xtbl (team 0-250 x3->1.1 + jitter, centre bg scissor 250-1000, main text
        // 500 x3->1.1, side bg 1000-1500, sub text 1000 x3->1.1, bottom bg 1250-1750, help 1750, continue 2000).
        // Which ornament fills which slot: as the success screen (GUESSED).
        Screen::Failed { gang, gang_sheet, name, title } => {
            let cy = 360.0 - 100.0;
            let y = |dy: f32| (cy + dy) * sc;
            let x = |dx: f32| cx + dx * sc;
            let k = ramp(t, 250.0, 750.0);
            if t >= 250.0 {
                cell(bg, S15, ORNATE_1, x(0.0), y(-20.0), ORNATE_1[2] * sc * 1.12, ORNATE_1[3] * sc * 1.12, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            if t >= 1000.0 {
                pair(bg, S15, ORNATE_5, x(0.0), 200.0 * sc, y(35.0), sc, ramp(t, 1000.0, 500.0), 1.0);
            }
            if t >= 1250.0 {
                let k = ramp(t, 1250.0, 500.0);
                cell(bg, S15, ORNATE_6, x(0.0), y(69.0), ORNATE_6[2] * sc, ORNATE_6[3] * sc, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            let ts = lerp(3.0, 1.1, ramp(t, 0.0, 250.0)) * 0.94;
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 1.0);
            cell(fg, *gang_sheet, *gang, x(0.0) + jx * sc, y(0.0) + jy * sc, gang[2] * ts * sc, gang[3] * ts * sc, 0.0, 0.0, false, false, ramp(t, 0.0, 250.0));
            let ms = lerp(3.0, 1.1, ramp(t, 500.0, 250.0));
            let (jx, jy) = jitter(t, 750.0, 250.0, 8.0, 2.0);
            giant(fg, f, name, true, x(0.0) + jx * sc, y(40.0) + jy * sc, 24.8 * ms * sc, ramp(t, 500.0, 250.0));
            let ss = lerp(3.0, 1.1, ramp(t, 1000.0, 250.0));
            let (jx, jy) = jitter(t, 1250.0, 250.0, 8.0, 3.0);
            giant(fg, f, title, false, x(0.0) + jx * sc, y(78.0) + jy * sc, 28.8 * ss * sc, ramp(t, 1000.0, 250.0));
            if let Some(b) = body {
                b.draw(fg, f.thin, x(0.0), y(135.0), 30.0 * sc * BODY_BOOST, ramp(t, 1750.0, 250.0));
            }
            cont.draw(fg, f.thin, x(0.0), y(180.0), 28.0 * sc, ramp(t, 2000.0, 250.0));
            let k = ramp(t, 2100.0, 250.0);
            if t >= 2100.0 {
                cell(bg, S15, ORNATE_3, x(0.0), y(194.0), ORNATE_3[2] * sc, ORNATE_3[3] * sc, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
        }
        Screen::Unlock { title, name, .. } => {
            let cy = 360.0 - 220.0;
            let y = |dy: f32| (cy + dy) * sc;
            let x = |dx: f32| cx + dx * sc;
            if t >= 150.0 {
                pair(bg, S15, ORNATE_4, x(0.0), 150.0 * sc, y(-5.0), sc, ramp(t, 150.0, 350.0), 1.0);
            }
            let ts = lerp(4.5, 1.5, ramp(t, 0.0, 250.0));
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 4.0);
            giant(fg, f, title, true, x(jx), y(jy), 24.0 * ts * sc, ramp(t, 0.0, 250.0));
            let img_cy = y(35.0) + 128.0 * sc;
            if t >= 500.0 {
                let k = ramp(t, 500.0, 300.0);
                let half = STARBURST[2] * sc * 1.25;
                for (fx, fy) in [(false, false), (true, false), (false, true), (true, true)] {
                    let qx = if fx { x(0.0) + half * 0.5 } else { x(0.0) - half * 0.5 };
                    let qy = if fy { img_cy + half * 0.5 } else { img_cy - half * 0.5 };
                    cell(bg, S15, STARBURST, qx, qy, half * k.max(0.01), half * k.max(0.01), 0.0, 0.0, fx, fy, 0.9 * k);
                }
                let is = if t < 800.0 { lerp(0.0, 1.3, k) } else { lerp(1.3, 1.0, ramp(t, 800.0, 150.0)) };
                let sz = 256.0 * is * sc;
                if sz > 0.5 {
                    let mut p = UiQuad::solid(x(0.0) - sz * 0.5, img_cy - sz * 0.5, sz, sz, [1.0, 1.0, 1.0, ramp(t, 500.0, 100.0)]);
                    p.texture = Some("pic".into()); // resolved by the picture pak (its only texture)
                    pic.push(p);
                }
            }
            let disp_y = y(35.0) + (256.0 + 32.0) * sc;
            let ds = lerp(3.9, 1.3, ramp(t, 850.0, 250.0));
            let (jx, jy) = jitter(t, 1100.0, 250.0, 8.0, 5.0);
            giant(fg, f, name, false, x(jx), disp_y + jy * sc, 23.8 * ds * sc, ramp(t, 850.0, 250.0));
            if t >= 1100.0 {
                pair(bg, S15, ORNATE_5, x(0.0), 175.0 * sc, disp_y + 34.0 * sc, sc, ramp(t, 1100.0, 250.0), 1.0);
            }
            let line_h = 30.0 * sc * BODY_BOOST;
            let mut last = disp_y + 47.0 * sc;
            if let Some(b) = body {
                last = b.draw(fg, f.thin, x(0.0), disp_y + 47.0 * sc + 2.0, line_h, ramp(t, 1100.0, 250.0));
            }
            let cy2 = last + 52.0 * sc;
            cont.draw(fg, f.thin, x(0.0), cy2, line_h, ramp(t, 1600.0, 250.0));
            let k = ramp(t, 1850.0, 250.0);
            if t >= 1850.0 {
                cell(bg, S15, ORNATE_3, x(0.0), cy2 + 14.0 * sc, ORNATE_3[2] * sc, ORNATE_3[3] * sc, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 0.85);
            }
        }
    }
}

/// Show MISSION COMPLETED + one UNLOCKED screen per unlock (blocking, Cross / Start to go on).
/// false = nothing shown (no hud.pak fonts / comp.pak / RAM): the caller shows its old text.
pub fn show(renderer: &mut Renderer, done: &Done) -> bool {
    let (f0, m0) = free_kib();
    let shown = show_inner(renderer, done, None, None, f0, m0);
    let (f2, m2) = free_kib();
    log(&format!("comp: closed (shown {shown}), free {f2} KiB, largest {m2} KiB (before {f0} / {m0})"));
    shown
}

/// s18 miss18: the retail MISSION FAILED screen ('SG Failure') for `mission` with the failure reason `reason`
/// (retail help text, e.g. "You ran away."; empty = none). Blocking, Cross / Start to go on; false = not shown.
pub fn show_failed(renderer: &mut Renderer, mission: &str, reason: &str) -> bool {
    let (f0, m0) = free_kib();
    let done = Done { mission, cash: 0, respect: 0, unlocks: &[] };
    let shown = show_inner(renderer, &done, Some(reason), None, f0, m0);
    let (f2, m2) = free_kib();
    log(&format!("comp: failure screen closed (shown {shown}), free {f2} KiB, largest {m2} KiB (before {f0} / {m0})"));
    shown
}

/// s18 miss18 (for act18): `show` with the big name + the second line given (activities: e.g. 'PROJECTS HITMAN' /
/// ACTIVITY_SUCCESS_SUB_TEXT) instead of MSN_<mission>_DISPLAY_NAME / MISSION COMPLETED.
pub fn show_titled(renderer: &mut Renderer, done: &Done, name: &str, title: &str) -> bool {
    let (f0, m0) = free_kib();
    let shown = show_inner(renderer, done, None, Some((name, title)), f0, m0);
    let (f2, m2) = free_kib();
    log(&format!("comp: closed (shown {shown}), free {f2} KiB, largest {m2} KiB (before {f0} / {m0})"));
    shown
}

/// s18 miss18 (for act18): the failure screen with the big name + second line given (e.g. ACTIVITY_FAILURE_SUB_TEXT).
pub fn show_failed_titled(renderer: &mut Renderer, mission: &str, name: &str, title: &str, reason: &str) -> bool {
    let (f0, m0) = free_kib();
    let done = Done { mission, cash: 0, respect: 0, unlocks: &[] };
    let shown = show_inner(renderer, &done, Some(reason), Some((name, title)), f0, m0);
    let (f2, m2) = free_kib();
    log(&format!("comp: failure screen closed (shown {shown}), free {f2} KiB, largest {m2} KiB (before {f0} / {m0})"));
    shown
}

fn show_inner(renderer: &mut Renderer, done: &Done, fail: Option<&str>, over: Option<(&str, &str)>, f0: usize, m0: usize) -> bool {
    log(&format!("comp: {} cash {} respect {} unlocks {:?}, free {f0} KiB, largest {m0} KiB", done.mission, done.cash, done.respect, done.unlocks));
    let ui = unsafe { (*UI.0.get()).as_ref() };
    let Some(ui) = ui else {
        log("comp: no hud.pak registered (set_ui) - old text");
        return false;
    };
    let (Some(thin), Some(gold), Some(silver)) = (font(ui, "px_thin.vf3_xbox2"), font(ui, "px_giantvar2.vf3_xbox2"), font(ui, "px_giantvar.vf3_xbox2")) else {
        log("comp: hud.pak has no giant / thin fonts - old text");
        return false;
    };
    let fonts = Fonts { thin, gold, silver, outline: font(ui, "px_giantout.vf3_xbox2") };
    if m0 * 1024 < NEED_LARGEST {
        log(&format!("comp: largest free block {m0} KiB < {} KiB - old text", NEED_LARGEST / 1024));
        return false;
    }
    let Some(pak) = Pak::open() else {
        log("comp: comp.pak missing or unreadable - old text");
        return false;
    };
    let s = |k: &str, d: &str| String::from(pak.string(k).filter(|v| !v.is_empty()).unwrap_or(d));
    let key = format!("MSN_{}_DISPLAY_NAME", done.mission.to_ascii_uppercase());
    let name = over.map_or_else(|| s(&key, done.mission), |o| String::from(o.0)).to_uppercase(); // s18 miss18: over
    let (gang_sheet, gang) = gang_cell(done.mission);
    let mut screens: Vec<Screen> = Vec::new();
    if fail.is_some() {
        // s18 miss18: MISSION_FAILURE_SUB_TEXT (not in comp17's comp.pak key list: the retail text built in)
        let title = over.map_or_else(|| s("MISSION_FAILURE_SUB_TEXT", "MISSION FAILED"), |o| String::from(o.1)).to_uppercase();
        screens.push(Screen::Failed { gang, gang_sheet, name: name.clone(), title });
    } else {
    screens.push(Screen::Complete {
        gang,
        gang_sheet,
        name,
        title: over.map_or_else(|| s("MISSION_SUCCESS_SUB_TEXT", "MISSION COMPLETED"), |o| String::from(o.1)).to_uppercase(), // s18 miss18: over
        cash_label: s("SUCCESS_CASH_TEXT", "CASH").to_uppercase(),
        respect_label: s("SUCCESS_RESPECT_TEXT", "RESPECT").to_uppercase(),
        cash: done.cash,
        respect: done.respect,
    });
    }
    for u in done.unlocks {
        let (dn, desc, picture) = pak.unlockable(u).unwrap_or(("", "", "lock-misc_mission"));
        screens.push(Screen::Unlock {
            title: s("UNLOCKABLE_TITLE_CAPS", "UNLOCKED").to_uppercase(),
            name: String::from(if dn.is_empty() { u } else { dn }).to_uppercase(),
            desc: String::from(desc),
            picture: String::from(if picture.is_empty() { "lock-misc_mission" } else { picture }),
        });
    }
    let cont_text = s("HUD_CONTINUE_TEXT", "Press %s to continue.");
    let cont_text = if cont_text.contains("%s") { cont_text } else { String::from("Press %s to continue.") };
    let sc = 272.0 / 720.0;
    let cont = Body::new(fonts.thin, &cont_text, 23.0 * sc * BODY_BOOST, 600.0 * sc);
    let mut draw = UiDraw::with_capacity(3072);
    let mut bg: Vec<UiQuad> = Vec::with_capacity(96);
    let mut picq: Vec<UiQuad> = Vec::with_capacity(2);
    let mut fg: Vec<UiQuad> = Vec::with_capacity(256);
    let (f1, m1) = free_kib();
    log(&format!("comp: open, {} screens, free {f1} KiB, largest {m1} KiB", screens.len()));
    let buttons = || {
        let mut pad = SceCtrlData::default();
        unsafe { sceCtrlPeekBufferPositive(&mut pad, 1) };
        pad.buttons
    };
    let mut prev = buttons();
    for (n, scr) in screens.iter().enumerate() {
        let (picture, body) = match scr {
            Screen::Unlock { picture, desc, .. } => {
                let p = pak.picture(picture);
                if p.is_none() {
                    log(&format!("comp: picture {picture} not in comp.pak"));
                }
                (p, Some(Body::new(fonts.thin, desc, 25.0 * 0.9 * sc * BODY_BOOST, 470.0 * sc)))
            }
            Screen::Complete { .. } => (None, None),
            Screen::Failed { .. } => (None, fail.filter(|r| !r.is_empty()).map(|r| Body::new(fonts.thin, r, 25.0 * 0.9 * sc * BODY_BOOST, 600.0 * sc))),
        };
        // the picture pak's only texture answers to "pic"
        let pic_pak = picture.map(|mut p| {
            if let Some(t) = p.textures.first_mut() {
                t.name = String::from("pic");
            }
            p
        });
        let (fs, ms) = free_kib();
        log(&format!("comp: screen {n} ({}) free {fs} KiB, largest {ms} KiB", if pic_pak.is_some() { "picture" } else { "text" }));
        let wait = continue_at(scr);
        let t0 = now_us();
        let mut frames = 0u32;
        let mut shot = 0u32;
        loop {
            let t = (now_us() - t0) as f32 / 1e6;
            let held = buttons();
            let pressed = held & !prev;
            prev = held;
            let go = t >= wait && (pressed.contains(CtrlButtons::CROSS) || pressed.contains(CtrlButtons::START));
            let qa_go = QA && t >= wait + QA_PRESS_AFTER;
            if go || qa_go || t > 600.0 {
                log(&format!("comp: screen {n} continue at {t:.2} s ({frames} frames{})", if qa_go { ", QA" } else { "" }));
                break;
            }
            bg.clear();
            picq.clear();
            fg.clear();
            build(scr, t, &fonts, body.as_ref(), &cont, &mut bg, &mut picq, &mut fg);
            let shown = renderer.frame_2d(0xff00_0000, || unsafe {
                draw.draw(Some(ui), &bg);
                if let Some(p) = pic_pak.as_ref() {
                    draw.draw(Some(p), &picq);
                }
                draw.draw(Some(ui), &fg);
            });
            unsafe { sceDisplayWaitVblankStart() };
            frames += 1;
            // QA: one shot mid-animation, one with the prompt up
            if QA && ((shot == 0 && t >= 0.9) || (shot == 1 && t >= wait + 0.5)) {
                shot += 1;
                let path = if fail.is_some() { format!("ms0:/PSP/stilwater-qa-fail-{}{shot}.bmp\0", done.mission) } else { format!("ms0:/PSP/stilwater-qa-comp-{}-{n}{shot}.bmp\0", done.mission) /* s21 story21: per mission (s19 sheet mixed tss01/tss01a unlock shots into tss02) */ };
                if let Ok(c) = core::ffi::CStr::from_bytes_with_nul(path.as_bytes()) {
                    unsafe { renderer.capture(c, shown) };
                }
                let (f, m) = free_kib();
                log(&format!("comp: QA shot comp{n}{shot} at {t:.2} s, quads {}+{}+{}, free {f} KiB, largest {m} KiB", bg.len(), picq.len(), fg.len()));
            }
        }
    }
    let _ = (f0, draw, pak);
    true
}
