// SPDX-License-Identifier: Apache-2.0
//! `creator.pak`: the retail player creator for the PSP.
//!
//! A player.pak (SWC1, player.rs) whose character is the retail creator body
//! (pc_body + customization_default_items outfit) wearing EVERY head item the
//! creator offers (all hair styles, eyebrows, sideburns, mustaches, beards) and the
//! eyeballs, with zero morph weights, plus a "CRTR" section (trailer before "MELE"):
//!
//!   "CRC1", u32 catalog_off, u32 parts_off, u32 targets_off, u32 eyes_off, pad
//!   catalog: the desktop CreatorCatalog (creator_core.rs = desktop creator.rs),
//!     serialized field by field (strings u16 len + utf8, f32, u32; see `Ser`).
//!   parts: u32 n, then per part: name[32] (mesh, lower case), u32 first_draw, u32 draws.
//!   targets: u32 n, then per target: u32 name hash, u32 count, u32 data_off;
//!     data: count x (u16 GE vertex, i16 dx, dy, dz) (metres x 8192). The deltas are
//!     exact: each target is assembled alone at weight 1 and diffed against the base
//!     (sr-character applies them linearly: pos += delta * weight).
//!   eyes: u32 n, then per eye colour: name[32], f32 iris rgb, f32 sclera rgb
//!     (pc_eyeballs material constants, desktop look25).
//!
//! The PSP shows/hides parts per draw range, applies morph deltas to the vertex
//! positions, and recolours skin (4) / hair (8) palettes (hair materials baked white).

use crate::creator_core::*;
use sr_character::assemble::{assemble, player_spec, CharacterSpec, ItemSpec};
use sr_character::{Assets, Character, MaterialKind};
use std::collections::HashSet;
use std::sync::Arc;

struct Ser(Vec<u8>);

impl Ser {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn s(&mut self, v: &str) {
        let b = v.as_bytes();
        self.u16(b.len().min(65535) as u16);
        self.0.extend_from_slice(&b[..b.len().min(65535)]);
    }
    fn os(&mut self, v: &Option<String>) {
        match v {
            Some(s) => {
                self.u8(1);
                self.s(s);
            }
            None => self.u8(0),
        }
    }
    fn choice(&mut self, c: &Choice) {
        self.s(&c.name);
        self.s(&c.display);
        self.os(&c.mesh);
        self.os(&c.variant);
        self.s(&c.category);
    }
    fn choices(&mut self, l: &[Choice]) {
        self.u32(l.len() as u32);
        for c in l {
            self.choice(c);
        }
    }
}

const DESKTOP_CREATOR: &str = include_str!("../../../../stilwater/crates/stilwater/src/creator.rs");

fn serialize(c: &CreatorCatalog) -> Vec<u8> {
    let mut w = Ser(Vec::new());
    w.u32(c.sets.len() as u32);
    for s in &c.sets {
        w.s(&s.name);
        w.s(&s.display);
        match s.camera {
            Some(cam) => {
                w.u8(1);
                for v in [cam.distance, cam.angle, cam.offset_y, cam.rotation] {
                    w.f32(v);
                }
            }
            None => w.u8(0),
        }
        w.u32(s.morphs.len() as u32);
        for m in &s.morphs {
            w.u16(*m as u16);
        }
    }
    w.u32(c.morphs.len() as u32);
    for m in &c.morphs {
        w.s(&m.name);
        w.s(&m.display);
        w.s(&m.category);
        w.f32(m.initial);
        w.u8(match m.kind {
            SliderKind::Basic => 0,
            SliderKind::Advanced => 1,
            SliderKind::Hidden => 2,
        });
        w.u32(m.keys.len() as u32);
        for k in &m.keys {
            w.s(&k.name);
            w.u32(k.hash);
            for v in [k.full, k.nill, k.full_shader, k.nill_shader] {
                w.f32(v);
            }
            w.os(&k.variable);
        }
    }
    w.choices(&c.presets);
    w.u32(c.preset_data.len() as u32);
    for p in &c.preset_data {
        w.s(&p.name);
        w.s(&p.display);
        w.u32(p.values.len() as u32);
        for (k, v) in &p.values {
            w.s(k);
            w.f32(*v);
        }
        w.s(&p.hair);
        w.f32(p.hair_length);
        w.s(&p.hair_colour);
        w.s(&p.eye_variant);
    }
    w.u32(c.hair.len() as u32);
    for h in &c.hair {
        w.choice(&h.choice);
        w.u8(h.length_slider as u8);
        let mut cols: Vec<_> = h.colours.iter().collect();
        cols.sort_by(|a, b| a.0.cmp(b.0));
        w.u32(cols.len() as u32);
        for (k, t) in cols {
            w.s(k);
            for v in t {
                w.f32(*v);
            }
        }
    }
    w.choices(&c.eyebrows);
    w.choices(&c.sideburns);
    w.choices(&c.mustaches);
    w.choices(&c.beards);
    w.u32(c.hair_colours.len() as u32);
    for h in &c.hair_colours {
        w.s(&h.name);
        w.s(&h.display_key);
        w.s(&h.display);
        for v in h.tint {
            w.f32(v);
        }
    }
    w.choices(&c.eye_colours);
    // strings the screen asks for: every upper-case literal of the desktop creator.rs,
    // PLAYER_CREATION_* and the catalog's own keys
    let mut want: HashSet<String> = HashSet::new();
    for part in DESKTOP_CREATOR.split('"').skip(1).step_by(2) {
        if part.len() > 3 && part.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') {
            want.insert(part.to_string());
        }
    }
    for h in &c.hair_colours {
        want.insert(h.display_key.clone());
    }
    for h in &c.hair {
        want.extend(h.colours.keys().cloned());
    }
    let mut strings: Vec<(&String, &String)> = c
        .strings
        .iter()
        .filter(|(k, _)| want.contains(k.as_str()) || k.starts_with("PLAYER_CREATION") || k.starts_with("CUST_CAT_HAIR") || k.starts_with("HAIR_COLOR"))
        .collect();
    strings.sort();
    w.u32(strings.len() as u32);
    for (k, v) in strings {
        w.s(k);
        w.s(v);
    }
    w.0
}

fn item(assets: &Assets, mesh: &str, variant: Option<String>) -> ItemSpec {
    let stem = mesh_stem(mesh);
    let m = format!("{stem}_pc.morph_xbox2");
    ItemSpec { morph: assets.exists(&m).then_some(m), mesh: stem, variant }
}

/// desktop character_spec_for_look, wearing every head item.
fn spec_all(assets: &Assets, tables: &sr_tables::TableSet, c: &CreatorCatalog, eye: &str) -> CharacterSpec {
    let mut spec = player_spec(assets).unwrap_or_default();
    spec.name = "player".into();
    spec.lod = 0;
    spec.items.retain(|i| {
        let m = i.mesh.to_ascii_lowercase();
        !HEAD_PREFIXES.iter().any(|p| m.starts_with(p)) && !m.starts_with("pc_eyeballs")
    });
    if let Ok(t) = tables.get("customization_default_items") {
        let outfit: Vec<ItemSpec> = t
            .records()
            .iter()
            .filter_map(|r| r.child("Defaults_List"))
            .flat_map(|l| l.children_named("Default"))
            .filter_map(|d| Some(item(assets, d.text_at("Wear_Option")?, d.text_at("Variant").map(str::to_string))))
            .collect();
        if !outfit.is_empty() {
            spec.items.retain(|i| i.mesh.to_ascii_lowercase().starts_with("pc_body"));
            spec.items.extend(outfit);
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let meshes = c
        .hair
        .iter()
        .map(|h| &h.choice)
        .chain(c.eyebrows.iter())
        .chain(c.sideburns.iter())
        .chain(c.mustaches.iter())
        .chain(c.beards.iter())
        .filter_map(|ch| ch.mesh.clone());
    for m in meshes {
        let stem = mesh_stem(&m);
        if seen.insert(stem.clone()) && assets.exists(&format!("{stem}.cmesh_xbox2")) {
            spec.items.push(item(assets, &stem, None));
        } else if !seen.contains(&stem) {
            println!("  creator: no mesh {stem}");
        }
    }
    spec.items.push(item(assets, "pc_eyeballs", Some(eye.to_string())));
    spec.morph_weights = Vec::new();
    spec
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_path: &str, max_tex: usize) {
    let assets = Assets::from_packset(packs.clone());
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let strings = assets.read("US_Strings.txt").ok();
    let cat = CreatorCatalog::build(&tables, strings.as_deref()).expect("creator tables");
    println!(
        "creator catalog: {} sets, {} sliders, {} presets, {} hair, {} brows, {} sideburns, {} mustaches, {} beards, {} hair colours, {} eye colours, {} strings",
        cat.sets.len(),
        cat.morphs.len(),
        cat.presets.len(),
        cat.hair.len(),
        cat.eyebrows.len(),
        cat.sideburns.len(),
        cat.mustaches.len(),
        cat.beards.len(),
        cat.hair_colours.len(),
        cat.eye_colours.len(),
        cat.strings.len()
    );
    let look = cat.defaults();
    let spec = spec_all(&assets, &tables, &cat, &look.eye_colour);
    let mut ch: Character = assemble(&assets, &spec).expect("assemble creator body");
    // hair materials white: the PSP multiplies the hair palettes by the chosen colour
    for part in &mut ch.parts {
        let m = part.mesh.to_ascii_lowercase();
        if HEAD_PREFIXES.iter().any(|p| m.starts_with(p)) {
            for mat in &mut part.materials {
                if matches!(mat.kind, MaterialKind::Hair | MaterialKind::AlphaTest) {
                    mat.tint = [1.0, 1.0, 1.0, 1.0];
                }
            }
        }
    }
    let base: Vec<Vec<[f32; 3]>> = ch.parts.iter().map(|p| p.vertices.iter().map(|v| v.position).collect()).collect();
    let mut hashes: Vec<u32> = cat.morphs.iter().filter(|m| m.keys.iter().all(|k| k.variable.is_none())).flat_map(|m| m.keys.iter().map(|k| k.hash)).collect();
    hashes.sort_unstable();
    hashes.dedup();
    println!("creator: {} parts, {} morph targets", ch.parts.len(), hashes.len());
    // every target alone at weight 1, diffed per source vertex
    let mut target_deltas: Vec<(u32, Vec<Vec<(u32, [f32; 3])>>)> = Vec::new();
    for (n, &h) in hashes.iter().enumerate() {
        let mut s = spec.clone();
        s.morph_weights = vec![(h, 1.0)];
        let Ok(c2) = assemble(&assets, &s) else {
            println!("  target {h:08x}: assemble failed");
            continue;
        };
        let mut per_part = Vec::new();
        let mut moved = 0;
        for (pi, p) in c2.parts.iter().enumerate() {
            let mut l = Vec::new();
            if let Some(b) = base.get(pi).filter(|b| b.len() == p.vertices.len()) {
                for (vi, v) in p.vertices.iter().enumerate() {
                    let d = [v.position[0] - b[vi][0], v.position[1] - b[vi][1], v.position[2] - b[vi][2]];
                    if d.iter().any(|x| x.abs() > 1.0 / 8192.0) {
                        l.push((vi as u32, d));
                    }
                }
            }
            moved += l.len();
            per_part.push(l);
        }
        if n % 16 == 0 {
            println!("  target {n}/{}: {h:08x} moves {moved} verts", hashes.len());
        }
        target_deltas.push((h, per_part));
    }
    // eye colours (pc_eyeballs material constants; desktop look25)
    let mut eyes: Vec<(String, [f32; 3], [f32; 3])> = Vec::new();
    if let Some(mesh) = assets.read("pc_eyeballs.cmesh_xbox2").ok().and_then(|b| sr_character::cmesh::parse(&b).ok()) {
        for e in &cat.eye_colours {
            let v = e.variant.clone().unwrap_or_else(|| e.name.clone()).to_ascii_lowercase();
            let id = sr_character::assemble::morph_hash(&v);
            if let Some(m) = mesh.materials.iter().find(|m| m.id == id) {
                let iris = m.constant(0x51ba_fab3).unwrap_or([1.0; 4]);
                let sclera = m.constant(sr_character::cmesh::TINT_HASH).unwrap_or([1.0; 4]);
                eyes.push((v, [iris[0], iris[1], iris[2]], [sclera[0], sclera[1], sclera[2]]));
            }
        }
    }
    println!("creator: {} eye colours with constants", eyes.len());
    let catalog = serialize(&cat);
    let extra = move |_ch: &Character, ge_src: &[(u16, u32)], parts: &[(String, u32, u32)]| -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[0..4].copy_from_slice(b"CRC1");
        let set = |b: &mut Vec<u8>, at: usize| {
            let v = b.len() as u32;
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        set(&mut b, 4);
        b.extend_from_slice(&catalog);
        while b.len() % 4 != 0 {
            b.push(0);
        }
        set(&mut b, 8);
        b.extend_from_slice(&(parts.len() as u32).to_le_bytes());
        for (name, first, count) in parts {
            let mut n = [0u8; 32];
            n[..name.len().min(31)].copy_from_slice(&name.as_bytes()[..name.len().min(31)]);
            b.extend_from_slice(&n);
            b.extend_from_slice(&first.to_le_bytes());
            b.extend_from_slice(&count.to_le_bytes());
        }
        // source vertex -> GE vertices
        assert!(ge_src.len() < 65536, "too many GE verts for u16 morph indices");
        let mut map: std::collections::HashMap<(u16, u32), Vec<u16>> = std::collections::HashMap::new();
        for (g, s) in ge_src.iter().enumerate() {
            map.entry(*s).or_default().push(g as u16);
        }
        set(&mut b, 12);
        b.extend_from_slice(&(target_deltas.len() as u32).to_le_bytes());
        let table = b.len();
        b.resize(table + target_deltas.len() * 12, 0);
        let mut total = 0;
        for (k, (h, per_part)) in target_deltas.iter().enumerate() {
            let off = b.len() as u32;
            let mut count = 0u32;
            for (pi, l) in per_part.iter().enumerate() {
                for (vi, d) in l {
                    for g in map.get(&(pi as u16, *vi)).into_iter().flatten() {
                        b.extend_from_slice(&g.to_le_bytes());
                        for c in d {
                            b.extend_from_slice(&((c * 8192.0).round().clamp(-32767.0, 32767.0) as i16).to_le_bytes());
                        }
                        count += 1;
                    }
                }
            }
            total += count;
            let r = table + k * 12;
            b[r..r + 4].copy_from_slice(&h.to_le_bytes());
            b[r + 4..r + 8].copy_from_slice(&count.to_le_bytes());
            b[r + 8..r + 12].copy_from_slice(&off.to_le_bytes());
        }
        set(&mut b, 16);
        b.extend_from_slice(&(eyes.len() as u32).to_le_bytes());
        for (n, iris, sclera) in &eyes {
            let mut nm = [0u8; 32];
            nm[..n.len().min(31)].copy_from_slice(&n.as_bytes()[..n.len().min(31)]);
            b.extend_from_slice(&nm);
            for v in iris.iter().chain(sclera) {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        println!("creator section: catalog {} B, {} parts, {} targets, {} morph entries, {} GE verts", catalog.len(), parts.len(), target_deltas.len(), total, ge_src.len());
        b
    };
    crate::player::build_full(packs, out_path, max_tex, Some(ch), Some(&extra));
}
