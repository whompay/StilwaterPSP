// SPDX-License-Identifier: Apache-2.0
//! Player creator looks for the PSP, ported from the desktop creator.rs (creator6):
//! the retail `player_presets.xtbl` presets over `player_creation.xtbl` morph
//! sliders (initial values, then the preset grid; Morph_Key weight =
//! clamp((v - Nill) / (Full - Nill))), the preset's hair style
//! (`player_creation_hair` x `customization_items` CUST_WEAR_NORMAL mesh) and eye
//! variant, on the retail creator outfit (`customization_default_items`).
//!
//! PSP choice: faces are baked per preset (no runtime morphing); skin tone and hair
//! colour stay live: skin textures are baked untoned (flag 4) and hair untinted
//! (flag 8), and the PSP recolours their 8-bit palettes (desktop tone_skin
//! formula; hair tint from the same palettes, written to looks.pak).

use sr_character::{Assets, Character, CharacterSpec, ItemSpec, MaterialKind};
use sr_tables::{Element, TableSet};
use std::collections::{BTreeMap, HashMap};

const HEAD_PREFIXES: [&str; 5] = ["htop", "heyeb", "hsbur", "hbear", "hmust"];
/// Skin (saturation, luminosity) slider values each race preset starts with
/// (desktop RACE_SKIN, GUESSED there too).
pub const RACE_SKIN: [(&str, f32, f32); 4] = [("white1", 0.5, 0.5), ("black1", 0.62, 0.17), ("hispanic1", 0.55, 0.38), ("asian1", 0.47, 0.45)];

fn norm(s: &str) -> String {
    s.chars().filter(|c| *c != '\'').collect::<String>().trim().to_ascii_lowercase()
}
fn f(e: &Element, p: &str, d: f32) -> f32 {
    e.f32_at(p).unwrap_or(d)
}
fn mesh_stem(m: &str) -> String {
    let m = m.to_ascii_lowercase();
    m.strip_suffix(".cmeshx").or_else(|| m.strip_suffix(".cmesh_xbox2")).unwrap_or(&m).to_string()
}

pub fn is_skin_texture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("pc_body_diffuse") || n.starts_with("pc_head_diffuse")
}

struct Key {
    hash: u32,
    full: f32,
    nill: f32,
    full_shader: f32,
    nill_shader: f32,
    variable: Option<String>,
}
impl Key {
    fn weight(&self, v: f32) -> f32 {
        let d = self.full - self.nill;
        if d.abs() < 1e-6 { 0.0 } else { ((v - self.nill) / d).clamp(0.0, 1.0) }
    }
}
struct Morph {
    name: String,
    initial: f32,
    keys: Vec<Key>,
}
pub struct Preset {
    pub name: String,
    pub display: String,
    values: Vec<(String, f32)>,
    hair: String,
    hair_colour: String,
    eye: String,
}
pub struct HairColour {
    pub name: String,
    pub display_key: String,
    pub tint: [f32; 3],
}

pub struct Catalog {
    morphs: Vec<Morph>,
    pub presets: Vec<Preset>,
    /// norm(hair item name) -> (mesh, per-style palette)
    hair: HashMap<String, (String, HashMap<String, [f32; 3]>)>,
    eyebrows_1: Option<String>,
    pub hair_colours: Vec<HairColour>,
}

impl Catalog {
    pub fn load(tables: &TableSet, strings: Option<&[u8]>) -> Option<Self> {
        let text: HashMap<String, String> = strings
            .map(|b| {
                let t = if b.starts_with(&[0xff, 0xfe]) {
                    String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
                } else {
                    String::from_utf8_lossy(b).into_owned()
                };
                t.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim_end_matches('\r').to_string())).collect()
            })
            .unwrap_or_default();
        let tr = |k: &str| text.get(k).cloned().unwrap_or_else(|| k.to_string());
        let mut morphs = Vec::new();
        for set in tables.get("player_creation").ok()?.records().iter().filter(|r| r.name == "Morph_Set") {
            for mi in set.path("Morph_Infos").into_iter().flat_map(|m| m.children_named("Morph_Info")) {
                let keys = mi
                    .path("Morph_Keys")
                    .into_iter()
                    .flat_map(|k| k.children_named("Morph_Key"))
                    .map(|k| Key {
                        hash: sr_character::assemble::morph_hash(k.text_at("Name").unwrap_or("")),
                        full: f(k, "Full_Value", 1.0),
                        nill: f(k, "Nill_Value", 0.0),
                        full_shader: f(k, "Full_Shader_Value/X", 0.0),
                        nill_shader: f(k, "Nill_Shader_Value/X", 0.0),
                        variable: k.text_at("Variable_Name").map(str::to_string),
                    })
                    .collect();
                morphs.push(Morph { name: mi.text_at("Name").unwrap_or("").to_string(), initial: f(mi, "Initial_Value", 0.5), keys });
            }
        }
        let mut presets = Vec::new();
        if let Ok(p) = tables.get("player_presets") {
            for r in p.records() {
                let name = r.text_at("Name").unwrap_or("").to_string();
                presets.push(Preset {
                    display: tr(r.text_at("DisplayName").unwrap_or(&name)),
                    values: r.path("Preset_Grid").into_iter().flat_map(|g| g.children.iter()).filter_map(|e| Some((e.text_at("Morph_Name")?.to_string(), e.f32_at("Value")?))).collect(),
                    hair: r.text_at("Hair").unwrap_or("").to_string(),
                    hair_colour: r.text_at("Hair_Color").unwrap_or("Black").to_string(),
                    eye: r.text_at("Eye_Variant").unwrap_or("eyes_brown").to_string(),
                    name,
                });
            }
        }
        let mut hair_colours = Vec::new();
        if let Ok(hc) = tables.get("player_creation_hair_color") {
            for g in hc.records() {
                for e in g.path("Hair_Color_Grid").into_iter().flat_map(|g| g.children_named("Hair_Color")) {
                    let key = e.text_at("Display_Name").unwrap_or("").to_string();
                    let lum = f(e, "Diffuse_Map_Lum", 1.0);
                    let rgb = [f(e, "Diffuse/X", 60.0), f(e, "Diffuse/Y", 50.0), f(e, "Diffuse/Z", 40.0)];
                    hair_colours.push(HairColour { name: e.text_at("Name").map(str::to_string).unwrap_or_else(|| key.clone()), display_key: key, tint: rgb.map(|v| v / 255.0 * lum) });
                }
            }
        }
        let mut offered: HashMap<String, HashMap<String, [f32; 3]>> = HashMap::new();
        if let Ok(h) = tables.get("player_creation_hair") {
            for g in h.records() {
                for e in g.path("Hair_Grid").into_iter().flat_map(|g| g.children_named("Hair_Element")) {
                    let cols = e
                        .path("Hair_Color_Grid")
                        .into_iter()
                        .flat_map(|g| g.children_named("Hair_Color"))
                        .filter_map(|hc| {
                            let lum = f(hc, "Diffuse_Map_Lum", 1.0);
                            let rgb = [f(hc, "Diffuse/X", 60.0), f(hc, "Diffuse/Y", 50.0), f(hc, "Diffuse/Z", 40.0)];
                            Some((hc.text_at("Display_Name")?.to_string(), rgb.map(|v| v / 255.0 * lum)))
                        })
                        .collect();
                    offered.insert(norm(e.text_at("Hair").unwrap_or("")), cols);
                }
            }
        }
        let mut hair = HashMap::new();
        let mut eyebrows_1 = None;
        for r in tables.get("customization_items").ok()?.records() {
            let cat = r.text_at("Category").unwrap_or("");
            let name = norm(r.text_at("Name").unwrap_or(""));
            let mesh = r
                .path("Wear_Options")
                .into_iter()
                .flat_map(|w| w.children_named("Wear_Option"))
                .find(|w| w.text_at("Name") == Some("CUST_WEAR_NORMAL"))
                .and_then(|w| w.text_at("Mesh_Name"))
                .map(mesh_stem);
            let Some(mesh) = mesh else { continue };
            if cat == "Hair" {
                if let Some(cols) = offered.get(&name) {
                    hair.insert(name, (mesh, cols.clone()));
                }
            } else if cat == "Eyebrows" && name == "eyebrows 1" {
                eyebrows_1 = Some(mesh);
            }
        }
        println!("  creator: {} sliders, {} presets ({}), {} hair styles, {} hair colours", morphs.len(), presets.len(), presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" "), hair.len(), hair_colours.len());
        Some(Self { morphs, presets, hair, eyebrows_1, hair_colours })
    }

    fn values(&self, p: &Preset) -> HashMap<String, f32> {
        let mut v: HashMap<String, f32> = self.morphs.iter().map(|m| (m.name.to_ascii_lowercase(), m.initial)).collect();
        for (k, x) in &p.values {
            v.insert(k.to_ascii_lowercase(), x.clamp(0.0, 1.0));
        }
        if let Some((_, sat, lum)) = RACE_SKIN.iter().find(|r| r.0.eq_ignore_ascii_case(&p.name)) {
            v.insert("saturation".into(), *sat);
            v.insert("luminosity".into(), *lum);
        }
        v
    }

    /// (saturation, luminosity) shader values (0..2, 1 = as authored) for slider values.
    pub fn skin(&self, sat_slider: f32, lum_slider: f32) -> (f32, f32) {
        let mut out = (1.0, 1.0);
        for m in &self.morphs {
            for k in &m.keys {
                let Some(var) = &k.variable else { continue };
                let v = if var.eq_ignore_ascii_case("Diffuse_Map_Saturation") { sat_slider } else { lum_slider };
                let s = k.nill_shader + (k.full_shader - k.nill_shader) * k.weight(v);
                if var.eq_ignore_ascii_case("Diffuse_Map_Saturation") {
                    out.0 = s;
                } else if var.eq_ignore_ascii_case("Diffuse_Map_Luminosity") {
                    out.1 = s;
                }
            }
        }
        out
    }

    pub fn preset_skin(&self, p: &Preset) -> (f32, f32) {
        let v = self.values(p);
        self.skin(*v.get("saturation").unwrap_or(&0.5), *v.get("luminosity").unwrap_or(&0.5))
    }

    /// Hair tint of the preset's style + colour (display values, as the desktop look23 path).
    pub fn preset_hair_tint(&self, p: &Preset) -> [f32; 3] {
        let col = self.hair_colours.iter().find(|c| c.name.eq_ignore_ascii_case(&p.hair_colour));
        let style = self.hair.get(&norm(&p.hair));
        match (col, style) {
            (Some(c), Some(s)) => s.1.get(&c.display_key).copied().unwrap_or(c.tint),
            (Some(c), None) => c.tint,
            _ => [0.23, 0.2, 0.16],
        }
    }

    pub fn spec(&self, assets: &Assets, p: &Preset) -> CharacterSpec {
        let mut spec = sr_character::assemble::player_spec(assets).unwrap_or_default();
        spec.items.retain(|i| {
            let m = i.mesh.to_ascii_lowercase();
            !HEAD_PREFIXES.iter().any(|x| m.starts_with(x)) && !m.starts_with("pc_eyeballs")
        });
        // the retail creator outfit (black tee, baggy jeans, red sneakers, boxers, socks)
        if let Ok(t) = assets.tables.get("customization_default_items") {
            let outfit: Vec<ItemSpec> = t
                .records()
                .iter()
                .filter_map(|r| r.child("Defaults_List"))
                .flat_map(|l| l.children_named("Default"))
                .filter_map(|d| Some(ItemSpec { mesh: mesh_stem(d.text_at("Wear_Option")?), variant: d.text_at("Variant").map(str::to_string), morph: None }))
                .collect();
            if !outfit.is_empty() {
                spec.items.retain(|i| i.mesh.to_ascii_lowercase().starts_with("pc_body"));
                spec.items.extend(outfit);
            }
        }
        let head: Vec<String> = [self.hair.get(&norm(&p.hair)).map(|h| h.0.clone()), self.eyebrows_1.clone()].into_iter().flatten().collect();
        for mesh in head {
            spec.items.push(ItemSpec { mesh, variant: None, morph: None });
        }
        spec.items.push(ItemSpec { mesh: "pc_eyeballs".into(), variant: Some(p.eye.clone()), morph: None });
        for item in spec.items.iter_mut() {
            if item.morph.is_none() {
                let m = format!("{}_pc.morph_xbox2", item.mesh.to_ascii_lowercase());
                if assets.exists(&m) {
                    item.morph = Some(m);
                }
            }
        }
        let v = self.values(p);
        let mut w: BTreeMap<u32, f32> = BTreeMap::new();
        for m in &self.morphs {
            if m.keys.iter().any(|k| k.variable.is_some()) {
                continue;
            }
            let x = *v.get(&m.name.to_ascii_lowercase()).unwrap_or(&m.initial);
            for k in &m.keys {
                *w.entry(k.hash).or_default() += k.weight(x);
            }
        }
        spec.morph_weights = w.into_iter().collect();
        spec
    }

    /// The preset's character with untinted hair (the PSP tints the palette).
    pub fn character(&self, assets: &Assets, p: &Preset) -> Option<Character> {
        let spec = self.spec(assets, p);
        let mut ch = sr_character::assemble::assemble(assets, &spec).ok()?;
        for part in &mut ch.parts {
            let m = part.mesh.to_ascii_lowercase();
            if HEAD_PREFIXES.iter().any(|x| m.starts_with(x)) {
                for mat in &mut part.materials {
                    if matches!(mat.kind, MaterialKind::Hair | MaterialKind::AlphaTest) {
                        mat.tint = [1.0, 1.0, 1.0, 1.0];
                    }
                }
            }
        }
        Some(ch)
    }
}

/// Is this material's texture recoloured on the PSP? 4 = skin, 8 = hair.
pub fn recolour_flag(mesh: &str, kind: MaterialKind, diffuse: Option<&str>) -> u8 {
    let m = mesh.to_ascii_lowercase();
    if diffuse.is_some_and(is_skin_texture) {
        4
    } else if HEAD_PREFIXES.iter().any(|x| m.starts_with(x)) && matches!(kind, MaterialKind::Hair | MaterialKind::AlphaTest) {
        8
    } else {
        0
    }
}
