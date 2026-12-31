// SPDX-License-Identifier: Apache-2.0
//! Retail-style pause menu on the PSP: a port of the desktop pause screen
//! (stilwater pause_menu.rs front27 / map55): dark title band with the gold
//! giant-font "PAUSED", the "<L  prev  CURRENT  next  R>" tab bar, the fleur
//! panel with the gold selection bar (hud_sheet_13 / hud_sheet_15 retail cells)
//! and the pause map window. Layout is the desktop's 1280x720 reference frame,
//! fitted to 480x272. PSP-only: the legend shows PSP button shapes, and text is
//! drawn 1.35x larger (GUESSED, readability on the small screen).

use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use glam::Vec2;
use psp::sys::CtrlButtons;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::sr_ui::{self, Align, FontAtlas, MapProjection, UiQuad, rect_uv, sprites};
use crate::ui::UiPak;

const S13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const R_FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0];
const R_SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
const R_ARROW_L: [f32; 4] = [261.0, 19.0, 16.0, 21.0];
const R_ARROW_R: [f32; 4] = [279.0, 19.0, 16.0, 21.0];
const R_BAR_GOLD: [f32; 4] = [1.0, 84.0, 254.0, 9.0];
const R_BAR_GREY: [f32; 4] = [1.0, 96.0, 254.0, 8.0];
const R_KNOB: [f32; 4] = [351.0, 19.0, 11.0, 21.0];
const R_SWIRL_WIDE: [f32; 4] = [231.0, 148.0, 283.0, 87.0];
const R_SWIRL_SMALL: [f32; 4] = [516.0, 153.0, 184.0, 62.0];

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const TEXT: [f32; 4] = [0.95, 0.95, 0.95, 1.0];
const ROW_GREY: [f32; 4] = [0.36, 0.36, 0.36, 1.0];
const ROW_DIM: [f32; 4] = [0.55, 0.55, 0.55, 1.0];
/// PSP: menu text drawn larger than the desktop caps.
const TEXT_BOOST: f32 = 1.35;

pub const TABS: [&str; 3] = ["MAP", "HELP", "OPTIONS"];
const TAB_MAP: usize = 0;
const TAB_HELP: usize = 1;
const TAB_OPTIONS: usize = 2;

/// Pause map: metres across the view at zoom 1, and the zoom range.
const MAP_SPAN_M: f32 = 1500.0;
const ZOOM_MIN: f32 = 0.4;
const ZOOM_MAX: f32 = 4.0;
/// Map view window (desktop map55 VIEW55, 1280x720 reference).
const VIEW: [f32; 4] = [328.7, 178.7, 623.3, 351.3];

#[derive(Clone, Copy)]
pub struct Options {
    pub radar_rotates: bool,
    pub hud: bool,
    pub invert_camera: bool,
    /// 0..1 -> 0.5x..1.5x camera turn speed.
    pub camera_speed: f32,
    pub show_fps: bool,
    /// Performance: view distance 200 m (far) or 120 m (near), and street props on / off.
    pub view_far: bool,
    pub props: bool,
    /// s12 traf12: moving street traffic on / off
    pub traffic: bool,
    /// s14 radio14: car radio volume 0..1
    pub radio_volume: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self { radar_rotates: true, hud: true, invert_camera: false, camera_speed: 0.5, show_fps: true, view_far: true, props: true, traffic: true, radio_volume: 0.8 }
    }
}

pub enum Action {
    None,
    Resume,
    Restart,
}

pub struct Fonts {
    text: Option<FontAtlas>,
    gold: Option<FontAtlas>,
    silver: Option<FontAtlas>,
    outline: Option<FontAtlas>,
}

pub struct Pause {
    pub open: bool,
    tab: usize,
    cursor: usize,
    zoom: f32,
    centre: [f32; 2],
    pub options: Options,
    fonts: Fonts,
    textures: bool,
}

enum Row {
    Info(&'static str, &'static str),
    Toggle(&'static str, bool, &'static str, &'static str),
    Slider(&'static str, f32),
    Button(&'static str),
}

impl Pause {
    pub fn new(pak: Option<&UiPak>) -> Self {
        let f = |n: &str| pak.and_then(|p| p.font(n));
        Self {
            open: false,
            tab: TAB_MAP,
            cursor: 0,
            zoom: 1.0,
            centre: [0.0; 2],
            options: Options::default(),
            fonts: Fonts { text: f("px_thin.vf3_xbox2"), gold: f("px_giantvar2.vf3_xbox2"), silver: f("px_giantvar.vf3_xbox2"), outline: f("px_giantout.vf3_xbox2") },
            textures: pak.is_some(),
        }
    }

    pub fn show(&mut self, player: [f32; 2]) {
        self.open = true;
        self.tab = TAB_MAP;
        self.cursor = 0;
        self.zoom = 1.0;
        self.centre = player;
    }

    /// s35 map35 QA: the whole city on the map tab (wider than ZOOM_MIN)
    pub fn qa_whole_city(&mut self) {
        self.zoom = 0.25;
        self.centre = [0.0, -330.0];
    }

    fn rows(&self) -> Vec<Row> {
        let o = &self.options;
        match self.tab {
            TAB_HELP => alloc::vec![
                Row::Info("Move", "Analog nub"),
                Row::Info("Sprint", "Hold Cross"),
                Row::Info("Jump", "Square"),
                Row::Info("Weapon wheel", "Hold R + nub"),
                Row::Info("Aim (gun out)", "Hold L"),
                Row::Info("Shoot / reload", "Triangle / Circle"),
                Row::Info("Turn camera", "D-pad left / right"),
                Row::Info("Camera behind", "L / D-pad up"),
                Row::Info("Car in / out", "Triangle"),
                Row::Info("Recruit (when asked)", "D-pad up"), // s35 homie35
                Row::Info("Drive", "X gas, Square brake"),
                Row::Info("Radio station", "D-pad left / right (in a car)"), // s14 radio14
                Row::Info("Horn", "Circle (in a car)"), // s14 radio14
                Row::Info("Pause", "Start"),
            ],
            _ => alloc::vec![
                Row::Toggle("Radar", o.radar_rotates, "Rotate", "North Up"),
                Row::Toggle("HUD", o.hud, "On", "Off"),
                Row::Toggle("Invert Camera", o.invert_camera, "On", "Off"),
                Row::Slider("Camera Speed", o.camera_speed),
                Row::Toggle("Show FPS", o.show_fps, "On", "Off"),
                Row::Toggle("View Distance", o.view_far, "Far", "Near"),
                Row::Toggle("Street Props", o.props, "On", "Off"),
                Row::Toggle("Traffic", o.traffic, "On", "Off"), // s12 traf12
                Row::Slider("Radio Volume", o.radio_volume), // s14 radio14
                Row::Button("Back to the Church"),
                Row::Button("Resume Game"),
            ],
        }
    }

    /// Menu input on button edges (`press`), held buttons and the nub. Real-time `dt`.
    pub fn input(&mut self, press: CtrlButtons, held: CtrlButtons, stick: Vec2, dt: f32) -> Action {
        if press.contains(CtrlButtons::START) || press.contains(CtrlButtons::CIRCLE) {
            self.open = false;
            return Action::Resume;
        }
        let n = TABS.len();
        if press.contains(CtrlButtons::LTRIGGER) {
            self.tab = (self.tab + n - 1) % n;
            self.cursor = 0;
        }
        if press.contains(CtrlButtons::RTRIGGER) {
            self.tab = (self.tab + 1) % n;
            self.cursor = 0;
        }
        if self.tab == TAB_MAP {
            let s = if stick.length() > 0.2 { stick } else { Vec2::ZERO };
            let speed = 600.0 / self.zoom * dt;
            self.centre[0] += s.x * speed;
            self.centre[1] += s.y * speed;
            if held.contains(CtrlButtons::UP) {
                self.zoom = (self.zoom * (1.0 + 1.5 * dt)).min(ZOOM_MAX);
            }
            if held.contains(CtrlButtons::DOWN) {
                self.zoom = (self.zoom / (1.0 + 1.5 * dt)).max(ZOOM_MIN);
            }
            return Action::None;
        }
        if self.tab == TAB_HELP {
            return Action::None;
        }
        let rows = self.rows().len();
        if press.contains(CtrlButtons::DOWN) {
            self.cursor = (self.cursor + 1) % rows;
        }
        if press.contains(CtrlButtons::UP) {
            self.cursor = (self.cursor + rows - 1) % rows;
        }
        let change = press.contains(CtrlButtons::LEFT) || press.contains(CtrlButtons::RIGHT) || press.contains(CtrlButtons::CROSS);
        let dir = if press.contains(CtrlButtons::LEFT) { -1.0 } else { 1.0 };
        let o = &mut self.options;
        match self.cursor {
            0 if change => o.radar_rotates = !o.radar_rotates,
            1 if change => o.hud = !o.hud,
            2 if change => o.invert_camera = !o.invert_camera,
            3 => {
                if held.contains(CtrlButtons::LEFT) || held.contains(CtrlButtons::RIGHT) {
                    let d = if held.contains(CtrlButtons::LEFT) { -1.0 } else { 1.0 };
                    o.camera_speed = (o.camera_speed + d * 0.6 * dt).clamp(0.0, 1.0);
                }
                let _ = dir;
            }
            4 if change => o.show_fps = !o.show_fps,
            5 if change => o.view_far = !o.view_far,
            6 if change => o.props = !o.props,
            7 if change => o.traffic = !o.traffic, // s12 traf12
            8 => {
                // s14 radio14: radio volume slider (like Camera Speed)
                if held.contains(CtrlButtons::LEFT) || held.contains(CtrlButtons::RIGHT) {
                    let d = if held.contains(CtrlButtons::LEFT) { -1.0 } else { 1.0 };
                    o.radio_volume = (o.radio_volume + d * 0.6 * dt).clamp(0.0, 1.0);
                }
            }
            9 if press.contains(CtrlButtons::CROSS) => {
                self.open = false;
                return Action::Restart;
            }
            10 if press.contains(CtrlButtons::CROSS) => {
                self.open = false;
                return Action::Resume;
            }
            _ => {}
        }
        Action::None
    }

    pub fn build(&self, out: &mut Vec<UiQuad>, player: [f32; 2], facing_fwd: [f32; 2]) {
        let Some(f) = self.fonts.text.as_ref() else {
            out.push(UiQuad::solid(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, 0.6]));
            return;
        };
        let mut r = R::new(out, f, &self.fonts, 480.0, 272.0);
        if self.tab == TAB_MAP {
            self.draw_map(&mut r, player, facing_fwd);
        } else {
            r.full([0.0, 0.0, 0.0, 0.62]);
            r.frame("PAUSED");
            r.tabs(&TABS, self.tab);
            let rows = self.rows();
            r.panel(TABS[self.tab], &rows, if self.tab == TAB_HELP { usize::MAX } else { self.cursor });
            if self.tab == TAB_OPTIONS {
                r.legend(Glyph::Cross, "SELECT", 140.0, 596.0);
            }
            r.legend(Glyph::Circle, "RESUME", 140.0, 641.0);
            r.legend(Glyph::Lr, "TABS", 900.0, 641.0);
        }
        let _ = self.textures;
    }

    fn draw_map(&self, r: &mut R, player: [f32; 2], fwd: [f32; 2]) {
        let w = r.w;
        let s = r.s;
        let band = |r: &mut R, y0: f32, y1: f32, a: f32| {
            let (ya, yb) = ((r.oy + y0 * s).round(), (r.oy + y1 * s).round());
            r.q.push(UiQuad::solid(0.0, ya.max(0.0), w, (yb - ya.max(0.0)).max(0.0), [0.0, 0.0, 0.0, a]));
        };
        // desktop map55 shell bands (retail: the game is not dimmed behind the map)
        band(r, -400.0, 88.0, 0.78);
        band(r, 88.0, 134.0, 0.47);
        band(r, 573.0, 619.0, 0.30);
        band(r, 619.0, 1200.0, 0.79);
        r.q.push(UiQuad::solid(0.0, r.oy + 89.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        r.q.push(UiQuad::solid(0.0, r.oy + 617.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        r.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
        r.big("PAUSED", 640.0, 66.0, 22.0, true);
        r.tabs(&TABS, self.tab);

        r.solid(320.0, 159.0, 640.0, 390.0, [0.0, 0.0, 0.0, 0.92]);
        let [vx, vy, vw, vh] = VIEW;
        r.solid(vx, vy, vw, vh, [0.0, 0.0, 0.0, 1.0]);
        // world rect of the view (north up), clipped to the painted map
        let proj = MapProjection::default();
        let m_per_ref = MAP_SPAN_M / self.zoom / vw;
        let (cx, cz) = (self.centre[0], self.centre[1]);
        let world = |sx: f32, sy: f32| [cx + (sx - (vx + vw * 0.5)) * m_per_ref, cz + (sy - (vy + vh * 0.5)) * m_per_ref];
        let [xa, za] = world(vx, vy);
        let [xb, zb] = world(vx + vw, vy + vh);
        let [u0, v0] = proj.uv(xa, za);
        let [u1, v1] = proj.uv(xb, zb);
        // clip to uv 0..1
        let cu0 = u0.max(0.0);
        let cu1 = u1.min(1.0);
        let cv0 = v0.max(0.0);
        let cv1 = v1.min(1.0);
        if cu1 > cu0 && cv1 > cv0 {
            let x0 = vx + (cu0 - u0) / (u1 - u0) * vw;
            let x1 = vx + (cu1 - u0) / (u1 - u0) * vw;
            let y0 = vy + (cv0 - v0) / (v1 - v0) * vh;
            let y1 = vy + (cv1 - v0) / (v1 - v0) * vh;
            let mut q = UiQuad::solid(r.x(x0), r.y(y0), (x1 - x0) * s, (y1 - y0) * s, WHITE);
            q.texture = Some(sr_ui::MAP_TEXTURE.1.into()); // s16 act16: inline TexName
            q.uv = rect_uv([cu0, cv0, cu1, cv1]);
            r.q.push(q);
        }
        // player arrow (yellow, retail radar arrow sprite) pointing along the facing
        let to_ref = |x: f32, z: f32| [vx + vw * 0.5 + (x - cx) / m_per_ref, vy + vh * 0.5 + (z - cz) / m_per_ref];
        // s8 (cine8): the radar icons (stores, save points, mission start, objective, enemies), retail
        // hud_sheet_03 cells; size in the 1280x720 reference frame (GUESSED, desktop map55 ~30 px).
        for b in crate::hud::current_blips(None) {
            let [bx, by] = to_ref(b.x, b.z);
            if bx < vx + 4.0 || bx > vx + vw - 4.0 || by < vy + 4.0 || by > vy + vh - 4.0 {
                continue;
            }
            let k = b.scale * 1.05 * s;
            let (w, h) = (b.sprite.px[2] as f32 * k, b.sprite.px[3] as f32 * k);
            r.q.push(UiQuad::sprite_centered(&b.sprite, r.x(bx), r.y(by), w.max(9.0), h.max(9.0), b.colour));
        }
        let [px, py] = to_ref(player[0], player[1]);
        if px > vx && px < vx + vw && py > vy && py < vy + vh {
            let rot = fwd[0].atan2(-fwd[1]);
            r.q.push(UiQuad::sprite_centered(&sprites::ARROW, r.x(px), r.y(py), 20.0 * s * 1.6, 27.0 * s * 1.6, [1.0, 0.9, 0.05, 1.0]).rotated(rot));
        }
        r.text(&format!("ZOOM {:.1}x", self.zoom), vx + vw - 6.0, vy + vh + 14.0, 11.0, TEXT, 1, true);
        r.legend(Glyph::Circle, "RESUME", 140.0, 641.0);
        r.legend(Glyph::Updown, "ZOOM", 140.0, 596.0);
        r.legend(Glyph::Lr, "TABS", 900.0, 641.0);
        r.legend(Glyph::Nub, "SCROLL", 900.0, 596.0);
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Cross,
    Circle,
    Lr,
    Updown,
    Nub,
}

/// Painter in the desktop's 1280x720 reference frame (pause_menu.rs R).
struct R<'a> {
    q: &'a mut Vec<UiQuad>,
    f: &'a FontAtlas,
    fonts: &'a Fonts,
    s: f32,
    ox: f32,
    oy: f32,
    w: f32,
}

impl<'a> R<'a> {
    fn new(q: &'a mut Vec<UiQuad>, f: &'a FontAtlas, fonts: &'a Fonts, w: f32, h: f32) -> Self {
        let s = (h / 720.0).min(w / 1280.0);
        Self { q, f, fonts, s, ox: (w - 1280.0 * s) * 0.5, oy: (h - 720.0 * s) * 0.5, w }
    }
    fn x(&self, x: f32) -> f32 {
        self.ox + x * self.s
    }
    fn y(&self, y: f32) -> f32 {
        self.oy + y * self.s
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let q = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        self.q.push(q);
    }
    fn full(&mut self, c: [f32; 4]) {
        self.q.push(UiQuad::solid(0.0, 0.0, self.w, 272.0, c));
    }
    #[allow(clippy::too_many_arguments)]
    fn spr(&mut self, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let mut u = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        u.texture = Some(sheet.0.into()); // s16 act16: inline TexName
        u.uv = rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
        self.q.push(u);
    }
    fn px(&self, cap: f32) -> f32 {
        cap * TEXT_BOOST * self.s / 0.68
    }
    fn measure(&self, t: &str, cap: f32) -> f32 {
        self.f.font.measure(t) * self.px(cap) / self.f.font.height().max(1) as f32 / self.s
    }
    /// Text centred vertically on `yc`; align -1 left, 0 centre, 1 right.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], align: i32, shadow: bool) {
        let px = self.px(cap);
        let x0 = self.x(x) - self.measure(t, cap) * self.s * (align + 1) as f32 * 0.5;
        let y0 = self.y(yc) - px * 0.56;
        if shadow {
            sr_ui::text(self.q, self.f, t, x0 + 1.0, y0 + 1.0, px, [0.0, 0.0, 0.0, c[3] * 0.85], Align::Left);
        }
        sr_ui::text(self.q, self.f, t, x0, y0, px, c, Align::Left);
    }
    fn big_w(&self, t: &str, cap: f32) -> f32 {
        match self.fonts.gold.as_ref() {
            Some(g) => g.font.measure(t) * (cap * TEXT_BOOST * self.s / 0.62) / g.font.height().max(1) as f32 / self.s,
            None => self.measure(t, cap),
        }
    }
    /// Gold (current) / silver retail giant fonts with their outline face.
    fn big(&mut self, t: &str, xc: f32, yc: f32, cap: f32, gold: bool) {
        let face = if gold { self.fonts.gold.as_ref() } else { self.fonts.silver.as_ref() };
        match face {
            Some(g) => {
                let px = cap * TEXT_BOOST * self.s / 0.62;
                let tw = g.font.measure(t) * px / g.font.height().max(1) as f32;
                let (x, y) = (self.x(xc) - tw * 0.5, self.y(yc) - px * 0.52);
                if let Some(o) = self.fonts.outline.as_ref() {
                    sr_ui::text(self.q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9], Align::Left);
                }
                sr_ui::text(self.q, g, t, x, y, px, WHITE, Align::Left);
            }
            None => {
                let c = if gold { [0.98, 0.78, 0.22, 1.0] } else { [0.62, 0.62, 0.62, 1.0] };
                self.text(t, xc, yc, cap, c, 0, true);
            }
        }
    }
    fn fleur(&mut self, xc: f32, yc: f32) {
        self.spr(S13, R_FLEUR, xc - 126.0, yc - 19.5, 252.0, 39.0, WHITE);
    }
    /// Retail menu frame: dark title band + rules, bottom legend band.
    fn frame(&mut self, title: &str) {
        let s = self.s;
        let yb = (self.oy + 90.0 * s).round();
        self.q.push(UiQuad::solid(0.0, 0.0, self.w, yb, [0.0, 0.0, 0.0, 0.55]));
        const N: usize = 12;
        for i in 0..N {
            let t = (i as f32 + 0.5) / N as f32;
            let ya = (self.oy + (520.0 + 98.0 * i as f32 / N as f32) * s).round();
            let yb = (self.oy + (520.0 + 98.0 * (i + 1) as f32 / N as f32) * s).round();
            self.q.push(UiQuad::solid(0.0, ya, self.w, (yb - ya).max(0.0), [0.0, 0.0, 0.0, 0.6 * t]));
        }
        let y618 = (self.oy + 618.0 * s).round();
        self.q.push(UiQuad::solid(0.0, y618, self.w, 272.0 - y618, [0.0, 0.0, 0.0, 0.7]));
        self.q.push(UiQuad::solid(0.0, self.oy + 89.0 * s, self.w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.q.push(UiQuad::solid(0.0, self.oy + 617.0 * s, self.w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
        self.big(title, 640.0, 66.0, 22.0, true);
    }
    /// "<L  prev  CURRENT  next  R>" tab bar.
    fn tabs(&mut self, labels: &[&str], cur: usize) {
        let n = labels.len();
        let (prev, next) = ((cur + n - 1) % n, (cur + 1) % n);
        let (cw, pw, nw) = (self.big_w(labels[cur], 19.0), self.big_w(labels[prev], 13.5), self.big_w(labels[next], 13.5));
        let gap = 24.0;
        let px = 640.0 - cw * 0.5 - gap - pw * 0.5;
        let nx = 640.0 + cw * 0.5 + gap + nw * 0.5;
        self.big(labels[prev], px, 112.0, 13.5, false);
        self.big(labels[cur], 640.0, 112.0, 19.0, true);
        self.big(labels[next], nx, 112.0, 13.5, false);
        let lx = px - pw * 0.5 - 16.0;
        let rx = nx + nw * 0.5 + 16.0;
        self.spr(S13, R_ARROW_L, lx - 14.0, 102.0, 14.0, 20.0, [0.9, 0.9, 0.9, 1.0]);
        self.shoulder("L", lx - 52.0, 112.0);
        self.spr(S13, R_ARROW_R, rx, 102.0, 14.0, 20.0, [0.9, 0.9, 0.9, 1.0]);
        self.shoulder("R", rx + 18.0, 112.0);
    }
    /// PSP shoulder button cap: grey rounded bar with the letter.
    fn shoulder(&mut self, t: &str, x: f32, yc: f32) {
        self.solid(x, yc - 12.0, 34.0, 24.0, [0.55, 0.55, 0.58, 0.95]);
        self.solid(x + 2.0, yc - 10.0, 30.0, 20.0, [0.18, 0.18, 0.2, 0.95]);
        self.text(t, x + 17.0, yc, 12.0, WHITE, 0, false);
    }
    /// PSP face button / pad glyph, `h` reference px high, left edge `x`; returns its width.
    fn glyph(&mut self, g: Glyph, x: f32, yc: f32, h: f32) -> f32 {
        let s = self.s;
        let (cx, cy) = (self.x(x + h * 0.5), self.y(yc));
        let d = h * s;
        match g {
            Glyph::Lr => {
                self.shoulder("L", x, yc);
                self.shoulder("R", x + 38.0, yc);
                return 72.0;
            }
            Glyph::Cross | Glyph::Circle | Glyph::Updown | Glyph::Nub => {
                self.q.push(UiQuad::sprite_centered(&sprites::DISC, cx, cy, d, d, [0.12, 0.12, 0.14, 0.95]));
            }
        }
        match g {
            Glyph::Cross => {
                for a in [core::f32::consts::FRAC_PI_4, -core::f32::consts::FRAC_PI_4] {
                    self.q.push(UiQuad::solid(cx - d * 0.3, cy - d * 0.05, d * 0.6, d * 0.1, [0.49, 0.65, 1.0, 1.0]).rotated(a));
                }
            }
            Glyph::Circle => {
                self.q.push(UiQuad::sprite_centered(&sprites::RING_WHITE, cx, cy, d * 0.56, d * 0.56, [1.0, 0.36, 0.42, 1.0]));
            }
            Glyph::Updown => {
                self.q.push(UiQuad::solid(cx - d * 0.09, cy - d * 0.34, d * 0.18, d * 0.68, [0.85, 0.85, 0.85, 1.0]));
                self.q.push(UiQuad::solid(cx - d * 0.25, cy - d * 0.34, d * 0.5, d * 0.1, [0.85, 0.85, 0.85, 1.0]));
                self.q.push(UiQuad::solid(cx - d * 0.25, cy + d * 0.24, d * 0.5, d * 0.1, [0.85, 0.85, 0.85, 1.0]));
            }
            Glyph::Nub => {
                self.q.push(UiQuad::sprite_centered(&sprites::DISC, cx, cy, d * 0.55, d * 0.55, [0.75, 0.75, 0.78, 1.0]));
            }
            Glyph::Lr => {}
        }
        h
    }
    fn legend(&mut self, g: Glyph, label: &str, x: f32, yc: f32) {
        let gw = self.glyph(g, x, yc, 30.0);
        self.text(label, x + gw + 8.0, yc, 15.0, TEXT, -1, true);
    }
    /// Centred fleur panel with the retail gold selection bar.
    fn panel(&mut self, header: &str, rows: &[Row], cursor: usize) {
        let xc = 640.0;
        let pitch = 27.67 * 1.15;
        let nr = rows.len().max(1) as f32;
        let half = 230.0;
        let (pl, pr) = (xc - half, xc + half);
        let first = 352.5 - ((nr - 1.0) * pitch + 135.0) * 0.5 + 87.0;
        self.solid(pl - 30.0, first - 100.0, pr - pl + 60.0, (nr - 1.0) * pitch + 170.0, [0.0, 0.0, 0.0, 0.45]);
        self.fleur(xc, first - 87.0);
        self.spr(S15, R_SWIRL_SMALL, xc - 123.0, first - 64.0, 246.0, 44.0, [0.5, 0.5, 0.5, 0.9]);
        self.big(&header.to_ascii_uppercase(), xc, first - 42.0, 17.0, true);
        self.solid(pl, first - 16.5, pr - pl, 1.5, [0.80, 0.80, 0.80, 0.9]);
        for (i, row) in rows.iter().enumerate() {
            let yc = first + i as f32 * pitch;
            let sel = i == cursor;
            let tc = if sel {
                self.spr(S13, R_SELECT, pl, yc - 15.0, pr - pl, 30.0, WHITE);
                [0.0, 0.0, 0.0, 1.0]
            } else if matches!(row, Row::Info(..)) {
                ROW_DIM
            } else {
                ROW_GREY
            };
            let tc = if !sel && !matches!(row, Row::Info(..)) { [0.85, 0.85, 0.85, 1.0] } else { tc };
            let (label, value): (&str, Option<String>) = match row {
                Row::Info(l, v) => (*l, Some((*v).to_owned())),
                Row::Toggle(l, on, a, b) => (*l, Some(format!("<  {}  >", if *on { *a } else { *b }))),
                Row::Slider(l, _) => (*l, None),
                Row::Button(l) => (*l, None),
            };
            self.text(label, pl + 6.0, yc, if sel { 15.0 } else { 13.5 }, tc, -1, false);
            if let Row::Slider(_, t) = row {
                let (bx, bw) = (pr - 170.0, 140.0);
                let t = t.clamp(0.0, 1.0);
                self.spr(S13, if sel { R_BAR_GOLD } else { R_BAR_GREY }, bx, yc - 3.5, bw, 7.0, WHITE);
                self.spr(S13, R_KNOB, bx + bw * t - 4.0, yc - 8.0, 8.0, 16.0, WHITE);
                let ac = if sel { [0.0, 0.0, 0.0, 1.0] } else { [0.6, 0.6, 0.6, 1.0] };
                self.spr(S13, R_ARROW_L, bx - 16.0, yc - 6.0, 9.0, 12.0, ac);
                self.spr(S13, R_ARROW_R, bx + bw + 7.0, yc - 6.0, 9.0, 12.0, ac);
            } else if let Some(v) = value {
                self.text(&v, pr - 8.0, yc, 12.5, tc, 1, false);
            }
        }
        self.fleur(xc, first + (nr - 1.0) * pitch + 48.0);
    }
}
