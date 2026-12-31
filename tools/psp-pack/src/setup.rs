// SPDX-License-Identifier: Apache-2.0
//! setup189: everything the PSP needs, from the player's own disc, in one go:
//! `psp-pack <packfiles> setup <new out dir> <videos dir>`. Runs this program once per step (each step keeps its own state), several at a
//! time. Lines for Setup: `PROGRESS <0..100> <text>`, at the end `READY` (exit 0) or `FAILED <step>` (exit 1, that step's output above).
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex};

struct Step { name: &'static str, text: &'static str, args: Vec<String>, after: &'static [&'static str], cost: u32, ram: u32 }

/// Every file of a finished build except the EBOOT (checked at the end: none missing, none empty).
const FILES: &str = include_str!("setup_files.txt");

pub fn run(packs: &str, out: &str, videos: &str) -> bool {
    // the steps run in another folder: full paths
    let full = |p: &str| std::path::absolute(p).expect("path").to_string_lossy().replace('\\', "/");
    let (packs, out, videos) = (&*full(packs), &*full(out), &*full(videos));
    let work = format!("{out}/_work");
    for d in ["cs", "fe", "sfx", "_work/raw", "_work/lit", "_work/strip", "_work/fin"] { std::fs::create_dir_all(format!("{out}/{d}")).expect("create folder"); }
    let mut l: Vec<Step> = Vec::new();
    let mut add = |name, text, args: &[&str], after, cost, ram| l.push(Step { name, text, args: args.iter().map(|a| a.replace("{o}", out).replace("{w}", &work).replace("{v}", videos)).collect(), after, cost, ram });
    // name, shown text, arguments, waits for, share of the time (s), memory (100 MB)
    add("city", "Building the city", &["{w}/raw/stilwater.pak", "128"], &[][..], 180, 19);
    add("props", "Placing street objects", &["{w}/raw/props.pak"], &[], 80, 13);
    add("interiors", "Building the shops", &["interiors", "{w}/raw/interiors.pak"], &[], 180, 11);
    add("church", "Building the church", &["church", "{w}/raw/church.pak"], &[], 16, 10);
    add("creator", "Preparing the character creator", &["{o}/creator.pak", "128"], &[], 33, 10);
    add("radio", "Recording the radio", &["radio", "{o}/sfx", "KRHYME,THE_ROCK", "40"], &[], 27, 8);
    add("nite", "Converting the menu video", &["fe-video", "{o}/fe", "{v}", "SR_nite_01"], &[], 20, 5);
    add("cs1", "Preparing the cutscenes", &["cutscene", "{o}/cs", "tss_intro,tss_main_story_intro"], &[], 13, 8);
    add("cs2", "Preparing the cutscenes", &["cutscene", "{o}/cs", "tss01_scene01,tss01_scene02,tss01_scene03"], &[], 13, 8);
    add("cloth", "Packing clothes", &["cloth", "{o}/cloth.pak"], &[], 8, 6);
    add("feaudio", "Converting music and speech", &["fe-audio", "{o}/fe"], &[], 4, 5);
    add("stills", "Converting music and speech", &["fe-stills", "{o}/fe"], &["feaudio"], 1, 2);
    add("fecue", "Converting music and speech", &["fe-cue", "{o}/fe", "TSS_MAINSTORY_INTRO=tss_main_story_intro"], &[], 2, 5);
    add("logo1", "Converting the logos", &["fe-video", "{o}/fe", "{v}", "logo_thq_hd"], &[], 3, 3);
    add("logo2", "Converting the logos", &["fe-video", "{o}/fe", "{v}", "logo_volition_hd"], &[], 4, 3);
    add("player", "Packing the player", &["{o}/player.pak", "128"], &[], 2, 6);
    add("looks", "Packing the player", &["{o}/looks.pak", "128"], &[], 3, 6);
    add("hud", "Packing the map and HUD", &["{o}/hud.pak"], &[], 1, 4);
    add("comp", "Packing the map and HUD", &["comp", "{o}/comp.pak"], &[], 1, 4);
    add("cars", "Packing cars and people", &["cars", "{o}", "64"], &[], 1, 5);
    add("peds", "Packing cars and people", &["peds", "{o}", "64"], &[], 2, 5);
    add("sidewalk", "Packing cars and people", &["sidewalk", "{o}/sidewalk.bin"], &[], 1, 3);
    add("roads", "Packing cars and people", &["sidewalk", "{o}/roads.pak"], &[], 1, 3);
    for m in ["mission", "tss01a", "tss02", "vk01", "vk02", "lc01", "activity"] { add(m, "Packing the missions", &[m, "{o}", "64"], &[], 1, 5); }
    add("shops", "Packing the missions", &["shops", "{o}/shops.pak"], &[], 1, 3);
    add("caraudio", "Converting sounds", &["car-audio", "{o}/sfx"], &[], 1, 4);
    add("homie", "Converting sounds", &["homie-audio", "{o}/sfx"], &[], 1, 4);
    add("gameaudio", "Converting sounds", &["game-audio", "{o}/sfx"], &[], 1, 4);
    add("rig", "Lighting the cutscenes", &["cs-rig", "{o}/cs"], &["cs1", "cs2"], 1, 2);
    add("relight", "Lighting the city", &["relight", "{w}/raw", "{w}/lit"], &["city", "props", "interiors", "church"], 60, 13);
    add("strip", "Finishing the city", &["strip35", "{w}/lit", "{w}/strip"], &["relight"], 15, 8);
    add("chunk", "Finishing the city", &["chunk36", "{w}/strip", "{w}/fin"], &["strip"], 15, 8);
    add("lod", "Finishing the characters", &["lod36", "{o}", "{o}/lod.pak"], &["creator", "cloth", "player", "looks", "cars", "peds", "mission", "tss01a", "tss02", "vk01", "vk02", "lc01", "activity"], 3, 3);

    struct St { todo: Vec<usize>, run: Vec<usize>, done: Vec<&'static str>, cost: u32, fail: bool }
    let total: u32 = l.iter().map(|s| s.cost).sum();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let ram = free_ram(); // 100 MB
    let st = Mutex::new(St { todo: (0..l.len()).collect(), run: Vec::new(), done: Vec::new(), cost: 0, fail: false });
    let (cv, exe) = (Condvar::new(), std::env::current_exe().unwrap());
    println!("setup: {} steps, {cores} threads, {:.1} GB free memory", l.len(), ram as f32 / 10.0);
    std::thread::scope(|s| {
        for _ in 0..cores.clamp(1, 7) {
            s.spawn(|| loop {
                let mut g = st.lock().unwrap();
                let i = loop {
                    if g.fail || g.todo.is_empty() { return; }
                    let used: u32 = g.run.iter().map(|&k| l[k].ram).sum();
                    let next = g.todo.iter().copied().filter(|&k| l[k].after.iter().all(|a| g.done.contains(a)) && (g.run.is_empty() || used + l[k].ram <= ram)).max_by_key(|&k| l[k].cost);
                    if let Some(k) = next { break k; }
                    g = cv.wait(g).unwrap();
                };
                g.todo.retain(|&k| k != i);
                g.run.push(i);
                println!("PROGRESS {} {}", g.cost * 100 / total, l[i].text);
                drop(g);
                let t = std::time::Instant::now();
                let r = Command::new(&exe).arg(packs).args(&l[i].args).current_dir(&work).stdin(Stdio::null()).output();
                let mut g = st.lock().unwrap();
                g.run.retain(|&k| k != i);
                match r {
                    Ok(o) if o.status.success() => {
                        g.done.push(l[i].name);
                        g.cost += l[i].cost;
                        println!("step {} {:.1}s", l[i].name, t.elapsed().as_secs_f32());
                        println!("PROGRESS {} {}", g.cost * 100 / total, g.run.iter().max_by_key(|&&k| l[k].cost).map_or(l[i].text, |&k| l[k].text));
                    }
                    r => {
                        if !g.fail {
                            if let Ok(o) = &r { for b in [&o.stdout, &o.stderr] { let t = String::from_utf8_lossy(b); let v: Vec<&str> = t.lines().collect(); println!("{}", v[v.len().saturating_sub(12)..].join("\n")); } }
                            println!("FAILED {}", l[i].name);
                        }
                        g.fail = true;
                    }
                }
                cv.notify_all();
            });
        }
    });
    if st.lock().unwrap().fail { return false; }
    for (from, n) in [("fin", "stilwater"), ("fin", "props"), ("fin", "church"), ("fin", "walls"), ("lit", "interiors"), ("raw", "ground")] {
        if let Err(e) = std::fs::rename(format!("{work}/{from}/{n}.pak"), format!("{out}/{n}.pak")) { println!("{n}.pak: {e}\nFAILED finish"); return false; }
    }
    let _ = std::fs::remove_dir_all(&work);
    let bad: Vec<&str> = FILES.split_whitespace().filter(|f| std::fs::metadata(format!("{out}/{f}")).map_or(0, |m| m.len()) == 0).collect();
    if !bad.is_empty() { println!("missing: {}\nFAILED check", bad.join(" ")); return false; }
    println!("PROGRESS 100 Done\nREADY");
    true
}

/// free memory in 100 MB, minus 1 GB for Windows
fn free_ram() -> u32 {
    #[repr(C)]
    struct Mem { len: u32, load: u32, v: [u64; 7] }
    #[link(name = "kernel32")]
    unsafe extern "system" { fn GlobalMemoryStatusEx(m: *mut Mem) -> i32; }
    let mut m = Mem { len: 64, load: 0, v: [0; 7] };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 { return 30; }
    ((m.v[1] / 100_000_000) as u32).saturating_sub(10)
}
