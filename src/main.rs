#![cfg_attr(target_os = "psp", no_std)]
#![cfg_attr(target_os = "psp", no_main)]
#![cfg_attr(target_os = "psp", feature(asm_experimental_arch))] // s16 crash16: cfc1/ctc1 (FPU traps off, watchdog.rs)

#[cfg(target_os = "psp")]
extern crate alloc;

#[cfg(target_os = "psp")]
include!(concat!(env!("OUT_DIR"), "/movement.rs"));

#[cfg(target_os = "psp")]
mod console;
#[cfg(target_os = "psp")]
mod float;
#[cfg(target_os = "psp")]
mod game;
#[cfg(target_os = "psp")]
mod gfx35; // s35 look35: CPU / GE overlap
#[cfg(target_os = "psp")]
mod skin35; // s35 look35: strips + fewer weights for skinned bodies
#[cfg(target_os = "psp")]
mod log35; // s35 look35: log lines off the main thread
mod qa33; // s33 walk33
#[cfg(target_os = "psp")]
mod qa35; // s35 map35
mod qa36; // s36 play36
#[cfg(target_os = "psp")]
mod graphics;
#[cfg(target_os = "psp")]
mod hud;
#[cfg(target_os = "psp")]
mod menu;
#[cfg(target_os = "psp")]
mod ui;
#[cfg(target_os = "psp")]
mod player;
#[cfg(target_os = "psp")]
mod creator;
#[cfg(target_os = "psp")]
mod creator_retail;
#[cfg(target_os = "psp")]
mod fxcard;
#[cfg(target_os = "psp")]
mod melee;
#[cfg(target_os = "psp")]
mod world;
// front end (boot flow, main menu, tss_intro cutscene), sound output, SWP1 video
#[cfg(target_os = "psp")]
mod audio;
#[cfg(target_os = "psp")]
mod frontend;
#[cfg(target_os = "psp")]
mod video;
// s8 (cine8): pre-rendered in-game cutscenes (tss01_scene01..03)
#[cfg(target_os = "psp")]
mod cutscene;
// s8 (miss8): the first mission, tss01 "Canonized"
#[cfg(target_os = "psp")]
mod mission;
// s7: in-game sounds (guns, footsteps, impacts, city ambience)
#[cfg(target_os = "psp")]
mod sound;
// s7: pedestrians (ped_<n>.pak)
#[cfg(target_os = "psp")]
mod peds;
// s7: cars (car_<n>.pak)
#[cfg(target_os = "psp")]
mod cars;
#[cfg(target_os = "psp")] // s35 drive35: the player's car model
mod drive35;
// s31 bld31: full-detail walls near the camera (walls.pak)
#[cfg(target_os = "psp")]
mod walls;
#[cfg(target_os = "psp")]
mod box34; // s34 wall34: batch boxes
#[cfg(target_os = "psp")]
mod ge36; // s36 perf36: display list words without repeated state
#[cfg(target_os = "psp")]
mod lod36; // s36 perf36: lighter index lists for bodies (lod.pak)
// s32 mem32: cutscene-only buffers from the top of RAM (keeps the game's free RAM in one piece)
#[cfg(target_os = "psp")]
mod highmem;
// s10 church10: the church in full detail near the player (church.pak)
#[cfg(target_os = "psp")]
mod church;
// s12 int12: walk-in store interiors (interiors.pak)
#[cfg(target_os = "psp")]
mod interior;
// s12 shop12: working retail stores (shops.pak)
#[cfg(target_os = "psp")]
mod shop;
#[cfg(target_os = "psp")]
mod radio; // s14 radio14: car radio + car sounds
#[cfg(target_os = "psp")]
mod watchdog; // s15 freeze15: freeze watchdog (logs where the game stopped)
#[cfg(target_os = "psp")]
mod perf16; // s16 act16: per-frame CPU / kernel allocation meter (log)
#[allow(dead_code)]
mod cloth; // s17 cloth17: player clothing + clothing stores (cloth.pak)
mod comp; // s17 comp17: retail MISSION COMPLETED / UNLOCKED screens
#[cfg(target_os = "psp")]
mod tss01a; // s17 miss17: tss01a "Back to Basics" (after tss01)
mod activity; // s18 act18: Hitman + Chop Shop LVL 1 (activity.pak)
mod tss02; // s18 miss18: tss02 "Reclamation" (after tss01a)
mod vk01; // s21 story21: vk01 "Aisha's Favor" (after tss02; the first Vice Kings mission)
mod vk02; // s21 story21: vk02 (after vk01; Aisha's car, the bomb, the stalker)
mod homie35; // s35 homie35: recruit button + follower faces
mod lc01; // s28 lc28: lc01 'Crack Down' (after tss02; the Carnales' drug labs)
#[cfg(target_os = "psp")]
mod save; // s18 save18: save / load game progress (ms0:/PSP/stilwater-save.txt)

#[cfg(target_os = "psp")]
psp::module!("StilwaterPSP", 1, 0);

#[cfg(target_os = "psp")]
fn psp_main() {
    watchdog::fpu_safe_main(); // s16 crash16: FPU traps off before anything else (watchdog.rs)
    console::run();
}

#[cfg(not(target_os = "psp"))]
fn main() {
    println!("Build with cargo psp to run on a PSP. The city data comes from tools/psp-pack.");
}
