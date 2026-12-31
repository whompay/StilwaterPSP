// SPDX-License-Identifier: Apache-2.0
//! setup189: cutscene light rig + mood, cs/<scene>_r.txt (read by the PSP's src/cutscene/rig.rs). Port of tools/cs_rig/cs_rig.py so
//! that Setup can make it from the player's own packfiles: retail light sets (*_lightsets.xtbl), the scene Lua (light_set_lights per
//! shot) and CTS (CS_$IngamePos). Only lights with LightCharacter=1 (they light the actors). The mood values are matched by eye to the
//! desktop renders (GUESSED, s31 cs31); `amb` / `lit` are the ones of the shipped s31 files (found again from them, they differ from the
//! ones left in cs_rig.py).
use sr_formats::vpp::PackSet;
use std::fmt::Write;

struct Scene { name: &'static str, xtbl: &'static str, set: &'static str, mood: &'static str, amb: [f64; 3], lit: [f64; 3], key: &'static str, rim: &'static str, cap: &'static str }
const NIGHT_RIM: &str = "0.42 0.48 0.72";
const YARD: &str = "0.8 0.74 0.76 128 118 138 35 190 0.74 0.63 0.72";
const YA: [f64; 3] = [1.3, 1.2125, 1.125];
const YL: [f64; 3] = [1.404, 1.3095, 1.215];
const NIGHT_KEY: &str = "1 0.86 0.7 0.55";
const YARD_KEY: &str = "1 0.9 0.76 0.7";
const SCENES: [Scene; 5] = [
    Scene { name: "tss_intro", xtbl: "cutscene_tss_intro_lightsets", set: "alltheday", mood: "1 0.89 0.84 26 22 34 10 130 0.15 0.115 0.17", amb: [0.896, 0.76, 0.64], lit: [1.3216, 1.121, 0.944], key: NIGHT_KEY, rim: NIGHT_RIM, cap: "1.35" },
    Scene { name: "tss01_scene01", xtbl: "tss01_scene01_lightsets", set: "Midday10-1459", mood: YARD, amb: YA, lit: YL, key: YARD_KEY, rim: "0.55 0.52 0.7", cap: "1.5" },
    Scene { name: "tss01_scene02", xtbl: "tss01_scene02_lightsets", set: "Midday1", mood: YARD, amb: YA, lit: YL, key: YARD_KEY, rim: "0.55 0.52 0.7", cap: "1.5" },
    Scene { name: "tss01_scene03", xtbl: "tss01_scene03_lightsets", set: "Midday1", mood: YARD, amb: YA, lit: YL, key: YARD_KEY, rim: "0.55 0.52 0.7", cap: "1.5" },
    Scene { name: "tss_main_story_intro", xtbl: "tss_main_story_intro_lightsets", set: "Midnight", mood: "0.7 0.64 0.57 20 17 15 12 90 0.12 0.1 0.1", amb: [0.784, 0.665, 0.56], lit: [0.896, 0.76, 0.64], key: NIGHT_KEY, rim: NIGHT_RIM, cap: "1.1" },
];

fn tag<'a>(t: &'a str, n: &str) -> &'a str {
    let (a, b) = (format!("<{n}>"), format!("</{n}>"));
    t.find(&a).and_then(|i| t[i + a.len()..].find(&b).map(|j| t[i + a.len()..i + a.len() + j].trim())).unwrap_or("")
}
fn blocks<'a>(t: &'a str, n: &str) -> Vec<&'a str> {
    let (a, b) = (format!("<{n}>"), format!("</{n}>"));
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(i) = t[at..].find(&a) {
        let s = at + i + a.len();
        let Some(j) = t[s..].find(&b) else { break };
        out.push(&t[s..s + j]);
        at = s + j + b.len();
    }
    out
}
fn nums(t: &str) -> Vec<f64> { t.split_whitespace().filter_map(|x| x.parse().ok()).collect() }
fn norm(n: &str) -> String {
    let l = n.to_ascii_lowercase().replace('#', "");
    let l = l.strip_prefix("cs_").unwrap_or(&l).replace('_', "");
    let l = l.trim_end_matches(|c: char| c.is_ascii_digit());
    let l = match l { "jnny" => "johnny", "jul" => "julius", x => x }.replace("sinatsa", "sainta");
    ["saints", "snt", "saint"].iter().find_map(|p| l.strip_prefix(p)).map_or(l.clone(), |r| format!("saint{r}"))
}
/// C's %.{p}g
fn g(v: f64, p: usize) -> String {
    if v == 0.0 { return "0".into(); }
    let e = format!("{:.*e}", p - 1, v);
    let x: i32 = e.split_once('e').unwrap().1.parse().unwrap();
    if x < -4 || x >= p as i32 {
        let (m, _) = e.split_once('e').unwrap();
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}e{}{:02}", if x < 0 { '-' } else { '+' }, x.abs());
    }
    let s = format!("{:.*}", (p as i32 - 1 - x).max(0) as usize, v);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s }
}
fn g3(v: &[f64]) -> String { v.iter().map(|x| g(*x, 4)).collect::<Vec<_>>().join(" ") }

fn origin(packs: &PackSet, scene: &str) -> [f64; 3] {
    for s in [scene, "tss01_scene01"] {
        let Ok(d) = packs.read(&format!("{s}.cts")) else { continue };
        let t = String::from_utf8_lossy(&d);
        let Some(i) = t.find("CS_$IngamePos\"") else { continue };
        let Some(j) = t[i..].find("$Pos:") else { continue };
        let r = &t[i + j..];
        if let (Some(a), Some(b)) = (r.find('<'), r.find('>')) {
            if let Ok(v) = <[f64; 3]>::try_from(nums(&r[a + 1..b])) { return v; }
        }
    }
    panic!("cs_rig: no origin for {scene}")
}

/// shot number -> lights that stay on, from the scene's Lua (`function shot<n>()` .. `end`)
fn shots(lua: &str) -> std::collections::BTreeMap<usize, Vec<String>> {
    let mut out = std::collections::BTreeMap::new();
    let lines: Vec<&str> = lua.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let Some(n) = lines[i].strip_prefix("function shot").and_then(|r| r.split_once("()")).and_then(|r| r.0.parse::<usize>().ok()) else { i += 1; continue };
        let mut body = lines[i].split_once("()").unwrap().1.to_owned();
        i += 1;
        while i < lines.len() && !lines[i].starts_with("end") { body.push('\n'); body += lines[i]; i += 1; }
        // local <name> = { "a", "b" }
        let mut tabs = std::collections::HashMap::new();
        for p in body.split("local ").skip(1) {
            let Some((name, r)) = p.split_once('=') else { continue };
            let r = r.trim_start();
            if let (true, Some(e)) = (r.starts_with('{'), r.find('}')) { tabs.insert(name.trim().to_owned(), r[1..e].split('"').skip(1).step_by(2).map(str::to_owned).collect::<Vec<_>>()); }
        }
        let (mut on, mut off) = (Vec::new(), Vec::new());
        for p in body.split("light_set_lights(").skip(1) {
            let a: Vec<&str> = p.split(')').next().unwrap().split(',').map(str::trim).collect();
            if a.len() < 3 { continue; }
            let l = tabs.get(a[0]).cloned().unwrap_or_default();
            match a[2] { "true" => on.extend(l), "false" => off.extend(l), _ => {} }
        }
        if !on.is_empty() || !off.is_empty() { out.insert(n - 1, on.into_iter().filter(|x| !off.contains(x)).collect()); }
    }
    out
}

/// `psp-pack <packfiles> cs-rig <cs dir>`: after `cutscene` (reads the cast and the number of shots from <scene>.pak)
pub fn build(packs: &PackSet, dir: &str) {
    for s in &SCENES {
        let d = std::fs::read(format!("{dir}/{}.pak", s.name)).expect("cutscene pak");
        let u = |a: usize| u32::from_le_bytes(d[a..a + 4].try_into().unwrap()) as usize;
        let (na, nshots, at) = (u(8), u(48), u(32));
        let names: Vec<String> = (0..na).map(|i| norm(&String::from_utf8_lossy(d[at + i * 64..at + i * 64 + 24].split(|c| *c == 0).next().unwrap()))).collect();
        let o = origin(packs, s.name);
        let x = packs.read(&format!("{}.xtbl", s.xtbl)).expect("light sets");
        let x = String::from_utf8_lossy(&x).into_owned();
        let set = blocks(&x, "LightSet").into_iter().find(|b| tag(b, "Name") == s.set).expect("light set");
        let ca = tag(set, "Character_Ambient");
        let amb: Vec<f64> = ["R", "G", "B"].iter().zip(s.amb).map(|(k, w)| tag(ca, k).parse::<f64>().unwrap_or(90.0) / 255.0 * w).collect();
        let key: Vec<&str> = s.key.split(' ').collect();
        let mut out = format!("SWCR 1\nmood {} {} {} {}\nrim {}\ncap {}\n", s.mood, g3(&amb), key[..3].join(" "), key[3], s.rim, s.cap);
        let mut ids: Vec<String> = Vec::new();
        for l in blocks(set, "LightProperties").into_iter().filter(|l| tag(l, "LightCharacter") == "1") {
            let (p, a) = (nums(tag(l, "Position")), nums(tag(l, "Attenuation")));
            let m: f64 = tag(l, "Multiplier").parse().unwrap_or(1.0);
            let c: Vec<f64> = nums(tag(l, "Color")).iter().zip(s.lit).map(|(v, w)| v * m * w).collect();
            let ex: Vec<String> = tag(l, "Exclude_List_Original_Names").split_whitespace().map(norm).collect();
            let mask: u64 = names.iter().enumerate().filter(|(_, n)| ex.contains(n)).map(|(i, _)| 1u64 << i).sum();
            writeln!(out, "light {:.2} {:.2} {:.2} {} {} {} {mask}", -(o[0] + p[0]), o[1] + p[1], o[2] + p[2], g3(&c), g(a[0], 6), g(a.iter().copied().fold(f64::MIN, f64::max), 6)).unwrap();
            ids.push(tag(l, "Name").to_owned());
        }
        let lua = packs.read(&format!("{}.lua", s.name)).expect("scene lua");
        let ll = shots(&String::from_utf8_lossy(&lua));
        for k in 0..nshots {
            let on: Vec<String> = match ll.get(&k) {
                Some(l) => l.iter().filter_map(|n| ids.iter().rposition(|x| x == n)).map(|i| i.to_string()).collect(),
                None if ll.is_empty() => (0..ids.len()).map(|i| i.to_string()).collect(),
                None => Vec::new(),
            };
            writeln!(out, "shot {k} {}", on.join(" ")).unwrap();
        }
        std::fs::write(format!("{dir}/{}_r.txt", s.name), &out).expect("write rig");
        println!("cs_rig {}: {} lights, {nshots} shots, {} bytes", s.name, ids.len(), out.len());
    }
}
