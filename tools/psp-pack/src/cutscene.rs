// SPDX-License-Identifier: Apache-2.0
//! s11 cine11: REAL-TIME cutscenes for the PSP (instead of the pre-rendered .swp videos).
//!
//! `psp-pack <packfiles> cutscene <out dir> <name> [max_tex]` writes
//! * `<out dir>/<name>.pak` ("SWCS"): actors, shot starts, subtitles, then a FRAME STREAM at FPS:
//!   per frame the camera (engine eye / forward / up, vertical fov, black fade, shot) and per actor
//!   its model position + yaw + visible flag and the bone local rotations (i16 x4) plus the local
//!   positions of the few bones whose translation moves (i16 x3 / 1024 m). The PSP reads one frame
//!   at a time from the Memory Stick (no clip data resident).
//! * `<out dir>/<name>_l<n>.pak`: one SWC1 look per actor char type (player.rs build_full, no clips).
//!   The player actor (#PLAYER#) has no look: the PSP draws the in-game (created) player.
//!
//! The scene logic is the desktop engine's (stilwater/crates/stilwater/src/cutscene: def.rs load,
//! csc.rs camera track, lua.rs shot calls, runtime.rs pose()/camera()/fov_fit/root_motion, subs.rs),
//! re-implemented here (the desktop crate is an app with a GPU renderer; its sources are untouched).
//!
//! Layout (little endian):
//!   0 "SWCS", 4 version (2), 8 actors, 12 frames, 16 f32 fps, 20 f32 duration, 24 frame stride,
//!   28 stream offset, 32 actor table offset, 36 subtitle table offset, 40 subtitles, 44 looks,
//!   48 shots, 52 shot table offset (f32 start per shot), 56 head size (= stream offset), pad to 64.
//!   Actor (64 B): name[24], i32 look (-1 = player), u32 bones, u32 moving bones, u32 record offset
//!   in the frame, u32 record size, u32 const positions offset (bones x 3 f32), u32 moving list offset
//!   (u16 bone indices), f32 height, pad.
//!   Subtitle (16 B): f32 start, f32 end, u32 text offset, u32 text length (UTF-8 bytes).
//!   Frame: camera 48 B: f32 eye[3], fwd[3], up[3], vfov (degrees), fade (0..1 black), u32 shot;
//!   then each actor: f32 pos[3], f32 yaw, u32 flags (1 = visible), pad x3 (32 B),
//!   bones x i16 quat xyzw (/32767), moving x (i16 pos xyz /1024, pad).

use glam::{Quat, Vec3};
use sr_character::Assets;
use std::sync::Arc;

pub const FPS: f32 = 15.0;
/// GUESSED (desktop runtime.rs): the CSC fov channel is the HORIZONTAL fov of a 16:9 frame.
fn fov_fit(h_deg: f32) -> f32 {
    let v = 2.0 * ((h_deg.to_radians() * 0.5).tan() / (16.0 / 9.0)).atan();
    v.to_degrees().clamp(5.0, 120.0)
}

// ---------------------------------------------------------------- camera (desktop csc.rs)
#[derive(Clone, Debug, Default)]
struct Channel<T> {
    times: Vec<f32>,
    values: Vec<T>,
}

#[derive(Clone, Debug, Default)]
struct Shot {
    start: f32,
    end: f32,
    pos: Channel<Vec3>,
    rot: Channel<Quat>,
    fov: Channel<f32>,
}

fn find(times: &[f32], t: f32) -> (usize, usize, f32) {
    let n = times.len();
    if n <= 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    for i in 1..n {
        if t <= times[i] {
            let span = (times[i] - times[i - 1]).max(1e-6);
            return (i - 1, i, ((t - times[i - 1]) / span).clamp(0.0, 1.0));
        }
    }
    (n - 1, n - 1, 0.0)
}

fn be32(d: &[u8], at: usize) -> Result<u32, String> {
    d.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("csc truncated at {at:#x}"))
}
fn bef(d: &[u8], at: usize) -> Result<f32, String> {
    let v = f32::from_bits(be32(d, at)?);
    if v.is_finite() { Ok(v) } else { Err(format!("csc non-finite at {at:#x}")) }
}

fn parse_csc(d: &[u8]) -> Result<Vec<Shot>, String> {
    let u16b = |at: usize| d.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or("csc truncated");
    if u16b(0)? != 4 {
        return Err("csc version".into());
    }
    let n = u16b(2)? as usize;
    if n == 0 || n > 512 {
        return Err(format!("csc {n} shots"));
    }
    let mut cur = 8 + be32(d, 4)? as usize;
    let mut raw = Vec::new();
    let mut bounds = Vec::new();
    for s in 0..n {
        let mut ch = [(0usize, 0usize, 0usize); 8];
        for c in ch.iter_mut() {
            *c = ((be32(d, cur)? >> 16) as usize, be32(d, cur + 4)? as usize, be32(d, cur + 8)? as usize);
            cur += 12;
        }
        if s + 1 < n {
            bounds.push((bef(d, cur)?, bef(d, cur + 4)?));
            cur += 8;
        }
        raw.push(ch);
    }
    let fs = |at: usize, k: usize| -> Result<Vec<f32>, String> { (0..k).map(|i| bef(d, at + i * 4)).collect() };
    let mut shots = Vec::new();
    for (i, ch) in raw.iter().enumerate() {
        let start = if i == 0 { 0.0 } else { bounds[i - 1].0 };
        let end = if i < bounds.len() { bounds[i].0 } else if i > 0 { bounds[i - 1].1 } else { 0.0 };
        let (pc, pv, pt) = ch[0];
        let (rc, rv, rt) = ch[1];
        let (fc, fv, ft) = ch[2];
        let pvals = fs(pv, pc * 3)?;
        let pos = Channel { times: fs(pt, pc)?, values: pvals.chunks_exact(3).map(|v| Vec3::new(v[0], v[1], v[2])).collect() };
        let mut rvals = Vec::new();
        for k in 0..rc {
            let q = |j: usize| u16b(rv + k * 8 + j * 2).map(|v| v as i16 as f32 / 16384.0);
            rvals.push(Quat::from_xyzw(q(0)?, q(1)?, q(2)?, q(3)?).normalize());
        }
        let rot = Channel { times: fs(rt, rc)?, values: rvals };
        let fov = Channel { times: fs(ft, fc)?, values: fs(fv, fc)? };
        if pos.values.is_empty() {
            return Err(format!("csc shot {i} no position keys"));
        }
        shots.push(Shot { start, end: end.max(start), pos, rot, fov });
    }
    Ok(shots)
}

fn shot_at(shots: &[Shot], t: f32) -> usize {
    shots.iter().position(|s| t < s.end).unwrap_or(shots.len() - 1)
}

fn cam_sample(shots: &[Shot], t: f32) -> (usize, Vec3, Quat, f32) {
    let i = shot_at(shots, t);
    let s = &shots[i];
    let (a, b, u) = find(&s.pos.times, t);
    let pos = s.pos.values[a].lerp(s.pos.values[b], u);
    let rot = if s.rot.values.is_empty() {
        Quat::IDENTITY
    } else {
        let (a, b, u) = find(&s.rot.times, t);
        s.rot.values[a].slerp(s.rot.values[b], u).normalize()
    };
    let fov = if s.fov.values.is_empty() {
        0.873
    } else {
        let (a, b, u) = find(&s.fov.times, t);
        s.fov.values[a] + (s.fov.values[b] - s.fov.values[a]) * u
    };
    (i, pos, rot, fov)
}

// ---------------------------------------------------------------- Lua shot calls (desktop lua.rs)
#[derive(Clone, Debug)]
enum Call {
    Teleport(String, Vec3, String),
    Action(String, String),
    FadeIn(f32),
    FadeOut(f32),
    Slate(String),
    Hide(String),
    Show(String),
    Delay(f32),
    /// s15 cine15: inv_item_equip(item, actor)
    Equip(String, String),
    /// s15 cine15: npc_unholster_best_weapon(actor) (desktop front26: the gun comes out)
    Unholster(String),
    Other,
}

fn args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in raw.chars() {
        match c {
            '"' => q = !q,
            ',' if !q => out.push(std::mem::take(&mut cur).trim().to_owned()),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    out
}

fn num(s: Option<&String>) -> f32 {
    s.and_then(|s| s.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn call(name: &str, raw: &str) -> Call {
    let a = args(raw);
    let s = |i: usize| a.get(i).cloned().unwrap_or_default();
    match name {
        "teleport_to_slate_pos" => Call::Teleport(s(0), Vec3::new(num(a.get(1)), num(a.get(2)), num(a.get(3))), s(4)),
        "play_custom_action_do" => Call::Action(s(0), s(1)),
        "fade_in" => Call::FadeIn(num(a.first()).max(0.0)),
        "fade_out" => Call::FadeOut(num(a.first()).max(0.0)),
        "delay" => Call::Delay(num(a.first()).max(0.0)),
        "select_slate" => Call::Slate(s(0)),
        "character_hide" => Call::Hide(s(0)),
        "character_show" => Call::Show(s(0)),
        "inv_item_equip" => Call::Equip(s(0), s(1)), // s15 cine15
        "npc_unholster_best_weapon" => Call::Unholster(s(0)), // s15 cine15
        _ => Call::Other,
    }
}

fn line_calls(line: &str) -> Vec<(String, String)> {
    let line = line.split("--").next().unwrap_or("");
    let mut out = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let name = &line[s..i];
            if i < b.len() && b[i] == b'(' {
                let mut depth = 0;
                let mut q = false;
                let a0 = i + 1;
                while i < b.len() {
                    match b[i] {
                        b'"' => q = !q,
                        b'(' if !q => depth += 1,
                        b')' if !q => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                let a1 = i.min(line.len());
                if name != "function" {
                    out.push((name.to_owned(), line[a0.min(a1)..a1].to_owned()));
                }
            }
        }
        i += 1;
    }
    out
}

/// (0-based shot, calls) from `cutscene_main`'s thread_new_cutscene_shot("shotN", N).
fn parse_lua(src: &str) -> Vec<(usize, Vec<Call>)> {
    let mut bodies: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut cur: Option<(String, Vec<(String, String)>)> = None;
    for line in src.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("function ") {
            if let Some(c) = cur.take() {
                bodies.push(c);
            }
            cur = Some((rest.split('(').next().unwrap_or("").trim().to_owned(), Vec::new()));
            continue;
        }
        if t == "end" {
            if let Some(c) = cur.take() {
                bodies.push(c);
            }
            continue;
        }
        if let Some((_, calls)) = cur.as_mut() {
            calls.extend(line_calls(t));
        }
    }
    if let Some(c) = cur.take() {
        bodies.push(c);
    }
    let mut shot_fn: Vec<(String, usize)> = Vec::new();
    for (f, calls) in &bodies {
        if f == "cutscene_main" {
            for (n, a) in calls {
                let a = args(a);
                if n == "thread_new_cutscene_shot" {
                    if let (Some(fname), Some(i)) = (a.first(), a.get(1).and_then(|s| s.parse::<usize>().ok())) {
                        shot_fn.push((fname.clone(), i.saturating_sub(1)));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (fname, idx) in shot_fn {
        if let Some((_, calls)) = bodies.iter().find(|(f, _)| *f == fname) {
            out.push((idx, calls.iter().map(|(n, a)| call(n, a)).collect()));
        }
    }
    out.sort_by_key(|x| x.0);
    out
}

// ---------------------------------------------------------------- subtitles (desktop subs.rs)
fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let a = s.find(&format!("<{t}>"))? + t.len() + 2;
    let b = s[a..].find(&format!("</{t}>"))? + a;
    Some(s[a..b].trim())
}

fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strings(bytes: &[u8]) -> std::collections::HashMap<String, String> {
    let text = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        bytes.iter().map(|&b| b as char).collect()
    };
    let mut map = std::collections::HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                map.insert(k.to_ascii_lowercase(), v.trim_end_matches('\r').to_string());
            }
        }
    }
    map
}

fn split_sentences(text: &str, max: usize) -> Vec<String> {
    if text.chars().count() <= max {
        return vec![text.to_owned()];
    }
    let mut sentences: Vec<String> = Vec::new();
    let mut cur = String::new();
    let cs: Vec<char> = text.chars().collect();
    for (i, &ch) in cs.iter().enumerate() {
        cur.push(ch);
        let end = matches!(ch, '.' | '!' | '?') && cs.get(i + 1).is_none_or(|n| n.is_whitespace()) && !cs.get(i + 1).is_some_and(|n| matches!(n, '.' | '!' | '?'));
        if end {
            let t = cur.trim().to_owned();
            if !t.is_empty() {
                sentences.push(t);
            }
            cur.clear();
        }
    }
    let t = cur.trim().to_owned();
    if !t.is_empty() {
        sentences.push(t);
    }
    let mut out: Vec<String> = Vec::new();
    for snt in sentences {
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + snt.chars().count() <= max => {
                l.push(' ');
                l.push_str(&snt);
            }
            _ => out.push(snt),
        }
    }
    out
}

fn subtitles(packs: &sr_formats::vpp::PackSet, stem: &str) -> Vec<(f32, f32, String)> {
    let Ok(x) = packs.read("cutscene.xtbl") else { return Vec::new() };
    let xtbl = String::from_utf8_lossy(&x).into_owned();
    let strs = packs.read("US_Strings.txt").map(|b| strings(&b)).unwrap_or_default();
    let needle = format!("<name>{}</name>", stem.to_ascii_lowercase());
    let lower = xtbl.to_ascii_lowercase();
    let Some(p) = lower.find(&needle) else { return Vec::new() };
    let rest = &xtbl[p + needle.len()..];
    let rl = &lower[p + needle.len()..];
    let end = [rl.find("</cutscene>"), rl.find("<name>")].into_iter().flatten().min().unwrap_or(rest.len());
    let body = &rest[..end];
    let Some(sp) = body.find("<Subtitles>") else { return Vec::new() };
    let mut raw: Vec<(f32, String, String)> = Vec::new();
    for blk in body[sp..].split("<Subtitle>").skip(1) {
        let (Some(id), Some(st)) = (tag(blk, "DisplayText"), tag(blk, "StartTime")) else { continue };
        let Ok(st) = st.parse::<f32>() else { continue };
        raw.push((st, id.to_owned(), tag(blk, "Hint").unwrap_or("").to_owned()));
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (i, (st, id, hint)) in raw.iter().enumerate() {
        let (text, dur) = match strs.get(&id.to_ascii_lowercase()) {
            Some(v) => {
                let v = v.trim();
                match v.rfind("\\n").and_then(|i| v[i + 2..].trim().parse::<f32>().ok().map(|ms| (i, ms))) {
                    Some((i, ms)) => (v[..i].replace("\\n", " ").trim().to_owned(), Some(ms / 1000.0)),
                    None => (v.replace("\\n", " "), None),
                }
            }
            None => (hint.clone(), None),
        };
        let next = raw.get(i + 1).map(|n| n.0);
        let end = match (dur, next) {
            (Some(d), Some(n)) => (st + d).min(n),
            (Some(d), None) => st + d,
            (None, Some(n)) => n,
            (None, None) => *st,
        };
        let text = strip_markup(&text);
        let chunks = split_sentences(&text, 100);
        let total: usize = chunks.iter().map(|c| c.chars().count().max(1)).sum();
        let mut t0 = *st;
        for (k, c) in chunks.iter().enumerate() {
            let t1 = if k + 1 == chunks.len() { end } else { t0 + (end - st) * c.chars().count().max(1) as f32 / total as f32 };
            out.push((t0, t1, c.clone()));
            t0 = t1;
        }
    }
    out
}

// ---------------------------------------------------------------- scene (desktop def.rs + runtime.rs pose)
struct Actor {
    name: String,
    preset: String,
    player: bool,
    /// (shot, pos, clip)
    shots: Vec<(usize, Option<Vec3>, Option<String>)>,
    visible: Vec<(usize, bool)>,
    visible_late: Vec<(f32, bool)>,
    slates: Vec<(usize, String)>,
    /// PSP GUESSED: actors with no clip at all (scripted_event "stand" etc.) loop the stand idle.
    nav_yaw: f32,
    /// s15 cine15: held items (shot, item) from CTS +Item (shot 0) and inv_item_equip; first firearm equip shot
    items: Vec<(usize, String)>,
    armed: Option<usize>,
    /// s15 cine15: tss_intro ambient walkers / standers (desktop def.rs install_tss_intro_ambient)
    amb: Option<Amb>,
}

/// s15 cine15: desktop AmbientDef (scripted_event move_to / play_action_sequence as a function of time).
#[derive(Clone)]
struct Amb {
    start_shot: usize,
    target: Vec3,
    speed: Option<f32>,
    start_yaw: f32,
    clips: Vec<String>,
    idle: String,
}

/// desktop runtime.rs is_firearm (cut32: a firearm equipped later by Lua is holstered until then).
fn is_firearm(item: &str) -> bool {
    let i = item.to_ascii_lowercase();
    ["magnum", "eagle", "mac10", "ak47", "tec9", "beretta", "glock", "uzi", "shotgun", "pistol", "rifle", "smg", "colt", "kobra", "vice9", "mp5", "sniper", "m16", "t3k", "ar50"].iter().any(|k| i.contains(k))
}

/// desktop arsenal.rs mesh_names + items_inventory Mesh/Filename + '<item>.smesh_xbox2' (runtime.rs held items).
fn item_meshes(item: &str, inv: &std::collections::HashMap<String, String>) -> Vec<String> {
    let w = item.trim().to_ascii_lowercase();
    let mut v: Vec<String> = inv.get(&w).cloned().into_iter().collect();
    let names: &[&str] = match w.as_str() {
        "glock" | "glockl" | "beretta" | "desert eagle" | "desert_eagle_gold" | "tanya_pistol" => &["p_glock21c.smesh_xbox2"],
        "magnum" | "magnuml" => &["p_colt_anaconda.smesh_xbox2"],
        "mac10" | "mac10l" => &["p_mac_10.smesh_xbox2"],
        "tec9" => &["p_tec9.smesh_xbox2"],
        "twelve_gauge" | "pimpcane" => &["p_dblb_shotgun.smesh_xbox2"],
        "pump_action_shotgun" => &["cut_shotgun.smesh_xbox2", "p_dblb_shotgun.smesh_xbox2"],
        "spas12" => &["p_spas_12.smesh_xbox2"],
        "ak47" | "ak47l" | "m16" => &["cut_ak47.smesh_xbox2"],
        "knife" | "knifel" => &["p_knife.smesh_xbox2"],
        "baseball_bat" => &["p_batwood.smesh_xbox2"],
        _ => &[],
    };
    v.extend(names.iter().map(|x| (*x).to_owned()));
    v.push(format!("{}.smesh_xbox2", w.replace(' ', "_")));
    v
}

/// s15 cine15: the player's own pak holds the game weapons (weapons.rs WEAPONS order); index for an item.
fn player_item(item: &str) -> Option<u32> {
    let w = item.trim().to_ascii_lowercase();
    let k = if w.contains("bat") { "baseball_bat" } else if w.contains("glock") || w.contains("beretta") || w.contains("eagle") || w.contains("magnum") || w.contains("pistol") { "glock" } else if w.contains("tec9") || w.contains("mac10") { "tec9" } else if w.contains("shotgun") || w.contains("gauge") { "pump_action_shotgun" } else if w.contains("ak47") || w.contains("m16") { "ak47" } else { return None };
    crate::weapons::WEAPONS.iter().position(|(n, _)| *n == k).map(|i| i as u32)
}

impl Actor {
    fn state_pos(&self, shot: usize) -> Option<Vec3> {
        let mut pos = None;
        for (s, p, _) in self.shots.iter().filter(|(s, _, _)| *s <= shot) {
            if p.is_some() {
                pos = *p;
            }
        }
        pos
    }
    fn visible_at_t(&self, shot: usize, t: f32, shot_start: impl Fn(usize) -> f32) -> bool {
        let a = self.visible.iter().filter(|(s, _)| *s <= shot).last().map(|(s, v)| (shot_start(*s), *v));
        let b = self.visible_late.iter().filter(|(at, _)| *at <= t).last().copied();
        match (a, b) {
            (Some(a), Some(b)) => if b.0 >= a.0 { b.1 } else { a.1 },
            (Some(x), None) | (None, Some(x)) => x.1,
            (None, None) => true,
        }
    }
    fn slate_at(&self, shot: usize) -> Option<&str> {
        self.slates.iter().filter(|(s, _)| *s <= shot).last().map(|(_, n)| n.as_str())
    }
    fn clips(&self) -> impl Iterator<Item = &str> {
        self.shots.iter().filter_map(|(_, _, c)| c.as_deref())
    }
}

/// Game to engine space (mirror X).
fn engine(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

fn root_motion(anim: &sr_anim::Anim, t: f32) -> Vec3 {
    let total = anim.root_motion_translation;
    if !total.is_finite() || total.length() < 1e-4 {
        return Vec3::ZERO;
    }
    let end = anim.ticks as f32;
    let u = if anim.duration() > 1e-3 { (t / anim.duration()).clamp(0.0, 1.0) } else { 1.0 };
    if let Some(m) = &anim.motion {
        if m.pos_times.windows(2).all(|w| w[0] <= w[1]) && m.pos_times.last().is_none_or(|&x| x <= anim.ticks) {
            if let (Some(a), Some(b)) = (m.position_at(0.0), m.position_at(end)) {
                if ((b - a) - total).length() < 0.05 + 0.1 * total.length() {
                    if let Some(p) = m.position_at(t * sr_anim::TICKS_PER_SECOND) {
                        return (p - a) + (total - (b - a)) * u;
                    }
                }
            }
        }
    }
    total * u
}

fn push_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn push_f32(b: &mut Vec<u8>, v: f32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn set_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn slate_at_shot(v: &[Option<String>], shot: usize) -> Option<&str> {
    v.iter().take(shot + 1).rev().find_map(|s| s.as_deref())
}

fn actor_index(actors: &mut Vec<Actor>, a: &str) -> usize {
    if let Some(i) = actors.iter().position(|x| x.name.eq_ignore_ascii_case(a)) {
        return i;
    }
    let player = a.eq_ignore_ascii_case("#PLAYER#");
    actors.push(Actor { name: a.to_owned(), preset: if player { "player".into() } else { a.trim_start_matches("CS_").to_owned() }, player, shots: Vec::new(), visible: Vec::new(), visible_late: Vec::new(), slates: Vec::new(), nav_yaw: 0.0, items: Vec::new(), armed: None, amb: None });
    actors.len() - 1
}

/// s29 cs29 (USER HW test 17:21: tss_intro's 'watches' dude "looks like fkn shit"): generic (`_X_`) actors the camera
/// is built around get their own look like a named character: CTS variant, LOD 0 (desktop mesh), FEATURED_TEX px
/// textures (thugs: cheapest LOD, max_tex px, one shared look per type). Cutscene looks are loaded only while the
/// scene plays.
const FEATURED: &[(&str, &str)] = &[("tss_intro", "CS_hustler")];
const FEATURED_TEX: usize = 128;
fn featured(stem: &str, actor: &str) -> bool {
    FEATURED.iter().any(|(s, a)| s.eq_ignore_ascii_case(stem) && a.eq_ignore_ascii_case(actor))
}

/// s31 cs31: pseudo LOD: LOD 2 body + LOD 0 head.
const HYBRID: usize = 9;
/// s31 cs31: a material on the head (by its texture name; hair by its shader).
fn head_material(m: &sr_character::PartMaterial) -> bool {
    let n = m.diffuse.as_deref().unwrap_or("").to_ascii_lowercase();
    m.kind == sr_character::MaterialKind::Hair
        || ["head", "face", "eye", "teeth", "hair", "afro", "cornrow", "dlock", "hat", "cap", "bandana", "headband", "visor", "beard", "mustache", "brow", "slick", "_mh_", "fedora"].iter().any(|x| n.contains(x))
}

/// s15 cine15: the car paint of cs_ props (desktop runtime.rs prop_paint); s31 cs31: own function (looks are built late).
fn paint(assets: &Assets, preset: &str, ch: &mut sr_character::Character) {
    if preset.to_ascii_lowercase().starts_with("cs_") {
        for part in &mut ch.parts {
            let Ok(bytes) = assets.read(&part.mesh) else { continue };
            let Ok(mesh) = sr_character::cmesh::parse(&bytes) else { continue };
            for m in mesh.materials.iter().filter(|m| m.shader == 0x1468_d022) {
                let Some(k) = m.constant(0x6d36_ce11) else { continue };
                if k.len() < 3 || !k[..3].iter().all(|v| v.is_finite() && (0.0..=4.0).contains(v)) {
                    continue;
                }
                for pm in part.materials.iter_mut().filter(|pm| pm.id == m.id) {
                    pm.tint = [k[0], k[1], k[2], 1.0];
                    println!("  paint {} {} {:08x} = {:.3?}", preset, part.mesh, m.id, &k[..3]);
                }
            }
        }
    }
}

pub fn build(packs: Arc<sr_formats::vpp::PackSet>, out_dir: &str, name: &str, max_tex: usize) {
    std::fs::create_dir_all(out_dir).expect("out dir");
    let stem = name.trim().to_ascii_lowercase();
    let read = |ext: &str| packs.read(&format!("{stem}.{ext}"));
    let shots = match read("csc_xbox2").map_err(|e| e.to_string()).and_then(|b| parse_csc(&b)) {
        Ok(s) => s,
        Err(e) => {
            println!("cutscene {stem}: camera: {e}");
            std::process::exit(1);
        }
    };
    let duration = shots.last().map_or(0.0, |s| s.end);
    let cts = read("cts").ok().and_then(|b| sr_cutscene::parse(&b).ok());
    let scene = cts.as_ref().map(|c| c.scene());
    let lua = read("lua").map(|b| parse_lua(&String::from_utf8_lossy(&b))).unwrap_or_default();
    // slates (desktop def.rs: CS_$IngamePos origin for every slate, yaw = the slate navpoint's)
    let mut origin = Vec3::ZERO;
    let mut slate_yaw = 0.0f32;
    let mut slates: Vec<(String, f32)> = Vec::new();
    let mut actors: Vec<Actor> = Vec::new();
    if let Some(sc) = &scene {
        match sc.navpoints.iter().find(|n| n.name.eq_ignore_ascii_case("CS_$IngamePos")).and_then(|n| n.position) {
            Some(p) => origin = p,
            None => println!("cutscene {stem}: no CS_$IngamePos (slate at the origin, UNRESOLVED)"),
        }
        for n in &sc.navpoints {
            if let Some(s) = n.slate_name.as_deref() {
                if !slates.iter().any(|x| x.0.eq_ignore_ascii_case(s)) {
                    slates.push((s.to_owned(), n.orientation.as_ref().and_then(|o| o.angle).unwrap_or(0.0)));
                }
            }
        }
        if let Some(a) = sc.navpoints.iter().find(|n| n.slate_name.is_some()).and_then(|n| n.orientation.as_ref()).and_then(|o| o.angle) {
            slate_yaw = a;
        }
        for c in &sc.characters {
            let preset = c.character_type.clone().unwrap_or_else(|| c.name.trim_start_matches("CS_").to_owned());
            // s29 cs29: FEATURED actors get their CTS +Variant (desktop def.rs: `<type>#<variant>`; the PSP ignored it =
            // the type's most likely variant: tss_intro's watch seller came out white with ginger hair, desktop black
            // with sunglasses). Other actors keep sharing one look per type (RAM).
            // job 29002 log: every tss_intro gang member has its own intro variant (intro_vkc, intro_wra, ...): the
            // VKs came out with the default look's bandana over the whole face (desktop: headband) -> every actor with a
            // real CTS +Variant gets it, and the look key includes the variant (actors of one type + variant share a look).
            let preset = match c.variant.as_deref().map(str::trim) {
                Some(v) if !v.is_empty() && !v.eq_ignore_ascii_case("undefined") => format!("{preset}#{v}"),
                _ => preset,
            };
            println!("  cts actor {} type {preset} variant {:?} featured {}", c.name, c.variant, featured(&stem, &c.name));
            let nav = c.start_nav.as_deref().and_then(|n| sc.navpoints.iter().find(|p| p.name.eq_ignore_ascii_case(n)));
            let start = nav.and_then(|n| n.position);
            let slate = nav.and_then(|n| n.uses_slate.clone());
            let nav_yaw = nav.and_then(|n| n.orientation.as_ref()).and_then(|o| o.angle).unwrap_or(0.0);
            // s15 cine15 (desktop def.rs s10-tss_props): CTS +Item = initial inventory
            let items: Vec<(usize, String)> = c.extra.attributes.iter().filter(|a| a.key.eq_ignore_ascii_case("Item")).filter_map(|a| a.value.as_text()).map(|i| (0, i.to_owned())).collect();
            actors.push(Actor {
                name: c.name.clone(),
                preset,
                player: false,
                shots: start.map(|p| vec![(0, Some(p), None)]).unwrap_or_default(),
                visible: Vec::new(),
                visible_late: Vec::new(),
                slates: slate.map(|s| vec![(0, s)]).unwrap_or_default(),
                nav_yaw,
                items,
                armed: None,
                amb: None,
            });
        }
    }
    // s15 cine15 (USER: tss01_scene03 = 'just a skybox'): scene03 has no CS_$IngamePos -> slate at the world origin,
    // the whole scene played at (0,0,0), far from any city cell. Desktop def.rs scene14: resolve the slate from
    // another cutscene CTS that names the same slate and has CS_$IngamePos (tss01_scene01/02: slate_chruch_yard).
    let has_origin = scene.as_ref().is_some_and(|sc| sc.navpoints.iter().any(|n| n.name.eq_ignore_ascii_case("CS_$IngamePos") && n.position.is_some()));
    if !has_origin && !slates.is_empty() {
        let mut names: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.clone()).collect();
        names.sort();
        names.dedup();
        'files: for file in names {
            if file.to_ascii_lowercase().trim_end_matches(".cts") == stem {
                continue;
            }
            let Ok(bytes) = packs.read(&file) else { continue };
            let Ok(other) = sr_cutscene::parse(&bytes) else { continue };
            let sc = other.scene();
            let Some(o) = sc.navpoints.iter().find(|x| x.name.eq_ignore_ascii_case("CS_$IngamePos")).and_then(|x| x.position) else { continue };
            for n in &sc.navpoints {
                let Some(name) = n.slate_name.as_deref() else { continue };
                if let Some(sl) = slates.iter_mut().find(|x| x.0.eq_ignore_ascii_case(name)) {
                    origin = o;
                    sl.1 = n.orientation.as_ref().and_then(|a| a.angle).unwrap_or(sl.1);
                    slate_yaw = sl.1;
                    println!("cutscene {stem}: slate {name} anchored from {file} at {o:?} yaw {:.3}", sl.1);
                    break 'files;
                }
            }
        }
    }
    let mut shot_slates: Vec<Option<String>> = vec![None; shots.len()];
    let mut fades: Vec<(f32, bool, f32)> = Vec::new();
    let (mut fade_in, mut fade_out) = (0.0f32, 0.0f32);
    let last = shots.len().saturating_sub(1);
    for (idx, calls) in &lua {
        let shot = (*idx).min(last);
        let shot_t = shots[shot].start;
        let mut delay = 0.0f32;
        for c in calls {
            match c {
                Call::Teleport(a, p, slate) => {
                    let i = actor_index(&mut actors, a);
                    actors[i].shots.push((shot, Some(*p), None));
                    actors[i].slates.push((shot, slate.clone()));
                }
                Call::Action(a, clip) => {
                    let i = actor_index(&mut actors, a);
                    actors[i].shots.push((shot, None, Some(clip.clone())));
                }
                Call::Slate(s) => shot_slates[shot] = Some(s.clone()),
                Call::Delay(s) => delay += *s,
                Call::FadeIn(s) => {
                    if shot == 0 && delay == 0.0 {
                        fade_in = *s;
                    }
                    fades.push((shot_t + delay, false, *s));
                }
                Call::FadeOut(s) => {
                    fade_out = *s;
                    fades.push((shot_t + delay, true, *s));
                }
                Call::Hide(a) | Call::Show(a) => {
                    let show = matches!(c, Call::Show(_));
                    let i = actor_index(&mut actors, a);
                    if delay > 0.0 {
                        actors[i].visible_late.push((shot_t + delay, show));
                    } else {
                        actors[i].visible.push((shot, show));
                    }
                }
                Call::Equip(item, a) => {
                    // s15 cine15 (desktop def.rs cutscene10 / front26)
                    let i = actor_index(&mut actors, a);
                    if is_firearm(item) {
                        actors[i].armed = Some(actors[i].armed.map_or(shot, |s| s.min(shot)));
                    }
                    actors[i].items.push((shot, item.clone()));
                }
                Call::Unholster(a) => {
                    let i = actor_index(&mut actors, a);
                    actors[i].armed = Some(actors[i].armed.map_or(shot, |s| s.min(shot)));
                }
                Call::Other => {}
            }
        }
    }
    // s15 cine15: desktop def.rs install_tss_intro_ambient (scene14 VERIFIED clips; GUESSED fallbacks there)
    if stem == "tss_intro" {
        let mut set = |name: &str, start_shot: usize, target: Vec3, speed: Option<f32>, start_yaw: f32, clips: &[&str], idle: &str| {
            if let Some(a) = actors.iter_mut().find(|a| a.name.eq_ignore_ascii_case(name)) {
                a.amb = Some(Amb { start_shot, target, speed, start_yaw, clips: clips.iter().map(|s| (*s).to_owned()).collect(), idle: idle.to_owned() });
            }
        };
        set("CS_walker01", 0, Vec3::new(16.382, 0.0, 0.884), Some(1.0), 1.58368, &["pfl1_bs_walk"], "pfl1_bs_sd");
        set("CS_walker02", 0, Vec3::new(10.969, -0.001, -0.750), Some(1.0), 5.14248, &["pfl1_bs_walk"], "pfl1_bs_sd");
        set("CS_ho02", 0, Vec3::new(6.131, 0.0, -1.293), None, 5.34738, &[], "pfl1_bs_sd");
        set("CS_stander01", 0, Vec3::new(5.136, 0.0, -0.875), None, 2.09115, &["pml1_dk_sd", "pml1_bs_sd_talk_yel"], "pml1_dk_sd");
        set("CS_walker03", 2, Vec3::new(-22.124, -0.001, -0.491), Some(3.0), 0.0682402, &["pfl1_bs_run"], "pfl1_bs_sd");
        set("CS_ho03", 3, Vec3::new(-27.908, 0.0, 17.157), None, 2.87194, &["pfl1_bs_sd", "pfl1_bs_sd_idle_flr"], "pfl1_bs_sd");
        set("CS_ho04", 3, Vec3::new(-31.030, 0.0, 15.941), None, 2.87194, &["pfl1_bs_sd", "pfl1_bs_sd_idle_hair"], "pfl1_bs_sd");
        set("CS_stander02", 4, Vec3::new(-4.522, 0.0, -28.940), None, 4.56865, &[], "pml1_bs_sd_reac_srp");
        set("CS_stander03", 4, Vec3::new(-5.023, 0.0, -29.072), None, 1.47209, &[], "pml1_dk_sd");
    }
    fades.sort_by(|a, b| a.0.total_cmp(&b.0));
    let fade_at = |t: f32| -> f32 {
        if let Some(first) = fades.first() {
            let mut a = if first.1 { 0.0 } else { 1.0 };
            for &(start, out, dur) in &fades {
                if t < start {
                    break;
                }
                let u = if dur > 1e-4 { ((t - start) / dur).clamp(0.0, 1.0) } else { 1.0 };
                let target = if out { 1.0 } else { 0.0 };
                a = a + (target - a) * u;
            }
            return a.clamp(0.0, 1.0);
        }
        let mut f = 0.0f32;
        if fade_in > 0.0 && t < fade_in {
            f = 1.0 - t / fade_in;
        }
        if fade_out > 0.0 && duration - t < fade_out {
            f = f.max(1.0 - (duration - t) / fade_out);
        }
        f
    };
    let slate_yaw_of = |s: Option<&str>| -> f32 { s.and_then(|n| slates.iter().find(|x| x.0.eq_ignore_ascii_case(n))).map_or(slate_yaw, |x| x.1) };
    let world = |slate: Option<&str>, local: Vec3| engine(origin + Quat::from_rotation_y(slate_yaw_of(slate)) * local);
    let world_dir = |slate: Option<&str>, local: Vec3| engine(Quat::from_rotation_y(slate_yaw_of(slate)) * local);
    // s29 cs29: env PSP_CS_DECAL_ONLY = write only <stem>_d.pak (the scene's decals), leave the stream pak and looks alone
    if std::env::var("PSP_CS_DECAL_ONLY").is_ok_and(|v| v.trim() == "1") {
        let assets = Assets::from_packset(packs.clone());
        let dslate = slate_at_shot(&shot_slates, 0).map(str::to_owned).or_else(|| slates.first().map(|s| s.0.clone()));
        crate::cs_decal::write(&assets, out_dir, &stem, &|p| world(dslate.as_deref(), p), &|v| world_dir(dslate.as_deref(), v), 256);
        return;
    }
    println!("cutscene {stem}: {:.2} s, {} shots {:?}, origin {origin:?}, slates {slates:?}", duration, shots.len(), shots.iter().map(|s| (s.start * 100.0).round() / 100.0).collect::<Vec<_>>());
    for a in &actors {
        println!("  actor {} = {} player {} clips {:?} visible {:?} late {:?} items {:?} armed {:?} amb {}", a.name, a.preset, a.player, a.clips().collect::<Vec<_>>(), a.visible, a.visible_late, a.items, a.armed, a.amb.is_some());
    }

    // looks: one per char type (variants share the first variant's look: RAM, GUESSED ok at PSP size)
    let assets = Assets::from_packset(packs.clone());
    let all_anims: Vec<String> = {
        let mut v: Vec<String> = packs.by_extension("anim_xbox2").map(|(_, e)| e.name.trim_end_matches(".anim_xbox2").to_ascii_lowercase()).collect();
        v.sort();
        v.dedup();
        v
    };
    // s15 cine15: held items per look key (union over the actors sharing it), only items with a mesh
    let look_key = |preset: &str, actor: &str| {
        if featured(&stem, actor) {
            return format!("{}+{}", preset.to_ascii_lowercase(), actor.to_ascii_lowercase()); // s29 cs29: own look
        }
        let (base, var) = preset.split_once('#').map_or((preset, None), |(b, v)| (b, Some(v)));
        let mut key = base.to_ascii_lowercase();
        if key.contains("_x_") && key.ends_with("-01b") {
            key.pop();
        }
        // s31 cs31: tss_main_story_intro keeps one look per gang member type (RAM after tss02: 2.7 MiB free; 9 looks = skipped)
        // setup189: the 9 looks are what s32 mem32 made room for and what job 36900 was tested with (PSP_CS189_LOOKS7=1 = 7)
        if let Some(v) = var.filter(|_| stem != "tss_main_story_intro" || !key.contains("_x_") || std::env::var_os("PSP_CS189_LOOKS7").is_none()) {
            key = format!("{key}#{}", v.to_ascii_lowercase()); // s29 cs29: one look per type + CTS variant
        }
        key
    };
    let inv: std::collections::HashMap<String, String> = {
        let tables = sr_tables::TableSet::from_packset(packs.clone());
        let mut m = std::collections::HashMap::new();
        if let Ok(t) = tables.get("items_inventory") {
            for r in t.records() {
                if let (Some(n), Some(f)) = (r.text_at("Name"), r.text_at("Mesh/Filename")) {
                    let f = f.trim().to_ascii_lowercase();
                    m.insert(n.trim().to_ascii_lowercase(), f.strip_suffix(".smeshx").map_or(f.clone(), |x| format!("{x}.smesh_xbox2")));
                }
            }
        }
        m
    };
    let mut key_items: std::collections::HashMap<String, Vec<(String, Vec<String>)>> = Default::default();
    for a in actors.iter().filter(|a| !a.player) {
        for (_, it) in &a.items {
            let it = it.trim().to_ascii_lowercase();
            let list = key_items.entry(look_key(&a.preset, &a.name)).or_default();
            if list.iter().any(|x| x.0 == it) {
                continue;
            }
            let cands: Vec<String> = item_meshes(&it, &inv).into_iter().filter(|f| packs.read(f).is_ok()).collect();
            if cands.is_empty() {
                println!("  item {it} for {}: no mesh (not drawn)", a.name);
                continue;
            }
            println!("  item {it} for {} ({}): {:?}", a.name, look_key(&a.preset, &a.name), cands);
            list.push((it, cands));
        }
    }
    let mut look_types: Vec<String> = Vec::new();
    let mut look_of: Vec<i32> = Vec::new();
    let mut rigs: Vec<sr_anim::Rig> = Vec::new(); // per actor
    let mut idles: Vec<Option<String>> = Vec::new(); // per actor (actors without any clip)
    let mut heights: Vec<f32> = Vec::new();
    let mut look_files: Vec<String> = Vec::new();
    // s31 cs31: looks are written after the frames are sampled (LOD + texture sizes by the closest shot)
    struct Pending {
        key: String,
        file: String,
        preset: String,
        named: bool,
        feat: bool,
        lod: usize,
        spec: sr_character::assemble::CharacterSpec,
    }
    let mut pending: Vec<Pending> = Vec::new();
    let player_rig = {
        let spec = sr_character::assemble::player_spec(&assets).expect("player spec");
        sr_character::assemble::assemble(&assets, &spec).expect("player").rig
    };
    for a in &actors {
        let no_clip = a.clips().next().is_none();
        if a.player {
            look_of.push(-1);
            rigs.push(player_rig.clone());
            idles.push(no_clip.then(|| "gml1_bs_sd".to_string()));
            heights.push(1.8);
            continue;
        }
        let base = a.preset.split('#').next().unwrap_or("").to_string();
        let mut spec = match sr_character::assemble::npc_spec(&assets, &a.preset).or_else(|_| sr_character::assemble::npc_spec(&assets, &base)) {
            Ok(s) => s,
            Err(e) => {
                println!("  actor {}: no spec for {}: {e}", a.name, a.preset);
                look_of.push(-2);
                rigs.push(player_rig.clone());
                idles.push(None);
                heights.push(0.0);
                continue;
            }
        };
        let set = spec.anim_set.to_ascii_lowercase();
        idles.push(no_clip.then(|| [format!("{set}_bs_sd"), "gml1_bs_sd".to_string()].into_iter().find(|c| all_anims.contains(c))).flatten());
        // 11207 (RAM): thug variants 'NN-01b' share the 'NN-01' look (same rig, near-identical at PSP size)
        // s29 cs29: + the CTS variant in the key; a featured generic actor = own look, treated like a named one
        let key = look_key(&a.preset, &a.name);
        let feat = featured(&stem, &a.name);
        // named characters (TS_A / TS_B / TS_W ...) get LOD 1 (close-ups), textures max_tex (env PSP_CS_NAMED_TEX overrides;
        // 128 px = +500 KiB for scene01 = OOM in the QA run 11205); thugs the cheapest LOD
        let named = !key.contains("_x_") || feat;
        let mut ch = None;
        // 11206 (USER: 'horrendous'): named chars at LOD 1 were broken (Gat LOD 1 = 1.07 m tall, heads without
        // hat / with floating teeth + eyes); the named cutscene chars use LOD 0 (the desktop's mesh)
        for lod in 0..4usize {
            spec.lod = lod;
            if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
                let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
                let (lo, hi) = c.parts.iter().flat_map(|p| p.vertices.iter()).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v.position[1]), hi.max(v.position[1])));
                println!("  lod check {} lod {lod}: {} parts {v} verts height {:.2}", a.preset, c.parts.len(), hi - lo);
            }
        }
        let lods: &[usize] = if named { &[0] } else { &[2, 1, 0] };
        let mut used_lod = 0;
        for &lod in lods {
            spec.lod = lod;
            if let Ok(c) = sr_character::assemble::assemble(&assets, &spec) {
                let v: usize = c.parts.iter().map(|p| p.vertices.len()).sum();
                if v > 0 {
                    println!("  look {} lod {lod}: {v} verts, {} bones", a.preset, c.rig.bones.len());
                    ch = Some(c);
                    used_lod = lod;
                    break;
                }
            }
        }
        let Some(mut ch) = ch else {
            println!("  actor {}: no mesh", a.name);
            look_of.push(-2);
            rigs.push(player_rig.clone());
            heights.push(0.0);
            continue;
        };
        // s15 cine15: desktop runtime.rs prop_paint (cs_ props: the car's paint colour is a material constant;
        // without it the tss_intro gang car came out WHITE in job 14501)
        paint(&assets, &a.preset, &mut ch);
        rigs.push(ch.rig.clone());
        let (lo, hi) = ch.parts.iter().flat_map(|p| p.vertices.iter()).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v.position[1]), hi.max(v.position[1])));
        heights.push(hi - lo);
        match look_types.iter().position(|t| *t == key) {
            Some(i) => look_of.push(i as i32),
            None => {
                let n = look_types.len();
                look_types.push(key.clone());
                let file = format!("{stem}_l{n}.pak");
                pending.push(Pending { key: key.clone(), file: file.clone(), preset: a.preset.clone(), named, feat, lod: used_lod, spec: spec.clone() });
                look_files.push(file);
                look_of.push(n as i32);
            }
        }
    }

    // clips
    let mut clips: std::collections::HashMap<String, sr_anim::Anim> = Default::default();
    for (a, idle) in actors.iter().zip(&idles) {
        let amb: Vec<String> = a.amb.iter().flat_map(|x| x.clips.iter().cloned().chain(core::iter::once(x.idle.clone()))).collect(); // s15 cine15
        for c in a.clips().map(str::to_owned).chain(idle.iter().cloned()).chain(amb) {
            let k = c.to_ascii_lowercase();
            if clips.contains_key(&k) {
                continue;
            }
            match assets.anim(&c) {
                Ok(x) => {
                    clips.insert(k, x);
                }
                Err(e) => println!("  clip {c}: {e}"),
            }
        }
    }
    println!("cutscene {stem}: {} clips loaded", clips.len());

    // sample every frame
    let frames = (duration * FPS).ceil() as usize + 1;
    let na = actors.len();
    // per actor per frame: (visible, pos, yaw, locals)
    let mut samp: Vec<Vec<(bool, Vec3, f32, Vec<(Quat, Vec3)>)>> = vec![Vec::with_capacity(frames); na];
    let mut held: Vec<Vec<u32>> = vec![Vec::with_capacity(frames); na]; // s15 cine15: item index + 1 per frame
    let mut cams: Vec<[f32; 12]> = Vec::with_capacity(frames);
    let shot_start = |s: usize| shots.get(s).map_or(0.0, |x| x.start);
    for f in 0..frames {
        let t = (f as f32 / FPS).min(duration);
        let (shot, cp, cr, cfov) = cam_sample(&shots, t);
        let cs = slate_at_shot(&shot_slates, shot);
        let eye = world(cs, cp);
        let fwd = world_dir(cs, cr.inverse() * Vec3::Z).normalize_or(Vec3::NEG_Z);
        let up = world_dir(cs, cr.inverse() * Vec3::Y).normalize_or(Vec3::Y);
        cams.push([eye.x, eye.y, eye.z, fwd.x, fwd.y, fwd.z, up.x, up.y, up.z, fov_fit(cfov.to_degrees().clamp(5.0, 120.0)), fade_at(t), f32::from_bits(shot as u32)]);
        for (i, a) in actors.iter().enumerate() {
            let rig = &rigs[i];
            let bind: Vec<(Quat, Vec3)> = rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect();
            let mut pos = a.state_pos(shot);
            let clip = a
                .shots
                .iter()
                .filter(|(s, _, c)| *s <= shot && c.as_deref().is_some_and(|c| clips.contains_key(&c.to_ascii_lowercase())))
                .max_by_key(|(s, _, _)| *s)
                .and_then(|(s, _, c)| c.as_deref().map(|c| (c.to_ascii_lowercase(), *s)));
            let slate = a.slate_at(shot);
            let mut yaw = -slate_yaw_of(slate);
            let mut root = Vec3::ZERO;
            // s15 cine15: held item (latest at or before this shot; a firearm equipped later is holstered until then)
            let item = a.items.iter().filter(|(s, _)| *s <= shot).last().map(|(_, it)| it.trim().to_ascii_lowercase()).filter(|it| !(is_firearm(it) && a.armed.is_some_and(|s| shot < s)));
            let hi = item.and_then(|it| if a.player { player_item(&it) } else { key_items.get(&look_key(&a.preset, &a.name)).and_then(|l| l.iter().position(|x| x.0 == it)).map(|p| p as u32) });
            held[i].push(hi.map_or(0, |x| x + 1));
            // s15 cine15: desktop runtime.rs scene14 ambient (movers at the clip's root-motion speed, then idle)
            let amb = a.amb.as_ref().filter(|x| shot >= x.start_shot);
            let mut amb_pose: Option<Vec<(Quat, Vec3)>> = None;
            let mut amb_yaw: Option<f32> = None;
            if let (Some(x), Some(start)) = (amb, pos) {
                let elapsed = (t - shot_start(x.start_shot)).max(0.0);
                let get = |n: &str| clips.get(&n.to_ascii_lowercase());
                let looped = |an: &sr_anim::Anim, tt: f32| if an.duration() > 1e-4 { tt.rem_euclid(an.duration()) } else { 0.0 };
                let idle = get(&x.idle);
                if let Some(mode) = x.speed {
                    let loco = x.clips.first().and_then(|c| get(c));
                    let fallback = if mode >= 2.0 { 4.5 } else { 1.4 };
                    let speed = loco.map(|an| an.root_motion_translation.length() / an.duration().max(1e-3)).filter(|v| v.is_finite() && *v > 0.2).unwrap_or(fallback);
                    let travel = (x.target - start).length() / speed;
                    let dir = world_dir(None, x.target - start);
                    amb_yaw = Some(Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero().x.atan2(Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero().z));
                    if elapsed < travel {
                        pos = Some(start.lerp(x.target, elapsed / travel.max(1e-3)));
                        amb_pose = loco.map(|an| an.sample_local_trs(rig, looped(an, elapsed)));
                    } else {
                        pos = Some(x.target);
                        amb_pose = idle.or(loco).map(|an| an.sample_local_trs(rig, looped(an, elapsed - travel)));
                    }
                } else {
                    pos = Some(x.target);
                    amb_yaw = Some(-x.start_yaw);
                    let mut t0 = 0.0;
                    for c in &x.clips {
                        let Some(an) = get(c) else { continue };
                        if elapsed < t0 + an.duration() {
                            amb_pose = Some(an.sample_local_trs(rig, elapsed - t0));
                            break;
                        }
                        t0 += an.duration();
                    }
                    if amb_pose.is_none() {
                        amb_pose = idle.map(|an| an.sample_local_trs(rig, looped(an, elapsed - t0)));
                    }
                }
            }
            let vis = look_of[i] != -2 && pos.is_some() && a.visible_at_t(shot, t, shot_start);
            let locals = if let Some(p) = amb_pose { if let Some(y) = amb_yaw { yaw = y; } p } else { match (&clip, &idles[i]) {
                (Some((c, s)), _) => {
                    let anim = &clips[c];
                    let lt = (t - shot_start(*s)).clamp(0.0, anim.duration());
                    root = root_motion(anim, lt);
                    anim.sample_local_trs(rig, lt)
                }
                (None, Some(idle)) => match clips.get(&idle.to_ascii_lowercase()) {
                    Some(anim) => {
                        // s15 cine15 = desktop FACE107 (VERIFIED there): a clip-less actor faces slate yaw - its CTS start $Orient
                        // (was -nav_yaw alone, ignoring the slate)
                        yaw -= a.nav_yaw;
                        let d = anim.duration().max(0.05);
                        anim.sample_local_trs(rig, (t + i as f32 * 0.37) % d)
                    }
                    None => bind.clone(),
                },
                _ => bind.clone(),
            } };
            let wp = world(slate, pos.unwrap_or(Vec3::ZERO) + root);
            samp[i].push((vis, wp, yaw, locals));
        }
    }
    // ---- looks (s31 cs31: after the sampling) ----
    let nl = pending.len();
    // frames (actors drawn by look) with the PSP's culling (aspect 16:9, between the letterbox bars)
    let mut px_of = vec![0.0f32; nl]; // screen pixels per metre: 80th percentile over the visible frames
    let mut px_all: Vec<Vec<f32>> = vec![Vec::new(); nl];
    let mut seen: Vec<Vec<usize>> = Vec::with_capacity(frames); // looks on screen per frame
    for f in 0..frames {
        let c = &cams[f];
        let (eye, fwd, up) = (Vec3::new(c[0], c[1], c[2]), Vec3::new(c[3], c[4], c[5]), Vec3::new(c[6], c[7], c[8]));
        let right = fwd.cross(up).normalize_or_zero();
        let up = right.cross(fwd);
        let ty = (c[9].to_radians() * 0.5).tan();
        let mut on = Vec::new();
        for i in 0..na {
            let (vis, p, _, _) = &samp[i][f];
            if !*vis || look_of[i] < 0 {
                continue;
            }
            let h = heights[i].max(0.5);
            let d = *p + Vec3::Y * (h * 0.5) - eye;
            let z = d.dot(fwd);
            if z < -0.5 * h || d.dot(right).abs() > z.max(0.0) * ty * 480.0 / 272.0 + 0.45 * h || d.dot(up).abs() > z.max(0.0) * ty * 0.78 + 0.55 * h {
                continue;
            }
            let l = look_of[i] as usize;
            on.push(l);
            px_all[l].push(272.0 / (2.0 * ty) / z.max(1.2));
        }
        seen.push(on);
    }
    // screen area of 1 m2 summed over the scene (how much of the player's screen time a look gets)
    let cov: Vec<f32> = px_all.iter().map(|v| v.iter().map(|p| p * p).sum::<f32>() / frames as f32).collect();
    for (n, v) in px_all.iter_mut().enumerate() {
        v.sort_by(|a, b| a.total_cmp(b));
        px_of[n] = v.get(v.len() * 4 / 5).copied().unwrap_or(0.0);
    }
    let new = crate::player::cs31();
    let env = |n: &str, d: f32| std::env::var(n).ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(d);
    let load = |p: &Pending, lod: usize| -> Option<sr_character::Character> {
        let mut s = p.spec.clone();
        // s31 cs31: HYBRID = the cheap body with the full mesh's head (the cheap heads have no lips / nose: bare teeth in
        // every close-up of the gang members, job 31003)
        if lod == HYBRID {
            s.lod = 2;
            let mut body = sr_character::assemble::assemble(&assets, &s).ok()?;
            s.lod = 0;
            let full = sr_character::assemble::assemble(&assets, &s).ok()?;
            let h = |c: &sr_character::Character| c.parts.iter().flat_map(|q| q.vertices.iter()).fold(f32::MIN, |m, v| m.max(v.position[1]));
            if body.rig.bones.len() != full.rig.bones.len() || (h(&body) - h(&full)).abs() > 0.06 {
                return None;
            }
            let mut heads = full.parts;
            let kept: usize = heads.iter_mut().map(|q| { let m = &q.materials; q.draws.retain(|d| head_material(&m[d.material])); q.draws.len() }).sum();
            if kept == 0 {
                return None;
            }
            for q in &mut body.parts {
                let m = &q.materials;
                q.draws.retain(|d| !head_material(&m[d.material]));
            }
            body.parts.extend(heads);
            return Some(body);
        }
        s.lod = lod;
        let mut c = sr_character::assemble::assemble(&assets, &s).ok().filter(|c| c.parts.iter().any(|q| !q.vertices.is_empty()))?;
        paint(&assets, &p.preset, &mut c);
        Some(c)
    };
    let tris_of = |c: &sr_character::Character| c.parts.iter().flat_map(|q| q.draws.iter().filter(|d| q.materials[d.material].kind != sr_character::MaterialKind::Hidden)).map(|d| d.count as usize / 3).sum::<usize>();
    let (mut lo_t, mut hi_t) = (vec![0usize; nl], vec![0usize; nl]);
    let mut lod = vec![0usize; nl];
    for (n, p) in pending.iter().enumerate() {
        lod[n] = p.lod;
        hi_t[n] = load(p, 0).map_or(0, |c| tris_of(&c));
        lo_t[n] = load(p, p.lod).map_or(0, |c| tris_of(&c));
    }
    let frame_tris = |t: &[usize]| seen.iter().map(|on| on.iter().map(|&l| t[l]).sum::<usize>()).collect::<Vec<_>>();
    let stat = |t: &[usize]| { let v = frame_tris(t); (v.iter().copied().max().unwrap_or(0), v.iter().sum::<usize>() / v.len().max(1)) };
    let before = stat(&lo_t);
    let mut cur = lo_t.clone();
    if new {
        // far generic actors with a full mesh (the street hos: named by their type name) go to the cheap LOD ...
        for (n, p) in pending.iter().enumerate() {
            if p.named && !p.feat && p.key.starts_with("pd_") && px_of[n] < 150.0 {
                if let Some(c) = load(p, 2) {
                    lod[n] = 2;
                    cur[n] = tris_of(&c);
                }
            }
        }
        for (n, p) in pending.iter().enumerate() {
            if lod[n] == 2 && p.key.contains("_x_") && px_of[n] >= 90.0 {
                if let Some(c) = load(p, HYBRID) {
                    lod[n] = HYBRID;
                    cur[n] = tris_of(&c);
                    println!("  hybrid {}: body + full head {} tris (lod 2 {}, lod 0 {})", p.key, cur[n], lo_t[n], hi_t[n]);
                }
            }
        }
        // ... and the generic actors closest to the camera get the full one, as long as the busiest frame stays in budget
        let budget = env("PSP_CS_TRIS", (before.0 as f32 * 1.12).max(24_000.0)) as usize;
        let min_px = env("PSP_CS_LOD_PX", 230.0);
        let mut order: Vec<usize> = (0..nl).filter(|&n| lod[n] != 0 && px_of[n] >= min_px).collect();
        order.sort_by(|a, b| cov[*b].total_cmp(&cov[*a]));
        for n in order {
            let mut t = cur.clone();
            t[n] = hi_t[n];
            if stat(&t).0 <= budget && stat(&t).1 as f32 <= before.1 as f32 * 1.25 {
                cur = t;
                lod[n] = 0;
            }
        }
    }
    println!("cutscene {stem}: actor tris per frame (look meshes, player not counted) max {} avg {} (names-only LOD rule: max {} avg {})", stat(&cur).0, stat(&cur).1, before.0, before.1);
    // texture sizes: everything at max_tex, then the upgrades (64 -> 128 -> 256) that give the most sharpened screen area
    // per KiB (faces x3) until the scene's budget is used
    // (job 31002: 128 px textures INSIDE the looks = files of 300-400 KiB = out of memory in tss01_scene03: 1312 KiB free but
    // no block > 259 KiB; so the looks stay at 64 px and the bigger levels are single 16-64 KiB blocks in <name>_h.pak)
    let write = |sizes: Option<&Vec<std::collections::HashMap<String, usize>>>| -> (usize, Vec<Vec<crate::player::TexReq>>, Vec<(usize, u16, String, usize, usize, Vec<u8>)>) {
        let mut total = 0;
        let mut reqs = Vec::new();
        let mut hi = Vec::new();
        for (n, p) in pending.iter().enumerate() {
            reqs.push(Vec::new());
            let Some(c) = load(p, lod[n]) else { continue };
            *crate::player::PED_CLIPS.lock().unwrap() = Some(Vec::new());
            *crate::weapons::CS_ITEMS.lock().unwrap() = key_items.get(&p.key).cloned().filter(|v| !v.is_empty()); // s15 cine15
            let tex = if new { max_tex } else if p.feat { FEATURED_TEX } else if p.named { std::env::var("PSP_CS_NAMED_TEX").ok().and_then(|v| v.parse().ok()).unwrap_or(max_tex) } else { max_tex }; // s29 cs29
            *crate::player::CS_TEX.lock().unwrap() = new.then(|| crate::player::CsTex { seen: Vec::new(), max: sizes.map(|s| s[n].clone()).unwrap_or_default(), hi: Vec::new() });
            crate::player::build_full(packs.clone(), &format!("{out_dir}/{}", p.file), tex, Some(c), None);
            if let Some(t) = crate::player::CS_TEX.lock().unwrap().take() {
                reqs[n] = t.seen;
                hi.extend(t.hi.into_iter().map(|(ti, k, w, h, d)| (n, ti, k, w, h, d)));
            }
            *crate::player::PED_CLIPS.lock().unwrap() = None;
            *crate::weapons::CS_ITEMS.lock().unwrap() = None;
            let sz = std::fs::metadata(format!("{out_dir}/{}", p.file)).map(|m| m.len()).unwrap_or(0) as usize;
            total += sz;
            if sizes.is_some() || !new {
                println!("  look {n} {} -> {} ({} KiB) lod {} px/m {:.0} cov {:.0} tris {}", p.key, p.file, sz / 1024, lod[n], px_of[n], cov[n], cur[n]);
            }
        }
        (total, reqs, hi)
    };
    let (base, reqs, _) = write(None);
    if new {
        let budget = base + env("PSP_CS_KIB", 900.0) as usize * 1024; // upper bound: the PSP loads them in this order while RAM allows
        let cap = env("PSP_CS_TEXCAP", 256.0) as usize;
        let mut sizes: Vec<std::collections::HashMap<String, usize>> = vec![Default::default(); nl];
        let mut total = base;
        let mut order: Vec<(usize, String, usize)> = Vec::new();
        let bytes = |r: &crate::player::TexReq, m: usize| r.w.min(m) * r.h.min(m) * 4 / 3;
        loop {
            let mut best: Option<(f32, usize, usize, usize)> = None;
            for (n, rs) in reqs.iter().enumerate() {
                for (i, r) in rs.iter().enumerate() {
                    let m = sizes[n].get(&r.key).copied().unwrap_or(max_tex);
                    if m >= cap || m >= r.w.max(r.h) || r.dens <= 0.0 {
                        continue;
                    }
                    let cost = bytes(r, m * 2) - bytes(r, m);
                    let have = ((r.w.min(m) * r.h.min(m)) as f32).sqrt() * r.dens;
                    // how blurred it still is at that size: 0 = a texel per pixel, 1 = 4+ pixels per texel
                    let blur = ((px_of[n] / have).log2() * 0.5).clamp(0.0, 1.0);
                    // faces first (the eye goes there), then hair / hats / skin; plain trousers and 256 px steps last
                    let has = |l: &[&str]| l.iter().any(|x| r.name.contains(x));
                    let is_face = has(&["head", "face", "_hd"]);
                    let face = if is_face { 12.0 } else if has(&["hair", "row", "dlock", "bandana", "hat", "cap", "fedora", "visor", "band"]) { 3.0 } else if has(&["arm", "hand"]) { 2.0 } else if has(&["denim", "khaki", "pant", "short", "shoe", "sneaker", "boot", "addidas"]) { 0.35 } else { 1.0 };
                    let face = face * if m >= 128 && !is_face { 0.35 } else if m >= 128 { 0.12 } else { 1.0 };
                    let v = cov[n] * r.area * blur * face / cost.max(1) as f32;
                    if v > 0.0 && total + cost <= budget && best.is_none_or(|b| v > b.0) {
                        best = Some((v, n, i, cost));
                    }
                }
            }
            let Some((_, n, i, cost)) = best else { break };
            let r = &reqs[n][i];
            let m = sizes[n].get(&r.key).copied().unwrap_or(max_tex) * 2;
            sizes[n].insert(r.key.clone(), m);
            order.push((n, r.key.clone(), m));
            total += cost;
        }
        for (n, p) in pending.iter().enumerate() {
            println!("  sizes {} : {}", p.key, reqs[n].iter().map(|r| format!("{} {}", r.name.trim_end_matches(".tga"), sizes[n].get(&r.key).copied().unwrap_or(max_tex).min(r.w.max(r.h)))).collect::<Vec<_>>().join(", "));
        }
        let (t, _, hi) = write(Some(&sizes));
        // cs/<stem>_h.pak: "SWCH", version 1, entries, 0; entry (16 B): u16 look, texture, w, h, u32 offset, size; 16-aligned data
        let mut rows: Vec<(usize, &(usize, u16, String, usize, usize, Vec<u8>))> = hi.iter().map(|x| (order.iter().position(|o| o.0 == x.0 && o.1 == x.2 && o.2 == x.3.max(x.4)).unwrap_or(usize::MAX), x)).collect();
        rows.sort_by_key(|r| (r.0, r.1.3));
        let mut b = Vec::new();
        b.extend_from_slice(b"SWCH");
        push_u32(&mut b, 1);
        push_u32(&mut b, rows.len() as u32);
        push_u32(&mut b, 0);
        let mut at = 16 + rows.len() * 16;
        for (_, x) in &rows {
            for v in [x.0 as u16, x.1, x.3 as u16, x.4 as u16] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            push_u32(&mut b, at as u32);
            push_u32(&mut b, x.5.len() as u32);
            at += x.5.len().div_ceil(16) * 16;
        }
        for (_, x) in &rows {
            b.extend_from_slice(&x.5);
            b.resize(b.len().div_ceil(16) * 16, 0);
        }
        std::fs::write(format!("{out_dir}/{stem}_h.pak"), &b).expect("write _h.pak");
        println!("cutscene {stem}: looks {} KiB (64 px), {} bigger texture levels {} KiB in {stem}_h.pak", t / 1024, rows.len(), b.len() / 1024);
    }

    // moving bones per actor (translation off the first sample by > 2 mm anywhere)
    let mut moving: Vec<Vec<u16>> = Vec::new();
    let mut consts: Vec<Vec<Vec3>> = Vec::new();
    let mut max_p = 0.0f32;
    for i in 0..na {
        let nb = rigs[i].bones.len();
        let c0: Vec<Vec3> = rigs[i].bones.iter().map(|b| b.local_offset).collect();
        let mut m = Vec::new();
        for b in 0..nb {
            if samp[i].iter().any(|s| (s.3[b].1 - c0[b]).length() > 0.002) {
                m.push(b as u16);
                for s in &samp[i] {
                    max_p = max_p.max(s.3[b].1.abs().max_element());
                }
            }
        }
        println!("  actor {} look {} bones {nb} moving {:?}", actors[i].name, look_of[i], m);
        moving.push(m);
        consts.push(c0);
    }
    println!("cutscene {stem}: max moving bone offset {max_p:.2} m (i16 / 1024 range 32 m)");

    // write
    let mut b = vec![0u8; 64];
    b[0..4].copy_from_slice(b"SWCS");
    set_u32(&mut b, 4, 2); // v2: actor records are 64 B (v1 wrote 60 B, the PSP reader assumed 64)
    set_u32(&mut b, 8, na as u32);
    set_u32(&mut b, 12, frames as u32);
    b[16..20].copy_from_slice(&FPS.to_le_bytes());
    b[20..24].copy_from_slice(&duration.to_le_bytes());
    set_u32(&mut b, 44, look_files.len() as u32);
    set_u32(&mut b, 48, shots.len() as u32);
    // shot table
    let shot_off = b.len();
    for s in &shots {
        push_f32(&mut b, s.start);
    }
    // const positions + moving lists
    let mut const_off = Vec::new();
    let mut mov_off = Vec::new();
    for i in 0..na {
        const_off.push(b.len() as u32);
        for p in &consts[i] {
            for k in 0..3 {
                push_f32(&mut b, p[k]);
            }
        }
        mov_off.push(b.len() as u32);
        for m in &moving[i] {
            b.extend_from_slice(&m.to_le_bytes());
        }
        while b.len() % 4 != 0 {
            b.push(0);
        }
    }
    // actor table
    let actors_off = b.len();
    let mut rec = 48u32;
    let mut rec_off = Vec::new();
    for i in 0..na {
        let nb = rigs[i].bones.len() as u32;
        let size = 32 + nb * 8 + moving[i].len() as u32 * 8;
        let mut name = [0u8; 24];
        let n = actors[i].name.as_bytes();
        name[..n.len().min(23)].copy_from_slice(&n[..n.len().min(23)]);
        b.extend_from_slice(&name);
        b.extend_from_slice(&look_of[i].to_le_bytes());
        push_u32(&mut b, nb);
        push_u32(&mut b, moving[i].len() as u32);
        push_u32(&mut b, rec);
        push_u32(&mut b, size);
        push_u32(&mut b, const_off[i]);
        push_u32(&mut b, mov_off[i]);
        push_f32(&mut b, heights[i]);
        push_u32(&mut b, 0);
        push_u32(&mut b, 0);
        debug_assert_eq!((b.len() - actors_off) % 64, 0);
        rec_off.push(rec);
        rec += size;
    }
    let stride = rec;
    // subtitles
    let subs = subtitles(&packs, &stem);
    let subs_off = b.len();
    let text_base = subs_off + subs.len() * 16;
    let mut text = Vec::new();
    for (s, e, t) in &subs {
        push_f32(&mut b, *s);
        push_f32(&mut b, *e);
        push_u32(&mut b, (text_base + text.len()) as u32);
        push_u32(&mut b, t.len() as u32);
        text.extend_from_slice(t.as_bytes());
        println!("  sub {s:.2}-{e:.2} {t}");
    }
    b.extend_from_slice(&text);
    while b.len() % 16 != 0 {
        b.push(0);
    }
    let stream_off = b.len();
    set_u32(&mut b, 24, stride);
    set_u32(&mut b, 28, stream_off as u32);
    set_u32(&mut b, 32, actors_off as u32);
    set_u32(&mut b, 36, subs_off as u32);
    set_u32(&mut b, 40, subs.len() as u32);
    set_u32(&mut b, 52, shot_off as u32);
    set_u32(&mut b, 56, stream_off as u32);
    // s15 cine15: moving-bone position scale (tss_intro's car root moves 35 m > the i16/1024 range); 0/absent = 1024
    let pscale: f32 = if max_p > 31.0 { (32000.0 / max_p).floor() } else { 1024.0 };
    b[60..64].copy_from_slice(&pscale.to_le_bytes());
    println!("cutscene {stem}: moving-bone position scale {pscale}");
    let q16 = |v: f32| (v * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
    let p16 = |v: f32| (v * pscale).round().clamp(-32767.0, 32767.0) as i16;
    for f in 0..frames {
        let start = b.len();
        for v in &cams[f][..11] {
            push_f32(&mut b, *v);
        }
        push_u32(&mut b, cams[f][11].to_bits());
        for i in 0..na {
            debug_assert_eq!((b.len() - start) as u32, rec_off[i]);
            let (vis, p, yaw, locals) = &samp[i][f];
            for v in [p.x, p.y, p.z, *yaw] {
                push_f32(&mut b, v);
            }
            push_u32(&mut b, *vis as u32);
            push_u32(&mut b, held[i][f]); // s15 cine15: rec+20 = held item index + 1 (0 = none)
            for _ in 0..2 {
                push_u32(&mut b, 0);
            }
            for (q, _) in locals {
                let q = if q.w < 0.0 { -*q } else { *q };
                for v in [q.x, q.y, q.z, q.w] {
                    b.extend_from_slice(&q16(v).to_le_bytes());
                }
            }
            for &m in &moving[i] {
                let p = locals[m as usize].1;
                for v in [p.x, p.y, p.z, 0.0] {
                    b.extend_from_slice(&p16(v).to_le_bytes());
                }
            }
        }
        assert_eq!((b.len() - start) as u32, stride);
    }
    let path = format!("{out_dir}/{stem}.pak");
    std::fs::write(&path, &b).expect("write cutscene pak");
    println!(
        "cutscene {stem}: wrote {path} ({:.2} MiB): {na} actors, {} looks, {frames} frames @ {FPS} fps, stride {stride} B ({:.0} KiB/s), head {} KiB, {} subtitles",
        b.len() as f64 / 1048576.0,
        look_files.len(),
        stride as f32 * FPS / 1024.0,
        stream_off / 1024,
        subs.len()
    );
    // a small text index for humans / QA
    let mut txt = format!("# {stem}: psp-pack cutscene (s11 cine11)\n");
    for (i, a) in actors.iter().enumerate() {
        txt += &format!("actor {} {} look {}\n", a.name, a.preset, look_of[i]);
    }
    for (n, f) in look_files.iter().enumerate() {
        txt += &format!("look {n} {f} {}\n", look_types[n]);
    }
    std::fs::write(format!("{out_dir}/{stem}.txt"), txt).ok();
    // s29 cs29: cutscene-authored decals (desktop tag118: the tss_intro ROLLERZ tag) -> <stem>_d.pak
    let dslate = slate_at_shot(&shot_slates, 0).map(str::to_owned).or_else(|| slates.first().map(|s| s.0.clone()));
    crate::cs_decal::write(&assets, out_dir, &stem, &|p| world(dslate.as_deref(), p), &|v| world_dir(dslate.as_deref(), v), 256);
}
