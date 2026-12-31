// SPDX-License-Identifier: Apache-2.0
//! Unarmed melee moves for player.pak, exactly as the desktop melee.rs MeleeBook
//! builds them: `melee.xtbl` MeleeMove records whose AttackAnim is an Action ID of
//! the GML1.xtbl `Default` group; the action's triggers (`impact start` /
//! `impact end` / `combo window start` / `start combo`) are frames at 30 per second.
//!
//! Section (appended to player.pak, found through the 8-byte trailer "MELE" + u32
//! offset at the end of the file): u32 count, then 64 B per move: name[24],
//! u16 clip (index into the clip list), u16 flags (1 knockdown, 2 moving attack,
//! 4 knockdown from behind), f32 range, f32 radius, f32 impact start, f32 impact end,
//! f32 combo window start, f32 start combo, u8 next[3][4] (move indices, 255 = none).

use std::collections::HashMap;

const FRAME: f32 = 1.0 / 30.0;

pub struct Move {
    pub name: String,
    pub clip: String,
    pub range: f32,
    pub radius: f32,
    pub flags: u16,
    pub impact: (f32, f32),
    pub combo_open: f32,
    pub combo_start: f32,
    pub next: [Vec<String>; 3],
}

fn gml_actions(gml: &sr_tables::Table, group: &str) -> HashMap<String, (String, Vec<(String, f32)>)> {
    fn walk(e: &sr_tables::Element, out: &mut HashMap<String, (String, Vec<(String, f32)>)>) {
        if e.name == "Action" {
            if let (Some(id), Some(file)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                let clip = file.trim().to_ascii_lowercase();
                let clip = clip.trim_end_matches(".animx").to_owned();
                let mut trig = Vec::new();
                if let Some(t) = e.path("Triggers") {
                    for t in t.children.iter().filter(|c| c.name == "Trigger") {
                        if let (Some(n), Some(f)) = (t.text_at("Name"), t.f32_at("Frame")) {
                            trig.push((n.trim().to_ascii_lowercase(), f));
                        }
                    }
                }
                out.entry(id.trim().to_ascii_lowercase()).or_insert((clip, trig));
            }
            return;
        }
        for c in &e.children {
            walk(c, out);
        }
    }
    let mut out = HashMap::new();
    let sets = gml.records().iter().flat_map(|r| r.children_named("Groups")).flat_map(|g| g.children_named("Group"));
    for g in sets {
        if g.text_at("group").is_some_and(|n| n.trim().eq_ignore_ascii_case(group)) {
            walk(g, &mut out);
        }
    }
    out
}

pub fn book(tables: &sr_tables::TableSet) -> Vec<Move> {
    let (Ok(melee), Ok(gml)) = (tables.get("melee"), tables.get("GML1")) else {
        println!("  melee: tables missing");
        return Vec::new();
    };
    let actions = gml_actions(&gml, "Default");
    let mut moves = Vec::new();
    for r in melee.records() {
        let Some(name) = r.text_at("Name") else { continue };
        let Some(action) = r.text_at("AttackAnim") else { continue };
        let Some((clip, trig)) = actions.get(&action.trim().to_ascii_lowercase()) else { continue };
        let frame = |n: &str| trig.iter().find(|(t, _)| t == n).map(|(_, f)| *f * FRAME);
        let flags: Vec<String> = r.list_at("Flags", "Flag").iter().map(|f| f.trim().to_ascii_lowercase()).collect();
        let links = |list: &str| -> Vec<String> { r.list_at(list, "MeleeMove").iter().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect() };
        let i0 = frame("impact start").unwrap_or(6.0 * FRAME);
        let i1 = frame("impact end").unwrap_or(i0 + 6.0 * FRAME).max(i0 + FRAME);
        let open = frame("combo window start").unwrap_or(i1);
        let start = frame("start combo").unwrap_or(open + 6.0 * FRAME).max(open);
        let mut f = 0u16;
        if flags.iter().any(|x| x == "always knock down") {
            f |= 1;
        }
        if flags.iter().any(|x| x == "moving attack") {
            f |= 2;
        }
        if flags.iter().any(|x| x.starts_with("knock down from behind")) {
            f |= 4;
        }
        moves.push(Move {
            name: name.trim().to_ascii_lowercase(),
            clip: clip.clone(),
            range: r.f32_at("HitRange").unwrap_or(1.0).clamp(0.3, 3.0),
            radius: r.f32_at("HitRadius").unwrap_or(0.15).clamp(0.0, 1.0),
            flags: f,
            impact: (i0, i1),
            combo_open: open,
            combo_start: start,
            next: [links("NextPrimary"), links("NextSecondary"), links("NextSpecial")],
        });
    }
    println!("  melee: {} moves ({})", moves.len(), moves.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(" "));
    moves
}

/// The section bytes; `clip_index` maps a clip name to its player.pak clip index.
pub fn section(moves: &[Move], clip_index: impl Fn(&str) -> Option<usize>) -> Vec<u8> {
    let mut b = Vec::new();
    let kept: Vec<&Move> = moves.iter().filter(|m| clip_index(&m.clip).is_some()).take(255).collect();
    b.extend_from_slice(&(kept.len() as u32).to_le_bytes());
    for m in &kept {
        let mut n = [0u8; 24];
        let l = m.name.len().min(23);
        n[..l].copy_from_slice(&m.name.as_bytes()[..l]);
        b.extend_from_slice(&n);
        b.extend_from_slice(&(clip_index(&m.clip).unwrap() as u16).to_le_bytes());
        b.extend_from_slice(&m.flags.to_le_bytes());
        for v in [m.range, m.radius, m.impact.0, m.impact.1, m.combo_open, m.combo_start] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for list in &m.next {
            let mut idx = [255u8; 4];
            for (k, name) in list.iter().take(4).enumerate() {
                if let Some(i) = kept.iter().position(|x| x.name == *name) {
                    idx[k] = i as u8;
                }
            }
            b.extend_from_slice(&idx);
        }
    }
    b
}
