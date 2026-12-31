// SPDX-License-Identifier: Apache-2.0
//! PSP front end: the SR1 boot flow and main menu, then the new-game
//! intro cutscene with its soundtrack (the creator follows in console.rs). Ported from the desktop
//! `stilwater/crates/stilwater/src/frontend.rs` (menu6 / menu11 / front14) and app.rs:
//!
//! * boot: the retail THQ and Volition logo movies with their audio (boot_logos.rs, front14),
//!   then the legal / loading art (startup_loading.tga) and the title (interface-startup.tga,
//!   logo, PRESS START) - the desktop's STILWATER_OLD_BOOT path, kept because the brief asks
//!   for it (the desktop's default retail_boot() goes from the logos straight to the menu);
//! * main menu over the retail backdrop movie SR_nite_01.bik (menu_movie.rs, menu11) with the
//!   7 retail items (MAIN_ITEMS), the hud_sheet_15 logo / swirls, hud_sheet_13 fleurs, the
//!   0.81 black panel and the gold gradient selection bar (metrics from the desktop's
//!   1920x1080 reference, scaled up for 480x272: panel/text x0.45, logo x0.30 - PSP choice,
//!   the desktop scale 0.25 makes the text unreadable);
//! * SYS_FE_MUSIC (first track, desktop picks at random) on title / main / options, the
//!   SYS_MENU_SCROLL / _SELECT / _BACK sounds (sfx.rs menu_key);
//! * NEW GAME: the cutscene the desktop new game plays (app.rs StartGame -> "tss_intro"),
//!   pre-rendered by the desktop exe (12.5 fps, 480x212, tools/video) with the CUTSCENES
//!   soundtrack (CUT_TSS_INTRO_V3_0..3 mixed), Start / Cross skips; then `creator::run`.
//!   NOTE: retail / desktop order is creator -> tss_intro; the brief asked for cutscene ->
//!   creator (console.rs runs the creator after this returns).
//!
//! Everything here is freed when `run` returns (only the audio thread, ~90 KB, stays).

use alloc::{format, string::String, vec::Vec};
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::graphics::Renderer;
use crate::sr_ui::{self, Align, FontAtlas, UiQuad};
use crate::ui::{UiDraw, UiPak};
use crate::video::Video;

const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// FE data folder next to the EBOOT (relative paths = the EBOOT's folder).
const DIR: &str = "fe/";

const MAIN_ITEMS: [&str; 7] = ["NEW GAME", "LOAD GAME", "XBOX LIVE", "SYSTEM LINK", "OPTIONS", "DOWNLOADABLE CONTENT", "EXTRAS"];
/// Desktop frontend.rs NOT_AVAILABLE.
const NOT_AVAILABLE: &str = "No Options Available";
/// GUESSED text.
const NO_SAVES: &str = "No Saved Games";
/// s18 save18: the save file(s) could not be read (GUESSED text)
const DAMAGED: &str = "The saved game is damaged";

const LOGO_TEXTURE: &str = "hud_sheet_15.tga";
const ORN_TEXTURE: &str = "hud_sheet_13.tga";
const FONT: &str = "px_thin.vf3_xbox2";

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const ITEM_GREY: [f32; 4] = [0.31, 0.31, 0.31, 1.0];
const LIGHT: [f32; 4] = [0.78, 0.78, 0.78, 1.0];
/// Panel black 0.81 (the desktop's gamma-space capture value; the PSP blends in gamma space).
const PANEL: [f32; 4] = [0.0, 0.0, 0.0, 0.81];
const GOLD_L: [f32; 3] = [0.761, 0.667, 0.353];
const GOLD_M: [f32; 3] = [0.686, 0.510, 0.082];
const GOLD_R: [f32; 3] = [0.580, 0.384, 0.012];

// desktop reference metrics (1920x1080)
const PANEL_X: f32 = 709.0;
const PANEL_W: f32 = 504.0;
const ROW_PITCH: f32 = 41.67;
const MAIN_FIRST_ROW: f32 = 498.5;
const CAP_ITEM: f32 = 19.0;
const CAP_SELECTED: f32 = 24.0;
/// PSP mapping of the reference: panel / list scale and where the panel top lands.
const K: f32 = 0.45;
const PANEL_TOP_Y: f32 = 88.0;
/// Logo: reference rect (395,198,1130,219) at x0.30, centred, top at 8 px.
const K_LOGO: f32 = 0.30;

fn atlas(x: f32, y: f32, w: f32, h: f32) -> [f32; 4] {
    [x / 640.0, y / 427.0, (x + w) / 640.0, (y + h) / 427.0]
}

pub fn log(text: &str) {
    if crate::log35::push(text) {
        return; // s35 look35
    }
    unsafe {
        let fd = sceIoOpen(c"ms0:/PSP/stilwater-log.txt".as_ptr().cast(), IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::APPEND, 0o666);
        if fd.0 >= 0 {
            sceIoWrite(fd, text.as_ptr().cast(), text.len());
            sceIoWrite(fd, b"\n".as_ptr().cast(), 1);
            sceIoClose(fd);
        }
    }
}

fn free_kib() -> (usize, usize) {
    unsafe { (sceKernelTotalFreeMemSize() / 1024, sceKernelMaxFreeMemSize() / 1024) }
}

fn now_us() -> u64 {
    unsafe { sceKernelGetSystemTimeWide() as u64 }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Logo(usize),
    Legal,
    Title,
    Main,
    Options,
}

/// Quads in screen pixels with the desktop Painter helpers (reference -> PSP mapping per call).
struct Painter<'a> {
    q: Vec<UiQuad>,
    font: Option<&'a FontAtlas>,
}

impl<'a> Painter<'a> {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        self.q.push(UiQuad::solid(x, y, w, h, c));
    }
    fn tex(&mut self, tex: &str, x: f32, y: f32, w: f32, h: f32, uv: [f32; 4], flip_x: bool, flip_y: bool, c: [f32; 4]) {
        let mut q = UiQuad::solid(x, y, w, h, c);
        let [mut u0, mut v0, mut u1, mut v1] = uv;
        if flip_x {
            core::mem::swap(&mut u0, &mut u1);
        }
        if flip_y {
            core::mem::swap(&mut v0, &mut v1);
        }
        q.texture = Some(tex.into()); // s16 act16: inline TexName
        q.uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        self.q.push(q);
    }
    /// Cell height in px for a cap height (px_thin caps are ~0.68 of the cell, menu.rs).
    fn px(cap: f32) -> f32 {
        cap / 0.68
    }
    fn text_w(&self, t: &str, cap: f32) -> f32 {
        self.font.map_or(0.0, |f| f.font.measure(t) * Self::px(cap) / f.font.height().max(1) as f32)
    }
    /// Text with its capitals centred on `cy`; align -1 left, 0 centre, 1 right.
    fn text(&mut self, t: &str, x: f32, cy: f32, cap: f32, c: [f32; 4], align: i32) {
        let Some(f) = self.font else { return };
        let px = Self::px(cap);
        let x0 = x - self.text_w(t, cap) * (align + 1) as f32 * 0.5;
        sr_ui::text(&mut self.q, f, t, x0, cy - px * 0.56, px, c, Align::Left);
    }
    fn gold_bar(&mut self, x: f32, y: f32, w: f32, h: f32) {
        const N: usize = 24;
        for i in 0..N {
            let t = (i as f32 + 0.5) / N as f32;
            let (a, b, k) = if t < 0.5 { (GOLD_L, GOLD_M, t * 2.0) } else { (GOLD_M, GOLD_R, t * 2.0 - 1.0) };
            let c = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, 1.0];
            self.rect(x + w * i as f32 / N as f32, y, w / N as f32 + 0.6, h, c);
        }
    }
}

/// Reference (1920x1080) -> PSP for the menu panel / list.
fn px_x(x: f32) -> f32 {
    240.0 + (x - 960.0) * K
}
fn px_y(y: f32) -> f32 {
    PANEL_TOP_Y + (y - (MAIN_FIRST_ROW - 53.5)) * K
}

struct Menu {
    screen: Screen,
    cursor: usize,
    dialog: Option<&'static str>,
    /// s18 save18: what LOAD GAME finds (probed on entering the main menu) + the 'load?' dialog summary
    save: crate::save::Probe,
    load_ask: Option<String>,
    music: f32,
    sfx: f32,
    t: f32,
}

impl Menu {
    fn logo(&self, p: &mut Painter, have: bool) {
        let (w, h) = (1130.0 * K_LOGO, 219.0 * K_LOGO);
        if have {
            p.tex(LOGO_TEXTURE, 240.0 - w * 0.5, 8.0, w, h, atlas(5.0, 2.0, 631.0, 122.0), false, false, WHITE);
        } else {
            p.text("SAINTS ROW", 240.0, 40.0, 24.0, WHITE, 0);
        }
    }

    /// Desktop ornaments(): hud_sheet_15 swirl left, mirrored right (reference placement).
    fn ornaments(&self, p: &mut Painter, top: f32) {
        let uv = atlas(0.0, 190.0, 175.0, 128.0);
        let y = px_y(top - 43.0);
        p.tex(LOGO_TEXTURE, px_x(575.0), y, 262.0 * K, 192.0 * K, uv, false, false, WHITE);
        p.tex(LOGO_TEXTURE, px_x(1920.0 - 575.0 - 262.0), y, 262.0 * K, 192.0 * K, uv, true, false, WHITE);
    }

    /// Desktop ornaments_over(): hud_sheet_13 fleur dividers over the panel edges.
    fn fleurs(&self, p: &mut Painter, top: f32, bottom: f32) {
        let uv = [3.0 / 512.0, 24.0 / 512.0, 259.0 / 512.0, 58.0 / 512.0];
        p.tex(ORN_TEXTURE, px_x(768.0), px_y(top - 33.0), 382.0 * K, 50.0 * K, uv, false, false, WHITE);
        p.tex(ORN_TEXTURE, px_x(768.0), px_y(bottom - 16.0), 382.0 * K, 50.0 * K, uv, false, true, WHITE);
    }

    fn rows(&self) -> Vec<String> {
        match self.screen {
            Screen::Options => alloc::vec![format!("Music Volume  {:.0}%", self.music * 100.0), format!("Effects Volume  {:.0}%", self.sfx * 100.0), String::from("Back")],
            _ => MAIN_ITEMS.iter().map(|s| String::from(*s)).collect(),
        }
    }

    /// Main-menu style centred list in the panel (desktop centred_list), with the ornaments.
    fn list(&self, p: &mut Painter, rows: &[String]) {
        let first = MAIN_FIRST_ROW;
        let top = first - 53.5;
        let bottom = first + (rows.len().max(1) - 1) as f32 * ROW_PITCH + 57.5;
        self.ornaments(p, top);
        p.rect(px_x(PANEL_X), px_y(top), PANEL_W * K, (bottom - top) * K, PANEL);
        for (i, r) in rows.iter().enumerate() {
            let c = first + i as f32 * ROW_PITCH;
            if i == self.cursor {
                p.gold_bar(px_x(PANEL_X + 12.0), px_y(c - 17.5), (PANEL_W - 25.0) * K, 42.0 * K);
                p.text(r, 240.0, px_y(c + 0.5), CAP_SELECTED * K, BLACK, 0);
            } else {
                p.text(r, 240.0, px_y(c + 1.5), CAP_ITEM * K, ITEM_GREY, 0);
            }
        }
        self.fleurs(p, top, bottom);
    }

    fn hints(&self, p: &mut Painter, back: bool) {
        // PSP legend (desktop hint_glyphs shows the Xbox buttons)
        let t = if back { "X Select    O Back" } else { "X Select" };
        p.text(t, 470.0, 262.0, 6.5, LIGHT, 1);
    }

    /// s18 save18: LOAD GAME? dialog (summary line, X Load / O Back)
    fn dialog_load(&self, p: &mut Painter, summary: &str) {
        p.rect(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, 0.5]);
        p.rect(90.0, 98.0, 300.0, 76.0, [0.0, 0.0, 0.0, 0.92]);
        p.gold_bar(90.0, 98.0, 300.0, 2.0);
        p.gold_bar(90.0, 172.0, 300.0, 2.0);
        p.text("LOAD GAME?", 240.0, 116.0, 9.0, WHITE, 0);
        p.text(summary, 240.0, 136.0, 7.0, LIGHT, 0);
        p.text("X Load    O Back", 240.0, 158.0, 7.0, LIGHT, 0);
    }

    fn dialog(&self, p: &mut Painter, text: &str) {
        p.rect(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, 0.5]);
        p.rect(110.0, 106.0, 260.0, 60.0, [0.0, 0.0, 0.0, 0.92]);
        p.gold_bar(110.0, 106.0, 260.0, 2.0);
        p.gold_bar(110.0, 164.0, 260.0, 2.0);
        p.text(text, 240.0, 128.0, 9.0, WHITE, 0);
        p.text("X OK", 240.0, 152.0, 7.0, LIGHT, 0);
    }
}

/// Scripted pad for QA builds: (frame in the current screen) -> buttons.
fn qa_pad(screen: Screen, f: u32, cursor: usize, dialog: bool, cutscene: bool, visit: u32) -> CtrlButtons {
    let mut b = CtrlButtons::empty();
    if cutscene {
        // let the intro play ~20 s (shots at 3 s / 10 s / 18 s), then skip it
        if f == 1260 {
            b |= CtrlButtons::START;
        }
        return b;
    }
    match screen {
        Screen::Logo(0) if f == 40 => b |= CtrlButtons::CROSS,
        Screen::Title if f == 60 => b |= CtrlButtons::START,
        Screen::Main if visit > 1 => {
            // back from OPTIONS: NEW GAME (cursor is on row 0 after a screen change)
            if f == 40 {
                b |= if cursor == 0 { CtrlButtons::CROSS } else { CtrlButtons::UP };
            }
        }
        Screen::Main => {
            // down, down (shot), up, up, OPTIONS row via down x4, open, back, then NEW GAME
            match f {
                60 | 80 => b |= CtrlButtons::DOWN,
                110 if dialog => b |= CtrlButtons::CROSS,
                130 | 150 => b |= CtrlButtons::UP,
                170 | 180 | 190 | 200 => b |= CtrlButtons::DOWN,
                230 if cursor == 4 => b |= CtrlButtons::CROSS,
                _ => {}
            }
            if f == 100 && cursor == 2 {
                b |= CtrlButtons::CROSS; // XBOX LIVE -> notice dialog
            }
            if f >= 400 && f % 20 == 0 {
                b |= if cursor == 0 { CtrlButtons::CROSS } else { CtrlButtons::UP };
            }
        }
        Screen::Options => {
            if f == 40 {
                b |= CtrlButtons::RIGHT;
            }
            if f == 70 {
                b |= CtrlButtons::CIRCLE;
            }
        }
        _ => {}
    }
    b
}

fn qa_shot(renderer: &mut Renderer, shown: u32, n: u32, what: &str) {
    if !QA {
        return;
    }
    let path = format!("ms0:/PSP/stilwater-menu{n}.bmp\0");
    let c = core::ffi::CStr::from_bytes_with_nul(path.as_bytes()).unwrap();
    unsafe { renderer.capture(c, shown) };
    let (f, m) = free_kib();
    log(&format!("fe shot {n}: {what}, free {f} KiB (largest {m} KiB)"));
}

struct Pad {
    prev: CtrlButtons,
}
impl Pad {
    fn poll(&mut self, qa: Option<CtrlButtons>) -> CtrlButtons {
        let mut pad = SceCtrlData::default();
        unsafe { sceCtrlPeekBufferPositive(&mut pad, 1) };
        let mut held = pad.buttons;
        // the nub as a d-pad for the menus
        if pad.ly < 40 {
            held |= CtrlButtons::UP;
        } else if pad.ly > 216 {
            held |= CtrlButtons::DOWN;
        }
        if let Some(q) = qa {
            held = q;
        }
        let pressed = held & !self.prev;
        self.prev = held;
        pressed
    }
}

/// Front end: boot -> main menu -> NEW GAME. console.rs then runs the creator and
/// `play_intro` (retail order: creator, then the tss_intro cutscene).
pub fn run(renderer: &mut Renderer) {
    let (f0, m0) = free_kib();
    log(&format!("fe: start, free {f0} KiB (largest {m0} KiB)"));
    let audio_ok = crate::audio::init();
    let sfx_scroll = crate::audio::load_sfx("fe/sfx_scroll.pcm");
    let sfx_select = crate::audio::load_sfx("fe/sfx_select.pcm");
    let sfx_back = crate::audio::load_sfx("fe/sfx_back.pcm");
    let ui_pak = UiPak::open();
    let font = ui_pak.as_ref().and_then(|p| p.font(FONT));
    let have_logo = ui_pak.as_ref().is_some_and(|p| p.find(LOGO_TEXTURE).is_some());
    let mut ui_draw = UiDraw::new();
    let (f1, _) = free_kib();
    log(&format!("fe: audio {audio_ok}, hud.pak {}, font {}, sfx {} {} {} samples, free {f1} KiB", ui_pak.is_some(), font.is_some(), sfx_scroll.len(), sfx_select.len(), sfx_back.len()));

    let mut menu = Menu { screen: Screen::Logo(0), cursor: 0, dialog: None, save: crate::save::Probe::None, load_ask: None, music: 0.8, sfx: 1.0, t: 0.0 }; // s18 save18: save / load_ask
    let mut pad = Pad { prev: CtrlButtons::empty() };
    let mut video: Option<Video> = None;
    let mut entered = true;
    let mut screen_frames = 0u32;
    let mut screen_t0 = now_us();
    let mut music_on = false;
    let mut shot = 1u32;
    let mut last = now_us();
    let mut quads: Vec<UiQuad> = Vec::with_capacity(256);
    let mut main_visits = 0u32;
    let mut fade_out: Option<f32> = None; // NEW GAME: fade to black, then the cutscene
    let logos = ["logo_thq_hd", "logo_volition_hd"];
    loop {
        let now = now_us();
        let dt = ((now - last) as f32 / 1e6).min(0.1);
        last = now;
        menu.t += dt;
        if entered {
            entered = false;
            screen_frames = 0;
            screen_t0 = now;
            menu.cursor = 0;
            if menu.screen == Screen::Main {
                main_visits += 1;
                // s18 save18: a readable save -> the cursor starts on LOAD GAME (retail 'continue' habit)
                menu.save = crate::save::probe();
                if matches!(menu.save, crate::save::Probe::Valid(_)) && (!QA || crate::save::QA_SAVE) {
                    menu.cursor = 1;
                }
            }
            video = None; // free the old one first
            video = match menu.screen {
                Screen::Logo(i) => Video::open(&format!("{DIR}{}.swp", logos[i])),
                Screen::Legal => Video::open("fe/legal.swp"),
                Screen::Title => Video::open("fe/title.swp"),
                Screen::Main | Screen::Options => Video::open("fe/sr_nite_01.swp"),
            };
            match menu.screen {
                Screen::Logo(i) => crate::audio::play_stream(&format!("{DIR}{}.pcm", logos[i]), false),
                Screen::Legal => crate::audio::stop_stream(),
                _ => {}
            }
            // SYS_FE_MUSIC on title / main / options (desktop fe_music_wanted)
            let want = matches!(menu.screen, Screen::Title | Screen::Main | Screen::Options);
            if want && !music_on {
                crate::audio::play_stream("fe/menu_music.pcm", true);
                crate::audio::set_stream_volume(menu.music);
                music_on = true;
            }
            let (f, m) = free_kib();
            log(&format!("fe: screen {:?}, video {}, free {f} KiB (largest {m} KiB)", menu.screen, video.as_ref().map_or(0, |v| v.frames)));
        }
        let qa = QA.then(|| crate::save::qa_fe(menu.screen == Screen::Main, screen_frames, menu.cursor).unwrap_or_else(|| qa_pad(menu.screen, screen_frames, menu.cursor, menu.dialog.is_some(), false, main_visits))); // s18 save18: QA_SAVE phases 2/3
        let pressed = pad.poll(qa);
        let accept = pressed.contains(CtrlButtons::CROSS) || pressed.contains(CtrlButtons::START);
        let back = pressed.contains(CtrlButtons::CIRCLE);
        let elapsed = now - screen_t0;
        // ---- input / screen logic ----
        if fade_out.is_none() {
            if menu.load_ask.is_some() {
                // s18 save18: LOAD GAME? X loads, O back
                if pressed.contains(CtrlButtons::CROSS) {
                    menu.load_ask = None;
                    crate::audio::play_sfx(sfx_select);
                    if crate::save::begin_load() {
                        fade_out = Some(0.0);
                    } else {
                        menu.dialog = Some(DAMAGED);
                    }
                } else if back {
                    menu.load_ask = None;
                    crate::audio::play_sfx(sfx_back);
                }
            } else if let Some(_) = menu.dialog {
                if accept || back {
                    menu.dialog = None;
                    crate::audio::play_sfx(sfx_select);
                }
            } else {
                match menu.screen {
                    Screen::Logo(i) => {
                        // the logo's own audio is the clock (front14 plays the Bink audio with it)
                        let done = video.as_ref().map_or(true, |v| elapsed > v.duration_us() + 300_000) || (crate::audio::stream_finished() && elapsed > 1_000_000);
                        if accept || done || elapsed > 10_000_000 {
                            log(&format!("fe: logo {i} ends at {:.2} s (skip {accept}, audio {:.2} s, finished {})", elapsed as f32 / 1e6, crate::audio::stream_seconds(), crate::audio::stream_finished()));
                            crate::audio::stop_stream();
                            menu.screen = if i == 0 { Screen::Logo(1) } else { Screen::Legal };
                            entered = true;
                        }
                    }
                    Screen::Legal => {
                        if accept || elapsed > 2_500_000 {
                            menu.screen = Screen::Title;
                            entered = true;
                        }
                    }
                    Screen::Title => {
                        if accept {
                            crate::audio::play_sfx(sfx_select);
                            menu.screen = Screen::Main;
                            entered = true;
                        }
                    }
                    Screen::Main | Screen::Options => {
                        let n = menu.rows().len();
                        if pressed.contains(CtrlButtons::UP) {
                            menu.cursor = (menu.cursor + n - 1) % n;
                            crate::audio::play_sfx(sfx_scroll);
                        }
                        if pressed.contains(CtrlButtons::DOWN) {
                            menu.cursor = (menu.cursor + 1) % n;
                            crate::audio::play_sfx(sfx_scroll);
                        }
                        let lr = (pressed.contains(CtrlButtons::RIGHT) as i32) - (pressed.contains(CtrlButtons::LEFT) as i32);
                        if menu.screen == Screen::Options && lr != 0 && menu.cursor < 2 {
                            let v = if menu.cursor == 0 { &mut menu.music } else { &mut menu.sfx };
                            *v = (*v + lr as f32 * 0.1).clamp(0.0, 1.0);
                            crate::audio::set_stream_volume(menu.music);
                            crate::audio::set_sfx_volume(menu.sfx);
                            crate::audio::play_sfx(sfx_scroll);
                        }
                        if back {
                            crate::audio::play_sfx(sfx_back);
                            menu.screen = if menu.screen == Screen::Options { Screen::Main } else { Screen::Title };
                            entered = true;
                        } else if pressed.contains(CtrlButtons::CROSS) {
                            crate::audio::play_sfx(sfx_select);
                            match (menu.screen, menu.cursor) {
                                (Screen::Main, 0) => {
                                    crate::save::new_game(); // s18 save18: fresh progress + default outfit
                                    fade_out = Some(0.0);
                                }
                                (Screen::Main, 1) => match &menu.save {
                                    // s18 save18
                                    crate::save::Probe::Valid(sum) => menu.load_ask = Some(sum.clone()),
                                    crate::save::Probe::Damaged => menu.dialog = Some(DAMAGED),
                                    crate::save::Probe::None => menu.dialog = Some(NO_SAVES),
                                },
                                (Screen::Main, 4) => {
                                    menu.screen = Screen::Options;
                                    entered = true;
                                }
                                (Screen::Main, _) => menu.dialog = Some(NOT_AVAILABLE),
                                (Screen::Options, 2) => {
                                    menu.screen = Screen::Main;
                                    entered = true;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        if let Some(f) = fade_out.as_mut() {
            *f += dt / 0.6;
            crate::audio::set_stream_volume(menu.music * (1.0 - *f).max(0.0));
            if *f >= 1.0 {
                break;
            }
        }
        // ---- video clock ----
        if let Some(v) = video.as_mut() {
            let clock = match menu.screen {
                Screen::Logo(_) if audio_ok && crate::audio::stream_samples() > 0 => crate::audio::stream_samples() as u64 * 1_000_000 / crate::audio::RATE as u64,
                _ => elapsed,
            };
            let target = v.frame_at(clock);
            v.seek(target, 4);
        }
        // ---- draw ----
        quads.clear();
        let mut p = Painter { q: core::mem::take(&mut quads), font: font.as_ref() };
        match menu.screen {
            Screen::Logo(_) | Screen::Legal => {}
            Screen::Title => {
                menu.logo(&mut p, have_logo);
                let a = 0.35 + 0.65 * (0.5 + 0.5 * (menu.t * 3.5).cos());
                p.text("PRESS START", 240.0, 212.0, 7.5, [1.0, 1.0, 1.0, a], 0);
            }
            Screen::Main | Screen::Options => {
                menu.logo(&mut p, have_logo);
                let rows = menu.rows();
                menu.list(&mut p, &rows);
                menu.hints(&mut p, true);
            }
        }
        if let Some(d) = menu.dialog {
            menu.dialog(&mut p, d);
        }
        if let Some(sum) = menu.load_ask.as_deref() {
            menu.dialog_load(&mut p, sum); // s18 save18
        }
        if let Some(f) = fade_out {
            p.rect(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, f.min(1.0)]);
        }
        if QA {
            p.text("TEST BUILD - scripted, ignores the pad", 4.0, 6.0, 6.0, [1.0, 0.3, 0.3, 1.0], -1);
        }
        quads = p.q;
        let pak = ui_pak.as_ref();
        let (vy, vs) = video.as_ref().map_or((0.0, 1.0), |v| ((272.0 - v.h as f32) * 0.5, 1.0));
        let shown = renderer.frame_2d(0xff00_0000, || unsafe {
            if let Some(v) = video.as_ref() {
                v.draw(0.0, vy.floor(), vs, 0xffff_ffff);
            }
            ui_draw.draw(pak, &quads);
        });
        unsafe { sceDisplayWaitVblankStart() };
        screen_frames += 1;
        if let Some(path) = crate::save::qa_fe_shot(menu.screen == Screen::Main, screen_frames) {
            unsafe { renderer.capture(path, shown) }; // s18 save18 QA_SAVE
            log(&format!("save18 QA fe shot {path:?}"));
        }
        if QA {
            let s = match (menu.screen, screen_frames) {
                (Screen::Logo(0), 30) => Some("THQ logo"),
                (Screen::Logo(1), 60) => Some("Volition logo"),
                (Screen::Legal, 30) => Some("legal / loading"),
                (Screen::Title, 50) => Some("title"),
                (Screen::Main, 50) => Some("main menu"),
                (Screen::Main, 90) => Some("main menu, cursor 2"),
                (Screen::Main, 105) => Some("not available dialog"),
                (Screen::Options, 60) => Some("options"),
                _ => None,
            };
            if let Some(what) = s {
                qa_shot(renderer, shown, shot, what);
                shot += 1;
            }
        }
    }
    crate::audio::stop_stream();
    drop(video);
    // s7: retail order = creator BEFORE tss_intro (desktop app.rs creator -> StartGame -> tss_intro):
    // console.rs runs the creator, then `play_intro`.
    let _ = &mut shot;
    crate::audio::set_stream_volume(1.0);
    let (f, m) = free_kib();
    log(&format!("fe: done, free {f} KiB (largest {m} KiB) before freeing the menu"));
}

/// The new-game intro cutscene, after the creator (console.rs).
pub fn play_intro(renderer: &mut Renderer, ui_pak: Option<&UiPak>) {
    let font = ui_pak.and_then(|p| p.font(FONT));
    let mut ui_draw = UiDraw::new();
    let mut pad = Pad { prev: CtrlButtons::empty() };
    let mut shot = 10u32;
    play_cutscene(renderer, &mut pad, &mut shot, font.as_ref(), ui_pak, &mut ui_draw);
    crate::audio::stop_stream();
    crate::audio::set_stream_volume(1.0);
    let (f, m) = free_kib();
    log(&format!("fe: intro done, free {f} KiB (largest {m} KiB)"));
}

/// The new-game intro (desktop app.rs StartGame: Cutscene::new(.., "tss_intro")), pre-rendered.
/// Clock = the soundtrack's played samples (falls back to the system clock without audio).
fn play_cutscene(renderer: &mut Renderer, pad: &mut Pad, shot: &mut u32, font: Option<&FontAtlas>, ui_pak: Option<&UiPak>, ui_draw: &mut UiDraw) {
    let Some(mut v) = Video::open("fe/tss_intro.swp") else {
        log("fe: fe/tss_intro.swp missing - no intro");
        return;
    };
    crate::audio::set_stream_volume(1.0);
    crate::audio::play_stream("fe/tss_intro.pcm", false);
    let t0 = now_us();
    let (f, m) = free_kib();
    log(&format!("fe: cutscene tss_intro {} frames {}x{}, free {f} KiB (largest {m} KiB)", v.frames, v.w, v.h));
    let mut frames = 0u32;
    let mut late = 0u32;
    let mut decode_us_max = 0u64;
    let mut quads: Vec<UiQuad> = Vec::new();
    loop {
        let qa = QA.then(|| qa_pad(Screen::Main, frames, 0, false, true, 0));
        let pressed = pad.poll(qa);
        let wall = now_us() - t0;
        let audio = crate::audio::stream_samples() as u64 * 1_000_000 / crate::audio::RATE as u64;
        let clock = if crate::audio::stream_samples() > 0 || wall < 1_000_000 { audio } else { wall };
        if (pressed.contains(CtrlButtons::START) || pressed.contains(CtrlButtons::CROSS)) && wall > 500_000 {
            log(&format!("fe: cutscene skipped at {:.2} s", clock as f32 / 1e6));
            break;
        }
        if clock >= v.duration_us() || (crate::audio::stream_finished() && wall > v.duration_us() + 2_000_000) {
            log("fe: cutscene ended");
            break;
        }
        let target = v.frame_at(clock);
        let t_dec = now_us();
        if target as i32 > v.cur + 1 {
            late += 1;
        }
        v.seek(target, 3);
        decode_us_max = decode_us_max.max(now_us() - t_dec);
        quads.clear();
        if QA {
            if let Some(f) = font {
                sr_ui::text(&mut quads, f, "TEST BUILD - scripted, ignores the pad", 4.0, 2.0, 9.0, [1.0, 0.3, 0.3, 1.0], Align::Left);
            }
        }
        let y = ((272 - v.h) / 2) as f32;
        let shown = renderer.frame_2d(0xff00_0000, || unsafe {
            v.draw(0.0, y, 1.0, 0xffff_ffff);
            ui_draw.draw(ui_pak, &quads);
        });
        unsafe { sceDisplayWaitVblankStart() };
        frames += 1;
        if QA && (frames == 180 || frames == 600 || frames == 1080) {
            log(&format!("fe: cutscene frame {} at {:.2} s (audio {:.2} s), late {late}, decode max {} us, read {} KiB, errors {}", v.cur, clock as f32 / 1e6, audio as f32 / 1e6, decode_us_max, v.bytes_read / 1024, v.errors));
            qa_shot(renderer, shown, *shot, "cutscene");
            *shot += 1;
            decode_us_max = 0;
        }
    }
    crate::audio::stop_stream();
    log(&format!("fe: cutscene stats: {frames} display frames, last video frame {}, late {late}, read {} KiB, errors {}", v.cur, v.bytes_read / 1024, v.errors));
}
