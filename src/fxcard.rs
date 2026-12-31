// SPDX-License-Identifier: Apache-2.0
//! The desktop renderer's `ParticleCard` (sr-render particles.rs) for the ported
//! gunfire effects (`fx.rs`), and their GE drawing: camera-facing billboards and
//! beams (tracers), the retail effect textures from hud.pak, additive or alpha
//! blended. Colours above 1.0 (the desktop renders HDR) use the GE's colour
//! doubling, so flashes still read as hot.

use alloc::{string::String, vec::Vec};
use core::ffi::c_void;
use glam::Vec3;
use psp::sys::*;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::ui::UiPak;

#[derive(Clone, Debug)]
pub struct ParticleCard {
    pub pos: Vec3,
    pub axis: Vec3,
    pub size: f32,
    pub rotation: f32,
    pub colour: [f32; 4],
    pub texture: Option<crate::ui::TexName>, // s16 act16: inline (was a String per card per frame)
    pub uv: [f32; 4],
    pub additive: bool,
    pub soft: bool,
    pub lit: bool,
    pub swap_uv: bool,
    pub world_yaw: Option<f32>,
}

impl Default for ParticleCard {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            axis: Vec3::ZERO,
            size: 0.1,
            rotation: 0.0,
            colour: [1.0; 4],
            texture: None,
            uv: [0.0, 0.0, 1.0, 1.0],
            additive: false,
            soft: true,
            lit: false,
            swap_uv: false,
            world_yaw: None,
        }
    }
}

impl ParticleCard {
    pub fn is_valid(&self) -> bool {
        self.pos.is_finite()
            && self.axis.is_finite()
            && self.size.is_finite()
            && self.size > 0.0
            && self.size < 1.0e4
            && self.rotation.is_finite()
            && self.colour.iter().all(|c| c.is_finite())
            && self.uv.iter().all(|c| c.is_finite())
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V {
    uv: [f32; 2],
    color: u32,
    pos: [f32; 3],
}

/// A 32x32 soft round mask (cards without a texture), RGBA8888.
#[repr(C, align(16))]
pub struct SoftMask([u32; 32 * 32]);

impl SoftMask {
    pub fn new() -> alloc::boxed::Box<Self> {
        let mut m = alloc::boxed::Box::new(SoftMask([0; 1024]));
        for y in 0..32 {
            for x in 0..32 {
                let (dx, dy) = ((x as f32 - 15.5) / 15.5, (y as f32 - 15.5) / 15.5);
                let a = (1.0 - (dx * dx + dy * dy)).max(0.0);
                let a = (a * a * 255.0) as u32;
                m.0[y * 32 + x] = 0x00ff_ffff | (a << 24);
            }
        }
        unsafe { sceKernelDcacheWritebackRange(m.0.as_ptr().cast(), 4096) };
        m
    }
}

/// Draw the cards (inside an open 3D display list; view/projection already set).
pub unsafe fn draw(cards: &mut Vec<ParticleCard>, eye: Vec3, target: Vec3, pak: Option<&UiPak>, soft: &SoftMask) {
    if cards.is_empty() {
        return;
    }
    let fwd = (target - eye).normalize_or(Vec3::NEG_Z);
    let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(fwd);
    // group by (blend, texture): few binds
    let tex_of = |c: &ParticleCard| c.texture.as_deref().and_then(|n| pak.and_then(|p| p.find(n)));
    cards.sort_by_key(|c| (c.additive, tex_of(c).map_or(-1, |t| t as i32)));
    unsafe {
        sceGuSetMatrix(MatrixMode::Model, &crate::graphics::identity());
        sceGuDepthMask(1);
        sceGuEnable(GuState::Blend);
        sceGuEnable(GuState::Texture2D);
        sceGuDisable(GuState::AlphaTest);
        sceGuTexFilter(TextureFilter::Linear, TextureFilter::Linear);
        sceGuTexWrap(GuTexWrapMode::Clamp, GuTexWrapMode::Clamp);
        sceGuTexScale(1.0, 1.0);
        sceGuTexOffset(0.0, 0.0);
        // modulate RGBA with colour doubling (bit 16): vertex colours carry colour / 2
        sceGuSendCommandi(GeCommand::TexFunc, (1 << 16) | (1 << 8) | TextureEffect::Modulate as i32);
        let mut i = 0;
        while i < cards.len() {
            let (add, tex) = (cards[i].additive, tex_of(&cards[i]));
            let mut j = i;
            while j < cards.len() && cards[j].additive == add && tex_of(&cards[j]) == tex {
                j += 1;
            }
            if add {
                sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::Fix, 0, 0xff_ffff);
            } else {
                sceGuBlendFunc(BlendOp::Add, BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, 0, 0);
            }
            match (tex, pak) {
                (Some(t), Some(p)) => p.bind(t),
                _ => {
                    sceGuTexMode(TexturePixelFormat::Psm8888, 0, 0, 0);
                    sceGuTexImage(MipmapLevel::None, 32, 32, 32, soft.0.as_ptr().cast());
                    sceGuTexFlush();
                }
            }
            let n = (j - i) * 6;
            let mem = sceGuGetMemory((n * core::mem::size_of::<V>()) as i32) as *mut V;
            let out = core::slice::from_raw_parts_mut(mem, n);
            for (k, c) in cards[i..j].iter().enumerate() {
                let lit = if c.lit { 0.8 } else { 1.0 };
                let ch = |v: f32| ((v * lit * 0.5).clamp(0.0, 1.0) * 255.0) as u32;
                let col = ch(c.colour[0]) | ch(c.colour[1]) << 8 | ch(c.colour[2]) << 16 | (((c.colour[3].clamp(0.0, 1.0)) * 255.0) as u32) << 24;
                // PSP: the desktop sizes are for 720p+; keep every card a few pixels big on the
                // 480x272 screen (1 m at distance d covers ~236 / d pixels with the 60 deg view)
                let px_per_m = |p: Vec3| 236.0 / (p - eye).dot(fwd).max(0.3);
                let corners: [Vec3; 4] = if c.axis.length_squared() > 1e-8 {
                    // beam: across = perpendicular to the beam and the view; >= 1 px half width
                    let mid = c.pos + c.axis * 0.5;
                    let size = c.size.max(1.0 / px_per_m(mid));
                    let w = c.axis.cross(mid - eye).normalize_or(up) * size;
                    let e = c.pos + c.axis;
                    [c.pos - w, c.pos + w, e + w, e - w]
                } else {
                    let boost = if c.additive { 1.6 } else { 1.25 };
                    let size = (c.size * boost).max(if c.additive { 2.5 } else { 1.5 } / px_per_m(c.pos));
                    let (s, co) = (c.rotation.sin(), c.rotation.cos());
                    let r = (right * co + up * s) * size;
                    let u = (up * co - right * s) * size;
                    [c.pos - r - u, c.pos + r - u, c.pos + r + u, c.pos - r + u]
                };
                let [u0, v0, u1, v1] = c.uv;
                let uvs = if c.swap_uv && c.axis.length_squared() > 1e-8 { [[u0, v0], [u0, v1], [u1, v1], [u1, v0]] } else { [[u0, v1], [u1, v1], [u1, v0], [u0, v0]] };
                let vtx = |q: usize| V { uv: uvs[q], color: col, pos: corners[q].to_array() };
                out[k * 6..k * 6 + 6].copy_from_slice(&[vtx(0), vtx(1), vtx(2), vtx(0), vtx(2), vtx(3)]);
            }
            sceGuDrawArray(
                GuPrimitive::Triangles,
                VertexType::TEXTURE_32BITF | VertexType::COLOR_8888 | VertexType::VERTEX_32BITF | VertexType::TRANSFORM_3D,
                n as i32,
                core::ptr::null(),
                mem as *const c_void,
            );
            i = j;
        }
        sceGuTexFunc(TextureEffect::Modulate, TextureColorComponent::Rgba);
        sceGuDisable(GuState::Blend);
        sceGuDepthMask(0);
    }
}
