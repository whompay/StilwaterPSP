// SPDX-License-Identifier: Apache-2.0
//! Retail HUD / menu art on the GE: `hud.pak` (tools/psp-pack hud.rs) holds the
//! retail sheets, the painted city map and the VF3 fonts. The desktop HUD code
//! (`sr-ui`, ported by build.rs) lays out `UiQuad`s in screen pixels; this
//! module turns them into GE through-mode (2D) triangles. The desktop shader's
//! circle / pie-slice masks become triangle fans with interpolated UVs.

use alloc::{string::String, vec::Vec};
use core::ffi::c_void;
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::sr_font::Font;
use crate::sr_ui::{FontAtlas, UiMask, UiQuad};
use crate::world::{Block, bytes};

/// s16 act16: overlay texture name stored inline (was a heap String per UiQuad: every HUD sprite
/// and every text glyph cost one kernel allocation + free per frame on the PSP). Names are <= 31
/// bytes (hud.pak names are <= 23); longer ones are cut (the quad then draws untextured).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TexName {
    len: u8,
    buf: [u8; 31],
}

impl TexName {
    pub fn new(s: &str) -> Self {
        let b = s.as_bytes();
        let mut n = b.len().min(31);
        while n > 0 && !s.is_char_boundary(n) {
            n -= 1;
        }
        let mut buf = [0u8; 31];
        buf[..n].copy_from_slice(&b[..n]);
        Self { len: n as u8, buf }
    }
    /// `a` + "_" + `b` (clip names: set_short).
    pub fn join(a: &str, b: &str) -> Self {
        let mut t = Self::new(a);
        for &c in core::iter::once(&b'_').chain(b.as_bytes()) {
            if (t.len as usize) < 31 {
                t.buf[t.len as usize] = c;
                t.len += 1;
            }
        }
        t
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len as usize]).unwrap_or("")
    }
}

impl core::ops::Deref for TexName {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl core::fmt::Debug for TexName {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl From<&str> for TexName {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<&String> for TexName {
    fn from(s: &String) -> Self {
        Self::new(s)
    }
}

impl From<String> for TexName {
    fn from(s: String) -> Self {
        Self::new(&s)
    }
}

pub struct UiTex {
    pub name: String,
    /// Stored (power-of-two) size and the content size inside it, in texels.
    w: u32,
    h: u32,
    cw: f32,
    ch: f32,
    clut: u32,
    data: u32,
}

pub struct UiPak {
    data: Vec<Block>,
    pub textures: Vec<UiTex>,
    pub fonts: Vec<(String, FontAtlas)>,
}

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn name32(d: &[u8], at: usize) -> String {
    let end = (0..32).find(|&k| d[at + k] == 0).unwrap_or(32);
    String::from(core::str::from_utf8(&d[at..at + end]).unwrap_or(""))
}

impl UiPak {
    pub fn open() -> Option<Self> {
        let data = crate::player::read_file(&[c"hud.pak", c"ms0:/PSP/GAME/StilwaterPSP/hud.pak"])?;
        Self::from_blocks(data)
    }

    /// s17 comp17: a SWH1 pak already in RAM (comp.pak holds one-texture SWH1 blobs, one per unlock picture).
    pub fn from_blocks(data: Vec<Block>) -> Option<Self> {
        let d = bytes(&data);
        if d.len() < 32 {
            return None;
        }
        if &d[0..4] != b"SWH1" || u32_at(d, 4) != 1 {
            return None;
        }
        let (nt, nf, to, fo) = (u32_at(d, 8) as usize, u32_at(d, 12) as usize, u32_at(d, 16) as usize, u32_at(d, 20) as usize);
        let mut textures = Vec::with_capacity(nt);
        let mut logical = Vec::with_capacity(nt);
        for i in 0..nt {
            let a = to + i * 64;
            let h = |k: usize| u16_at(d, a + 32 + k * 2) as u32;
            textures.push(UiTex { name: name32(d, a), w: h(0), h: h(1), cw: h(2) as f32, ch: h(3) as f32, clut: u32_at(d, a + 44), data: u32_at(d, a + 48) });
            logical.push((h(4), h(5)));
        }
        let mut fonts = Vec::with_capacity(nf);
        for i in 0..nf {
            let a = fo + i * 48;
            let (off, len, tex) = (u32_at(d, a + 32) as usize, u32_at(d, a + 36) as usize, u32_at(d, a + 40) as usize);
            let Ok(font) = Font::parse(&d[off..off + len]) else { continue };
            let Some(&(lw, lh)) = logical.get(tex) else { continue };
            let mut atlas = FontAtlas::new(font, lw, lh);
            // fonts bind by the pak's texture name (the atlas the pack found)
            atlas.texture = textures[tex].name.clone();
            fonts.push((name32(d, a), atlas));
        }
        Some(Self { data, textures, fonts })
    }

    /// s8 (cine8): the static radar / map icons (psp-pack hud.rs POI table; empty for old paks):
    /// (engine x, engine z, hud_sheet_03 cell x, cell y, category, name).
    pub fn pois(&self) -> Vec<(f32, f32, u16, u16, u8, String)> {
        let d = bytes(&self.data);
        let (off, n) = (u32_at(d, 24) as usize, u32_at(d, 28) as usize);
        let mut v = Vec::with_capacity(n);
        if off == 0 || off + n * 32 > d.len() {
            return v;
        }
        let f = |at: usize| f32::from_bits(u32_at(d, at));
        for i in 0..n {
            let a = off + i * 32;
            let end = (0..16).find(|&k| d[a + 16 + k] == 0).unwrap_or(16);
            let name = String::from(core::str::from_utf8(&d[a + 16..a + 16 + end]).unwrap_or(""));
            v.push((f(a), f(a + 4), u16_at(d, a + 8), u16_at(d, a + 10), d[a + 12], name));
        }
        v
    }

    /// s27 save27: the retail navpoint y of each POI (same order as `pois`), None = not in the pak (older hud.pak).
    pub fn pois_y(&self) -> Vec<Option<f32>> {
        let d = bytes(&self.data);
        let (off, n) = (u32_at(d, 24) as usize, u32_at(d, 28) as usize);
        if off == 0 || off + n * 32 > d.len() {
            return Vec::new();
        }
        (0..n).map(|i| (d[off + i * 32 + 13] == 1).then(|| u16_at(d, off + i * 32 + 14) as i16 as f32 * 0.1)).collect()
    }

    pub fn font(&self, name: &str) -> Option<FontAtlas> {
        self.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, f)| f.clone())
    }

    pub fn ptr(&self, off: u32) -> *const u8 {
        unsafe { bytes(&self.data).as_ptr().add(off as usize) }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.textures.iter().position(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// Bind texture `i` (8-bit CLUT, one level) for 3D drawing (the effect cards).
    pub unsafe fn bind(&self, i: usize) {
        let t = &self.textures[i];
        unsafe {
            sceGuTexMode(TexturePixelFormat::PsmT8, 0, 0, 1);
            sceGuClutMode(ClutPixelFormat::Psm8888, 0, 0xff, 0);
            sceGuClutLoad(32, self.ptr(t.clut).cast());
            sceGuTexImage(MipmapLevel::None, t.w as i32, t.h as i32, t.w as i32, self.ptr(t.data).cast());
            sceGuTexFlush();
        }
    }
}

/// GE through-mode vertex: TEXTURE_32BITF | COLOR_8888 | VERTEX_32BITF.
#[derive(Clone, Copy)]
#[repr(C)]
struct V {
    u: f32,
    v: f32,
    color: u32,
    x: f32,
    y: f32,
    z: f32,
}

fn rgba(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16 | b(c[3]) << 24
}

/// Corner-bilinear map of quad-local (-1..1, y down) to screen position and UV.
struct Frame {
    c: [f32; 2],
    ax: [f32; 2],
    ay: [f32; 2],
    uv: [[f32; 2]; 4],
}

impl Frame {
    fn new(q: &UiQuad) -> Self {
        let c = q.centre();
        let (s, k) = if q.rotation == 0.0 { (0.0, 1.0) } else { q.rotation.sin_cos() }; // s34 wall34
        let (hw, hh) = (q.size[0] * 0.5, q.size[1] * 0.5);
        Self { c, ax: [k * hw, s * hw], ay: [-s * hh, k * hh], uv: q.uv }
    }
    fn at(&self, lx: f32, ly: f32, scale: [f32; 2], color: u32) -> V {
        let (a, b) = ((lx + 1.0) * 0.5, (ly + 1.0) * 0.5);
        let w = [(1.0 - a) * (1.0 - b), a * (1.0 - b), a * b, (1.0 - a) * b];
        let (mut u, mut v) = (0.0, 0.0);
        for i in 0..4 {
            u += self.uv[i][0] * w[i];
            v += self.uv[i][1] * w[i];
        }
        V {
            u: u * scale[0],
            v: v * scale[1],
            color,
            x: self.c[0] + self.ax[0] * lx + self.ay[0] * ly,
            y: self.c[1] + self.ax[1] * lx + self.ay[1] * ly,
            z: 0.0,
        }
    }
}

/// Pie slice / ellipse boundary points in quad-local coordinates (clockwise from up).
fn fan_points(mask: UiMask, out: &mut Vec<[f32; 2]>) {
    use core::f32::consts::{FRAC_PI_4, PI, TAU};
    out.clear();
    match mask {
        UiMask::None => {}
        UiMask::Circle => {
            for k in 0..=32 {
                let a = k as f32 * TAU / 32.0;
                out.push([a.sin(), -a.cos()]);
            }
        }
        UiMask::Arc { start, end } => {
            let (start, end) = (start, end.min(start + TAU));
            if end <= start {
                return;
            }
            // to the quad's square boundary; the corners (45 deg + k 90) are added exactly
            let edge = |a: f32| {
                let (x, y) = (a.sin(), -a.cos());
                let m = x.abs().max(y.abs());
                [x / m, y / m]
            };
            let step = PI / 24.0;
            let mut a = start;
            out.push(edge(a));
            while a < end {
                // s35 homie35: + 1e-3: at a = 24 steps the rounding gave the same `a` again = endless loop until the RAM was full
                // (first seen with the followers' health arc, 180..270 degrees; job 35800)
                let b = a + 1e-3;
                let next_step = ((b / step).floor() + 1.0) * step;
                let next_corner = (((b - FRAC_PI_4) / (PI / 2.0)).floor() + 1.0) * (PI / 2.0) + FRAC_PI_4;
                a = next_step.min(next_corner).min(end);
                out.push(edge(a));
            }
        }
    }
}

/// s35 look35: STILWATER_LOOK35_UI_OLD build = every HUD quad as two triangles.
const SPRITES: bool = option_env!("STILWATER_LOOK35_UI_OLD").is_none();

pub struct UiDraw {
    /// s35 look35: `verts` are sprites (2 per quad); texture to bind before the run's first draw
    sprites: bool,
    tex: Option<Option<usize>>,
    verts: Vec<V>,
    fan: Vec<[f32; 2]>,
}

impl UiDraw {
    pub fn new() -> Self {
        Self { sprites: false, tex: None, verts: Vec::with_capacity(2048), fan: Vec::with_capacity(64) }
    }

    /// s11 cine11: a smaller vertex buffer (real-time cutscenes draw only bars + 2 subtitle lines; 4096 = 96 KiB).
    pub fn with_capacity(verts: usize) -> Self {
        Self { sprites: false, tex: None, verts: Vec::with_capacity(verts), fan: Vec::with_capacity(64) }
    }

    /// Draw `quads` (screen pixels) on top of the current frame. Call inside an open display list.
    pub unsafe fn draw(&mut self, pak: Option<&UiPak>, quads: &[UiQuad]) {
        unsafe {
            sceGuDisable(GuState::DepthTest);
            sceGuDisable(GuState::Fog);
            sceGuDisable(GuState::AlphaTest);
            sceGuDisable(GuState::Lighting);
            sceGuEnable(GuState::Blend);
            sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, 0, 0);
            sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
            sceGuTexFilter(TextureFilter::Linear, TextureFilter::Linear);
            sceGuTexWrap(GuTexWrapMode::Clamp, GuTexWrapMode::Clamp);
            sceGuTexLevelMode(TextureLevelMode::Auto, 0.0);
            sceGuClutMode(ClutPixelFormat::Psm8888, 0, 0xff, 0);
            // s34 wall34: names are looked up once per run (was: every sheet's name compared for every glyph))
            let find = |q: &UiQuad| q.texture.as_deref().and_then(|n| pak.and_then(|p| p.find(n)));
            let mut i = 0;
            let mut tex = quads.first().and_then(|q| find(q));
            while i < quads.len() {
                // one GE draw per run of quads on the same texture
                let scale = match (tex, pak) {
                    (Some(t), Some(p)) => [p.textures[t].cw, p.textures[t].ch],
                    _ => [0.0, 0.0],
                };
                let mut j = i;
                let mut next = tex;
                self.verts.clear();
                self.sprites = false;
                self.tex = Some(tex); // s35 look35: bound with the run's first vertices (emit)
                loop {
                    self.push(&quads[j], scale, pak);
                    j += 1;
                    if j >= quads.len() {
                        break;
                    }
                    if quads[j].texture != quads[j - 1].texture {
                        next = find(&quads[j]);
                        if next != tex {
                            break;
                        }
                    }
                }
                self.emit(pak);
                i = j;
                tex = next;
            }
            sceGuDisable(GuState::Blend);
            sceGuDisable(GuState::Texture2D);
        }
    }

    /// s35 look35: draw what `push` collected (sprites: 2 vertices per quad, or triangles) with the run's texture.
    unsafe fn emit(&mut self, pak: Option<&UiPak>) {
        if self.verts.is_empty() {
            return;
        }
        unsafe {
            if let Some(tex) = self.tex.take() {
                match (tex, pak) {
                    (Some(t), Some(p)) => {
                        let t = &p.textures[t];
                        sceGuEnable(GuState::Texture2D);
                        sceGuTexMode(TexturePixelFormat::PsmT8, 0, 0, 1);
                        sceGuClutLoad(32, p.ptr(t.clut).cast());
                        sceGuTexImage(MipmapLevel::None, t.w as i32, t.h as i32, t.w as i32, p.ptr(t.data).cast());
                        sceGuTexFlush();
                    }
                    _ => sceGuDisable(GuState::Texture2D),
                }
            }
            let n = self.verts.len();
            let mem = sceGuGetMemory((n * core::mem::size_of::<V>()) as i32) as *mut V;
            core::ptr::copy_nonoverlapping(self.verts.as_ptr(), mem, n);
            sceGuDrawArray(
                if self.sprites { GuPrimitive::Sprites } else { GuPrimitive::Triangles },
                VertexType::TEXTURE_32BITF | VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_2D,
                n as i32,
                core::ptr::null(),
                mem as *const c_void,
            );
        }
        self.verts.clear();
    }

    fn push(&mut self, q: &UiQuad, scale: [f32; 2], pak: Option<&UiPak>) {
        if q.size[0] <= 0.0 || q.size[1] <= 0.0 || q.colour[3] <= 0.0 {
            return;
        }
        // s35 look35: an upright quad with an upright texture = one GE sprite (2 vertices, was 6; every glyph is one)
        let uv = &q.uv;
        let sprite = SPRITES
            && q.rotation == 0.0
            && matches!(q.mask, UiMask::None)
            && uv[0][0] == uv[3][0]
            && uv[1][0] == uv[2][0]
            && uv[0][1] == uv[1][1]
            && uv[3][1] == uv[2][1]
            && uv[1][0] >= uv[0][0]
            && uv[3][1] >= uv[0][1];
        if sprite != self.sprites || self.verts.len() > 1500 {
            unsafe { self.emit(pak) };
            self.sprites = sprite;
        }
        if sprite {
            let (c, color) = (q.centre(), rgba(q.colour));
            let (hw, hh) = (q.size[0] * 0.5, q.size[1] * 0.5);
            self.verts.push(V { u: uv[0][0] * scale[0], v: uv[0][1] * scale[1], color, x: c[0] - hw, y: c[1] - hh, z: 0.0 });
            self.verts.push(V { u: uv[2][0] * scale[0], v: uv[2][1] * scale[1], color, x: c[0] + hw, y: c[1] + hh, z: 0.0 });
            return;
        }
        let f = Frame::new(q);
        let color = rgba(q.colour);
        match q.mask {
            UiMask::None => {
                // s34 wall34: corner k has exactly uv[k] (no bilinear mix)
                let v = |k: usize, x: f32, y: f32| V {
                    u: f.uv[k][0] * scale[0],
                    v: f.uv[k][1] * scale[1],
                    color,
                    x: f.c[0] + f.ax[0] * x + f.ay[0] * y,
                    y: f.c[1] + f.ax[1] * x + f.ay[1] * y,
                    z: 0.0,
                };
                let c = [v(0, -1.0, -1.0), v(1, 1.0, -1.0), v(2, 1.0, 1.0), v(3, -1.0, 1.0)];
                self.verts.extend_from_slice(&[c[0], c[1], c[2], c[0], c[2], c[3]]);
            }
            mask => {
                let mut fan = core::mem::take(&mut self.fan);
                fan_points(mask, &mut fan);
                let centre = f.at(0.0, 0.0, scale, color);
                for w in fan.windows(2) {
                    self.verts.push(centre);
                    self.verts.push(f.at(w[0][0], w[0][1], scale, color));
                    self.verts.push(f.at(w[1][0], w[1][1], scale, color));
                }
                self.fan = fan;
            }
        }
    }
}
