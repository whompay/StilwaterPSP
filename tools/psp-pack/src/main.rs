// SPDX-License-Identifier: Apache-2.0
//! psp-pack: build `stilwater.pak` for the PSP from the retail Saints Row data.
//!
//! What goes in (all retail data, read with the desktop engine's decoders):
//! * render geometry: the game's own low-detail city layer (every exterior
//!   chunk's `_al` file, the layer the game draws for the far city);
//! * textures: the `_al` textures from `sr_alwaysload*.peg_xbox2` (plus the
//!   base chunk PEG as fallback), shrunk to <= MAX_TEX px, 8-bit palettised,
//!   mip-mapped and swizzled for the PSP GE;
//! * ground: a 2 m height map rasterised from the full chunks' collision.
//!
//! Usage: psp-pack <packfiles dir> <out.pak> [max_tex]

mod fe_audio;
mod fe_video; // setup189: Bink videos + stills -> .swp
mod cs_rig; // setup189: cs/<scene>_r.txt
mod setup; // setup189: everything in one go (the PSP installer)
mod game_audio;
mod peds; // s7: pedestrians (ped_<n>.pak)
mod mission; // s8: tss01 mission NPCs (mission_<n>.pak + mission.txt)
mod activity; // s18 act18: Hitman + Chop Shop LVL 1 (activity.pak + act_0.pak + act_car_0.pak)
mod sidewalk; // s7: retail sidewalk graph for the peds
mod cars; // s7: car_<n>.pak // s7: in-game sounds (guns, footsteps, impacts, ambience) // front end audio (cutscene soundtrack, menu music / sounds, legal + title stills)
mod hud;
mod inspect;
mod melee;
mod creator;
mod creator_core;
mod creator_pak;
mod pak;
mod bake33; // s33 bake33: city-wide flood for ground.pak + the 2 m map
mod fine; // s10 coll10: fine collision near the player (ground.pak) + colldump
mod player;
mod props;
mod walls; // s31 bld31: full-detail near walls
mod gaps35;
mod facade; // s34 wall34: `_al` building atlases painted from the full chunks
mod wallmerge; // s31 bld31: their budget
mod blockers; // s33 vis33: draw what blocks but was invisible
mod tunnel; // s33 vis33: the highway tunnel drawn open
mod road34; // s34 road34: road decals
mod vis33; // s33 vis33: drawn-versus-blocking dumps
mod fence; // s20 fence20: collider props (props.pak class 2) + census
mod trees; // s24 ramp24: cheap SpeedTrees in props.pak
mod texture;
mod roof36; // s36 look36: true roof colours
mod light34; // s34 light34: relight <in dir> <out dir>
mod strip35; // s35 look35: strip35 <in dir> <out dir>
mod lod36; // s36 perf36: lod36 <dir> <lod.pak>
mod chunk36; // s36 perf36: chunk36 <in dir> <out dir>, after strip35
mod weapons;
mod cutscene; // s11 cine11: real-time cutscene paks (cs/<name>.pak)
mod cs_decal; // s29 cs29: cutscene-authored decals (cs/<name>_d.pak, tss_intro ROLLERZ tag)
mod church; // s10 church10: church.pak (full-detail church)
mod interiors; // s12 int12: interiors.pak (walk-in stores)
mod shops; // s12 shop12: shops.txt (retail stores, items, prices)
mod radio; // s14 radio14: car radio stations + car sounds
mod cloth; // s17 cloth17: cloth.pak (player clothing for the clothing stores)
mod comp; // s17 comp17: comp.pak (MISSION COMPLETED / UNLOCKED screens)

use pak::*;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use std::time::Instant;

const CELL: f32 = 64.0;
/// PSP: the GE drops any triangle that projects far outside the screen (no
/// x/y clipping), so ground pieces near the camera vanish and flicker unless
/// they are small. 24 m showed holes on hardware; 8 m keeps them in the guard band.
/// Only near the camera though: every cell is written twice, FINE_EDGE pieces
/// (streamed and drawn within FINE_RANGE) and COARSE_EDGE pieces for the distance,
/// which keeps the streamed geometry (and RAM) small.
const FINE_EDGE: f32 = 8.0;
const COARSE_EDGE: f32 = 24.0;
pub const FINE_RANGE: f32 = 56.0;
const UV_BUCKET: f32 = 16.0;
/// s16 gfx16: max UV span (repeats) of a merged per-texture batch.
const UV_MERGE: f32 = 64.0;
/// s16 gfx16: fewer draws / triangles (env PSP_GFX16=0 = the s15 layout, for A/B).
fn gfx16_on() -> bool {
    std::env::var("PSP_GFX16").map_or(true, |v| v != "0")
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn stem(n: &str) -> &str {
    n.rsplit_once('.').map_or(n, |(a, _)| a)
}

#[derive(Clone, Copy)]
struct V {
    p: [f32; 3],
    n: [f32; 3],
    uv: [f32; 2],
}

fn mid(a: &V, b: &V) -> V {
    let l = |x: f32, y: f32| (x + y) * 0.5;
    V {
        p: [l(a.p[0], b.p[0]), l(a.p[1], b.p[1]), l(a.p[2], b.p[2])],
        n: [l(a.n[0], b.n[0]), l(a.n[1], b.n[1]), l(a.n[2], b.n[2])],
        uv: [l(a.uv[0], b.uv[0]), l(a.uv[1], b.uv[1])],
    }
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// Split until every edge is <= MAX_EDGE (the GE drops triangles that reach far
/// outside the screen instead of clipping them, so big ground/wall faces vanish
/// near the camera unless they are cut up).
fn subdivide(t: [V; 3], out: &mut Vec<[V; 3]>, depth: u32, max_edge: f32) {
    let e = [dist2(t[0].p, t[1].p), dist2(t[1].p, t[2].p), dist2(t[2].p, t[0].p)];
    let (i, m) = e.iter().enumerate().fold((0, 0.0), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
    if m <= max_edge * max_edge || depth > 10 {
        out.push(t);
        return;
    }
    let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
    let d = mid(&a, &b);
    subdivide([a, d, c], out, depth + 1, max_edge);
    subdivide([d, b, c], out, depth + 1, max_edge);
}

/// s20 wall20: the PSP GE drops a whole triangle when a vertex in front of the near plane projects outside
/// its 4096 px guard band (~8.7x the vertex depth up/down/sideways with our 60 deg view): a 16 m wall
/// piece whose top corner is 1-2 m from the camera vanished = see-through building walls on hardware.
/// Wall pieces of the fine records / church are cut until no edge rises more than WALL_DY m (+8.7 % fine
/// tris; full 8 m pieces would be +23 %). Env PSP_WALL20=0 = old pieces.
pub const WALL_DY: f32 = 7.0;
pub fn wall20_on() -> bool {
    std::env::var("PSP_WALL20").map_or(true, |v| v != "0")
}
/// s20 wall20: split the edge with the largest height change until every edge rises <= max_dy.
fn split_tall(t: [V; 3], out: &mut Vec<[V; 3]>, depth: u32, max_dy: f32) {
    let e = [(t[0].p[1] - t[1].p[1]).abs(), (t[1].p[1] - t[2].p[1]).abs(), (t[2].p[1] - t[0].p[1]).abs()];
    let (i, m) = e.iter().enumerate().fold((0, 0.0), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
    if m <= max_dy || depth > 10 {
        out.push(t);
        return;
    }
    let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
    let d = mid(&a, &b);
    split_tall([a, d, c], out, depth + 1, max_dy);
    split_tall([d, b, c], out, depth + 1, max_dy);
}
/// s20 wall20: split_tall over a list (no-op with PSP_WALL20=0).
pub fn split_tall_all(v: Vec<[V; 3]>) -> Vec<[V; 3]> {
    if !wall20_on() {
        return v;
    }
    let mut out = Vec::with_capacity(v.len());
    for t in v {
        split_tall(t, &mut out, 0, WALL_DY);
    }
    out
}

/// Baked light: soft sky + one sun, like a hazy SR afternoon. 0..1.
fn light(n: [f32; 3]) -> f32 {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
    let n = [n[0] / len, n[1] / len, n[2] / len];
    let sun = [0.45_f32, 0.78, 0.43];
    let s = sun.iter().map(|v| v * v).sum::<f32>().sqrt();
    let d = (n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2]) / s;
    let sky = 0.5 + 0.5 * n[1];
    (0.50 + 0.18 * sky + 0.42 * d.max(0.0)).min(1.0)
}

struct Tri {
    v: [V; 3],
    tex: u16,
    alpha: bool,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: psp-pack <packfiles dir> <out.pak> [max_tex]");
        std::process::exit(2);
    }
    let max_tex: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(128);
    let t0 = Instant::now();
    // setup189
    if args[2] == "setup" && args.len() > 4 { std::process::exit(if setup::run(&args[1], &args[3], &args[4]) { 0 } else { 1 }); }
    if args[2] == "fe-video" && args.len() > 5 { fe_video::build(&args[3], &args[4], &args[5]); return; }
    if args[2] == "fe-stills" && args.len() > 3 { fe_video::stills(&args[3]); return; }
    let packs = PackSet::open_dir(&args[1]).expect("open packfiles");
    if args[2] == "cs-rig" && args.len() > 3 { cs_rig::build(&packs, &args[3]); return; }
    if args[2].to_ascii_lowercase().ends_with("props.pak") {
        props::build(&packs, &args[2]);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // front end: retail cutscene / menu audio as raw PCM + legal / title stills (PPM)
    if args[2] == "cars" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        cars::build(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "sidewalk" {
        sidewalk::build(&packs, args.get(3).map_or("dist/StilwaterPSP/sidewalk.bin", |s| s.as_str()));
        return;
    }
    if args[2] == "peds-list" {
        peds::list(&packs);
        return;
    }
    if args[2] == "peds" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        peds::build(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s17 miss17: tss01a looks + navs + strings (tss01a_<n>.pak + tss01a.pak text)
    if args[2] == "tss01a" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build_tss01a(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s18 miss18: single cutscene soundtracks: fe-cue <out dir> CUE=file[,CUE=file]
    if args[2] == "fe-cue" {
        let list: Vec<(String, String)> = args.get(4).map_or("", |s| s.as_str()).split(',').filter_map(|p| p.split_once('=')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
        fe_audio::build_cues(&packs, args.get(3).map_or("dist/StilwaterPSP/fe", |s| s.as_str()), &list);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s18 miss18: tss02 looks + police car + navs + strings (tss02_<n>.pak, tss02_cop_0.pak, tss02.pak text)
    if args[2] == "tss02" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build_tss02(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s18 act18: activities (activity.pak text + act_0.pak target look + act_car_0.pak wanted car)
    // s21 story21: vk01 'Aisha's Favor' (vk01.pak text + vk01_<n>.pak looks + vk01_car_0.pak)
    // s21 story21: vk02 (vk02.pak text + vk02_0.pak Aisha + vk02_car_0.pak / _1.pak)
    if args[2] == "vk02" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build_vk02(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s28 lc28: lc01 'Crack Down' (lc01.pak text + lc01_<n>.pak looks)
    if args[2] == "lc01" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build_lc01(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "vk01" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build_vk01(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "activity" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        activity::build(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "mission" {
        let tex = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64);
        mission::build(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP", |s| s.as_str()), tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s14 radio14: car radio (radio-list / radio <out> <stations> [MB] / car-audio <out> <cars>)
    if args[2] == "radio-list" {
        radio::list(&packs);
        return;
    }
    if args[2] == "radio" {
        radio::build(&packs, args.get(3).map_or("dist/StilwaterPSP/sfx", |s| s.as_str()), args.get(4).map_or("", |s| s.as_str()), args.get(5).and_then(|s| s.parse().ok()).unwrap_or(40.0));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "car-audio" {
        radio::car_build(&packs, args.get(3).map_or("dist/StilwaterPSP/sfx", |s| s.as_str()), args.get(4).map_or("car_4dr_standard08,car_2dr_compact01,car_4dr_taxi01", |s| s.as_str()));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s35 homie35: the recruit whistle (whistle.pcm)
    if args[2] == "homie-audio" {
        game_audio::homie(&packs, args.get(3).map_or("dist/StilwaterPSP/sfx", |s| s.as_str()));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "game-audio" {
        game_audio::build(&packs, args.get(3).map_or("dist/StilwaterPSP/sfx", |s| s.as_str()));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "fe-audio" {
        fe_audio::build(&packs, args.get(3).map_or("dist/StilwaterPSP/fe", |s| s.as_str()));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "trees24b" {
        // s24 trees24b: bake every tree impostor and write them as TGA (args[3] = out dir)
        let mut m = trees::Models::new(&packs);
        for h in m.hashes() {
            let _ = m.get(&packs, h);
        }
        trees::dump(args.get(3).map_or("trees24b", |s| s.as_str()));
        trees::dump_bark(&packs, &mut m, args.get(3).map_or("trees24b", |s| s.as_str())); // s34 light34
        return;
    }
    // s34 light34: recolour finished paks: relight <in dir> <out dir>
    if args[2] == "lod36" && args.len() > 4 {
        lod36::run(&args[3], &args[4]); // s36 perf36: lighter index lists for the bodies
        return;
    }
    if args[2] == "chunk36" && args.len() > 4 {
        chunk36::run(&args[3], &args[4]); // s36 perf36: strips sorted into pieces the PSP can leave out
        return;
    }
    if args[2] == "strip35" && args.len() > 4 {
        strip35::run(&args[3], &args[4]); // s35 look35: triangle strips in finished paks
        return;
    }
    if args[2] == "relight" && args.len() > 4 {
        light34::run(&packs, &args[3], &args[4]);
        return;
    }
    // s33 bake33: only the two collision maps (no geometry): maps <out ground.pak> -> + <out>.2m (raw i16, lower then upper)
    if args[2] == "maps" {
        let out = args.get(3).map_or("ground.pak", |s| s.as_str());
        let _ = fine::FINE_OUT.set(out.to_owned());
        let _ = ground_maps(&packs, &fine::exterior_bases(&packs), [-2303.0, -2367.0], [1535.0, 1855.0]); // the grid of stilwater.pak
        if let Some((lo, up)) = bake33::NEW2M.lock().unwrap().take() {
            bake33::dump2m(&lo, &up, &format!("{out}.2m"));
        }
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2] == "colldump" {
        // s10 coll10: collision triangles round a point for the python checks
        let f = |i: usize, d: f32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
        fine::colldump(&packs, args.get(3).map_or("colldump.bin", |s| s.as_str()), f(4, 734.9), f(5, 103.3), f(6, 160.0));
        return;
    }
    // s33 vis33: visdump <out.bin>
    if args[2] == "visdump" {
        vis33::visdump(&packs, args.get(3).map_or("visdump.bin", |s| s.as_str()));
        return;
    }
    // s34 road34: seadump <out.bin>
    if args[2] == "seadump" {
        road34::seadump(&packs, args.get(3).map_or("sea.bin", |s| s.as_str()));
        return;
    }
    // s34 road34: roaddump <out.bin> x,z,r [x,z,r ..]
    if args[2] == "roaddump" {
        let p: Vec<[f32; 3]> = args.iter().skip(4).filter_map(|a| { let v: Vec<f32> = a.split(',').filter_map(|x| x.parse().ok()).collect(); v.try_into().ok() }).collect();
        road34::roaddump(&packs, args.get(3).map_or("road.bin", |s| s.as_str()), &p);
        return;
    }
    // s31 bld31: offline wall dump: walldump <out.bin> x,z,r [x,z,r ..]
    if args[2] == "walldump" {
        let p: Vec<[f32; 3]> = args.iter().skip(4).filter_map(|a| { let v: Vec<f32> = a.split(',').filter_map(|x| x.parse().ok()).collect(); v.try_into().ok() }).collect();
        walls::walldump(&packs, args.get(3).map_or("walldump.bin", |s| s.as_str()), &p);
        return;
    }
    if args[2] == "spot" { gaps35::at_spot(&packs, args[3].parse().unwrap(), args[4].parse().unwrap()); return; }
    if args[2] == "gaps" { gaps35::census(&packs, args.get(3).map_or("gaps.txt", |s| s.as_str())); return; } // s35 build35
    if args[2] == "inspect" {
        inspect::run(&packs);
        return;
    }
    // s11 cine11: real-time cutscene pak (cs/<name>.pak + looks)
    if args[2] == "cutscene" { let tex = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(64); let packs = std::sync::Arc::new(packs); for n in args.get(4).map_or("tss01_scene01", |s| s.as_str()).split(',') { cutscene::build(packs.clone(), args.get(3).map_or("dist/StilwaterPSP/cs", |s| s.as_str()), n, tex); } /* s15 cine15: comma list */ println!("done in {:.1}s", t0.elapsed().as_secs_f32()); return; }
    if args[2] == "comp" { comp::build(&packs, args.get(3).map_or("dist/StilwaterPSP/comp.pak", |s| s.as_str()), args.get(4).and_then(|s| s.parse().ok()).unwrap_or(128)); println!("done in {:.1}s", t0.elapsed().as_secs_f32()); return; } // s17 comp17
    if args[2] == "cloth" { cloth::build(std::sync::Arc::new(packs), args.get(3).map_or("dist/StilwaterPSP/cloth.pak", |s| s.as_str()), args.get(4).and_then(|s| s.parse().ok()).unwrap_or(64)); return; } // s17 cloth17
    if args[2] == "shops" { shops::build(&packs, args.get(3).map_or("dist/StilwaterPSP/shops.pak", |s| s.as_str())); return; } // s12 shop12
    // s12 int12: interiors.pak (store interiors); `interiors <out> inspect [i..]` = dump only
    if args[2] == "interiors" {
        if args.get(4).is_some_and(|a| a == "inspect") {
            let w: Vec<usize> = args.iter().skip(5).filter_map(|a| a.parse().ok()).collect();
            interiors::inspect(&packs, &w);
        } else {
            interiors::build(&packs, args.get(3).map_or("dist/StilwaterPSP/interiors.pak", |s| s.as_str()));
        }
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    // s10 church10: church.pak
    if args[2] == "church" {
        church::build(&packs, args.get(3).map_or("dist/StilwaterPSP/church.pak", |s| s.as_str()));
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2].to_ascii_lowercase().ends_with("hud.pak") {
        hud::build(&packs, &args[2]);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2].to_ascii_lowercase().ends_with("creator.pak") {
        creator_pak::build(std::sync::Arc::new(packs), &args[2], max_tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2].to_ascii_lowercase().ends_with("looks.pak") {
        player::build_looks(std::sync::Arc::new(packs), &args[2], max_tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    if args[2].to_ascii_lowercase().ends_with("player.pak") {
        player::build(std::sync::Arc::new(packs), &args[2], max_tex);
        println!("done in {:.1}s", t0.elapsed().as_secs_f32());
        return;
    }
    let read = |n: &str| packs.read(&lower(n)).ok();

    let city = sr_world::parse_city(&read("sr_city.bbcity_xbox2").expect("sr_city")).expect("parse city");
    // New-game start outside the Saints' church (stilwater world.rs CHURCH_START_GAME).
    let spawn = [734.8558_f32, -3.855, 103.27705]; // engine space (x mirrored)
    println!("city: {} chunks, spawn {:?}", city.chunks.len(), spawn);

    // (al file, base chunk name)
    let mut layers: Vec<(String, String)> = Vec::new();
    for c in city.exterior_chunks() {
        let Some(al) = &c.distant else { continue };
        layers.push((format!("{}.bbchunk_xbox2", lower(al)), lower(&c.name)));
    }
    layers.sort();
    layers.dedup();
    println!("al layers: {}", layers.len());

    // ---- textures (index by lower-case name) ----
    let mut tex_names: Vec<String> = Vec::new();
    let mut tex_index: HashMap<String, u16> = HashMap::new();
    let mut tex_pegs: Vec<Vec<String>> = Vec::new();
    let mut tris: Vec<Tri> = Vec::new();
    let (mut src_tris, mut skipped) = (0usize, 0usize);

    let mut road_kind: HashMap<u16, road34::Kind> = HashMap::new(); // s34 road34
    let mut al_src: Vec<u32> = Vec::new(); // s13 line13: source layer/mesh/submesh of each `_al` tri
    for (li, (al, base)) in layers.iter().enumerate() {
        let Some(data) = read(al) else {
            println!("  missing {al}");
            continue;
        };
        let chunk = match sr_chunk::parse(&data) {
            Ok(c) => c,
            Err(e) => {
                println!("  {al}: {e}");
                continue;
            }
        };
        let pegs = vec![
            "sr_alwaysload.peg_xbox2".to_owned(),
            "sr_alwaysload_user.peg_xbox2".to_owned(),
            format!("{base}.peg_xbox2"),
        ];
        let before = tris.len();
        for (mi, m) in chunk.meshes.iter().enumerate() {
            for (si, sm) in m.submeshes.iter().enumerate() {
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER;
                if sm.flags & skip != 0 || m.uvs.len() != m.positions.len() {
                    skipped += (sm.index_count / 3) as usize;
                    continue;
                }
                let Some(ti) = sm.texture else {
                    skipped += (sm.index_count / 3) as usize;
                    continue;
                };
                let name = lower(&chunk.textures[ti]);
                let (rk, uv1) = road34::kind(&chunk, m, sm); // s34 road34
                let tex = *tex_index.entry(road34::key(&name, rk)).or_insert_with(|| {
                    tex_names.push(name.clone());
                    tex_pegs.push(pegs.clone());
                    (tex_names.len() - 1) as u16
                });
                if let Some(k) = rk { road_kind.insert(tex, k); }
                let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                for t in idx.chunks_exact(3) {
                    src_tris += 1;
                    let v = |i: u32| {
                        let i = i as usize;
                        V {
                            p: m.positions[i],
                            n: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                            uv: if uv1 { m.uvs1[i] } else { m.uvs[i] }, // s34 road34
                        }
                    };
                    let tv = [v(t[0]), v(t[1]), v(t[2])];
                    if tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) {
                        continue;
                    }
                    tris.push(Tri { v: tv, tex, alpha });
                    al_src.push((li as u32) << 20 | (mi as u32 & 0xfff) << 8 | (si as u32 & 0xff)); // s13 line13
                }
            }
        }
        println!("  {al}: {} meshes -> {} tris", chunk.meshes.len(), tris.len() - before);
    }
    println!("source tris {src_tris}, skipped {skipped}, kept {}, textures {}", tris.len(), tex_names.len());
    tunnel::clean_al(&mut tris, &mut al_src, &tex_names); // s33 vis33
    let mut src = tris; // s35 build35: + mut
    assert_eq!(src.len(), al_src.len()); // s13 line13
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for t in &src {
        for v in &t.v {
            lo = [lo[0].min(v.p[0]), lo[1].min(v.p[2])];
            hi = [hi[0].max(v.p[0]), hi[1].max(v.p[2])];
        }
    }
    println!("city xz bounds {lo:?} .. {hi:?}");
    let bases: Vec<String> = layers.iter().map(|l| l.1.clone()).collect();
    // s10 coll10: ground_maps also writes ground.pak (fine collision) next to stilwater.pak
    let _ = fine::FINE_OUT.set(std::path::Path::new(&args[2]).with_file_name("ground.pak").to_string_lossy().into_owned());
    let (hm, low, upper) = ground_maps(&packs, &bases, lo, hi);
    // s35 build35: houses and walls that the `_al` layer does not have at all (textures: 16 colours like the full ground)
    let al_n = src.len();
    let tex_before = tex_names.len();
    if gaps35::on() {
        if std::env::var("PSP_GAPS35").as_deref() == Ok("list") { gaps35::missing(&packs, &bases, &src, &hm, &low).iter().for_each(|g| println!("  gap {}", g.name)); return; }
        for (gi, g) in gaps35::missing(&packs, &bases, &src, &hm, &low).into_iter().enumerate() {
            println!("  gap {}", g.name);
            for t in g.twin {
                src.push(t);
                al_src.push(0xfff0_0000 | (gi as u32 & 0xfff) << 8);
            }
            for (pi, (name, peg, list)) in g.parts.into_iter().enumerate() {
                let tex = *tex_index.entry(name.clone()).or_insert_with(|| {
                    tex_names.push(name.clone());
                    tex_pegs.push(vec![peg, "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()]);
                    (tex_names.len() - 1) as u16
                });
                for v in list {
                    src.push(Tri { v, tex, alpha: false });
                    al_src.push(0xfff0_0000 | (gi as u32 & 0xfff) << 8 | pi as u32);
                }
            }
        }
        println!("s35 build35: {} triangles, {} textures of buildings the `_al` layer does not have", src.len() - al_n, tex_names.len() - tex_before);
    }
    // s31 bld31: near walls (walls.pak) + the `_al` walls of the FINE records moved behind them
    let mut src_fine: Option<Vec<Tri>> = walls::on().then(|| {
        let sel = walls::select(&packs, &bases, &hm, &low, &src);
        walls::write(&packs, &sel, &std::path::Path::new(&args[2]).with_file_name("walls.pak").to_string_lossy());
        let mut f: Vec<Tri> = src.iter().map(|t| Tri { v: t.v, tex: t.tex, alpha: t.alpha }).collect();
        walls::push_al(&mut f, &sel);
        f
    });

    // ---- full-detail ground for the FINE records (paving, paths, curbs, grass patches):
    // up-facing triangles on the lowest surface of every full chunk mesh that is not a
    // prop (props.rs is_prop draws those); where it covers, it replaces the `_al` ground.
    let mut full_ground: Vec<Tri> = Vec::new();
    let mut ground_src: Vec<u32> = Vec::new(); // s12 tex12: source mesh/submesh of each tri
    for base in &bases {
        let Some(data) = read(&format!("{base}.bbchunk_xbox2")) else { continue };
        let Ok(chunk) = sr_chunk::parse(&data) else { continue };
        let pegs = vec![format!("{base}.peg_xbox2"), "sr_alwaysload.peg_xbox2".to_owned(), "sr_alwaysload_user.peg_xbox2".to_owned()];
        for (mi, m) in chunk.meshes.iter().enumerate() {
            if m.uvs.len() != m.positions.len() {
                continue;
            }
            let ground = ground_under(&low, m.bounds_min, m.bounds_max);
            // a flat ground mesh (paths, curbs, plazas): its low vertical faces are curb sides
            let flat = m.bounds_max[1] - m.bounds_min[1] <= 1.5;
            for (si, sm) in m.submeshes.iter().enumerate() {
                let src_id = (bases.iter().position(|b| b == base).unwrap_or(0) as u32) << 20 | (mi as u32 & 0xfff) << 8 | (si as u32 & 0xff);
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                if sm.flags & skip != 0 {
                    continue;
                }
                let Some(ti) = sm.texture else { continue };
                let name = lower(&chunk.textures[ti]);
                if props::is_prop(m.bounds_min, m.bounds_max, ground, &name) || ["shd_", "missing", "flat-", "proxy", "norender", "shadow"].iter().any(|p| name.starts_with(p)) {
                    continue;
                }
                let idx = &m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
                let alpha = sm.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                let (rk, uv1) = road34::kind(&chunk, m, sm); // s34 road34
                let mut tex = None;
                for t in idx.chunks_exact(3) {
                    let tv = [t[0], t[1], t[2]].map(|i| V { p: m.positions[i as usize], n: m.normals.get(i as usize).copied().unwrap_or([0.0, 1.0, 0.0]), uv: if uv1 { m.uvs1[i as usize] } else { m.uvs[i as usize] } });
                    if uv1 && road34::parked(&tv) { continue; } // s34 road34
                    if tv.iter().any(|v| v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite())) || !(is_ground_ex(&tv, &low, flat) || tunnel::ground(&tv, &name)) /* s33 vis33 */ {
                        continue;
                    }
                    let tex = *tex.get_or_insert_with(|| {
                        let k = *tex_index.entry(road34::key(&name, rk)).or_insert_with(|| {
                            tex_names.push(name.clone());
                            tex_pegs.push(pegs.clone());
                            (tex_names.len() - 1) as u16
                        });
                        if let Some(r) = rk { road_kind.insert(k, r); }
                        k
                    });
                    full_ground.push(Tri { v: tv, tex, alpha });
                    ground_src.push(src_id);
                }
            }
        }
    }
    // s12 tex12: retail draws overlay ground (lane lines, crosswalks, patches) coplanar with
    // the road and a depth bias; the PSP has none -> z-fighting / flicker on roads (USER, real
    // PSP + QA). Lift each overlapping layer 5 cm above the one under it.
    // s13 line13: layering moved below the texture conversion (it now orders by texture
    // transparency) and also covers the `_al` ground
    let covered = coverage(&full_ground);
    println!("full-detail ground: {} tris, {} new textures, {} km2 covered", full_ground.len(), tex_names.len() - tex_before, covered.len() as f32 * 4.0 / 1e6);

    // s33 vis33: the open tunnel (walls, ceiling, arches, lamps)
    let (tube, tube_far) = tunnel::tube(&packs, &bases, |n, pegs| {
        *tex_index.entry(n.to_owned()).or_insert_with(|| {
            tex_names.push(n.to_owned());
            tex_pegs.push(pegs);
            (tex_names.len() - 1) as u16
        })
    });

    // ---- decode + convert textures ----
    let mut peg_cache: HashMap<String, Option<(Vec<u8>, Vec<sr_formats::peg::PegEntry>)>> = HashMap::new();
    let mut textures: Vec<texture::PspTexture> = Vec::new();
    let mut tex_alpha = vec![false; tex_names.len()];
    let mut missing = 0;
    let ground_tex: std::collections::HashSet<u16> = full_ground.iter().map(|t| t.tex).collect(); // s34 road34
    let mut road_img: HashMap<u16, (usize, usize, Vec<u8>)> = HashMap::new(); // s34 road34: ground images for the pre-blend
    // s34 wall34: facade atlases painted from the full chunks (2x size, 16 colours)
    let mut roof_uv = Vec::new(); // s36 look36
    let mut painted = facade::bake(&packs, &bases, &low, &src, &al_src, al_n, &tex_names[..tex_before], &tex_pegs, &mut roof_uv);
    // s36 look36: roofs that showed a piece of a wall
    for (i, uv) in &roof_uv {
        for k in 0..3 {
            src[*i as usize].v[k].uv = uv[k];
            if let Some(f) = src_fine.as_mut() { f[*i as usize].v[k].uv = uv[k]; }
        }
    }
    if facade::on() && std::env::var("PSP_FACADE_DUMP").is_ok() {
        return;
    }
    for (i, name) in tex_names.iter().enumerate() {
        if let Some(t) = painted.remove(&(i as u16)) {
            textures.push(t);
            continue;
        }
        let mut found = None;
        for p in &tex_pegs[i] {
            let entry = peg_cache.entry(p.clone()).or_insert_with(|| {
                let d = read(p)?;
                let e = sr_formats::peg::entries(&d).ok()?;
                Some((d, e))
            });
            let Some((data, entries)) = entry else { continue };
            let want_stem = stem(name);
            let e = entries
                .iter()
                .find(|e| lower(&e.name) == *name)
                .or_else(|| entries.iter().find(|e| stem(&lower(&e.name)) == want_stem && !lower(&e.name).ends_with(".tgn")));
            if let Some(e) = e {
                if let Ok(d) = sr_formats::peg::decode(data, e) {
                    found = Some(d);
                    break;
                }
            }
        }
        let t = match found {
            Some(mut d) => {
                tex_alpha[i] = d.has_cutout;
                let grate = road34::grating(name, &mut d.rgba); // s34 road34
                if grate { tex_alpha[i] = false; }
                if road_kind.get(&(i as u16)) == Some(&road34::Kind::Solid) {
                    d.rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255); // s34 road34
                    tex_alpha[i] = false;
                }
                if road34::on() && ground_tex.contains(&(i as u16)) {
                    road_img.insert(i as u16, (d.width, d.height, d.rgba.clone()));
                }
                if grate {
                    texture::road(d.width, d.height, &d.rgba, 1.0, &[[80.0; 3]], 1, 64, 64, 0.0, 0.0) // s34 road34: levels down to 8 px (moire)
                } else if i >= tex_before {
                    // full-detail ground textures: 16 colours (GE T4), resident part ~0.6 KB each
                    // (decals such as skid marks keep their cut-out alpha)
                    texture::convert4(d.width, d.height, &d.rgba, max_tex)
                } else {
                    texture::convert(d.width, d.height, &d.rgba, max_tex)
                }
            }
            None => {
                missing += 1;
                texture::convert(4, 4, &[150u8, 150, 150, 255].repeat(16), max_tex)
            }
        };
        textures.push(t);
    }
    println!("textures converted: {} (missing {missing})", textures.len());
    // s34 road34: lane lines, crosswalks, grime and patches pre-blended with the road under them
    let mut road_rank: HashMap<u16, u32> = HashMap::new();
    if road34::on() {
        let mut add = Vec::new();
        road34::bake(&mut full_ground, textures.len(), &tex_names, &road_kind, &road_img, &mut add);
        for (from, t) in add {
            road_rank.insert(textures.len() as u16, road34::rank(&tex_names[from as usize]));
            tex_alpha.push(t.alpha);
            textures.push(t);
            tex_names.push(tex_names[from as usize].clone());
        }
    }
    drop(road_img);
    // full-detail ground decals (skid marks, stains: mostly transparent) draw with their
    // cut-out; paving with a few transparent texels stays solid (else it shows pinholes)
    let mut decal: Vec<bool> = textures
        .iter()
        .map(|t| {
            let lv = &t.levels[0];
            let n = if t.bpp4 { lv.len() * 2 } else { lv.len() };
            let clear = (0..n)
                .filter(|&i| {
                    let idx = if t.bpp4 { (lv[i / 2] >> ((i % 2) * 4)) & 15 } else { lv[i] } as usize;
                    t.clut.get(idx).is_some_and(|c| c >> 24 < 128)
                })
                .count();
            clear * 10 >= n * 3
        })
        .collect();
    println!("ground decals (>= 30% transparent): {}", decal.iter().enumerate().filter(|(i, d)| *i >= tex_before && **d).count());
    // s13 line13: coplanar ground overlays (centre lines, crosswalks, patches) go ABOVE the
    // ground under them, ordered by how see-through their texture is (decal on top), for the
    // full-detail ground AND the `_al` ground. USER (real PSP + PPSSPP): the centre line still
    // flickered after s12, because (1) the line was `_al` geometry coplanar with `_al` asphalt
    // and drawn WITHOUT alpha test (s12 layered only full_ground), (2) s12 layered in retail
    // draw order, so asphalt often went 5 cm ABOVE line / crosswalk decals.
    let mut clear: Vec<f32> = textures.iter().map(clear_frac).collect();
    for (&t, &r) in &road_rank {
        decal[t as usize] = textures[t as usize].alpha; // s34 road34
        clear[t as usize] = 2.0 + r as f32 * 0.1; // retail painter's order
    }
    let (n_lift, max_layer) = layer_ground(&mut full_ground, &ground_src, &clear);
    println!("ground layers: {n_lift} tris lifted (max layer {max_layer})");
    let al_layer = ground_layers(&src, &al_src, &clear);
    println!("_al ground layers: {} tris lifted (max layer {})", al_layer.iter().filter(|&&l| l > 0).count(), al_layer.iter().max().unwrap_or(&0));
    if std::env::var("PSP_TOPDOWN").is_ok() {
        // ground textures used within 60 m of the church start: tris, average colour of the converted level 0
        let mut use_: HashMap<u16, usize> = HashMap::new();
        for t in &full_ground {
            let c = [(t.v[0].p[0] + t.v[1].p[0] + t.v[2].p[0]) / 3.0, (t.v[0].p[2] + t.v[1].p[2] + t.v[2].p[2]) / 3.0];
            if (c[0] - 734.86).hypot(c[1] - 103.28) < 60.0 {
                *use_.entry(t.tex).or_default() += 1;
            }
        }
        let mut v: Vec<_> = use_.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (tex, n) in v {
            let t = &textures[tex as usize];
            let pal: Vec<[u8; 4]> = t.clut.iter().map(|c| c.to_le_bytes()).collect();
            let mut acc = [0u64; 3];
            let lv = &t.levels[0];
            let cnt = if t.bpp4 { lv.len() * 2 } else { lv.len() };
            for i in 0..cnt {
                let idx = if t.bpp4 { (lv[i / 2] >> ((i % 2) * 4)) & 15 } else { lv[i] } as usize;
                for k in 0..3 { acc[k] += pal[idx][k] as u64; }
            }
            println!("  near ground {:<34} tris {n:<5} avg rgb {:?} {}x{} bpp4 {}", tex_names[tex as usize], acc.map(|x| x / cnt.max(1) as u64), t.w, t.h, t.bpp4);
        }
    }

    let mut out = PakBuilder::default();
    out.quads = std::env::var("PSP_QUADS").map_or(true, |v| v != "0"); // s18 perf18: quadrant tables (PSP draws only quadrants in view)
    for (i, t) in textures.iter().enumerate() {
        out.textures.push(TexOut { tex: t.clone(), alpha: tex_alpha[i] || t.alpha });
    }
    for (fine, edge) in [(true, FINE_EDGE), (false, COARSE_EDGE)] {
    let mut tris: Vec<Tri> = Vec::new();
    let mut ramp35: std::collections::HashSet<usize> = std::collections::HashSet::new(); // s35 build35
    let mut replaced = 0usize;
    let mut sunk = 0usize;
    let (mut g16_big, mut g16_high) = (0usize, 0usize); // s16 gfx16
    let mut dbg: Vec<([[f32; 3]; 3], [u8; 3])> = Vec::new();
    let debug = fine && std::env::var("PSP_TOPDOWN").is_ok();
    let extra: &[Tri] = if fine { &full_ground } else { &[] };
    let tube: &[Tri] = if fine { &tube } else { &tube_far }; // s33 vis33
    let src = if fine { src_fine.as_ref().unwrap_or(&src) } else { &src }; // s31 bld31
    for (i, t) in src.iter().chain(extra.iter()).chain(tube.iter()).enumerate() {
        let al = i < src.len();
        // s13 line13: `_al` overlay layers: AL_LIFT_FINE in the fine records (< ~100 m),
        // AL_LIFT_COARSE in the coarse ones (56-200 m, where 16-bit depth needs more)
        let lifted_t;
        let t = if al && al_layer[i] > 0 {
            let mut c = Tri { v: t.v, tex: t.tex, alpha: true };
            let h = if fine { AL_LIFT_FINE } else { AL_LIFT_COARSE } * al_layer[i] as f32;
            for v in c.v.iter_mut() {
                v.p[1] += h;
            }
            lifted_t = c;
            &lifted_t
        } else {
            t
        };
        let first35 = tris.len(); // s35 build35
        let mut out = Vec::new();
        // walls only need 16 m pieces (the GE-dropped big triangles are the ground under the
        // camera); the PSP-1000 GE budget is ~450k triangles/s
        let (a, b, c) = (t.v[0].p, t.v[1].p, t.v[2].p);
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
        let wall = (n[1] / len).abs() < 0.6;
        // s16 gfx16: in the FINE records the `_al` pieces were ALL cut to 8 m (3.9M of the 5.5M fine
        // tris; coarse = 0.77M): now an `_al` ground piece lying entirely under the full-detail
        // ground (the sunk backstop, every 2 m sample covered) stays a 24 m piece, and faces 6+ m
        // above the street (roofs, awnings) use 16 m like walls. Open ground stays 8 m (GE
        // guard band near the camera). PSP_GFX16=0 = old pieces.
        if fine && al && !wall && gfx16_on() {
            let mut big = Vec::new();
            subdivide(t.v, &mut big, 0, COARSE_EDGE);
            for p in big {
                if is_ground(&p, &low) {
                    let inside = coverage(&[Tri { v: p, tex: t.tex, alpha: t.alpha }]);
                    if !inside.is_empty() && inside.iter().all(|c| covered.contains(c)) {
                        let mut p = p;
                        let sink: f32 = std::env::var("PSP_SINK").ok().and_then(|v| v.parse().ok()).unwrap_or(0.3);
                        for x in p.iter_mut() {
                            x.p[1] -= sink;
                        }
                        sunk += 1;
                        g16_big += 1;
                        tris.push(Tri { v: p, tex: t.tex, alpha: t.alpha });
                        continue;
                    }
                    subdivide(p, &mut out, 0, edge);
                } else {
                    let c = [(p[0].p[0] + p[1].p[0] + p[2].p[0]) / 3.0, (p[0].p[1] + p[1].p[1] + p[2].p[1]) / 3.0, (p[0].p[2] + p[1].p[2] + p[2].p[2]) / 3.0];
                    let high = low.get(c[0], c[2]).is_some_and(|g| c[1] - g > 6.0);
                    if high {
                        g16_high += 1;
                    }
                    subdivide(p, &mut out, 0, if high { edge.max(16.0) } else { edge });
                }
            }
        } else {
            match if fine && al && wall { tunnel::open_porch(&t.v) } else { None } {
                Some(left) => left.into_iter().for_each(|p| subdivide(p, &mut out, 0, edge.max(16.0))), // s33 vis33: walkable porches
                None => subdivide(t.v, &mut out, 0, if wall { edge.max(16.0) } else { edge }),
            }
            if fine && wall {
                out = split_tall_all(out); // s20 wall20: no tall wall pieces near the camera (GE guard band)
            }
        }
        for v in out {
            if fine && al && is_ground(&v, &low) {
                let cell = |p: [f32; 3]| ((p[0] / pak::SPACING).floor() as i32, (p[2] / pak::SPACING).floor() as i32);
                let c = [(v[0].p[0] + v[1].p[0] + v[2].p[0]) / 3.0, 0.0, (v[0].p[2] + v[1].p[2] + v[2].p[2]) / 3.0];
                let hits = v.iter().filter(|x| covered.contains(&cell(x.p))).count();
                let centre = covered.contains(&cell(c));
                // every 2 m sample inside the piece must be covered: a narrow uncovered strip
                // (curb edging drawn by props.pak) across a piece would otherwise be a hole
                let inside = coverage(&[Tri { v, tex: t.tex, alpha: t.alpha }]);
                // never removed: the full-detail ground has thin gaps (curb edging drawn by
                // props.pak, 0.5-1 m) that no 2 m sampling sees; the _al ground stays 30 cm
                // below it as a backstop, so a gap shows ground, not the water sheet
                let _ = inside;
                if centre || hits > 0 {
                    // partly covered: keep it 30 cm lower, so the full-detail ground draws on
                    // top and its edges show ground, not the water sheet (GUESSED 30 cm: clear
                    // of the 16-bit depth precision at the 96 m fine range)
                    sunk += 1;
                    if debug {
                        dbg.push((v.map(|x| x.p), [255, 140, 0]));
                    }
                    let mut v = v;
                    let sink: f32 = std::env::var("PSP_SINK").ok().and_then(|v| v.parse().ok()).unwrap_or(0.3);
                    for x in v.iter_mut() {
                        x.p[1] -= sink;
                    }
                    tris.push(Tri { v, tex: t.tex, alpha: t.alpha });
                    continue;
                }
            }
            if debug {
                let mut col = if !al { [40, 200, 40] } else if is_ground(&v, &low) { [230, 220, 40] } else { [150, 150, 150] };
                if std::env::var("PSP_TOPDOWN").as_deref() == Ok("2") {
                    // real texture colour: the average of the converted level 0 as the GE would sample it
                    let tx = &textures[t.tex as usize];
                    let pal: Vec<[u8; 4]> = tx.clut.iter().map(|c| c.to_le_bytes()).collect();
                    let lv = &tx.levels[0];
                    let cnt = if tx.bpp4 { lv.len() * 2 } else { lv.len() };
                    let mut acc = [0u64; 3];
                    for i in 0..cnt {
                        let idx = if tx.bpp4 { (lv[i / 2] >> ((i % 2) * 4)) & 15 } else { lv[i] } as usize;
                        for k in 0..3 { acc[k] += pal.get(idx).map_or(255, |p| p[k]) as u64; }
                    }
                    col = acc.map(|x| (x / cnt.max(1) as u64) as u8);
                }
                dbg.push((v.map(|x| x.p), col));
            }
            tris.push(Tri { v, tex: t.tex, alpha: t.alpha });
        }
        // s35 build35: the `_al` church's own ramps / terraces reach up from the street (centre below HIDE_Y) and stood in
        // church.pak's floor as big grey triangles: hidden with the rest of the `_al` church
        if al {
            for k in first35..tris.len() {
                let v = &tris[k].v;
                let c = church::centroid(v);
                if church::in_hide(c[0], 0.0, c[2]) && v.iter().any(|x| x.p[1] > -3.0) && gaps35::on() {
                    ramp35.insert(k);
                }
            }
        }
    }
    if debug {
        topdown(&dbg, &low, "psp_topdown.bmp");
    }
    if fine {
        println!("fine: {replaced} _al ground pieces replaced by full-detail ground, {sunk} partly covered ones sunk 30 cm");
        println!("s16 gfx16: {g16_big} sunk backstop pieces kept at 24 m, {g16_high} high (6+ m) up-facing pieces at 16 m (gfx16 {})", gfx16_on());
    }
    // ---- bucket triangles into cells / batches ----
    let mut cells: HashMap<(i32, i32, u8), Vec<usize>> = HashMap::new(); // s10 church10: + inside church::HIDE (s12 int12: u8, 1 church, 2+ store rect)
    for (i, t) in tris.iter().enumerate() {
        let cx = (t.v[0].p[0] + t.v[1].p[0] + t.v[2].p[0]) / 3.0;
        let cz = (t.v[0].p[2] + t.v[1].p[2] + t.v[2].p[2]) / 3.0;
        let cy = (t.v[0].p[1] + t.v[1].p[1] + t.v[2].p[1]) / 3.0; // s10 church10
        let hid = if church::in_hide(cx, cy, cz) || ramp35.contains(&i) /* s35 build35 */ { 1 } else { match interiors::hide_id(cx, cy, cz) { 0 => 0, k => k + 1 } }; // s12 int12
        cells.entry(((cx / CELL).floor() as i32, (cz / CELL).floor() as i32, hid)).or_default().push(i); // s10 church10
    }
    let mut keys: Vec<_> = cells.keys().copied().collect();
    keys.sort();

    for key in keys {
        let list = &cells[&key];
        // batch key: texture, uv bucket
        let mut groups: HashMap<(u16, i32, i32, bool), Vec<usize>> = HashMap::new(); // s12 tex12: + alpha (overlays alpha-tested)
        // s16 gfx16: ONE batch per (texture, alpha) when its UVs span <= UV_MERGE repeats
        // (16-bit UVs keep >= 512 steps per repeat), else the old 16-repeat buckets. Was ~2.2x the
        // draws (each GE draw ~20-30 tris).
        let mut uv_box: HashMap<(u16, bool), [f32; 4]> = HashMap::new();
        if gfx16_on() {
            for &ti in list {
                let t = &tris[ti];
                let e = uv_box.entry((t.tex, t.alpha)).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
                for v in &t.v {
                    *e = [e[0].min(v.uv[0]), e[1].min(v.uv[1]), e[2].max(v.uv[0]), e[3].max(v.uv[1])];
                }
            }
        }
        for &ti in list {
            let t = &tris[ti];
            if uv_box.get(&(t.tex, t.alpha)).is_some_and(|e| (e[2] - e[0].floor()).max(e[3] - e[1].floor()) <= UV_MERGE) {
                groups.entry((t.tex, i32::MIN, i32::MIN, t.alpha)).or_default().push(ti);
                continue;
            }
            let mu = t.v.iter().map(|v| v.uv[0]).fold(f32::MAX, f32::min);
            let mv = t.v.iter().map(|v| v.uv[1]).fold(f32::MAX, f32::min);
            groups
                .entry((t.tex, (mu / UV_BUCKET).floor() as i32, (mv / UV_BUCKET).floor() as i32, t.alpha))
                .or_default()
                .push(ti);
        }
        let mut gkeys: Vec<_> = groups.keys().copied().collect();
        gkeys.sort();
        let mut cell = CellOut::default();
        cell.group = (((key.0 + 1024) as u32) << 16) | ((key.1 + 1024) as u32 & 0xffff);
        if fine { cell.far = FINE_RANGE; } else { cell.near = FINE_RANGE; }
        if key.2 == 1 { cell.far = church::mark(if fine { FINE_RANGE } else { 4096.0 }); } // s10 church10: church records (src/church.rs hides them)
        if key.2 >= 2 { cell.far = interiors::mark(if fine { FINE_RANGE } else { 4096.0 }); } // s12 int12: store records (src/interior.rs hides them)
        for gk in gkeys {
            let g = &groups[&gk];
            let (u0, v0) = if gk.1 == i32::MIN {
                let e = uv_box[&(gk.0, gk.3)]; // s16 gfx16: merged batch
                (e[0].floor(), e[1].floor())
            } else {
                (gk.1 as f32 * UV_BUCKET, gk.2 as f32 * UV_BUCKET)
            };
            let mut ext: f32 = 1.0;
            for &ti in g {
                for v in &tris[ti].v {
                    ext = ext.max(v.uv[0] - u0).max(v.uv[1] - v0);
                }
            }
            let scale = ext.max(1.0).log2().ceil().exp2();
            let mut batch = BatchOut { tex: gk.0, alpha: gk.3 || (decal[gk.0 as usize] && (gk.0 as usize >= tex_before || tex_alpha[gk.0 as usize])), /* s13 line13: + `_al` cut-out decals (the centre line was drawn without alpha test) */ uv_scale: scale, tris: Vec::new() };
            for &ti in g {
                let t = &tris[ti];
                let vs = t.v.map(|v| VertOut {
                    p: v.p,
                    uv: [((v.uv[0] - u0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16, ((v.uv[1] - v0) / scale * 32768.0).round().clamp(0.0, 65535.0) as u16],
                    light: tunnel::shade(v.p, light(v.n), &tex_names[gk.0 as usize]), // s33 vis33
                });
                batch.tris.push(vs);
            }
            cell.batches.push(batch);
        }
        out.cells.push(cell);
    }
    println!("{} cells ({edge} m pieces): {} tris", if fine { "fine" } else { "coarse" }, tris.len());
    }
    println!("cells {} records", out.cells.len());

    // s33 bake33: the new 2 m map (tunnels, underpasses, drawbridge); None = PSP_BAKE33=0
    let new2m = bake33::NEW2M.lock().unwrap().take();
    let bytes = match &new2m {
        Some((lo, up)) => out.write_layers(spawn, -6.02, lo, Some(up)),
        None => out.write_layers(spawn, -6.02, &hm, upper.as_ref()),
    };
    std::fs::write(&args[2], &bytes).expect("write pak");
    println!("wrote {} ({:.2} MiB) in {:.1}s", args[2], bytes.len() as f64 / 1048576.0, t0.elapsed().as_secs_f32());
}

/// Height maps from the full chunks' collision: (highest surface, lowest surface).
pub fn ground_maps(packs: &PackSet, bases: &[String], lo: [f32; 2], hi: [f32; 2]) -> (HeightMap, HeightMap, Option<HeightMap>) {
    // s8b (coord8): walkable layered map instead of the highest surface (pak.rs LayerMap);
    // PSP_HM_HIGHEST=1 = the old highest-surface map
    let old_hm = std::env::var("PSP_HM_HIGHEST").is_ok_and(|v| v == "1");
    let mut hm = HeightMap::new(lo, hi);
    let mut layers = pak::LayerMap::new(lo, hi);
    let mut low = HeightMap::new_lowest(lo, hi);
    let mut coll_tris = 0usize;
    // s10 coll10: every collision triangle for the fine map (ground.pak), only in the pack run
    let fine_on = fine::FINE_OUT.get().is_some();
    let mut fine_tris: Vec<[[f32; 3]; 3]> = Vec::new();
    for base in bases {
        let Ok(data) = packs.read(&lower(&format!("{base}.bbchunk_xbox2"))) else { continue };
        let mut mesh = match sr_collision::extract(&data) {
            Ok((m, _)) => m,
            Err(e) => {
                println!("  coll {base}: {e}");
                continue;
            }
        };
        if let Ok(l) = sr_chunk::layout::walk(&data) {
            if let Ok(x) = sr_collision::extract_extras(&data, &l) {
                sr_collision::append(&mut mesh, &x.solid);
            }
        }
        // s33 bake33: the drawbridge leaves are movers without collision data: their drawn deck is solid
        for t in bake33::mover_floor(&lower(base), &data) {
            if fine_on {
                fine_tris.push(t);
            }
        }
        // s10 coll10: the church front door leaves are walked through (fine.rs OPEN_DOORS)
        let doors = fine::open_door_instances(&lower(base), &data);
        for t in 0..mesh.triangle_count() {
            if mesh.flags.get(t).is_some_and(|f| f & sr_collision::TRI_WATER != 0) {
                continue;
            }
            if bake33::skipped(&lower(base), mesh.instances.get(t).copied().unwrap_or(u32::MAX)) {
                continue; // s33 bake33: vis33's list
            }
            if !doors.is_empty() && fine::is_open_door(&doors, mesh.instances.get(t).copied().unwrap_or(u32::MAX), &mesh.triangle(t)) {
                continue;
            }
            if fine_on {
                fine_tris.push(mesh.triangle(t));
            }
            if old_hm {
                hm.raster(mesh.triangle(t));
            } else {
                layers.raster(mesh.triangle(t));
            }
            low.raster(mesh.triangle(t));
        }
        coll_tris += mesh.triangle_count();
    }
    let mut upper = None;
    if !old_hm {
        let (h, u) = layers.walkable();
        hm = h;
        upper = Some(u);
    }
    println!("heightmap: {} collision tris, {}x{} tiles, {} used", coll_tris, hm.tx, hm.tz, hm.used());
    if let Some(out) = fine::FINE_OUT.get().filter(|_| !fine_tris.is_empty()) {
        if bake33::on() {
            let (lanes, sides) = sidewalk::seeds(packs); // s33 bake33
            *bake33::NEW2M.lock().unwrap() = Some(bake33::build(&fine_tris, &lanes, &sides, &hm, upper.as_ref(), out));
        } else {
            fine::build(&fine_tris, &hm, upper.as_ref(), out);
        }
    }
    (hm, low, upper)
}

/// Lowest ground under a box: the minimum of the ground map at its corners and centre.
pub fn ground_under(low: &HeightMap, min: [f32; 3], max: [f32; 3]) -> Option<f32> {
    let c = [(min[0] + max[0]) * 0.5, (min[2] + max[2]) * 0.5];
    [[min[0], min[2]], [max[0], min[2]], [min[0], max[2]], [max[0], max[2]], c]
        .iter()
        .filter_map(|p| low.get(p[0], p[1]))
        .reduce(f32::min)
}

fn face_up(t: &[V; 3]) -> f32 {
    let (a, b, c) = (t[0].p, t[1].p, t[2].p);
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if l < 1e-9 { 0.0 } else { (n[1] / l).abs() }
}

/// A ground triangle: facing up, on the lowest surface (not a roof). With
/// `curbs`, also the short vertical faces between ground levels (curb sides of a
/// flat ground mesh; without them the water sheet shows through the steps).
fn is_ground_ex(t: &[V; 3], low: &HeightMap, curbs: bool) -> bool {
    let c = [(t[0].p[0] + t[1].p[0] + t[2].p[0]) / 3.0, (t[0].p[1] + t[1].p[1] + t[2].p[1]) / 3.0, (t[0].p[2] + t[1].p[2] + t[2].p[2]) / 3.0];
    let ys = [t[0].p[1], t[1].p[1], t[2].p[1]];
    let span = ys.iter().cloned().fold(f32::MIN, f32::max) - ys.iter().cloned().fold(f32::MAX, f32::min);
    (face_up(t) > 0.6 || (curbs && span <= 0.6)) && low.get(c[0], c[2]).is_some_and(|g| (c[1] - g) > -1.0 && (c[1] - g) < 0.75)
}

fn is_ground(t: &[V; 3], low: &HeightMap) -> bool {
    is_ground_ex(t, low, false)
}

/// 2 m cells covered by triangles (sample centres inside, plus each centroid).
fn coverage(tris: &[Tri]) -> std::collections::HashSet<(i32, i32)> {
    let mut set = std::collections::HashSet::new();
    for t in tris {
        let [a, b, c] = [t.v[0].p, t.v[1].p, t.v[2].p];
        set.insert(((((a[0] + b[0] + c[0]) / 3.0) / pak::SPACING).floor() as i32, (((a[2] + b[2] + c[2]) / 3.0) / pak::SPACING).floor() as i32));
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-6 {
            continue;
        }
        let s = pak::SPACING;
        let (x0, x1) = ((a[0].min(b[0]).min(c[0]) / s).floor() as i32, (a[0].max(b[0]).max(c[0]) / s).floor() as i32);
        let (z0, z1) = ((a[2].min(b[2]).min(c[2]) / s).floor() as i32, (a[2].max(b[2]).max(c[2]) / s).floor() as i32);
        if (x1 - x0) as i64 * (z1 - z0) as i64 > 200_000 {
            continue;
        }
        for sz in z0..=z1 {
            for sx in x0..=x1 {
                let (px, pz) = ((sx as f32 + 0.5) * s, (sz as f32 + 0.5) * s);
                let w1 = ((px - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (pz - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (pz - a[2]) - (px - a[0]) * (b[2] - a[2])) / det;
                if w1 >= 0.0 && w2 >= 0.0 && 1.0 - w1 - w2 >= 0.0 {
                    set.insert((sx, sz));
                }
            }
        }
    }
    set
}

/// Debug (PSP_TOPDOWN=1): top-down 0.25 m/px map of 160 m around the church start.
/// green = full-detail ground, yellow = _al ground kept, orange = _al ground sunk,
/// grey = other _al (buildings), black = nothing (the water sheet shows), red dot = start.
fn topdown(tris: &[([[f32; 3]; 3], [u8; 3])], low: &HeightMap, path: &str) {
    let (cx, cz, half, px) = (734.8558_f32, 103.27705_f32, 80.0_f32, 0.25_f32);
    let n = (2.0 * half / px) as usize;
    let mut img = vec![[0u8; 3]; n * n];
    let mut top = vec![f32::MIN; n * n];
    for (t, col) in tris {
        let [a, b, c] = *t;
        let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
        if det.abs() < 1e-9 { continue; }
        let to = |v: f32, o: f32| ((v - (o - half)) / px).floor() as i64;
        let (x0, x1) = (to(a[0].min(b[0]).min(c[0]), cx).max(0), to(a[0].max(b[0]).max(c[0]), cx).min(n as i64 - 1));
        let (z0, z1) = (to(a[2].min(b[2]).min(c[2]), cz).max(0), to(a[2].max(b[2]).max(c[2]), cz).min(n as i64 - 1));
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                let (x, z) = (cx - half + (ix as f32 + 0.5) * px, cz - half + (iz as f32 + 0.5) * px);
                let w1 = ((x - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (z - a[2])) / det;
                let w2 = ((b[0] - a[0]) * (z - a[2]) - (x - a[0]) * (b[2] - a[2])) / det;
                let w0 = 1.0 - w1 - w2;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { continue; }
                let y = a[1] * w0 + b[1] * w1 + c[1] * w2;
                let k = iz as usize * n + ix as usize;
                if y > top[k] { top[k] = y; img[k] = *col; }
            }
        }
    }
    let _ = low;
    for dz in -2..=2i64 { for dx in -2..=2i64 { let k = ((n / 2) as i64 + dz) as usize * n + ((n / 2) as i64 + dx) as usize; img[k] = [255, 0, 0]; } }
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    let row = (n * 3).next_multiple_of(4);
    for v in [(54 + row * n) as u32, 0, 54, 40, n as u32, n as u32] { b.extend_from_slice(&v.to_le_bytes()); }
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0u8; 24]);
    for iz in (0..n).rev() {
        let mut r = Vec::with_capacity(row);
        for ix in 0..n { let p = img[iz * n + ix]; r.extend_from_slice(&[p[2], p[1], p[0]]); }
        r.resize(row, 0);
        b.extend_from_slice(&r);
    }
    std::fs::write(path, b).unwrap();
    println!("topdown -> {path}");
}

/// s13 line13: share of see-through texels (alpha < 128) in level 0 of a converted texture.
fn clear_frac(t: &texture::PspTexture) -> f32 {
    let lv = &t.levels[0];
    let n = if t.bpp4 { lv.len() * 2 } else { lv.len() };
    let clear = (0..n)
        .filter(|&i| {
            let idx = if t.bpp4 { (lv[i / 2] >> ((i % 2) * 4)) & 15 } else { lv[i] } as usize;
            t.clut.get(idx).is_some_and(|c| c >> 24 < 128)
        })
        .count();
    clear as f32 / n.max(1) as f32
}

/// Full-detail ground lift per layer (fine records only, drawn < ~100 m from the camera).
const FULL_LIFT: f32 = 0.06;
/// `_al` ground lift per layer in the fine / coarse records (s13 line13).
const AL_LIFT_FINE: f32 = 0.06;
const AL_LIFT_COARSE: f32 = 0.16;

/// s12 tex12 + s13 line13: lift full-detail ground overlays FULL_LIFT per layer and alpha-test
/// them (their see-through texels must show the road under them). Returns (lifted, top layer).
fn layer_ground(tris: &mut [Tri], src: &[u32], clear: &[f32]) -> (usize, u32) {
    let layer = ground_layers(tris, src, clear);
    let (mut lifted, mut top) = (0usize, 0u32);
    for (t, &l) in tris.iter_mut().zip(&layer) {
        if l > 0 {
            lifted += 1;
            top = top.max(l);
            for v in t.v.iter_mut() {
                v.p[1] += if road34::on() { road34::LIFT } else { FULL_LIFT } * l as f32;
            }
            t.alpha = !road34::on() || clear.get(t.tex as usize).is_some_and(|c| *c > 0.0); // s34 road34: solid layers stay solid (1 draw per texture)
        }
    }
    (lifted, top)
}

/// s13 line13 (was s12 tex12 layer_ground): layer of every up-facing ground triangle that lies on
/// another source mesh's ground (same height within 8 cm). Triangles are placed in order of
/// texture transparency (opaque asphalt first, then patches, then lines / crosswalks; retail
/// order inside), so a decal always ends up above the road under it. Huge triangles (big `_al`
/// road pieces) are checked too (s12 skipped them, so lines on them were never lifted).
fn ground_layers(tris: &[Tri], src: &[u32], clear: &[f32]) -> Vec<u32> {
    const SAME: f32 = 0.08;
    const G: f32 = 2.0;
    const MAX_LAYER: u32 = 3;
    let up = |t: &Tri| -> bool {
        let (a, b, c) = (t.v[0].p, t.v[1].p, t.v[2].p);
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        len > 1e-9 && (n[1] / len).abs() > 0.7
    };
    let prio = |t: &Tri| -> (u32, bool) { ((clear.get(t.tex as usize).copied().unwrap_or(0.0) * 20.0).round() as u32, t.alpha) };
    let mut order: Vec<usize> = (0..tris.len()).filter(|&i| up(&tris[i])).collect();
    order.sort_by_key(|&i| prio(&tris[i])); // stable: retail order kept inside a class
    let orig: Vec<[[f32; 3]; 3]> = tris.iter().map(|t| t.v.map(|v| v.p)).collect();
    let height_at = |j: usize, x: f32, z: f32| -> Option<f32> {
        let [a, b, c] = orig[j];
        let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
        if d.abs() < 1e-6 {
            return None;
        }
        let l1 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / d;
        let l2 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / d;
        let l3 = 1.0 - l1 - l2;
        let e = -1e-3;
        (l1 >= e && l2 >= e && l3 >= e).then(|| l1 * a[1] + l2 * b[1] + l3 * c[1])
    };
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    const BG: f32 = 64.0; // huge triangles: coarse grid
    let mut big: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let mut layer = vec![0u32; tris.len()];
    for &i in &order {
        let [a, b, c] = orig[i];
        let cen = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0];
        // centroid, points 70 % of the way to each corner and the edge midpoints pulled 20 % in
        let mut samples = vec![cen];
        for v in [a, b, c] {
            samples.push([cen[0] + (v[0] - cen[0]) * 0.7, cen[1] + (v[1] - cen[1]) * 0.7, cen[2] + (v[2] - cen[2]) * 0.7]);
        }
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let m = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0];
            samples.push([cen[0] + (m[0] - cen[0]) * 0.8, cen[1] + (m[1] - cen[1]) * 0.8, cen[2] + (m[2] - cen[2]) * 0.8]);
        }
        let mut l = 0u32;
        for p in &samples {
            let k = ((p[0] / G).floor() as i32, (p[2] / G).floor() as i32);
            let kb = ((p[0] / BG).floor() as i32, (p[2] / BG).floor() as i32);
            for &j in grid.get(&k).map(|v| v.as_slice()).unwrap_or(&[]).iter().chain(big.get(&kb).map(|v| v.as_slice()).unwrap_or(&[]).iter()) {
                if src[j] == src[i] || layer[j] + 1 <= l {
                    continue;
                }
                if let Some(h) = height_at(j, p[0], p[2]) {
                    if (h - p[1]).abs() < SAME {
                        l = layer[j] + 1;
                    }
                }
            }
        }
        layer[i] = l.min(if road34::on() { 5 } else { MAX_LAYER });
        let (x0, x1) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
        let (z0, z1) = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
        let (gx0, gx1, gz0, gz1) = ((x0 / G).floor() as i32, (x1 / G).floor() as i32, (z0 / G).floor() as i32, (z1 / G).floor() as i32);
        if (gx1 - gx0 + 1) as i64 * (gz1 - gz0 + 1) as i64 > 4096 {
            for bx in (x0 / BG).floor() as i32..=(x1 / BG).floor() as i32 {
                for bz in (z0 / BG).floor() as i32..=(z1 / BG).floor() as i32 {
                    big.entry((bx, bz)).or_default().push(i);
                }
            }
            continue;
        }
        for gx in gx0..=gx1 {
            for gz in gz0..=gz1 {
                grid.entry((gx, gz)).or_default().push(i);
            }
        }
    }
    layer
}
