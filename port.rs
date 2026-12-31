// SPDX-License-Identifier: Apache-2.0
// Source-to-source port of desktop Stilwater crates to the PSP's `no_std + alloc`
// (included by build.rs; kept in its own file so it can be tested on a desktop).

/// Every `static X: std::sync::OnceLock<..>` + `std::env::var(..)` switch becomes its desktop default.
#[allow(dead_code)]
fn env_defaults(source: &str, path: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut it = source.lines().peekable();
    while let Some(line) = it.next() {
        if line.contains("std::sync::OnceLock<") {
            let next = it.next().unwrap_or_default();
            let indent = &next[..next.len() - next.trim_start().len()];
            let value = if line.contains("OnceLock<bool>") {
                if next.contains("map_or(false") || next.contains("== Ok(\"1\")") { "false" } else { "true" }
            } else {
                "None"
            };
            assert!(next.contains("std::env::var"), "unexpected OnceLock in {path}");
            lines.push(format!("{indent}{value}"));
        } else {
            lines.push(line.to_owned());
        }
    }
    lines.join("\n")
}

/// Drop `#[cfg(test)] mod tests { .. }` (always the tail of the file).
#[allow(dead_code)]
fn strip_tests(source: &str) -> String {
    match source.find("#[cfg(test)]") {
        Some(at) => source[..at].to_owned(),
        None => source.to_owned(),
    }
}

/// `std::env::var("X").as_deref() == Ok("1")` (opt-in desktop switches) -> false.
#[allow(dead_code)]
fn env_inline(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("std::env::var(\"") {
        let tail = &rest[at..];
        let close = tail.find(')').unwrap() + 1;
        let after = &tail[close..];
        let (value, len) = if let Some(r) = after.strip_prefix(".as_deref() == Ok(\"1\")") {
            ("false", tail.len() - r.len())
        } else if let Some(r) = after.strip_prefix(".as_deref() != Ok(\"0\")") {
            ("true", tail.len() - r.len())
        } else {
            panic!("unhandled env switch: {}", &tail[..tail.len().min(80)]);
        };
        out.push_str(&rest[..at]);
        out.push_str(value);
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

#[allow(dead_code)]
pub fn port_sr_font(source: &str) -> String {
    let s = strip_tests(&source.replace("\r\n", "\n"));
    let s = s
        .replace("use std::collections::HashMap;\n", "use alloc::collections::BTreeMap as HashMap;\n#[allow(unused_imports)]\nuse alloc::{borrow::ToOwned, format, string::String, vec::Vec};\n")
        .replace("use thiserror::Error;\n", "")
        .replace("#[derive(Debug, Error)]", "#[derive(Debug)]")
        .replace("HashMap::with_capacity(count)", "HashMap::new()");
    let s: Vec<&str> = s.lines().filter(|l| !l.trim_start().starts_with("#[error(")).collect();
    let s = s.join("\n");
    let s = port_sr_font_act16(s);
    assert!(!s.contains("std::"), "sr-font: std left");
    s
}

/// s16 act16: Font::layout_with (calls back per glyph, no Vec); layout() and measure() use it
/// (measure() was a Vec per call, sr_ui::text a Vec growing from 0 per string, every frame).
fn port_sr_font_act16(s: String) -> String {
    let mut s = s;
    for (from, to) in [
        (
            "    pub fn layout(&self, text: &str, x: f32, y: f32, scale: f32) -> Vec<GlyphQuad> {\n",
            "    pub fn layout(&self, text: &str, x: f32, y: f32, scale: f32) -> Vec<GlyphQuad> {\n        let mut quads = Vec::with_capacity(text.len());\n        self.layout_with(text, x, y, scale, |g| quads.push(g));\n        quads\n    }\n\n    /// s16 act16: layout() calling `emit` per glyph.\n    pub fn layout_with(&self, text: &str, x: f32, y: f32, scale: f32, mut emit: impl FnMut(GlyphQuad)) {\n",
        ),
        ("        let mut quads = Vec::new();\n        let (mut pen_x, mut pen_y) = (x, y);", "        let (mut pen_x, mut pen_y) = (x, y);"),
        ("                quads.push(GlyphQuad {", "                emit(GlyphQuad {"),
        ("        quads\n    }\n\n    /// Width in pixels", "    }\n\n    /// Width in pixels"),
        (
            "                let q = self.layout(line, 0.0, 0.0, 1.0);\n                q.last().map_or(0.0, |q| q.x + q.w)",
            "                let mut e = 0.0f32;\n                self.layout_with(line, 0.0, 0.0, 1.0, |q| e = q.x + q.w);\n                e",
        ),
    ] {
        assert!(s.matches(from).count() == 1, "sr-font act16: {from} not found once");
        s = s.replace(from, to);
    }
    s
}

#[allow(dead_code)]
pub fn port_sr_ui(source: &str) -> String {
    let s = strip_tests(&source.replace("\r\n", "\n"));
    let s = env_defaults(&s, "sr-ui");
    let s = env_inline(&s);
    let s = s
        .replace(
            "use sr_font::Font;\n",
            "use crate::sr_font::Font;\nuse alloc::{borrow::ToOwned, format, string::{String, ToString}, vec, vec::Vec};\n#[allow(unused_imports)] use crate::float::FloatExt as _;\n",
        )
        .replace("use std::collections::HashSet;", "use alloc::collections::BTreeSet as HashSet;")
        .replace("sr_font::Error", "crate::sr_font::Error")
        .replace("std::f32::consts", "core::f32::consts")
        .replace("std::array::from_fn", "core::array::from_fn")
        // PSP: the HUD is drawn larger than 1:1-at-720p (small screen held close)
        .replace("(h / REFERENCE_HEIGHT).max(0.25)", "(h / REFERENCE_HEIGHT * crate::hud::HUD_SCALE).max(0.25)");
    // PSP: with the larger HUD, anchor y to the nearer screen edge too (as x already is),
    // so the radar frame and the health cluster stay on screen
    let from = "[x, h * 0.5 + (p[1] - 360.0) * s]";
    assert!(s.contains(from), "sr-ui place() changed");
    let s = s.replace(from, "[x, if p[1] < 360.0 { p[1] * s } else { h - (REFERENCE_HEIGHT - p[1]) * s }]");
    let s = port_sr_ui_act16(s);
    assert!(!s.contains("std::"), "sr-ui: std left: {}", &s[s.find("std::").unwrap() - 60..s.find("std::").unwrap() + 60]);
    s
}

/// s16 act16 (PSP: every heap allocation is a kernel call): UiQuad texture names inline
/// (crate::ui::TexName) instead of a String per quad / glyph; has_texture without a lowercase copy;
/// Hud::build_into fills the caller's Vec (Hud::build stays for other callers).
fn port_sr_ui_act16(s: String) -> String {
    let mut s = s;
    for (from, to) in [
        ("    pub texture: Option<String>,\n    /// sRGB colour multiplier", "    pub texture: Option<crate::ui::TexName>,\n    /// sRGB colour multiplier"),
        ("Some(sprite.texture.to_owned())", "Some(crate::ui::TexName::new(sprite.texture))"),
        ("Some(MAP_TEXTURE.1.to_owned())", "Some(crate::ui::TexName::new(MAP_TEXTURE.1))"),
        ("texture: Some(f.texture.clone()),", "texture: Some(crate::ui::TexName::new(&f.texture)),"),
        ("self.textures.contains(&name.to_ascii_lowercase())", "self.textures.iter().any(|t| t.eq_ignore_ascii_case(name))"),
        ("    for g in f.font.layout(s, x, y, scale) {\n", "    f.font.layout_with(s, x, y, scale, |g| {\n"),
        ("        });\n    }\n}\n\n/// `1234567`", "        });\n    });\n}\n\n/// `1234567`"),
    ] {
        assert!(s.matches(from).count() == 1, "sr-ui act16: {from} not found once");
        s = s.replace(from, to);
    }
    // Hud::build -> build_into(&mut Vec) (same body), build() calls it
    let head = "    pub fn build(&self, state: &HudState, width: u32, height: u32) -> Vec<UiQuad> {\n        let mut out = Vec::new();\n";
    let tail = "        out\n    }\n\n    /// hud16: retail radar";
    let a = s.find(head).expect("sr-ui act16: Hud::build head");
    let b = a + s[a..].find(tail).expect("sr-ui act16: Hud::build tail");
    let body = &s[a + head.len()..b];
    assert!(body.matches("return out;").count() == 1, "sr-ui act16: Hud::build early return");
    let body = body.replace("return out;", "return;").replace("&mut out", "out");
    let new = format!(
        "    pub fn build(&self, state: &HudState, width: u32, height: u32) -> Vec<UiQuad> {{\n        let mut out = Vec::new();\n        self.build_into(&mut out, state, width, height);\n        out\n    }}\n\n    /// s16 act16: Hud::build into the caller's (reused) Vec.\n    pub fn build_into(&self, out: &mut Vec<UiQuad>, state: &HudState, width: u32, height: u32) {{\n{body}    }}\n\n    /// hud16: retail radar"
    );
    s.replace_range(a..b + tail.len(), &new);
    s
}

/// Desktop gunfire particles (stilwater/src/fx.rs): only the card type changes.
#[allow(dead_code)]
pub fn port_fx(source: &str) -> String {
    let s = strip_tests(&source.replace("\r\n", "\n"));
    let s = s
        .replace(
            "use sr_render::ParticleCard;\n",
            "use crate::fxcard::ParticleCard;\n#[allow(unused_imports)]\nuse alloc::{borrow::ToOwned, vec::Vec};\n#[allow(unused_imports)] use crate::float::FloatExt as _;\n",
        )
        .replace("        crate::night169::flash(pos); // night169: muzzle-flash light\n", "") // s33 car33: desktop-only light
        // s34 psp176: desktop s176 BLOOD176 (retail blood emitters + Options > Gore) is desktop only: PSP keeps its blood puff
        .replace("        if crate::blood176::on() { // blood176 #262: Options > Gore + the retail blood-hit01 emitters\n            if crate::blood176::gore() == 0 || !crate::blood176::hit(pos, dir) { return; }\n            if self.blood_retail176(pos, dir) { return; }\n        }\n", "")
        .replace("std::array::from_fn", "core::array::from_fn");
    // s25 trees25: desktop s118 spray118 (tss_intro paint puffs) lives in the desktop cutscene module, not on PSP
    let s = s.replace("\n            .chain(crate::cutscene::spray118::cards()) // spray118: tss_intro paint puffs", "");
    // s26 near26: desktop s122 FXWHITE122 (std OnceLock / Mutex) and s131 EXPFX131 (retail explosion emitters, std
    // Arc / HashMap; its code sits after #[cfg(test)] so strip_tests already drops it) -> PSP keeps the old look:
    // FXWHITE122 off, no missing-texture list, no exp131 field / hooks. Each rule must match exactly once.
    let mut s = s;
    for (from, to) in [
        ("    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();\n    *ON.get_or_init(|| std::env::var(\"STILWATER_FXWHITE122\").map_or(true, |v| v.trim() != \"0\"))\n", "    false\n"),
        ("static MISSING122: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());\npub fn note_missing122(tex: &str) {\n    if let Ok(mut m) = MISSING122.lock() {\n        if !m.iter().any(|t| t == tex) {\n            m.push(tex.to_owned());\n        }\n    }\n}\n", "pub fn note_missing122(_tex: &str) {}\n"),
        ("        let missing: Vec<String> = if fxwhite122_on() { MISSING122.lock().map(|m| m.clone()).unwrap_or_default() } else { Vec::new() };\n", ""),
        ("            .filter(|p| missing.is_empty() || p.tex.is_none_or(|t| !missing.iter().any(|m| m == t))) // play122\n", ""),
        ("    /// phys131c EXPFX131: running retail explosion emitter sets.\n    exp131: Vec<Inst131>,\n", ""),
        ("            exp131: Vec::new(), // phys131c\n", ""),
        ("        if self.start131(pos, \"exp_big\") { return; } // phys131c EXPFX131: retail CarDamage-Explosion = exp_big.effectx\n", ""),
        ("        self.step131(dt); // phys131c EXPFX131\n", ""),
    ] {
        assert!(s.matches(from).count() == 1, "fx near26: {from} not found once");
        s = s.replace(from, to);
    }
    // s30 slow30: desktop s141 SKID141 tyre smoke QA knobs (std OnceLock + env) -> their defaults on the PSP
    for (from, to) in [
        ("    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();\n    *ON.get_or_init(|| std::env::var(\"STILWATER_SKID141_DBG\").is_ok_and(|v| v.trim() == \"1\"))\n", "    false\n"),
        ("let a141 = { static A: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); *A.get_or_init(|| std::env::var(\"STILWATER_SKID141_SMOKEA\").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.30f32).clamp(0.02, 1.0)) };", "let a141 = 0.30f32;"),
    ] {
        assert!(s.matches(from).count() == 1, "fx slow30: {from} not found once");
        s = s.replace(from, to);
    }
    // s16 act16: ParticleCard.texture is an inline crate::ui::TexName (no String per card per frame)
    for from in ["texture: p.tex.map(str::to_owned),", "texture: Some(TEX_FLARE.to_owned()),"] {
        assert!(s.matches(from).count() == 1, "fx act16: {from} not found once");
    }
    let s = s
        .replace("texture: p.tex.map(str::to_owned),", "texture: p.tex.map(crate::ui::TexName::new),")
        .replace("texture: Some(TEX_FLARE.to_owned()),", "texture: Some(crate::ui::TexName::new(TEX_FLARE)),");
    assert!(!s.contains("std::"), "fx: std left");
    s
}
