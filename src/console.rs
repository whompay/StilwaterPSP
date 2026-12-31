// SPDX-License-Identifier: Apache-2.0
use alloc::format;
use glam::{Mat4, Vec2, Vec3};
use psp::sys::*;
#[allow(unused_imports)]
use crate::float::FloatExt as _;

use alloc::vec::Vec;

use crate::game::{Game, Input};
use crate::hud::HudUi;
use crate::menu::{Action, Pause};
use crate::ui::{UiDraw, UiPak};
use crate::graphics::{FAR, Renderer};
use crate::player::Player;
use crate::world::World;

/// QA builds (STILWATER_QA_BITMAP set at build time) walk a fixed route and save frames.
const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// s10 (coll10): QA build with STILWATER_QA_COLL too: frames 100-1500 walk the collision checks
/// (graveyard gates, between the gravestone rows, into the church) instead of the normal route.
const QA_COLL: bool = QA && option_env!("STILWATER_QA_COLL").is_some();
/// s11 miss11: QA build with STILWATER_QA_LEASH too: the first 3 tss01 tries run away (leash fail,
/// retry RAM check), the 4th fights to the win.
/// s12 shop12: QA build with STILWATER_QA_SHOP too: frames 100-520 buy at three stores (shop.rs qa_*)
const QA_SHOP: bool = QA && option_env!("STILWATER_QA_SHOP").is_some();
/// s12 int12: QA build with STILWATER_QA_INT too: frames 100-420 walk into the first store of
/// interiors.pak (shots stilwater-qa-int*.bmp)
const QA_INT: bool = QA && option_env!("STILWATER_QA_INT").is_some();
/// s17 cloth17: QA build with STILWATER_QA_CLOTH too: frames 100-cloth::QA_END clothing store route (cloth.rs qa_*)
const QA_CLOTH: bool = QA && option_env!("STILWATER_QA_CLOTH").is_some();
const QA_LEASH: bool = QA && option_env!("STILWATER_QA_LEASH").is_some();
/// s12 traf12: QA build with STILWATER_QA_TRAFFIC too: frames 100-1000 watch the street traffic
/// (overhead + chase shots stilwater-qa-tr*.bmp, hijack a traffic car, a car stopping for the player).
const QA_TRAFFIC: bool = QA && option_env!("STILWATER_QA_TRAFFIC").is_some();
/// s13 line13: QA build with STILWATER_QA_LINE too: frames 100-420 stand still while a camera
/// glides down the street NW of the spawn (yellow centre line); 3 runs of 16 CONSECUTIVE frames
/// (low chase cam, high car cam, far view) -> stilwater-qa-line00..47.bmp (road-line flicker check).
const QA_LINE: bool = QA && option_env!("STILWATER_QA_LINE").is_some();
/// s14 radio14: QA build with STILWATER_QA_RADIO too: frames 100-1000 drive a parked car with the radio
/// (switch stations, horn, out / back in), 'radio QA' log lines + stilwater-qa-radio*.bmp shots
const QA_RADIO: bool = QA && option_env!("STILWATER_QA_RADIO").is_some();
/// s14 hit14: QA build with STILWATER_QA_HIT too: frames 100..QA_HIT_END drive a car into peds /
/// a car / a wall at set speeds (cars.rs qa_hit), shots stilwater-qa-hit<test><nn>.bmp
const QA_HIT: bool = QA && option_env!("STILWATER_QA_HIT").is_some();
const QA_HIT_END: u32 = 1080;
/// s16 crash16: QA build with STILWATER_QA_DRIVE too: frames 100..QA_DRIVE_END get into the nearest
/// car and drive the streets (cars.rs qa_drive: aims at peds ahead, wanders, backs off walls),
/// 'drive QA' log lines, shots stilwater-qa-drive<k>.bmp; the default route waits (qa_main).
const QA_DRIVE: bool = QA && option_env!("STILWATER_QA_DRIVE").is_some();
const QA_DRIVE_END: u32 = if option_env!("STILWATER_QA_CAR33").is_some() || option_env!("STILWATER_QA_DRIVE35").is_some() { 90_000 } else { 7300 }; // s33 car33
/// s24 ramp24 (P2): with QA_DRIVE + STILWATER_QA_RAMP: from frame QA_RAMP_START the driven car is put at each
/// QA_RAMP_SPOTS (x, z, yaw) for QA_RAMP_EACH frames: 60 still, then full gas straight; 'ramp24' log every 10
/// frames (car y, street height, height_near), shots stilwater-qa-ramp<k><a|b>.bmp. Spots from the python sim
/// (_engine_scratch/psp/s24/ramp24/sim straight.py, 14 m/s straight): 0-2 old code floats 35-49 frames up to 12-16 m
/// over the ground after an edge, 3 = a real slope.
const QA_CAR33: bool = QA_DRIVE && option_env!("STILWATER_QA_CAR33").is_some(); // s33 car33: cars.rs qa_route33
/// s35 drive35: STILWATER_QA_DRIVE35 (with QA_DRIVE; from frame 400): scripted runs on an open lot: gas + brake, corner, handbrake
/// turn, slalom (cars.rs qa_demo35), log 'demo35', shots stilwater-qa-car33_NN.bmp. Value 'slow' = +40 ms a frame and a 350 ms hitch.
const QA_DEMO35: bool = QA_DRIVE && option_env!("STILWATER_QA_DRIVE35").is_some();
/// s35 drive35: STILWATER_QA_CAM35 (with QA_DRIVE): cars.rs qa_cam35, shots car33_00..11 (even = rule on, odd = off)
const QA_CAM35: bool = QA_DRIVE && option_env!("STILWATER_QA_CAM35").is_some();
static QA33_SHOT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const QA_RAMP: bool = QA_DRIVE && option_env!("STILWATER_QA_RAMP").is_some();
/// s30 slow30 (USER HW 2026-12-17: ~0.1 fps 'out of nowhere' after a fast drive west; log ends at (-514, -477)):
/// with QA_DRIVE + STILWATER_QA_WEST the driven car is moved along the USER's logged route (QA_WEST_PTS, x z) at
/// QA_WEST_SPEED from frame QA_WEST_START, then on 1.2 km further west; 'west30' log line every 15 frames.
const QA_WEST: bool = QA_DRIVE && option_env!("STILWATER_QA_WEST").is_some();
const QA_WEST_START: u32 = 400;
/// s30 slow30: STILWATER_QA_SLOW30 = frames QA_SLOW30_FROM.. +40 take 0.7 s each (checks the slow-frame log lines)
const QA_SLOW30: bool = QA && option_env!("STILWATER_QA_SLOW30").is_some();
const QA_SLOW30_FROM: u32 = 900;
/// s30 slow30: STILWATER_SLOW30_OLD build = no driven-car NaN guard (traffic.rs: old full lane scan)
const SLOW30_OLD: bool = option_env!("STILWATER_SLOW30_OLD").is_some();
/// s30 slow30: slow-frame log lines per boot (each one Memory Stick write)
const SLOW30_MAX: u32 = 400;
const QA_WEST_SPEED: f32 = 39.0;
const QA_WEST_PTS: [(f32, f32); 8] = [(179.8, -23.1), (64.4, -57.5), (-42.9, -203.5), (-167.0, -339.2), (-324.8, -422.7), (-514.3, -476.9), (-1000.0, -616.0), (-1700.0, -816.0)];
static QA_WEST_S: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// s30 slow30: STILWATER_QA_WEST_PHYS too = the car is DRIVEN (real physics, full gas, steered at the next route point;
/// stuck 90 frames -> put 25 m further along the route) instead of moved.
const QA_WEST_PHYS: bool = QA_WEST && option_env!("STILWATER_QA_WEST_PHYS").is_some();
static QA_WEST_K: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);
static QA_WEST_STUCK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const QA_RAMP_START: u32 = 900;
const QA_RAMP_EACH: u32 = 300;
const QA_RAMP_SPOTS: [(f32, f32, f32); 4] = [(-81.0, -341.0, 3.14), (1079.0, -1215.0, 5.5), (1023.0, -1215.0, 0.79), (-140.0, -330.0, 2.36)];
/// s24 oom24 (P1 OOM 1 MiB in a car): STILWATER_QA_GOV4 = the driving governor steps 1 -> 4 every 60 frames from
/// frame 160 like on the real PSP, then stays at level 4; STILWATER_QA_LOWRAM = kernel ballast blocks so the largest
/// free block is ~450 KiB (real PSP in a car: 427-481 KiB). With QA_DRIVE.
const QA_GOV4: bool = QA && option_env!("STILWATER_QA_GOV4").is_some();
const QA_LOWRAM: bool = QA && option_env!("STILWATER_QA_LOWRAM").is_some();
/// s24 oom24: STILWATER_QA_SLOW = +65 ms per frame from frame 120 (real PSP driving ~80 ms/frame: big dt, the real
/// governor climbs to level 4 by itself).
const QA_SLOW: bool = QA && option_env!("STILWATER_QA_SLOW").is_some();
/// s24 oom24: STILWATER_QA_TOUR (with QA_DRIVE) = from frame 300 every 150 frames leave the car, teleport to the next
/// of 24 road points spread over the city (roads.pak, >= 300 m apart) and take the nearest car there (streams new areas).
const QA_TOUR: bool = QA && option_env!("STILWATER_QA_TOUR").is_some();
static QA_TOUR_AT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const QA_TOUR_PTS: [(f32, f32, f32); 24] = [(541.0, -3.0, 117.0), (441.0, -3.0, -15.0), (639.0, -3.0, -199.0), (949.0, -3.0, -166.0), (796.0, -3.0, 264.0), (765.0, -3.0, 348.0), (909.0, -3.0, 399.0), (1019.0, -3.0, 291.0), (916.0, 2.2, 834.0), (881.0, 2.3, 865.0), (985.0, 2.1, 904.0), (830.0, 3.6, 1092.0), (647.0, 5.4, 1216.0), (578.0, 5.0, 1239.0), (599.0, 4.1, 1079.0), (522.0, 20.6, 871.0), (287.0, -3.0, 604.0), (438.0, -3.0, 338.0), (114.0, -3.0, 91.0), (12.0, -3.0, -129.0), (40.0, -3.0, -311.0), (-160.0, -3.0, -340.0), (-298.0, -3.0, -118.0), (-452.0, -3.0, 7.0)];
static QA_BALLAST_KB: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// s16 gfx16: QA build with STILWATER_QA_GFX too: frames 100..QA_GFX_END stand at fixed spots
/// (spawn, church fight, street, car camera on the road) and shoot 4 headings each (+ back-face
/// culling A/B at the first heading): stilwater-qa-gfx<spot><heading><cull>.bmp + 'gfx QA' log lines.
const QA_GFX: bool = QA && option_env!("STILWATER_QA_GFX").is_some();
/// s17 miss17: after the default route wins tss01, play tss01a to the end (tss01a::Qa, shots stilwater-qa-t1a_NN.bmp)
const QA_TSS01A: bool = QA && option_env!("STILWATER_QA_TSS01A").is_some();
/// s18 act18: QA build with STILWATER_QA_ACT too: from frame activity::QA_START Hitman LVL 1 then Chop Shop LVL 1
/// (activity::Qa, teleports + restream, shots stilwater-qa-act_NN.bmp); the default route waits
const QA_ACT: bool = QA && option_env!("STILWATER_QA_ACT").is_some();
/// s18 miss18: tss01 (default route) -> tss01a (tss01a::Qa, won at once) -> tss02 to the end (tss02::Qa, shots stilwater-qa-t2_NN.bmp)
const QA_TSS02: bool = QA && option_env!("STILWATER_QA_TSS02").is_some();
/// s21 story21: LOAD GAME (save with tss02 done) -> vk01 to the end (vk01::Qa, shots stilwater-qa-vk_NN.bmp)
const QA_VK01: bool = crate::vk01::QA_VK01;
/// s21 story21: LOAD GAME (save with vk01 done) -> vk02 (vk02::Qa, shots stilwater-qa-v2_NN.bmp)
const QA_VK02: bool = crate::vk02::QA_VK02;
/// s28 lc28: LOAD GAME (save with tss02 done) -> lc01 to the end (lc01::Qa, shots stilwater-qa-lc_NN.bmp)
const QA_LC01: bool = crate::lc01::QA_LC01;
/// s27 map27: QA build with STILWATER_QA_MAP27 too: 60 frames after every change of the story map state
/// (hud::refresh_story_blips) a radar shot stilwater-qa-map27_NNr.bmp, the next frame the pause map (map tab, zoom 1)
/// stilwater-qa-map27_NNm.bmp + a 'map27 QA' log line (blips per kind); works with any route (QA_TSS02, QA_VK01 LOAD).
const QA_MAP27: bool = QA && option_env!("STILWATER_QA_MAP27").is_some();
static QA_MAP27_AT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static QA_MAP27_N: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static QA_MAP27_OPEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
const QA_MAP27_SHOTS: [(&core::ffi::CStr, &core::ffi::CStr); 12] = [
    (c"ms0:/PSP/stilwater-qa-map27_00r.bmp", c"ms0:/PSP/stilwater-qa-map27_00m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_01r.bmp", c"ms0:/PSP/stilwater-qa-map27_01m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_02r.bmp", c"ms0:/PSP/stilwater-qa-map27_02m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_03r.bmp", c"ms0:/PSP/stilwater-qa-map27_03m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_04r.bmp", c"ms0:/PSP/stilwater-qa-map27_04m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_05r.bmp", c"ms0:/PSP/stilwater-qa-map27_05m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_06r.bmp", c"ms0:/PSP/stilwater-qa-map27_06m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_07r.bmp", c"ms0:/PSP/stilwater-qa-map27_07m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_08r.bmp", c"ms0:/PSP/stilwater-qa-map27_08m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_09r.bmp", c"ms0:/PSP/stilwater-qa-map27_09m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_10r.bmp", c"ms0:/PSP/stilwater-qa-map27_10m.bmp"),
    (c"ms0:/PSP/stilwater-qa-map27_11r.bmp", c"ms0:/PSP/stilwater-qa-map27_11m.bmp"),
];
const QA_GFX_EACH: u32 = 240;
const QA_GFX_SPOTS: [([f32; 3], f32, bool); 4] = [
    ([685.67, -4.0, 53.27], 0.0, false),     // spawn (saintsrow_prologue_start)
    ([734.86, -3.87, 103.28], 0.0, false),   // church yard: the mission fight spot
    ([700.18, -3.92, 90.39], 0.0, false),    // street by the church (real-PSP heartbeat 'in car' spot)
    ([689.0, -4.0, 123.0], 0.0, true),       // car camera on the road (line13 centre-line road)
];
const QA_GFX_END: u32 = 100 + QA_GFX_EACH * QA_GFX_SPOTS.len() as u32;
/// s20 wall20: QA build with STILWATER_QA_WALL too: frames 100..QA_WALL_END stand next to building walls (street
/// samples next to a 10+ m height-map step) with the GAME camera (pull-in included): 8 yaws x [default, CULL 0,
/// near 0.3 m] then 4 car-camera yaws x the same: stilwater-qa-wall<spot><yaw><variant><car>.bmp + 'wall QA' log lines.
const QA_WALL: bool = QA && option_env!("STILWATER_QA_WALL").is_some();
/// s20 wall20: STILWATER_QA_WALL_SOFT too = short route for PPSSPP's software renderer (old camera only, 8 yaws).
const QA_WALL_SOFT: bool = QA_WALL && option_env!("STILWATER_QA_WALL_SOFT").is_some();
const QA_WALL_EACH: u32 = if QA_WALL_SOFT { 190 } else { 390 };
const QA_WALL_SPOTS: [[f32; 3]; 8] = [
    [694.5, -3.875, 90.5],
    [706.5, -3.875, 112.5],
    [726.5, -3.875, 76.5],
    [680.5, -3.875, 114.5],
    [668.5, -3.875, 90.5],
    [706.5, -4.0, 58.5],
    [744.5, -3.875, 94.5],
    [676.5, -3.875, 50.5],
];
const QA_WALL_END: u32 = 100 + QA_WALL_EACH * QA_WALL_SPOTS.len() as u32;
/// s20 fence20: QA build with STILWATER_QA_FENCE too: frames 100..QA_FENCE_END walk INTO fences / low walls /
/// posts / rocks (teleport to `from`, stand 60 frames, run to `to` 270 frames): shot with the game camera
/// (stilwater-qa-fence<k>g.bmp, t 345) and a side camera (..<k>c.bmp, t 362) + 'fence QA' log lines.
const QA_FENCE: bool = QA && option_env!("STILWATER_QA_FENCE").is_some();
const QA_FENCE_EACH: u32 = 400;
/// s20 fence20: player position at t 300 of the walk (f32 bits x, z): BLOCKED = moved < 0.3 m by t 330
static QA_FENCE_P: [core::sync::atomic::AtomicU32; 2] = [core::sync::atomic::AtomicU32::new(0), core::sync::atomic::AtomicU32::new(0)];
const QA_FENCE_SEGS: [([f32; 2], [f32; 2]); 8] = [
    ([725.0, 127.0], [725.0, 110.0]), // graveyard wall (ChurchWall05) from the north
    ([700.0, 113.0], [720.0, 113.0]), // wood fence fenceWdA west of the graveyard
    ([765.0, 112.0], [745.0, 112.0]), // graveyard east side
    ([730.0, 119.0], [730.0, 108.0]), // headstones
    ([749.0, 176.0], [749.0, 162.0]), // EL track support foot
    ([690.0, 52.0], [700.0, 26.0]),   // SR_blk01_railpostA posts (were invisible)
    ([598.0, 126.0], [620.0, 126.0]), // stoneB rocks (ter_ texture, were invisible)
    ([757.0, 127.0], [757.0, 110.0]), // ChurchWall06
];
const QA_FENCE_END: u32 = 100 + QA_FENCE_EACH * QA_FENCE_SEGS.len() as u32;
/// s20 wall20: (player, camera yaw, variant 0 old camera / 1 new camera / 2 old camera + near 0.3 m / 3 new camera + CULL 0,
/// car camera, shot name) for this frame.
fn qa_wall(frame: u32) -> Option<(Vec3, f32, u8, bool, Option<alloc::string::String>)> {
    if !(100..QA_WALL_END).contains(&frame) {
        return None;
    }
    let (k, t) = ((frame - 100) / QA_WALL_EACH, (frame - 100) % QA_WALL_EACH);
    let p = Vec3::from_array(QA_WALL_SPOTS[k as usize]);
    // 150 frames to stream, then 48 steps of 5 frames (shot at +3): 8 yaws x 4 variants, 4 car yaws x 4 variants
    let (h, v, car, shot) = if QA_WALL_SOFT {
        if t < 150 { (0, 0, false, false) } else { ((t - 150) / 5, 0, false, (t - 150) % 5 == 3) }
    } else if t < 150 || t >= 150 + 48 * 5 {
        (0, 0, false, false)
    } else {
        let (s, f) = ((t - 150) / 5, (t - 150) % 5);
        if s < 32 { (s / 4, (s % 4) as u8, false, f == 3) } else { ((s - 32) / 4 * 2, ((s - 32) % 4) as u8, true, f == 3) }
    };
    let yaw = h as f32 * core::f32::consts::FRAC_PI_4;
    let name = shot.then(|| alloc::format!("ms0:/PSP/stilwater-qa-wall{k}{h}{v}{}.bmp\0", car as u8));
    Some((p, yaw, v, car, name))
}
/// s16 gfx16: (player, eye, target, cull mode, shot name) for this QA_GFX frame (shot = None between shots).
fn qa_gfx(frame: u32) -> Option<(Vec3, Vec3, Vec3, u8, Option<alloc::string::String>)> {
    if !(100..QA_GFX_END).contains(&frame) {
        crate::world::LOD_QA_OFF.store(false, core::sync::atomic::Ordering::Relaxed); // s21 gfx21
        return None;
    }
    let (k, t) = ((frame - 100) / QA_GFX_EACH, (frame - 100) % QA_GFX_EACH);
    let (p, _, car) = QA_GFX_SPOTS[k as usize];
    let p = Vec3::from_array(p);
    // 150 frames to stream, then heading h at 150 + 15 h (shot at +12), culling A/B (the other mode) at 226
    let (h, cull, shot) = match t {
        150..=209 => ((t - 150) / 15, crate::graphics::CULL_DEFAULT, (t - 150) % 15 == 12),
        210..=229 => (0, if crate::graphics::GFX_OLD { 2 } else { 0 }, t == 226),
        230..=239 => (0, crate::graphics::CULL_DEFAULT, t == 236), // s21 gfx21: collider LOD off (A/B)
        _ => (0, crate::graphics::CULL_DEFAULT, false),
    };
    crate::world::LOD_QA_OFF.store((230..=239).contains(&t), core::sync::atomic::Ordering::Relaxed); // s21 gfx21
    let a = h as f32 * core::f32::consts::FRAC_PI_2;
    let fwd = Vec3::new(a.sin(), 0.0, a.cos());
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    let anchor = p + Vec3::Y * 1.45;
    let eye = if car { anchor - fwd * 7.0 + Vec3::Y * 2.4 } else { anchor - fwd * 4.6 + Vec3::Y * 1.4 + right * 0.55 };
    let name = shot.then(|| if t >= 230 { alloc::format!("ms0:/PSP/stilwater-qa-gfx{k}{h}x.bmp\0") } else { alloc::format!("ms0:/PSP/stilwater-qa-gfx{k}{h}{cull}.bmp\0") }); // s21 gfx21: x = LOD off
    Some((p, eye, anchor + fwd * 2.2 + right * 0.35, cull, name))
}
/// s22 liq22: QA build with STILWATER_QA_LIQ too: frames 100..QA_LIQ_END look at Saint's Row Liquor (705,31; USER PC
/// shots of its low planter / retaining walls SR_blk01_wallA/C, railA) from QA_LIQ_VIEWS (near, 40, 80, 120 m):
/// stilwater-qa-liq<nn>.bmp + 'liq22' log lines. The player stands under the eye (streaming follows him).
const QA_LIQ: bool = QA && (option_env!("STILWATER_QA_LIQ").is_some() || QA_P0); // s24 ramp24: + QA_P0
/// s24 ramp24 (P0 invisible colliders): STILWATER_QA_P0 = the QA_LIQ mechanism with QA_P0_VIEWS (trees, fences
/// dropped by the cap, chain-link, freeway side walls): stilwater-qa-p0<nn>.bmp + 'liq22' log lines.
const QA_P0: bool = QA && (option_env!("STILWATER_QA_P0").is_some() || QA_VIS33 || QA_L34 || QA_W34 || QA_R34 || QA_LOOK36);
/// s34 wall34: STILWATER_QA_W34=1 = the QA_P0 mechanism on streets with facades 15..60 m away in 9 places + 3 in the tunnel;
/// =move = a 24 m walk up to a facade near the church in 12 shots.
const QA_W34: bool = QA && option_env!("STILWATER_QA_W34").is_some();
fn qa_w34(k: usize) -> ([f32; 3], [f32; 3]) {
    if matches!(option_env!("STILWATER_QA_W34"), Some(v) if v.len() > 1) {
        // the brownstone corner north-east of the spawn (s34 base gfx000): 42 -> 9 m
        let t = k as f32 / 11.0;
        let (a, b) = ([700.0f32, -1.2, 40.0], [716.0f32, -1.2, 12.0]);
        let e = [a[0] + (b[0] - a[0]) * t, -1.2, a[2] + (b[2] - a[2]) * t];
        return (e, [728.0, 3.5, -8.0]);
    }
    const V: [([f32; 3], [f32; 3]); 12] = [
        ([369.6, 0.9, 905.9], [383.7, 4.9, 892.1]),
        ([77.0, -9.0, -268.0], [100.0, -11.0, -236.0]) /* tunnel */,
        ([941.1, 1.8, -310.6], [928.9, 5.8, -294.7]),
        ([117.0, -11.0, -215.0], [145.0, -11.5, -186.0]) /* tunnel */,
        ([323.8, 9.8, -1198.9], [310.6, 13.8, -1214.0]),
        ([120.8, 24.9, -738.5], [113.6, 28.9, -757.1]),
        ([-103.4, 22.7, -1415.7], [-119.5, 26.7, -1427.3]),
        ([398.8, -3.4, 180.9], [386.9, 0.6, 164.9]),
        ([203.0, -9.8, -98.0], [180.0, -11.6, -136.0]) /* tunnel */,
        ([760.4, -0.1, 388.0], [771.5, 3.9, 371.7]),
        ([144.2, -1.4, 534.0], [149.7, 2.6, 553.2]),
        ([700.2, -1.0, 90.4], [724.0, 4.0, 40.0]),
    ];
    V[k]
}
/// s34 road34: STILWATER_QA_R34 = the QA_P0 mechanism on road paint (church street x3, 3 other districts), the drawbridge, water edges and
/// a road below the water level that is dry in retail.
const QA_R34: bool = QA && option_env!("STILWATER_QA_R34").is_some();
const QA_R34_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([700.2, -1.0, 86.0], [697.0, -3.5, 97.0]),
    ([684.0, -1.2, 120.0], [695.0, -3.7, 108.0]),
    ([708.0, -1.0, 70.0], [701.0, -3.7, 82.0]),
    ([64.0, -1.2, 40.0], [66.0, -3.7, 70.0]),
    ([-611.0, -1.2, 300.0], [-613.0, -3.7, 330.0]),
    ([836.0, -1.2, 180.0], [826.0, -3.7, 205.0]),
    ([85.0, 25.0, -650.0], [85.0, 22.5, -680.0]),
    ([-500.0, -1.0, 560.0], [-441.0, -7.0, 590.0]),
    ([-335.0, -1.5, 665.0], [-314.0, -6.8, 638.0]),
    ([-215.0, -4.5, 205.0], [-215.0, -9.5, 165.0]),
    ([95.0, 26.0, -700.0], [180.0, -6.0, -640.0]),
    ([701.0, -1.0, 83.0], [697.8, -3.5, 94.0]),
];
/// s36 look36: STILWATER_QA_LOOK36 = the QA_P0 mechanism on glaring buildings / roofs, a pond, the beach dip.
const QA_LOOK36: bool = QA && option_env!("STILWATER_QA_LOOK36").is_some();
const QA_LOOK36_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([1024.9, -1.0, -135.4], [1024.9, -1.5, -145.4]),
    ([1000.0, 25.0, -135.0], [1035.0, 0.0, -175.0]),
    ([713.0, 45.0, 15.0], [740.0, -4.0, -20.0]),
    ([713.0, 45.0, 15.0], [680.0, -4.0, 40.0]),
    ([544.2, -1.5, 372.0], [534.0, -2.0, 372.0]),
    ([544.2, 40.0, 372.0], [580.0, -2.0, 372.0]),
    ([-100.0, 55.0, -200.0], [-60.0, -4.0, -240.0]),
    ([-500.0, -1.0, 560.0], [-441.0, -7.0, 590.0]),
    ([-335.0, -1.5, 665.0], [-314.0, -6.8, 638.0]),
    ([-480.0, 30.0, 585.0], [-440.0, -4.0, 540.0]),
    ([700.0, -1.2, 90.0], [724.0, 4.0, 40.0]),
    ([-100.0, -1.4, -205.0], [-70.0, 0.0, -240.0]),
];
/// s34 light34: STILWATER_QA_L34 = the QA_P0 mechanism on streets in 9 districts + the tunnel, under the EL track, a store.
const QA_L34: bool = QA && option_env!("STILWATER_QA_L34").is_some();
const QA_L34_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([148.1, -1.4, 995.1], [148.1, -2.4, 975.1]),
    ([-503.0, 8.9, -1383.4], [-483.5, 7.8, -1378.6]),
    ([-804.7, -1.4, 253.2], [-813.2, -2.4, 235.1]),
    ([594.8, 26.4, -1242.9], [594.0, 25.2, -1223.0]),
    ([-312.8, -1.4, -360.2], [-306.5, -2.4, -379.1]),
    ([-97.6, -1.4, 619.4], [-97.6, -2.4, 599.4]),
    ([866.7, -1.4, 391.0], [885.6, -2.4, 397.5]),
    ([561.4, -1.4, 77.1], [552.3, -2.4, 94.9]),
    ([-1.5, 24.9, -447.6], [6.5, 23.9, -465.9]),
    ([117.0, -11.0, -215.0], [145.0, -11.5, -186.0]),
    ([749.0, -1.5, 186.0], [749.0, -0.5, 160.0]),
    ([700.0, 4.0, 70.0], [735.0, -2.0, 100.0]),
];
/// s33 vis33: STILWATER_QA_VIS33 = the QA_P0 mechanism at the highway tunnel (0-6) + 5 blockers that were invisible.
const QA_VIS33: bool = QA && option_env!("STILWATER_QA_VIS33").is_some();
const QA_VIS33_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([65.0, -4.6, -283.0], [92.0, -10.0, -247.0]),
    ([77.0, -9.0, -268.0], [100.0, -11.0, -236.0]),
    ([117.0, -11.0, -215.0], [145.0, -11.5, -186.0]),
    ([156.0, -11.0, -162.0], [180.0, -11.5, -130.0]),
    ([218.0, -5.2, -73.0], [200.0, -10.0, -102.0]),
    ([203.0, -9.8, -98.0], [180.0, -11.6, -136.0]),
    ([99.0, -4.6, -153.0], [120.0, -10.0, -172.0]),
    ([-431.6, -2.3, -397.6], [-419.9, -1.6, -394.4]),
    ([-362.0, -2.2, -357.8], [-361.4, -1.6, -373.9]),
    ([464.8, -2.1, -19.1], [450.6, -2.5, -39.9]),
    ([-309.9, -2.2, -314.2], [-297.5, -2.5, -313.9]),
    ([688.6, 5.9, 1009.8], [684.7, 6.3, 1001.6]),
];
const QA_P0_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([722.0, -1.5, 86.0], [734.0, 0.0, 98.0]),
    ([700.0, 4.0, 70.0], [735.0, -2.0, 100.0]),
    ([-598.0, -1.6, 488.0], [-610.0, -3.0, 499.0]),
    ([-296.0, -1.6, -108.0], [-307.0, -3.0, -99.0]),
    ([700.0, -2.0, 112.0], [684.0, 3.0, 100.0]),
    ([705.0, -2.0, 60.0], [686.0, 4.0, 62.0]),
    ([712.0, -1.6, 19.0], [705.0, -3.2, 30.0]),
    ([696.0, -1.6, 50.0], [684.0, -3.2, 46.0]),
    ([585.0, -1.5, 75.0], [615.0, 0.0, 105.0]),
    ([650.0, -1.5, -115.0], [672.0, 2.0, -96.0]),
    ([-140.0, 28.0, -1490.0], [-170.0, 24.0, -1515.0]),
    ([650.0, -1.5, 80.0], [627.0, 4.0, 69.0]),
];
const QA_LIQ_EACH: u32 = 120;
/// (eye, look-at): the wall U in front of the door (wallA + railA), the long wallA along the street, wallC, then 40 / 80 / 120 m
const QA_LIQ_VIEWS: [([f32; 3], [f32; 3]); 12] = [
    ([712.0, -1.6, 19.0], [705.0, -3.2, 30.0]),
    ([697.0, -1.6, 21.0], [704.0, -3.2, 29.0]),
    ([726.0, -1.6, 32.0], [718.0, -3.2, 38.0]),
    ([676.0, -1.6, 18.0], [690.0, -3.2, 33.0]),
    ([696.0, -1.6, 50.0], [684.0, -3.2, 46.0]),
    ([730.0, -0.5, 0.0], [706.0, -3.0, 30.0]),
    ([660.0, -0.5, 0.0], [690.0, -3.0, 30.0]),
    ([724.2, 12.0, -6.0], [700.0, -3.0, 32.0]),
    ([737.6, 16.0, -27.1], [700.0, -3.0, 32.0]),
    ([751.0, 20.0, -48.2], [700.0, -3.0, 32.0]),
    ([660.0, 12.0, 2.0], [700.0, -3.0, 32.0]),
    ([636.0, 16.0, -16.0], [700.0, -3.0, 32.0]),
];
const QA_LIQ_END: u32 = 100 + 150 + QA_LIQ_EACH * QA_LIQ_VIEWS.len() as u32;
fn qa_liq(frame: u32) -> Option<(Vec3, Vec3, Vec3, Option<alloc::string::String>)> {
    if !(100..QA_LIQ_END).contains(&frame) {
        return None;
    }
    let t = frame - 100;
    let (k, t) = if t < 150 { (0, 0) } else { ((t - 150) / QA_LIQ_EACH, (t - 150) % QA_LIQ_EACH) };
    let (e, c) = if QA_LOOK36 { QA_LOOK36_VIEWS[k as usize] } else if QA_R34 { QA_R34_VIEWS[k as usize] } else if QA_W34 { qa_w34(k as usize) } else if QA_L34 { QA_L34_VIEWS[k as usize] } else if QA_VIS33 { QA_VIS33_VIEWS[k as usize] } else if QA_P0 { QA_P0_VIEWS[k as usize] } else { QA_LIQ_VIEWS[k as usize] }; // s24 ramp24
    let (eye, c) = (Vec3::from_array(e), Vec3::from_array(c));
    let p = Vec3::new(eye.x, if QA_P0 { eye.y - 2.0 } else { -3.6 }, eye.z); // s24 ramp24
    if QA_W34 {
        // s34 wall34: the same camera with (t - 6) and without (t - 3) the batch boxes
        crate::box34::QA_OFF.store(t >= QA_LIQ_EACH - 5, core::sync::atomic::Ordering::Relaxed);
        if t == QA_LIQ_EACH - 6 || t == QA_LIQ_EACH - 3 {
            return Some((p, eye, c, Some(alloc::format!("ms0:/PSP/stilwater-qa-w{k:02}{}.bmp\0", if t == QA_LIQ_EACH - 6 { 'b' } else { 'n' }))));
        }
        return Some((p, eye, c, None));
    }
    let name = (t == QA_LIQ_EACH - 4).then(|| if QA_P0 { alloc::format!("ms0:/PSP/stilwater-qa-p0{k:02}.bmp\0") } else { alloc::format!("ms0:/PSP/stilwater-qa-liq{k:02}.bmp\0") });
    Some((p, eye, c, name))
}
/// s13 line13: QA_LINE camera for `frame` (eye, look-at), None outside the 3 runs.
fn qa_line_cam(frame: u32) -> Option<(Vec3, Vec3)> {
    // centre line (_al tex 192) runs straight from (689, 123) to (716, 72), road at y -4.0
    let dir = Vec3::new(27.0, 0.0, -51.0).normalize();
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let a = Vec3::new(689.0, -4.0, 123.0);
    let (k, t) = match frame {
        200..=215 => (0, (frame - 200) as f32),
        300..=315 => (1, (frame - 300) as f32),
        400..=415 => (2, (frame - 400) as f32),
        _ => return None,
    };
    Some(match k {
        // low chase cam in the right lane, 12 cm per frame
        0 => {
            let eye = a - dir * 12.0 + side * 1.8 + dir * (t * 0.12) + Vec3::Y * 2.3;
            (eye, eye + dir * 12.0 - Vec3::Y * 1.8)
        }
        // high car cam, 20 cm per frame
        1 => {
            let eye = a - dir * 16.0 + side * 1.5 + dir * (t * 0.2) + Vec3::Y * 4.5;
            (eye, eye + dir * 25.0 - Vec3::Y * 4.5)
        }
        // far view: low and far back, the line 20-70 m away
        _ => {
            let eye = a - dir * 22.0 + side * 1.0 + dir * (t * 0.1) + Vec3::Y * 1.9;
            (eye, eye + dir * 60.0 - Vec3::Y * 1.9)
        }
    })
}
const STREAM_RADIUS: f32 = FAR + 40.0;
/// props.pak cells are drawn to at most 90 m (psp-pack props.rs NEAR_BIG).
const PROP_RADIUS: f32 = 110.0;
/// s15 cine15: RAM the boot takes after props.pak (peds, cars, sounds, texture cache, ui), held while the
/// real-time tss_intro triggers the stream arena (see the intro block).
const INTRO_BALLAST: usize = 3072 * 1024; // 14502: 3456 gave a 1856 KiB arena (normal boot ~2176); 3072 -> ~2240

fn log(text: &str) {
    if crate::log35::push(text) {
        return; // s35 look35
    }
    unsafe {
        let fd = sceIoOpen(
            c"ms0:/PSP/stilwater-log.txt".as_ptr().cast(),
            IoOpenFlags::WR_ONLY | IoOpenFlags::CREAT | IoOpenFlags::APPEND,
            0o666,
        );
        if fd.0 >= 0 {
            sceIoWrite(fd, text.as_ptr().cast(), text.len());
            sceIoWrite(fd, b"\n".as_ptr().cast(), 1);
            sceIoClose(fd);
        }
    }
}

pub fn run() {
    // s10: boot markers written without allocating (real PSP powers off before the first log)
    psp::alloc_impl::blackbox(if psp::alloc_impl::POOL { b"boot 1: main (pooled allocator)" } else { b"boot 1: main (stock allocator)" });
    psp::enable_home_button();
    psp::alloc_impl::blackbox(b"boot 2: home button");
    unsafe {
        // homebrew starts at 222 MHz; run the CPU / GE at the full 333 / 166 MHz
        scePowerSetClockFrequency(333, 333, 166);
        sceCtrlSetSamplingCycle(0);
        sceCtrlSetSamplingMode(CtrlMode::Analog);
    }
    psp::alloc_impl::blackbox(b"boot 3: clock 333 MHz");
    psp::alloc_impl::blackbox_reserve(); // s15 freeze15: log file kept open for a kernel-out-of-memory hang
    crate::watchdog::start(); // s15 freeze15: logs where the game stopped if no frame is shown for 3 s
    { let (b, n) = crate::watchdog::fpu_state(); crate::frontend::log(&format!("fpu: main thread FCR31 at boot 0x{b:08x} -> now 0x{n:08x} (s16 crash16: FPU traps off in every thread, denormals flushed)")); } // s16 crash16
    let free = || unsafe { sceKernelTotalFreeMemSize() } / 1024;
    // s10: startup steps are logged in normal builds too (real-PSP black screen report:
    // the last 'load:' line in ms0:/PSP/stilwater-log.txt shows where it stopped)
    let step = |what: &str| {
        {
            log(&format!("load: {what}, free {} KiB (largest block {} KiB)", free(), unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
    };
    step("start");
    let mut renderer = Renderer::new();
    renderer.blank();
    step("renderer");
    // FRONT END: boot logos, legal, title, main menu, NEW GAME (frontend.rs).
    // Everything it loads is freed when it returns; the creator, then the tss_intro cutscene follow.
    crate::frontend::run(&mut renderer);
    step("front end");
    // hud.pak first: the player creator uses its fonts, and runs before the world paks load
    let ui_pak = UiPak::open();
    step("hud.pak");
    if ui_pak.is_none() {
        log("hud.pak not found: no HUD art");
    }
    // CREATOR HOOK (front end merge: the main menu / cutscene call this after the intro)
    // s18 save18: LOAD GAME rebuilds the saved look (no creator screen, no intro); unreadable -> the creator
    let loading = crate::save::loading();
    let saved = crate::save::look_text().and_then(|t| crate::creator::from_saved(&t));
    let (look, mut player) = match saved {
        Some(r) => r,
        None => crate::creator::run(&mut renderer, ui_pak.as_ref(), QA),
    };
    step("creator");
    // retail order: the tss_intro cutscene after the creator (frontend.rs)
    // s15 cine15: with cs/tss_intro.pak the intro plays REAL TIME in the city, after props.pak (below)
    let intro_rt = crate::cutscene::has_rt("tss_intro");
    if !intro_rt && !loading /* s18 save18 */ {
        log("cutscene tss_intro: no real-time pak (cs/tss_intro.pak), video");
        crate::frontend::play_intro(&mut renderer, ui_pak.as_ref());
    }
    step("intro");
    if QA {
        log(&format!("creator: look {} ({}) skin sat {:.2} lum {:.2} hair {:?}", look.index, look.file, look.sat, look.lum, look.hair));
    }
    renderer.blank();
    let Some(mut world) = World::open() else {
        log("stilwater.pak not found or invalid");
        loop {
            renderer.blank();
        }
    };
    step("stilwater.pak");
    if player.is_none() {
        player = Player::open();
    }
    step("player.pak");
    if player.is_none() {
        log("player.pak not found: stand-in player, no animations");
    }
    let mut props = World::open_props();
    step("props.pak");
    if props.is_none() {
        log("props.pak not found: no street props");
    }
    // s15 cine15: tss_intro real time (city + props streamed round the scene; peds / cars / mission not open yet)
    if intro_rt && !loading /* s18 save18 */ {
        if let Some(c) = crate::cutscene::centre("tss_intro") {
            // the first World::stream sizes the stream arena from the largest free block (world.rs arena_init); here
            // that is ~3.4 MB more than in the normal boot (peds/cars/sounds/texture cache/ui are not loaded yet) and
            // the arena came out 3072 KiB instead of ~2.2 MB = ~850 KiB less heap in the mission (job 14501). A
            // ballast of what those take (props.pak -> ui: 3428 KiB in job 12950-era logs) keeps the arena the size
            // it gets in the normal boot; it is freed right after (the intro looks use it, then peds/cars/sounds).
            // full-size city textures in the intro too (volatile partition, not the heap; job 14501 drew the small mips)
            world.init_texture_cache(1536 * 1024);
            let ballast: alloc::vec::Vec<u8> = alloc::vec::Vec::with_capacity(INTRO_BALLAST);
            while world.stream(c, STREAM_RADIUS, 64) > 0 {}
            log(&format!("cutscene tss_intro: ballast {} KiB held while the stream arena was made", core::hint::black_box(ballast.as_ptr()).is_null() as usize + ballast.capacity() / 1024));
            drop(ballast);
            if let Some(p) = props.as_mut() {
                while p.stream(c, PROP_RADIUS, 64) > 0 {}
            }
            step("intro: city streamed round the scene");
        }
        // s15 cine15 (USER: intro background 'just a skybox'): mutable scene = rt streams round the camera path
        crate::cutscene::set_scene_mut(&mut world, props.as_mut(), player.as_mut(), ui_pak.as_ref(), STREAM_RADIUS, PROP_RADIUS);
        let ok = crate::cutscene::play(&mut renderer, "tss_intro"); // falls back to fe/tss_intro.swp itself (logged)
        crate::cutscene::clear_scene();
        crate::audio::stop_stream();
        crate::audio::set_stream_volume(1.0);
        log(&format!("cutscene tss_intro: played {ok}"));
        step("intro (real time)");
    }
    // s8: the first mission (mission.txt + mission_<n>.pak; none = no mission)
    let mut mission = crate::mission::Mission::open();
    step("mission");
    // s7: pedestrians (ped_<n>.pak + peds.txt; none = no peds). s8: the mission actors live
    // in the same list, so with a mission there is always a Peds (maybe without street looks)
    let mut peds = crate::peds::Peds::open_with(mission.is_some());
    step("peds");
    if QA {
        log(&format!("peds: {} looks, sidewalk {} edges", peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().map_or(0, |p| p.sidewalk_edges())));
    }
    // s7: cars (car_<n>.pak + cars.txt; none = no cars)
    let mut cars = crate::cars::Cars::open();
    let mut driving: Option<usize> = None;
    step("cars");
    if QA {
        log(&format!("cars: {} models", cars.as_ref().map_or(0, |c| c.models())));
    }
    // s12 traf12: the retail lane network for the moving traffic (cars/traffic.rs, roads.pak)
    log(&format!("traffic: roads {:?} (lanes, bytes; None = no roads.pak or RAM short), free {} KiB, largest {} KiB", cars.as_ref().and_then(|c| c.roads_info()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
    let mut traffic_us = 0i64;
    let mut game = Game::new(&world, player.as_ref());
    // s11 miss11: retail new game = saintsrow_main teleports the player to saintsrow_prologue_start
    // after tss_intro (facing the tss01 marker 44 m ENE); Select / 'back to start' / the bay go there too
    if let Some((at, facing)) = mission.as_ref().and_then(|m| m.spawn()) {
        world.stream_height(at);
        let at = crate::game::place(&world, at);
        game.set_spawn(at, facing);
        log(&format!("spawn: saintsrow_prologue_start {at:?} facing {facing:.3}"));
    }
    let mut hud = HudUi::new(ui_pak.as_ref());
    crate::comp::set_ui(ui_pak.as_ref()); // s17 comp17: hud.pak for the mission complete screens
    crate::save::set_points(ui_pak.as_ref()); // s18 save18: save points + cribs (hud.pak POIs)
    // the retail guns of player.pak (weapons.xtbl stats, GML1 clips) on the wheel slots
    if let Some(p) = player.as_ref() {
        let mut defs = [None; 8];
        for (slot, (_, name)) in crate::hud::SLOTS.iter().enumerate() {
            let Some(name) = name else { continue };
            let Some(wi) = p.weapons.iter().position(|w| w.name.eq_ignore_ascii_case(name)) else { continue };
            let w = &p.weapons[wi];
            if w.mag == 0 || slot == 0 || slot == 5 {
                continue; // melee / thrown: no gun
            }
            let reload = w.clips[2].map_or(1.2, |c| p.clips[c].duration);
            defs[slot] = Some((wi, w.mag, w.max_rounds, w.refire, w.pellets, w.cone_deg, w.auto || w.refire < 0.15 /* burst weapons hold-to-fire */, reload, name.contains("rpg")));
        }
        hud.set_guns(defs);
    }
    crate::save::apply(&mut world, &mut game, &mut hud); // s18 save18: a loaded game: position, cash, guns
    // s7: in-game sounds (psp-pack game-audio -> sfx/)
    let mut sounds = {
        let names: Vec<&str> = player.as_ref().map(|p| p.weapons.iter().map(|w| w.name.as_str()).collect()).unwrap_or_default();
        crate::sound::Sounds::load(&names)
    };
    step("sounds");
    let mut radio = crate::radio::Radio::open(); // s14 radio14: car radio + car sounds
    log(&format!("{}, free {} KiB, largest {} KiB", radio.info(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024)); // s14 radio14
    if QA {
        log(&format!("sounds: {} KiB", sounds.kib()));
    }
    let mut pause = Pause::new(ui_pak.as_ref());
    let mut shop = crate::shop::Shops::open(); // s12 shop12
    // s17 cloth17: clothing (cloth.pak) on the player + the clothing stores' stock
    if let Some(p) = player.as_mut() {
        crate::cloth::attach(p);
    }
    if let (Some(s), Some(p)) = (shop.as_mut(), player.as_ref()) {
        s.add_cloth(crate::cloth::catalog(p), crate::cloth::worn_list(p));
    }
    let mut cloth_cam = false; // s17 cloth17: front camera while a clothing store is open
    let mut qa17 = crate::tss01a::Qa::default(); // s17 miss17 (STILWATER_QA_TSS01A)
    let mut acts = crate::activity::Activities::open(); // s18 act18: Hitman + Chop Shop (activity.pak; None = no activities)
    if let Some(a) = acts.as_mut() {
        // s21 story21: a loaded game's activity progress (zeros on a new game)
        let (lv, r) = crate::save::activity();
        a.set_progress(lv[0], lv[1], r);
        crate::frontend::log(&format!("act: progress from save: hitman {} chop {} respect {r}", lv[0], lv[1]));
    }
    let mut qa_act = crate::activity::Qa::default(); // s18 act18 (STILWATER_QA_ACT)
    let mut qa35 = crate::qa35::Qa::default(); // s35 map35 (STILWATER_QA_MAP35)
    let mut qa33 = crate::qa33::Qa::default(); // s33 walk33 (STILWATER_QA_WALK33)
    let mut qa36 = crate::qa36::Qa::default(); // s36 play36 (STILWATER_QA_PLAY36)
    let mut qa18 = crate::tss02::Qa::default(); // s18 miss18 (STILWATER_QA_TSS02)
    let mut qa21 = crate::vk01::Qa::default(); // s21 story21 (STILWATER_QA_VK01)
    let mut qa22 = crate::vk02::Qa::default(); // s21 story21 (STILWATER_QA_VK02)
    let mut qa28 = crate::lc01::Qa::default(); // s28 lc28 (STILWATER_QA_LC01)
    if QA_TSS02 && option_env!("STILWATER_QA_T2LOSE").is_none() /* s19 story19: T2LOSE keeps tss01a's lose try (MISSION FAILED screen) */ {
        qa17.skip_lose(); // s18 miss18: tss01a won at the first try on the way to tss02
    }
    let mut shop_back: Option<Vec3> = None; // s12 shop12 QA
    let mut ui_draw = UiDraw::new();
    let mut quads: Vec<crate::sr_ui::UiQuad> = Vec::with_capacity(512);
    let mut perf_line = alloc::string::String::with_capacity(160); // s16 act16: FPS meter text, reused
    let mut restart = false;
    let mut aim_hold = 0.0f32;
    let mut fx = crate::fx::Fx::new();
    let mut melee = crate::melee::Melee::default();
    let mut melee_t = 0.0f32;
    let mut qa_done: Option<u32> = None; // s8 QA: frame the mission ended
    let (mut bat_cool, mut bat_swing) = (0.0f32, None::<usize>);
    // texture cache for the city's full-size levels: rest of the volatile partition
    if world.texture_slots().1 == 0 { // s15 cine15: the real-time tss_intro made it already
        world.init_texture_cache(1536 * 1024);
    }
    step("texture cache");
    step("ui");
    let t0 = unsafe { sceKernelGetSystemTimeWide() };
    crate::church::update(game.focus(), &world); // s12 ram12: church.pak leases its arena block before the cells fill it
    church_wait35(&mut world, props.as_mut(), game.focus()); // s35 build35: LOAD at the church: behind the loading screen
    while world.stream(game.focus(), STREAM_RADIUS, 64) > 0 {}
    while world.stream_fine(game.player, true) > 0 {} // s10 coll10
    log(&format!("fine collision (ground.pak): {:?} (bytes, tiles, loads), free {} KiB, largest {} KiB", world.fine_stats(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
    if let Some(p) = props.as_mut() {
        while p.stream(game.focus(), PROP_RADIUS, 64) > 0 {}
    }
    // s12 ram12: city cells the stream arena dropped for nearer props are freed and refilled
    for _ in 0..2 {
        while world.stream(game.focus(), STREAM_RADIUS, 64) > 0 {}
        if let Some(p) = props.as_mut() {
            while p.stream(game.focus(), PROP_RADIUS, 64) > 0 {}
        }
    }
    crate::world::ram_log("boot", &world, props.as_ref());
    let t1 = unsafe { sceKernelGetSystemTimeWide() };
    if QA {
        log(&format!(
            "texture cache {:?} (used, slots, slot bytes), height tiles {} KiB; player: {}; props: {:?}; loaded: {} textures, {} cells, resident {} KiB, streamed {} KiB in {} ms, spawn {:?} -> {:?}, free {} KiB",
            world.texture_slots(),
            world.height_bytes() / 1024,
            player.as_ref().map_or(0, |p| p.clips.len()),
            props.as_ref().map(|p| (p.textures.len(), p.cells.len(), p.volatile, p.resident_bytes / 1024, p.streamed_bytes / 1024)),
            world.textures.len(),
            world.cells.len(),
            world.resident_bytes / 1024,
            world.streamed_bytes / 1024,
            (t1 - t0) / 1000,
            world.spawn,
            game.player,
            unsafe { sceKernelTotalFreeMemSize() } / 1024
        ));
        log(&format!("gfx27 tex sizes {:?} (none, <=1K, <=4K, <=5K, <=16K, more) slot {:?}", world.big_len_hist(), world.texture_slots())); // s27 gfx27
    }

    let mut previous = CtrlButtons::empty();
    let mut edges = CtrlButtons::empty();
    let mut last = unsafe { sceKernelGetSystemTimeWide() };
    let mut accumulated = 0;
    let mut frame = 0u32;
    let mut frame_us = 0i64;
    let mut slow30_n = 0u32; // s30 slow30
    let (mut focus35, mut church35) = (game.focus(), 0u32); // s35 build35
    let mut slow30_good: Option<(Vec3, f32)> = None;
    let mut slow30_bad = 0u32;
    let mut slow30_io = (0u32, 0u32, 0u32, 0u32);
    let mut last_frame = last;
    let mut update_us: i64 = 0;
    sounds.start_ambience();
    loop {
        crate::perf16::lap(crate::perf16::END); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_INPUT); // s15 freeze15
        let mut pad = SceCtrlData::default();
        if unsafe { sceCtrlPeekBufferPositive(&mut pad, 1) } <= 0 {
            pad.lx = 128;
            pad.ly = 128;
        }
        let mut held = pad.buttons;
        let mut stick = Vec2::new((pad.lx as f32 - 128.0) / 127.0, (pad.ly as f32 - 128.0) / 127.0);
        if QA {
            let (b, st) = qa_input(frame);
            held = b;
            stick = st;
            // s8: the mission part of the route (frame 1850+): walk into the marker, fight
            if frame >= 1850 {
                let (b, st) = qa_mission(frame, mission.as_ref(), peds.as_ref(), &game);
                held = b;
                stick = st;
            }
            // s12 traf12: traffic watch (frames 100-1000): stand still, hijack (601), gas, brake, get out (710)
            if QA_TRAFFIC && (100..1000).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
                if frame == 601 || frame == 710 {
                    held = CtrlButtons::TRIANGLE;
                }
                if (603..640).contains(&frame) {
                    held = CtrlButtons::CROSS;
                }
                if (640..705).contains(&frame) {
                    held = CtrlButtons::SQUARE;
                }
            }
            // s16 gfx16: fixed-spot draw cost (camera only)
            if QA_GFX && (100..QA_GFX_END).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
            }
            if QA_LIQ && (100..QA_LIQ_END).contains(&frame) { // s22 liq22: camera only
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
            }
            if QA_WALL && (100..QA_WALL_END).contains(&frame) { // s20 wall20
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
            }
            // s13 line13: road-line flicker check: stand still (camera only)
            if QA_LINE && (100..420).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
            }
            // s14 radio14: radio QA route (frames 100-1000)
            if QA_RADIO && (100..1000).contains(&frame) {
                (held, stick) = crate::radio::qa_input(frame);
            }
            // s14 hit14: car impact QA: no pad (cars.rs qa_hit drives)
            if QA_HIT && (100..QA_HIT_END).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
            }
            // s16 crash16: long street drive (STILWATER_QA_DRIVE): into the nearest car, then autopilot
            if QA_DRIVE && (100..QA_DRIVE_END).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
                match (driving, cars.as_mut()) {
                    (None, Some(cs)) => {
                        if QA_TOUR && frame >= 300 && frame / 150 != QA_TOUR_AT.load(core::sync::atomic::Ordering::Relaxed) {
                            // s24 oom24: next tour point
                            QA_TOUR_AT.store(frame / 150, core::sync::atomic::Ordering::Relaxed);
                            let (x, y, z) = QA_TOUR_PTS[(frame / 150) as usize % QA_TOUR_PTS.len()];
                            let gy = world.height_near(x, z, y).unwrap_or(y);
                            game.teleport(Vec3::new(x, gy, z), 0.0);
                            log(&format!("oom24 tour f{frame}: point {} at ({x},{gy},{z}), free {} KiB, largest {} KiB", (frame / 150) as usize % QA_TOUR_PTS.len(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                        } else if cs.near(game.player, 1.6).is_some() {
                            if frame % 2 == 0 {
                                held = CtrlButtons::TRIANGLE;
                            }
                        } else if frame % 30 == 0 {
                            // next to the nearest car (QA teleport)
                            if let Some(c) = cs.near(game.player, 80.0).and_then(|i| cs.car(i)).copied() {
                                let at = c.pos + Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin()) * 1.6;
                                let y = world.height_near(at.x, at.z, c.pos.y).unwrap_or(c.pos.y);
                                game.teleport(Vec3::new(at.x, y, at.z), c.yaw);
                                log(&format!("drive QA f{frame}: teleported next to a car at {:?}", c.pos));
                            }
                        }
                    }
                    (Some(_), Some(_)) if QA_TOUR && frame >= 300 && frame / 150 != QA_TOUR_AT.load(core::sync::atomic::Ordering::Relaxed) => {
                        // s24 oom24: tour: stop and get out (then the on-foot branch teleports)
                        held = CtrlButtons::SQUARE | if frame % 2 == 0 { CtrlButtons::TRIANGLE } else { CtrlButtons::empty() };
                    }
                    (Some(ci), Some(cs)) => {
                        if frame_us < 30_000 && !QA_DEMO35 && !QA_CAR33 && !QA_TOUR && (!QA_WEST || QA_WEST_PHYS) /* s35 look35: the fast drive measures the frame time */ {
                            unsafe { sceKernelDelayThread(30_000) }; // s35 drive35: the emulator runs at 200-500 fps, the autopilot counts frames
                        }
                        let (steer, gas, brake, line) = cs.qa_drive(frame, ci, peds.as_ref());
                        // s24 ramp24: QA_RAMP spots override the autopilot
                        let ramp_k = frame.checked_sub(QA_RAMP_START).map(|t| (t / QA_RAMP_EACH, t % QA_RAMP_EACH)).filter(|(k, _)| QA_RAMP && (*k as usize) < QA_RAMP_SPOTS.len());
                        let (steer, gas, brake, line) = if let Some((k, t)) = ramp_k {
                            let (x, z, yaw) = QA_RAMP_SPOTS[k as usize];
                            if let Some(c) = cs.list.get_mut(ci) {
                                if t == 60 {
                                    c.speed = 14.0; // s24 ramp24: straight at 14 m/s (the sim's runs)
                                }
                                if t < 60 {
                                    let y = world.height(x, z).unwrap_or(c.pos.y);
                                    c.pos = Vec3::new(x, y, z);
                                    c.yaw = yaw;
                                    c.speed = 0.0;
                                    c.vel = Vec3::ZERO;
                                    c.spin = 0.0;
                                }
                                if t % 10 == 0 {
                                    let p = c.pos;
                                    log(&format!("ramp24 spot {k} t {t}: car {:.1} {:.2} {:.1} yaw {:.2} speed {:.1} | street {:?} near {:?}", p.x, p.y, p.z, c.yaw, c.speed, world.height(p.x, p.z), world.height_near(p.x, p.z, p.y)));
                                }
                            }
                            if t < 60 { (0.0, 0.0, 1.0, None) } else { (0.0, 1.0, 0.0, None) }
                        } else if QA_CAM35 && frame >= 400 {
                            let (l, shot) = cs.qa_cam35(&world, ci, frame, (game.focus(), game.camera_yaw));
                            if let Some(n) = shot {
                                QA33_SHOT.store(n + 1, core::sync::atomic::Ordering::Relaxed);
                            }
                            (0.0, 0.0, 0.0, l)
                        } else if QA_DEMO35 && frame >= 400 {
                            // s35 drive35
                            let (st, g, b, hb, l, shot) = cs.qa_demo35(&world, ci, frame);
                            if hb {
                                held |= CtrlButtons::RTRIGGER;
                            }
                            if let Some(n) = shot {
                                QA33_SHOT.store(n + 1, core::sync::atomic::Ordering::Relaxed);
                            }
                            (st, g, b, l)
                        } else if QA_CAR33 && frame >= crate::cars::QA33_START {
                            // s33 car33: over the drawbridge both ways + through the underpass
                            if frame_us < 30_000 {
                                unsafe { sceKernelDelayThread(30_000) }; // s35 drive35: the emulator now runs at 500 fps, the route's limits are in frames
                            }
                            let (st, g, b, l, shot) = cs.qa_route33(&world, ci, frame);
                            if let Some(n) = shot {
                                QA33_SHOT.store(n + 1, core::sync::atomic::Ordering::Relaxed);
                            }
                            if frame % 30 == 0 {
                                let r = crate::world::IO_READS.load(core::sync::atomic::Ordering::Relaxed);
                                log(&format!("car33 f{frame}: frame {frame_us} us, tris {} draws {} list {} us cars {} us, io reads {r} {} KiB, free {} KiB largest {} KiB", renderer.stats.tris, renderer.stats.batches, renderer.stats.build_us, cs.qa.us, crate::world::IO_BYTES.load(core::sync::atomic::Ordering::Relaxed) / 1024, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                            }
                            (st, g, b, l)
                        } else if QA_WEST_PHYS && frame >= QA_WEST_START {
                            use core::sync::atomic::Ordering::Relaxed;
                            let mut out = (0.0, 0.0, 0.0, None);
                            if let Some(c) = cs.list.get_mut(ci) {
                                if frame == QA_WEST_START {
                                    let (a, b) = (QA_WEST_PTS[0], QA_WEST_PTS[1]);
                                    let d = Vec3::new(b.0 - a.0, 0.0, b.1 - a.1).normalize_or_zero();
                                    let y = world.height(a.0, a.1).unwrap_or(c.pos.y);
                                    c.pos = Vec3::new(a.0, y, a.1);
                                    c.yaw = d.x.atan2(d.z);
                                    c.speed = 0.0;
                                    c.vel = Vec3::ZERO;
                                    c.spin = 0.0;
                                }
                                let mut k = QA_WEST_K.load(Relaxed) as usize;
                                while k < QA_WEST_PTS.len() && Vec3::new(QA_WEST_PTS[k].0 - c.pos.x, 0.0, QA_WEST_PTS[k].1 - c.pos.z).length() < 25.0 {
                                    k += 1;
                                }
                                QA_WEST_K.store(k as u32, Relaxed);
                                if k < QA_WEST_PTS.len() {
                                    let to = Vec3::new(QA_WEST_PTS[k].0 - c.pos.x, 0.0, QA_WEST_PTS[k].1 - c.pos.z);
                                    let side = to.dot(Vec3::new(-c.yaw.cos(), 0.0, c.yaw.sin())) / to.length().max(0.1);
                                    let stuck = if c.speed.abs() < 3.0 && frame > QA_WEST_START + 120 { QA_WEST_STUCK.fetch_add(1, Relaxed) + 1 } else { QA_WEST_STUCK.store(0, Relaxed); 0 };
                                    if stuck > 90 {
                                        // 25 m further towards the target, facing it
                                        QA_WEST_STUCK.store(0, Relaxed);
                                        let d = to.normalize_or_zero();
                                        let p = c.pos + d * 25.0f32.min(to.length());
                                        let y = world.height(p.x, p.z).unwrap_or(c.pos.y);
                                        log(&format!("west30 f{frame}: stuck at ({:.0},{:.1},{:.0}) -> ({:.0},{:.1},{:.0})", c.pos.x, c.pos.y, c.pos.z, p.x, y, p.z));
                                        c.pos = Vec3::new(p.x, y, p.z);
                                        c.yaw = d.x.atan2(d.z);
                                        c.speed = 0.0;
                                        c.vel = Vec3::ZERO;
                                        c.spin = 0.0;
                                    }
                                    out = ((side * 3.0).clamp(-1.0, 1.0), 1.0, 0.0, None);
                                } else if frame % 60 == 0 {
                                    log(&format!("west30 f{frame}: route done (driven)"));
                                }
                                if frame % 15 == 0 {
                                    let a = crate::world::arena_stats();
                                    let r = crate::world::IO_READS.load(Relaxed);
                                    let kb = crate::world::IO_BYTES.load(Relaxed) / 1024;
                                    let (fdt, sl) = crate::perf16::last_frame();
                                    log(&format!("west30 f{frame}: DRIVE k {k} at ({:.0},{:.1},{:.0}) speed {:.1} frame {:.1} ms [game {:.1} strm {:.1} pose {:.1} hud {:.1} church {:.1} draw {:.1} end {:.1}] list {:.1} GE {:.1} ms, {} tris {} draws | view {} gov {} | io reads {r} {kb} KiB | arena {}/{} KiB, compactions {}, free {} KiB, largest {} KiB",
                                        c.pos.x, c.pos.y, c.pos.z, c.speed, fdt as f32 / 1000.0, sl[0] as f32 / 1000.0, sl[1] as f32 / 1000.0, sl[2] as f32 / 1000.0, sl[3] as f32 / 1000.0, sl[4] as f32 / 1000.0, sl[5] as f32 / 1000.0, sl[6] as f32 / 1000.0,
                                        renderer.stats.build_us as f32 / 1000.0, renderer.stats.ge_us as f32 / 1000.0, renderer.stats.tris, renderer.stats.batches,
                                        crate::graphics::VIEW_FAR.load(Relaxed), crate::graphics::drive_lvl(),
                                        a.used / 1024, a.size / 1024, a.compactions, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                                }
                            }
                            out
                        } else if QA_WEST && frame >= QA_WEST_START {
                            // s30 slow30: kinematic replay of the USER route (distance along the polyline, 1 cm units)
                            if let Some(c) = cs.list.get_mut(ci) {
                                let step = (frame_us.clamp(1, 66_667) as f32 / 1_000_000.0) * QA_WEST_SPEED;
                                let mut s = QA_WEST_S.load(core::sync::atomic::Ordering::Relaxed) as f32 / 100.0 + if frame == QA_WEST_START { 0.0 } else { step };
                                let mut at = None;
                                for w in QA_WEST_PTS.windows(2) {
                                    let (a, b) = (Vec3::new(w[0].0, 0.0, w[0].1), Vec3::new(w[1].0, 0.0, w[1].1));
                                    let len = (b - a).length();
                                    if s <= len {
                                        at = Some((a + (b - a) * (s / len), (b - a) / len));
                                        break;
                                    }
                                    s -= len;
                                }
                                if let Some((p, d)) = at {
                                    let total = QA_WEST_S.load(core::sync::atomic::Ordering::Relaxed) as f32 / 100.0 + if frame == QA_WEST_START { 0.0 } else { step };
                                    QA_WEST_S.store((total * 100.0) as u32, core::sync::atomic::Ordering::Relaxed);
                                    let y = world.height(p.x, p.z).unwrap_or(c.pos.y);
                                    c.pos = Vec3::new(p.x, y, p.z);
                                    c.yaw = d.x.atan2(d.z); // cars.rs forward = (sin yaw, 0, cos yaw)
                                    c.speed = QA_WEST_SPEED;
                                    c.vel = d * QA_WEST_SPEED;
                                    c.spin = 0.0;
                                    if frame % 15 == 0 {
                                        let a = crate::world::arena_stats();
                                        let r = crate::world::IO_READS.load(core::sync::atomic::Ordering::Relaxed);
                                        let kb = crate::world::IO_BYTES.load(core::sync::atomic::Ordering::Relaxed) / 1024;
                                        let (fdt, sl) = crate::perf16::last_frame();
                                        log(&format!("west30 f{frame}: s {total:.0} m at ({:.0},{:.1},{:.0}) frame {:.1} ms [game {:.1} strm {:.1} pose {:.1} hud {:.1} church {:.1} draw {:.1} end {:.1}] list {:.1} GE {:.1} ms, {} tris {} draws | view {} gov {} | io reads {r} {kb} KiB | arena {}/{} KiB, compactions {}, free {} KiB, largest {} KiB",
                                            p.x, y, p.z, fdt as f32 / 1000.0, sl[0] as f32 / 1000.0, sl[1] as f32 / 1000.0, sl[2] as f32 / 1000.0, sl[3] as f32 / 1000.0, sl[4] as f32 / 1000.0, sl[5] as f32 / 1000.0, sl[6] as f32 / 1000.0,
                                            renderer.stats.build_us as f32 / 1000.0, renderer.stats.ge_us as f32 / 1000.0, renderer.stats.tris, renderer.stats.batches,
                                            crate::graphics::VIEW_FAR.load(core::sync::atomic::Ordering::Relaxed), crate::graphics::drive_lvl(),
                                            a.used / 1024, a.size / 1024, a.compactions, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                                    }
                                } else if frame % 60 == 0 {
                                    log(&format!("west30 f{frame}: route done"));
                                }
                            }
                            (0.0, 0.0, 0.0, None)
                        } else {
                            (steer, gas, brake, line)
                        };
                        stick = Vec2::new(steer, 0.0);
                        if gas > 0.0 {
                            held |= CtrlButtons::CROSS;
                        }
                        if brake > 0.0 {
                            held |= CtrlButtons::SQUARE;
                        }
                        if let Some(l) = line {
                            log(&l);
                        }
                    }
                    _ => {}
                }
            }
            // s17 miss17: tss01a QA route (STILWATER_QA_TSS01A, once tss01 is done)
            if QA_TSS01A || QA_TSS02 /* s18 miss18 */ {
                if let (Some(m), Some(pd)) = (mission.as_ref(), peds.as_ref()) {
                    if let Some(t) = m.next.as_ref().filter(|_| m.state == crate::mission::State::Done) {
                        let open = shop.as_ref().is_some_and(|s| s.is_open());
                        if let Some((b, st)) = qa17.step(frame, t, pd, cars.as_mut(), driving, open, &mut game, &mut world) {
                            held = b;
                            stick = st;
                        }
                    }
                }
            }
            // s18 miss18: tss02 QA route (STILWATER_QA_TSS02, once tss01a is done)
            if QA_TSS02 {
                if let (Some(m), Some(pd)) = (mission.as_ref(), peds.as_ref()) {
                    if let Some(t) = m.next2.as_ref().filter(|_| m.tss02_open()) {
                        if let Some((b, st)) = qa18.step(frame, t, pd, cars.as_mut(), driving, &mut game, &mut world) {
                            held = b;
                            stick = st;
                        }
                    }
                }
            }
            // s21 story21: vk01 QA route (STILWATER_QA_VK01, a loaded game with tss02 done)
            if QA_VK01 {
                if let (Some(m), Some(pd)) = (mission.as_ref(), peds.as_ref()) {
                    if let Some(t) = m.next3.as_ref().filter(|_| m.vk01_open()) {
                        if let Some((b, st)) = qa21.step(frame, t, pd, cars.as_mut(), driving, &mut game, &mut world) {
                            held = b;
                            stick = st;
                        }
                        // s21 story21: QA only - the bot misses a lot, top up the selected gun (j21504 ran dry at the push-back)
                        if let Some(i) = hud.selected {
                            if let Some(g) = hud.guns[i] {
                                if hud.ammo[i].0 + hud.ammo[i].1 < 10 {
                                    log(&format!("vk QA f{frame}: ammo {:?} -> ({}, 60) (QA)", hud.ammo[i], g.mag));
                                    hud.ammo[i] = (g.mag, 60);
                                }
                            }
                        }
                    }
                }
            }
            // s28 lc28: lc01 QA route (STILWATER_QA_LC01, a loaded game with tss02 done): the pistol, ammo top-up
            if QA_LC01 {
                if let (Some(m), Some(pd)) = (mission.as_ref(), peds.as_ref()) {
                    if let Some(t) = m.next5.as_ref().filter(|_| m.lc01_open()) {
                        if hud.selected.is_none() && hud.guns.get(1).is_some_and(|g| g.is_some()) {
                            hud.selected = Some(1);
                            log(&format!("lc QA f{frame}: pistol selected (QA)"));
                        }
                        if let Some((b, st)) = qa28.step(frame, t, pd, &mut game, &mut world) {
                            held = b;
                            stick = st;
                        }
                        if let Some(i) = hud.selected {
                            if let Some(g) = hud.guns[i] {
                                if hud.ammo[i].0 + hud.ammo[i].1 < 10 {
                                    log(&format!("lc QA f{frame}: ammo {:?} -> ({}, 60) (QA)", hud.ammo[i], g.mag));
                                    hud.ammo[i] = (g.mag, 60);
                                }
                            }
                        }
                    }
                }
            }
            // s21 story21: vk02 QA route (STILWATER_QA_VK02, a loaded game with vk01 done)
            if QA_VK02 {
                if let Some(m) = mission.as_ref() {
                    if let Some(t) = m.next4.as_ref().filter(|_| m.vk02_open()) {
                        if let Some((b, st)) = qa22.step(frame, t, cars.as_mut(), driving, &mut game, &mut world) {
                            held = b;
                            stick = st;
                        }
                    }
                }
            }
            // s18 act18: activities route (STILWATER_QA_ACT): Hitman LVL 1 then Chop Shop LVL 1
            if QA_ACT {
                if frame == crate::activity::QA_START && hud.selected.is_none() {
                    hud.selected = Some(1); // the pistol (owned in a new game)
                }
                if let Some(a) = acts.as_ref() {
                    if let Some((b, st)) = qa_act.step(frame, a, peds.as_ref(), cars.as_mut(), driving, &mut game, &world) {
                        held = b;
                        stick = st;
                    }
                    if let Some((at, f)) = qa_act.teleport.take() {
                        game.teleport(at, f);
                        int13_restore(&mut world, props.as_mut(), &mut game);
                        last = unsafe { sceKernelGetSystemTimeWide() };
                    }
                }
            }
            // s35 map35: story steps on the map + activity starts (STILWATER_QA_MAP35)
            if crate::qa35::ON {
                if let (Some(m), Some(a)) = (mission.as_mut(), acts.as_mut()) {
                    held = CtrlButtons::empty();
                    stick = Vec2::ZERO;
                    if let Some((at, f)) = qa35.frame(frame, m, a, &mut game) {
                        game.teleport(at, f);
                        int13_restore(&mut world, props.as_mut(), &mut game);
                        last = unsafe { sceKernelGetSystemTimeWide() };
                    }
                }
            }
            // s12 int12: store interior walk (STILWATER_QA_INT builds only): stand, walk in (240-330)
            if QA_INT && (100..crate::interior::QA_END).contains(&frame) {
                // s13 int13: enter / shop / exit cycles (interior.rs qa_step decides the pad)
                (held, stick) = crate::interior::qa_input();
            }
            // s17 cloth17: clothing store route (STILWATER_QA_CLOTH builds only)
            if QA_CLOTH && (100..crate::cloth::QA_END).contains(&frame) {
                (held, stick) = crate::cloth::qa_input();
            }
            // s12 shop12: shop route (STILWATER_QA_SHOP builds only)
            if QA_SHOP && (100..520).contains(&frame) {
                held = crate::shop::qa_input(frame);
                stick = Vec2::ZERO;
            }
            // s18 save18: save / load route (STILWATER_QA_SAVE builds only)
            if let Some(b) = crate::save::qa_input(frame, qa_done) {
                held = b;
                stick = Vec2::ZERO;
            }
            if let Some((b, st)) = crate::save::qa27_input(frame, &mut world, &mut game) {
                (held, stick) = (b, st); // s27 save27: church save spot route (STILWATER_QA_SAVE27)
            }
            // s10 coll10: collision walks (teleport + walk to a target), log where they end
            if QA_COLL && (100..1500).contains(&frame) {
                held = CtrlButtons::empty();
                stick = Vec2::ZERO;
                if let Some((i, seg)) = QA_SEGS.iter().enumerate().find(|(_, s)| (s.0..s.0 + 280).contains(&frame)) {
                    let (a, b) = (Vec3::new(seg.1, 0.0, seg.2), Vec3::new(seg.3, 0.0, seg.4));
                    let d = (b - a).normalize_or_zero();
                    if frame == seg.0 {
                        while world.stream_fine(a, true) > 0 {}
                        let h = world.height(a.x, a.z).unwrap_or(game.player.y);
                        let y = world.player_ground(a.x, a.z, h).unwrap_or(h);
                        game.teleport(Vec3::new(a.x, y, a.z), (-d.x).atan2(-d.z));
                        log(&format!("coll QA seg {i} {}: start {:?} -> target {:?}", seg.5, game.player, b));
                    } else if frame < seg.0 + 270 {
                        let w = Vec3::new(b.x - game.player.x, 0.0, b.z - game.player.z);
                        if w.length() > 0.4 {
                            let w = w.normalize_or_zero();
                            let view = crate::sr1::forward(game.camera_yaw);
                            stick = Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view)); // run
                        }
                    }
                    if (frame - seg.0) % 20 == 0 || frame == seg.0 + 279 {
                        let left = Vec2::new(b.x - game.player.x, b.z - game.player.z).length();
                        let verdict = match (frame == seg.0 + 279, left < 1.0) {
                            (true, true) => " -> PASSED",
                            (true, false) => " -> BLOCKED",
                            _ => "",
                        };
                        log(&format!("coll QA seg {i} f{frame}: player {:?} {left:.1} m to go, fine {:?}, free {} KiB, largest {} KiB{verdict}", game.player, world.fine_stats(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                }
            }
        }
        // s20 fence20: QA_FENCE walks into fences / low walls (frames 100..QA_FENCE_END)
        if QA_FENCE && (100..QA_FENCE_END).contains(&frame) {
            held = CtrlButtons::empty();
            stick = Vec2::ZERO;
            let (k, t) = ((frame - 100) / QA_FENCE_EACH, (frame - 100) % QA_FENCE_EACH);
            let (a, b) = QA_FENCE_SEGS[k as usize];
            let (a, b) = (Vec3::new(a[0], 0.0, a[1]), Vec3::new(b[0], 0.0, b[1]));
            let d = (b - a).normalize_or_zero();
            if t == 0 {
                while world.stream_fine(a, true) > 0 {}
                let h = world.height(a.x, a.z).unwrap_or(game.player.y);
                let y = world.player_ground(a.x, a.z, h).unwrap_or(h);
                game.teleport(Vec3::new(a.x, y, a.z), (-d.x).atan2(-d.z));
                log(&format!("fence QA seg {k}: start {:?} -> target {:?}", game.player, b));
            } else if (60..330).contains(&t) {
                if t == 300 {
                    QA_FENCE_P[0].store(game.player.x.to_bits(), core::sync::atomic::Ordering::Relaxed);
                    QA_FENCE_P[1].store(game.player.z.to_bits(), core::sync::atomic::Ordering::Relaxed);
                }
                let w = Vec3::new(b.x - game.player.x, 0.0, b.z - game.player.z);
                if w.length() > 0.4 {
                    let w = w.normalize_or_zero();
                    let view = crate::sr1::forward(game.camera_yaw);
                    stick = Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view)); // run (PPSSPP QA ~130 fps)
                }
            }
        }
        // s36 play36: pinned camera + followers, old / new (STILWATER_QA_PLAY36)
        if crate::qa36::ON {
            let slot = qa36.gun();
            if hud.guns.get(slot).is_some_and(|g| g.is_some()) {
                hud.selected = Some(slot);
            }
            unsafe { sceKernelDelayThread(30_000) }; // a playable speed (the emulator runs at 200+ fps)
            let dt = ((unsafe { sceKernelGetSystemTimeWide() } - last).clamp(0, 66_667)) as f32 / 1_000_000.0;
            if let Some((st, b)) = qa36.step(frame, &mut world, &mut game, peds.as_mut(), cars.as_mut(), dt) {
                held = b;
                stick = st;
            }
        }
        // s33 walk33: on-foot legs / followers / bridge + tunnel routes (STILWATER_QA_WALK33)
        if crate::qa33::ON {
            if let Some((st, sprint)) = qa33.step(frame, &mut world, &mut game, peds.as_mut()) {
                held = if sprint { CtrlButtons::CROSS } else { CtrlButtons::empty() };
                stick = st;
                last = last.max(unsafe { sceKernelGetSystemTimeWide() } - 100_000);
            }
        }
        // s13 int13: store door fades freeze the pad; Triangle at a door is taken (no punch / car)
        if crate::interior::busy() {
            held = CtrlButtons::empty();
            stick = Vec2::ZERO;
        }
        let pressed = held & !previous;
        let (pressed, held) = crate::interior::take_button(pressed, held);
        edges |= pressed;
        previous = held;
        let now = unsafe { sceKernelGetSystemTimeWide() };
        let dt = ((now - last).clamp(0, 66_667)) as f32 / 1_000_000.0;
        frame_us = (frame_us * 7 + (now - last)) / 8;

        crate::watchdog::stage(crate::watchdog::S_PLAYER); // s15 freeze15
        // s27 map27 QA: the pause map for one frame right after the radar shot
        if QA_MAP27 {
            let at = QA_MAP27_AT.load(core::sync::atomic::Ordering::Relaxed);
            if QA_MAP27_OPEN.swap(false, core::sync::atomic::Ordering::Relaxed) {
                pause.open = false; // the map shot was taken last frame
                QA_MAP27_N.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                if QA_MAP27_AT.load(core::sync::atomic::Ordering::Relaxed) + 1 < frame {
                    QA_MAP27_AT.store(0, core::sync::atomic::Ordering::Relaxed);
                }
            } else if at != 0 && frame == at + 1 && !pause.open {
                pause.show([game.player.x, game.player.z]);
                if crate::qa35::ON {
                    pause.qa_whole_city(); // s35 map35
                }
                QA_MAP27_OPEN.store(true, core::sync::atomic::Ordering::Relaxed);
            }
        }
        // pause menu (START): the world keeps drawing behind it, the game is frozen
        if pause.open {
            match pause.input(pressed, held, stick, dt) {
                Action::Restart => restart = true,
                Action::Resume | Action::None => {}
            }
            edges = CtrlButtons::empty();
            last = now;
        } else if shop.as_mut().is_some_and(|s| s.input(pressed, &mut hud, &mut game)) {
            // s12 shop12: store menu open: the world is frozen like the pause menu
            edges = CtrlButtons::empty();
            last = now;
        } else {
            // s12 shop12: store prompt; Triangle at a store opens the menu (instead of a punch / car)
            let pressed = match shop.as_mut() { Some(s) => s.step(pressed, &game, mission.as_ref().is_some_and(|m| m.fighting()), hud.wheel_held(), dt), None => pressed };
            let held = if shop.as_ref().is_some_and(|s| s.is_open()) { held & !CtrlButtons::TRIANGLE } else { held }; // s12 shop12: no auto-fire on the opening press
            // s18 save18: autosave after a mission win + save points ("Press [triangle] to save game.")
            let pressed = crate::save::step(pressed, &game, &hud, mission.as_ref().is_some_and(|m| m.fighting() || m.next.as_ref().is_some_and(|n| n.running()) || m.next2.as_ref().is_some_and(|n| n.running()) || m.next3.as_ref().is_some_and(|n| n.running()) || m.next4.as_ref().is_some_and(|n| n.running()) || m.next5.as_ref().is_some_and(|n| n.running()) /* s28 lc28 */ /* s27 save27: any story mission */), crate::interior::inside() || crate::interior::busy() || shop.as_ref().is_some_and(|s| s.is_open()), hud.wheel_held(), dt);
            // s35 homie35: D-pad up = recruit when a mission follower waits near the player (else the camera, as before)
            let pressed = crate::homie35::press(pressed, &mut edges, mission.as_ref().is_some_and(|m| m.recruits35(peds.as_ref(), &game)), hud.wheel_held());
            if pressed.contains(CtrlButtons::START) {
                pause.show([game.player.x, game.player.z]);
            }
            // s7: cars - Triangle next to a car (not aiming) gets in, Triangle when slow gets out
            let mut entered = false;
            if driving.is_none() && pressed.contains(CtrlButtons::TRIANGLE) && !held.contains(CtrlButtons::LTRIGGER) && !hud.wheel_held() && !crate::interior::inside() /* s13 int13 */ {
                if let Some(ci) = cars.as_ref().and_then(|c| c.near(game.player, 1.6)) {
                    if let Some(cs) = cars.as_mut() {
                        cs.enter(ci);
                    }
                    driving = Some(ci);
                    entered = true;
                    game.in_car = true;
                    melee.active = None;
                    if QA {
                        log(&format!("cars QA: frame {frame} got into car {ci}"));
                    }
                }
            }
            if let (Some(ci), false) = (driving, entered) {
                // Cross = gas, Square = brake / reverse, nub = steer, R = handbrake
                let gas = f32::from(held.contains(CtrlButtons::CROSS));
                let brake = f32::from(held.contains(CtrlButtons::SQUARE));
                // s35 drive35: nub dead zone + soft middle (the QA drivers send exact values)
                let steer = if crate::cars::DRIVE35_OLD || QA { if stick.x.abs() > 0.15 { stick.x } else { 0.0 } } else { crate::drive35::nub(stick.x) };
                if let Some(cs) = cars.as_mut() {
                    cs.drive(ci, &world, steer, gas, brake, held.contains(CtrlButtons::RTRIGGER), dt, peds.as_mut());
                    // s30 slow30: FPU traps are off since s16 (a NaN no longer crashes): a non-finite / runaway driven car would
                    // feed NaN into the camera + every matrix (real GE: garbage-size triangles, PPSSPP drops them). Put it
                    // back at the last good state, log it (USER HW 2026-12-17 ~0.1 fps after a fast drive; s24 logs show
                    // 'fpu flags V(invalid) O(overflow)' right after getting into a car).
                    if let Some(c) = cs.list.get_mut(ci) {
                        let ok = c.pos.is_finite() && c.vel.is_finite() && c.speed.is_finite() && c.yaw.is_finite() && c.spin.is_finite()
                            && c.pos.x.abs() < 20_000.0 && c.pos.z.abs() < 20_000.0 && c.pos.y > -500.0 && c.pos.y < 2_000.0 && c.speed.abs() < 200.0 && c.vel.length() < 200.0;
                        if ok {
                            c.yaw = c.yaw.rem_euclid(core::f32::consts::TAU); // never grows without bound
                            slow30_good = Some((c.pos, c.yaw));
                        } else if !SLOW30_OLD {
                            slow30_bad += 1;
                            if slow30_bad <= 20 {
                                log(&format!("slow30 f{frame}: BAD driven car #{ci} pos {:?} vel {:?} speed {} yaw {} spin {} -> back to {:?}, fpu {}", c.pos, c.vel, c.speed, c.yaw, c.spin, slow30_good, crate::watchdog::fpu_flag_text(crate::watchdog::fpu_seen())));
                            }
                            let (p, y) = slow30_good.unwrap_or((game.player, game.facing));
                            c.pos = if p.is_finite() { p } else { Vec3::new(685.67, -4.0, 53.27) };
                            c.yaw = if y.is_finite() { y } else { 0.0 };
                            c.speed = 0.0;
                            c.vel = Vec3::ZERO;
                            c.spin = 0.0;
                        }
                    }
                    if !game.camera_yaw.is_finite() {
                        game.camera_yaw = 0.0; // s30 slow30
                    }
                    if QA && frame % 10 == 0 {
                        if let Some(c) = cs.car(ci) {
                            log(&format!("cars QA drive f{frame}: pos {:?} yaw {:.2} speed {:.1} block {:?}", c.pos, c.yaw, c.speed, cs.last_block));
                        }
                    }
                    if let Some(c) = cs.car(ci).copied() {
                        game.player = c.pos;
                        // chase camera: camera forward (-sin, -cos) = car forward (sin, cos) -> yaw + PI
                        // s35 drive35: in a slide the camera looks half way to where the car goes; further back under gas, closer while braking
                        let mut rate = 4.0;
                        let mut slide = 0.0;
                        if let Some((_, _, more)) = cs.ride(ci) {
                            rate = 4.5;
                            if c.speed > 3.0 {
                                let left = c.vel.x * c.yaw.cos() - c.vel.z * c.yaw.sin();
                                slide = (left / c.speed).clamp(-1.0, 1.0) * 0.5;
                            }
                            let (room, up) = cs.cam_room(ci, &world, game.camera_yaw);
                            let back = more.clamp(-0.6, 2.0) + (c.st.ax * 0.07).clamp(-0.7, 0.7);
                            let back = if room { back } else { back.min(0.0) };
                            game.car_up += (up - game.car_up) * (dt * 5.0).min(1.0);
                            game.car_back += (back - game.car_back) * (dt * 3.0).min(1.0);
                        }
                        let want = c.yaw + slide + core::f32::consts::PI;
                        let mut d = (want - game.camera_yaw) % core::f32::consts::TAU;
                        if d > core::f32::consts::PI {
                            d -= core::f32::consts::TAU;
                        } else if d < -core::f32::consts::PI {
                            d += core::f32::consts::TAU;
                        }
                        game.camera_yaw += d * (1.0 - (-dt * rate).exp()); // s35 drive35: rate
                        game.facing = c.yaw + core::f32::consts::PI;
                        if pressed.contains(CtrlButtons::TRIANGLE) && c.speed.abs() < 6.0 {
                            if let Some((at, yaw)) = cs.exit(ci, &world) {
                                game.player = at;
                                game.facing = yaw + core::f32::consts::PI;
                            }
                            driving = None;
                            game.in_car = false;
                        }
                    }
                }
                if let Some(pd) = peds.as_mut() {
                    pd.update(&world, game.player, game.camera_yaw, dt);
                }
                last = now;
                accumulated = 0;
                edges = CtrlButtons::empty();
            } else if !entered {
            // weapon radial: hold R, the nub picks a slot, release equips; the world runs at 1/4 speed while it is open
            hud.wheel_step(held.contains(CtrlButtons::RTRIGGER), stick, dt);
            let wheel = hud.wheel_held();
            // Controls (Liberty City Stories style, one analog nub):
            //   nub = move (camera relative), X = sprint (hold), Square = jump,
            //   D-pad left/right = turn the camera, L / D-pad up = camera behind,
            //   R = weapon wheel, Start = pause, Select = back to the church.
            let o = pause.options;
            let turn = f32::from(held.contains(CtrlButtons::RIGHT)) - f32::from(held.contains(CtrlButtons::LEFT));
            let input = Input {
                stick: if wheel { Vec2::ZERO } else { stick },
                sprint: held.contains(CtrlButtons::CROSS),
                jump: edges.contains(CtrlButtons::SQUARE),
                center_camera: (edges.contains(CtrlButtons::LTRIGGER) && hud.gun().is_none()) || edges.contains(CtrlButtons::UP),
                camera_turn: turn * (if o.invert_camera { -1.0 } else { 1.0 }) * (0.5 + o.camera_speed),
                reset: (edges.contains(CtrlButtons::SELECT) && !crate::interior::inside() /* s13 int13 */) || core::mem::take(&mut restart),
                hold: false,
            };
            // shooting (desktop combat.rs style): hold L to aim over the shoulder, Triangle fires
            // from the gun's muzzle at the screen centre, Circle reloads; the body turns to the
            // camera while aiming / firing and plays the weapon's retail clips on the upper body
            let armed = hud.gun();
            let fired = if wheel { None } else { hud.fire_step(held.contains(CtrlButtons::TRIANGLE), pressed.contains(CtrlButtons::TRIANGLE), pressed.contains(CtrlButtons::CIRCLE), dt) };
            game.aiming = armed.is_some() && held.contains(CtrlButtons::LTRIGGER);
            if fired.is_some() || hud.reload_started {
                aim_hold = 1.0; // s36 play36: the body faces the camera for 0.6 s of it (as before), the arm stays up for all of it
            }
            aim_hold = (aim_hold - dt).max(0.0);
            game.aim_yaw = (armed.is_some() && (game.aiming || aim_hold > 0.4)).then_some(game.camera_yaw);
            if game.aim_yaw.is_some() {
                game.facing = game.camera_yaw;
            }
            if let Some(p) = player.as_mut() {
                let w = armed.and_then(|g| g.weapon).and_then(|i| p.weapons.get(i).map(|w| (i, w.clips)));
                p.equipped = w.map(|(i, _)| i);
                match w {
                    None => p.set_upper(None, false, false),
                    Some((_, [ready, fire, reload])) => {
                        if hud.reload_started && reload.is_some() {
                            p.set_upper(reload, false, true);
                        } else if fired.is_some() && fire.is_some() {
                            p.set_upper(fire, false, true);
                        } else if !(game.aiming || aim_hold > 0.0 || hud.reloading() || crate::graphics::PLAY36_OLD.load(core::sync::atomic::Ordering::Relaxed)) {
                            // s36 play36: not aiming = the gun is lowered (retail: 'stand', not 'stand ready'); he stood and ran with
                            // the arm stretched out, sideways when the camera looked another way
                            p.set_upper(None, false, false);
                        } else if !hud.reloading() && p.upper_done() || (p.upper_clip() != fire && p.upper_clip() != reload && p.upper_clip() != ready) {
                            p.set_upper(ready, true, false);
                        }
                    }
                }
            }
            // s7: gun / reload sounds (weapons.xtbl Fire_Sound / Reload_Sound)
            let gun_name = hud.gun().and_then(|g| g.weapon).and_then(|wi| player.as_ref().and_then(|p| p.weapons.get(wi)).map(|w| crate::ui::TexName::new(&w.name))); // s16 act16: inline copy, no String per frame
            if let Some(n) = gun_name.as_deref() {
                if fired.is_some() {
                    sounds.fire(n);
                }
                if hud.reload_started {
                    sounds.reload(n);
                }
            }
            let rifle = gun_name.as_deref().is_some_and(|n| n.contains("ak47"));
            if fired.is_some() {
                if let Some(pd) = peds.as_mut() {
                    pd.scare(game.player, 30.0);
                }
            }
            if let Some(g) = fired {
                let (eye, target) = crate::graphics::Renderer::camera(&game, &world);
                let aim = (target - eye).normalize();
                let model = crate::graphics::Renderer::player_model(&game);
                let from = match (player.as_ref(), g.weapon) {
                    (Some(p), Some(wi)) => p.hand().map(|h| (model * h).transform_point3(p.weapons[wi].muzzle)),
                    _ => None,
                }
                .unwrap_or(game.player + Vec3::Y * 1.3 + crate::sr1::forward(game.camera_yaw) * 0.6);
                let rt = aim.cross(Vec3::Y).normalize_or_zero();
                let up = rt.cross(aim);
                for k in 0..g.pellets {
                    let h = |n: u32| (frame.wrapping_mul(2654435761).wrapping_add(n) % 1000) as f32 / 1000.0 - 0.5;
                    let dir = (aim + rt * h(k * 97) * 2.0 * g.spread + up * h(k * 131 + 7) * 2.0 * g.spread).normalize();
                    // the shot follows the screen-centre ray (from the eye) to the first wall / ground
                    let mut to = eye + dir * 120.0;
                    let mut t = 1.0;
                    while t < 120.0 {
                        let p = eye + dir * t;
                        if world.height_near(p.x, p.z, p.y).is_some_and(|h| h > p.y) {
                            to = p;
                            break;
                        }
                        t += 0.5;
                    }
                    // s7: a ped in the way takes the bullet
                    let mut ped_hit = false;
                    if let Some(pd) = peds.as_mut() {
                        if let Some((pi, pt, at)) = pd.ray(eye, dir, t) {
                            to = at;
                            t = pt;
                            ped_hit = true;
                            fx.blood(at, dir);
                            let dmg = if g.rocket { 1000.0 } else if g.pellets > 1 { 40.0 } else { 100.0 };
                            let killed = pd.hurt(pi, dmg, game.player);
                            if QA {
                                log(&format!("peds QA: frame {frame} bullet hit ped {pi} at {at:?} (t {pt:.1}), killed {killed}"));
                            }
                        }
                    }
                    // s28 lc28: lc01 lab equipment in the bullet's way (before the wall it hits)
                    if !ped_hit {
                        if let Some(m) = mission.as_mut() {
                            let dmg = if g.rocket { 1000.0 } else if g.pellets > 1 { 40.0 } else { 100.0 };
                            if m.lc01_hit_ray(eye, dir, t, dmg) {
                                sounds.impact(false);
                            }
                        }
                    }
                    // desktop fx.rs: tracer muzzle -> hit, impact sparks / dust / chips (or the rocket blast)
                    fx.tracer(from, to);
                    if g.rocket && (t < 120.0 || ped_hit) {
                        if let Some(m) = mission.as_mut() {
                            m.lc01_hit_blast(to); // s28 lc28
                        }
                        if let Some(pd) = peds.as_mut() {
                            for pi in 0..pd.list.len() {
                                if pd.list[pi].pos.distance(to) < 4.5 {
                                    pd.hurt(pi, 1000.0, to);
                                }
                            }
                        }
                    }
                    if ped_hit && !g.rocket {
                        sounds.impact(false);
                    } else if t < 120.0 {
                        let ground = world.height_near(to.x, to.z, to.y).is_some_and(|h| (to.y - h).abs() < 0.6);
                        let n = if ground { Vec3::Y } else { -Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::Y) };
                        if g.rocket {
                            fx.explosion(to);
                            sounds.explosion();
                        } else {
                            fx.impact(to, n, dir);
                            if k == 0 {
                                sounds.impact(rifle);
                            }
                        }
                    }
                    if k == 0 {
                        fx.muzzle_flash(from, (to - from).normalize_or(aim));
                    }
                }
            }
            for s in renderer.shots.iter_mut() {
                s.age += dt;
            }
            renderer.shots.retain(|s| s.age < 1.0);
            // melee: fists (no slot) = the retail move book; the bat (slot 0) swings its retail clip
            let fists = hud.selected.is_none() && !wheel;
            let (mut punch_hit, mut bat_hit) = (false, false);
            if let Some(p) = player.as_ref() {
                let press = if !fists {
                    None
                } else if pressed.contains(CtrlButtons::TRIANGLE) {
                    Some(crate::melee::PRIMARY)
                } else if pressed.contains(CtrlButtons::CIRCLE) {
                    Some(crate::melee::SECONDARY)
                } else if pressed.contains(CtrlButtons::DOWN) {
                    Some(crate::melee::SPECIAL)
                } else {
                    None
                };
                if stick.length() > 0.35 && press.is_none() {
                    melee.cancel_to_move(&p.melee);
                }
                let clip_len = |c: usize| p.clips.get(c).map_or(0.5, |c| c.duration);
                if melee.step(&p.melee, &clip_len, dt, press, game.moving > 0.5).is_some() {
                    melee_t = 0.0;
                    // no target to lock (no peds): face the stick direction at the move start
                    if stick.length() > 0.35 {
                        let view = crate::sr1::forward(game.camera_yaw);
                        let d = crate::sr1::right(view) * stick.x - view * stick.y;
                        game.facing = (-d.x).atan2(-d.z);
                    }
                    // s8: soft lock on the nearest mission thug (retail melee targeting)
                    if let Some(e) = peds.as_ref().and_then(|pd| pd.nearest_enemy(game.player, 2.6)) {
                        let d = e - game.player;
                        game.facing = (-d.x).atan2(-d.z);
                    }
                }
                if let Some(a) = &melee.active {
                    let imp = p.melee[a.mv].impact.0;
                    if melee_t < imp && a.t >= imp {
                        punch_hit = true;
                    }
                    // the clip's root motion (rig space, X mirrored to the mesh) turned by the facing
                    let c = &p.clips[p.melee[a.mv].clip];
                    let d = c.motion_at(a.t) - c.motion_at(melee_t);
                    melee_t = a.t;
                    let m = Mat4::from_rotation_y(game.facing + core::f32::consts::PI);
                    let w = m.transform_vector3(Vec3::new(-d.x, 0.0, d.z));
                    game.shove(&world, w);
                }
                // bat
                let bat = (hud.selected == Some(0)).then(|| p.weapons.iter().position(|w| w.name.eq_ignore_ascii_case("baseball_bat"))).flatten();
                bat_cool = (bat_cool - dt).max(0.0);
                if let Some(bi) = bat {
                    if pressed.contains(CtrlButtons::TRIANGLE) && bat_cool <= 0.0 && !wheel {
                        if let Some(fire) = p.weapons[bi].clips[1] {
                            bat_swing = Some(fire);
                            bat_cool = p.clips[fire].duration.max(0.3);
                            sounds.fire("baseball_bat");
                            bat_hit = true;
                        }
                    }
                }
            }
            // s28 lc28: fists / bat against lc01's lab equipment
            if punch_hit || bat_hit {
                if let Some(m) = mission.as_mut() {
                    let fwd = crate::sr1::forward(game.facing);
                    if m.lc01_hit_melee(game.player, fwd, if bat_hit { 1.7 } else { 1.3 }, if bat_hit { 100.0 } else { 34.0 }) {
                        sounds.impact(false);
                    }
                }
            }
            // s7: fists / bat hit the peds in front
            if punch_hit || bat_hit {
                if let Some(pd) = peds.as_mut() {
                    let yaw = game.facing + core::f32::consts::PI;
                    for pi in pd.in_front(game.player, yaw, if bat_hit { 1.7 } else { 1.3 }) {
                        let at = pd.list[pi].pos + Vec3::Y * 1.3;
                        fx.blood(at, crate::sr1::forward(game.facing));
                        sounds.impact(false);
                        pd.hurt(pi, if bat_hit { 100.0 } else { 34.0 }, game.player);
                    }
                }
            }
            let mut input = input;
            input.hold = melee.busy();
            let speed = if hud.wheel_open() { 15 } else { 60 };
            // up to 100 ms of game time per frame (at 10+ fps the game keeps real speed)
            accumulated += (now - last).clamp(0, 100_000) * speed;
            last = now;
            let t_upd = unsafe { sceKernelGetSystemTimeWide() };
            while accumulated >= 1_000_000 {
                game.update(&world, input);
                input.jump = false;
                input.center_camera = false;
                input.reset = false;
                edges = CtrlButtons::empty();
                accumulated -= 1_000_000;
            }
            update_us = unsafe { sceKernelGetSystemTimeWide() } - t_upd;
            sounds.feet(game.player, game.grounded, dt);
            if let Some(pd) = peds.as_mut().filter(|_| !crate::interior::inside()) { // s13 int13: street frozen while in a store
                crate::watchdog::stage(crate::watchdog::S_PEDS); // s15 freeze15
                let scale = if hud.wheel_open() { 0.25 } else { 1.0 };
                pd.update(&world, game.player, game.camera_yaw, dt * scale);
                // QA: a ped in front of the camera (shots 1-2) and one on the aim line before the pistol shot
                if QA && (frame == 5 || frame == 615 && !QA_ACT /* s18 act18 */) {
                    let (eye, target) = crate::graphics::Renderer::camera(&game, &world);
                    let d = Vec3::new(target.x - eye.x, 0.0, target.z - eye.z).normalize_or(Vec3::Z);
                    let at = game.player + d * if frame == 5 { 4.0 } else { 7.0 };
                    pd.qa_place(&world, at, (-d.x).atan2(-d.z), (frame / 100) as usize);
                    log(&format!("peds QA: placed a ped at {at:?} (frame {frame})"));
                }
                if QA && frame % 200 == 0 {
                    let near = pd.list.iter().filter(|p| p.pos.distance(game.player) < 30.0).count();
                    let (on, alive, _) = pd.qa_stats(game.player);
                    log(&format!("peds frame {frame}: {} alive/bodies, {near} within 30 m, {on}/{alive} on a sidewalk edge, kills {}", pd.list.len(), pd.kills));
                }
                // QA: a camera beside the nearest walker (sidewalk check), shots at 1505 / 1525
                if QA && qa_main(frame) && (1500..=1526).contains(&frame) {
                    if let (_, _, Some((at, yaw))) = pd.qa_stats(game.player) {
                        let side = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
                        let eye = at + side * 4.5 + Vec3::Y * if frame < 1515 { 2.0 } else { 9.0 } - Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 2.0;
                        game.debug_cam = Some((eye, at + Vec3::Y * 0.9));
                        if frame == 1500 {
                            log(&format!("peds QA: camera on the walker at {at:?}"));
                        }
                    }
                }
                if QA && qa_main(frame) && frame == 1527 {
                    game.debug_cam = None;
                }
            }
            // s7: parked cars block the walking player
            if let Some(cs) = cars.as_ref() {
                game.player = cs.push_out(game.player);
            }
            crate::watchdog::stage(crate::watchdog::S_MISSION); // s15 freeze15
            // s8: the mission (tss01): marker -> scene01 -> fight -> scene03 / scene02 -> reward
            if let Some(m) = mission.as_mut() {
                m.intro_tick(dt); // s11 miss11: retail 'Go meet the Saints' + reminders
                // s17 miss17: street_release moved below the foot/car if-chain (also runs while driving)
            }
            if let (Some(m), Some(pd)) = (mission.as_mut(), peds.as_mut()) {
                if m.state == crate::mission::State::Ready && m.triggered(&game) && !crate::interior::inside() /* s13 int13 */ && !acts.as_ref().is_some_and(|a| a.running()) /* s18 act18 */ {
                    // RAM for the cutscene + mission actors: the parked cars go (back after the mission)
                    cars = None;
                    melee.active = None;
                    step("mission trigger (cars dropped)");
                    crate::watchdog::stage(crate::watchdog::S_MISSION_START); // s15 freeze15
                    radio.hold(); // s14 radio14: cutscene ahead: radio paused, car muted
                    crate::cutscene::set_scene(&world, props.as_ref(), player.as_mut(), ui_pak.as_ref()); // s11 cine11 hook
                    if !m.start(&mut renderer, &world, pd, &mut game) {
                        cars = crate::cars::Cars::open();
                    }
                    crate::cutscene::clear_scene(); // s11 cine11 hook
                    step("mission started");
                    last = unsafe { sceKernelGetSystemTimeWide() };
                    accumulated = 0;
                } else if m.fighting() {
                    hud.selected = None; // retail inv_item_remove_all: fists only
                    let scale = if hud.wheel_open() { 0.25 } else { 1.0 };
                    if m.trace > 0 {
                        psp::alloc_impl::blackbox(b"trace: fight step"); // s11 miss11 (real-PSP freeze hunt)
                    }
                    crate::watchdog::stage_d(crate::watchdog::S_FIGHT, m.frames); // s15 freeze15
                    // s15 freeze15 QA (STILWATER_QA_HANG): the main loop stops for 5 s at fight frame 200 -> the watchdog must log it
                    if QA && option_env!("STILWATER_QA_HANG").is_some() && m.frames == 200 {
                        let t0 = unsafe { sceKernelGetSystemTimeWide() };
                        while unsafe { sceKernelGetSystemTimeWide() } - t0 < 5_000_000 {
                            core::hint::spin_loop();
                        }
                    }
                    let (dmg, out) = m.fight(&world, pd, &mut game, dt * scale);
                    if m.trace > 0 {
                        log(&format!("trace f{} t {:.2}: fight ok, dmg {dmg:.2}, out {out:?}, health {:.2}, enemies {}, free {} KiB, largest {} KiB", m.frames, m.t, game.health, pd.enemies().count(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if dmg > 0.0 {
                        fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                        sounds.impact(false);
                    }
                    // QA: a high side view of the ring (thugs + spectators) for shot m6
                    if QA && (296..=300).contains(&m.frames) {
                        if let Some(c) = m.qa_centre() {
                            game.debug_cam = Some((c + Vec3::new(-7.0, 6.0, -8.0), c + Vec3::Y * 0.5));
                        }
                    }
                    if QA && m.frames % 100 == 0 {
                        log(&format!("mission QA f{frame}: fight frame {} t {:.1} health {:.2} kills {} enemies {:?} player {:?}", m.frames, m.t, game.health, m.kills, pd.enemies().collect::<Vec<_>>(), game.player));
                    }
                    if let Some(o) = out {
                        melee.active = None;
                        radio.hold(); // s14 radio14
                        crate::cutscene::set_scene(&world, props.as_ref(), player.as_mut(), ui_pak.as_ref()); // s11 cine11 hook
                        crate::watchdog::stage(crate::watchdog::S_MISSION_END); // s15 freeze15
                        m.finish(&mut renderer, &world, pd, &mut game, o);
                        crate::cutscene::clear_scene(); // s11 cine11 hook
                        // s11 miss11: street peds + parked cars come back once away from the church (Mission::street_release)
                        step("mission over");
                        qa_done = Some(frame);
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            }
            // s11 miss11 / s17 miss17: street peds + parked cars back after a mission (at once after a win, else away from
            // the church), retried while missing; on foot AND in a car (job 17503: never ran while driving)
            if let (Some(m), Some(pd)) = (mission.as_mut(), peds.as_mut()) {
                if m.street_release(&game, pd, cars.is_none(), dt) {
                    cars = crate::cars::Cars::open(); // s11 miss11
                    log(&format!("mission: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    step("street peds + cars back");
                }
            }
            if let Some(pd) = peds.as_mut() {
                pd.set_lead(game.player, cars.as_ref(), dt); // s36 play36: the followers' places beside the player, round the cars
            }
            game.cars36_n = if game.in_car || crate::interior::inside() { 0 } else { cars.as_ref().map_or(0, |c| c.blocks36(game.player, 7.0, &mut game.cars36)) }; // s36 play36: the camera over them
            // s17 miss17: tss01a "Back to Basics" after tss01 (on foot AND in a car): Troy, Friendly Fire, the VKs, the drive
            let act_busy = acts.as_ref().is_some_and(|a| a.running()); // s18 act18: no story mission frame while an activity runs
            if let (Some(m), Some(pd)) = (mission.as_mut().filter(|_| !act_busy), peds.as_mut()) {
                let purchases = shop.as_ref().map_or(0, |s| s.purchases);
                if let Some(f) = m.tss01a_frame(&world, pd, &mut game, purchases, cars.is_none(), dt) {
                    if f.dmg > 0.0 {
                        fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                        sounds.impact(false);
                    }
                    if f.shots > 0 {
                        sounds.fire("glock"); // VK / Troy berettas (retail beretta = the glock sound set here)
                    }
                    if f.cars_back {
                        cars = crate::cars::Cars::open();
                        log(&format!("tss01a: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if f.end == Some(crate::tss01a::End::Win) {
                        melee.active = None;
                        radio.hold(); // s14 radio14: full-screen splash ahead
                        m.tss01a_complete(&mut renderer);
                        step("tss01a complete");
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                    // s18 miss18: retail MISSION FAILED screen
                    if f.end == Some(crate::tss01a::End::Failed) {
                        melee.active = None;
                        radio.hold();
                        m.fail_screen(&mut renderer, "tss01a", &f.fail_line);
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            // s18 miss18: tss02 "Reclamation" after tss01a (on foot AND in a car): Troy + Julius, the docks, the cops, the church
            if let (Some(m), Some(pd)) = (mission.as_mut().filter(|_| !act_busy) /* s18 act18 */, peds.as_mut()) {
                let missing = cars.is_none();
                if let Some(f) = m.tss02_frame(&world, pd, &mut game, cars.as_mut(), driving, missing, dt) {
                    if driving.is_some() {
                        driving = cars.as_ref().and_then(|cs| cs.list.iter().position(|c| c.driven)); // cop cars may have gone
                    }
                    if f.dmg > 0.0 {
                        fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                        sounds.impact(false);
                    }
                    if f.shots > 0 {
                        sounds.fire("glock");
                    }
                    if f.cars_back {
                        cars = crate::cars::Cars::open();
                        log(&format!("tss02: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if let Some(e) = f.end {
                        melee.active = None;
                        radio.hold(); // full-screen cutscene / splash ahead
                        if e == crate::tss02::End::Win {
                            // retail tss02_drop_off: vehicle_stop + the cutscene; PSP: out of the car, parked cars out (RAM
                            // for tss_main_story_intro; street_release reopens them)
                            if let (Some(cs), Some(ci)) = (cars.as_mut(), driving) {
                                if let Some((at, yaw)) = cs.exit(ci, &world) {
                                    game.player = at;
                                    game.facing = yaw + core::f32::consts::PI;
                                }
                            }
                            driving = None;
                            game.in_car = false;
                            cars = None;
                            crate::cutscene::set_scene(&world, props.as_ref(), player.as_mut(), ui_pak.as_ref()); // s19 story19: tss_main_story_intro real time (was 'no scene registered' -> skipped)
                            m.tss02_complete(&mut renderer);
                            crate::cutscene::clear_scene(); // s19 story19
                            step("tss02 complete");
                        } else {
                            m.fail_screen(&mut renderer, "tss02", &f.fail_line);
                        }
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            // s21 story21: vk01 "Aisha's Favor" after tss02 (on foot AND in a car): the kidnapper, the warehouse, the pimp, the girls
            if let (Some(m), Some(pd)) = (mission.as_mut().filter(|_| !act_busy), peds.as_mut()) {
                let missing = cars.is_none();
                if let Some(f) = m.vk01_frame(&world, pd, &mut game, cars.as_mut(), driving, missing, dt) {
                    if driving.is_some() {
                        driving = cars.as_ref().and_then(|cs| cs.list.iter().position(|c| c.driven)); // the kidnapper's car may have gone
                    }
                    if f.dmg > 0.0 {
                        fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                        sounds.impact(false);
                    }
                    if f.shots > 0 {
                        sounds.fire("glock");
                    }
                    if f.cars_back {
                        cars = crate::cars::Cars::open();
                        log(&format!("vk01: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if let Some(e) = f.end {
                        melee.active = None;
                        radio.hold(); // full-screen splash ahead
                        if e == crate::vk01::End::Win {
                            m.vk01_complete(&mut renderer);
                            step("vk01 complete");
                        } else {
                            m.fail_screen(&mut renderer, "vk01", &f.fail_line);
                        }
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            // s21 story21: vk02 after vk01 (on foot AND in a car): Aisha's car, the garage, the bomb timer, the stalker's van
            if let (Some(m), Some(pd)) = (mission.as_mut().filter(|_| !act_busy), peds.as_mut()) {
                let missing = cars.is_none();
                if let Some(f) = m.vk02_frame(&world, pd, &mut game, cars.as_mut(), driving, missing, dt) {
                    if driving.is_some() {
                        driving = cars.as_ref().and_then(|cs| cs.list.iter().position(|c| c.driven)); // vk02 end: out of Aisha's car
                    }
                    if f.cars_back {
                        cars = crate::cars::Cars::open();
                        log(&format!("vk02: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if let Some(e) = f.end {
                        melee.active = None;
                        radio.hold(); // full-screen splash ahead
                        if e == crate::vk02::End::Win {
                            m.vk02_complete(&mut renderer);
                            step("vk02 complete");
                        } else {
                            m.fail_screen(&mut renderer, "vk02", &f.fail_line);
                        }
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            // s28 lc28: lc01 'Crack Down' after tss02 (on foot AND in a car): the two drug labs
            if let (Some(m), Some(pd)) = (mission.as_mut().filter(|_| !act_busy), peds.as_mut()) {
                let missing = cars.is_none();
                if let Some(f) = m.lc01_frame(&world, pd, &mut game, missing, dt) {
                    if f.dmg > 0.0 {
                        fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                        sounds.impact(false);
                    }
                    if f.shots > 0 {
                        sounds.fire("glock");
                    }
                    if let Some(at) = f.blast {
                        fx.explosion(at);
                        sounds.explosion();
                        pd.scare(at, 30.0);
                    }
                    if f.cars_back {
                        cars = crate::cars::Cars::open();
                        log(&format!("lc01: parked cars reopen: {} models, free {} KiB, largest {} KiB", cars.as_ref().map_or(0, |c| c.models()), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                    }
                    if let Some(e) = f.end {
                        melee.active = None;
                        radio.hold(); // full-screen splash ahead
                        if e == crate::lc01::End::Win {
                            m.lc01_complete(&mut renderer);
                            step("lc01 complete");
                        } else {
                            m.fail_screen(&mut renderer, "lc01", &f.fail_line);
                        }
                        last = unsafe { sceKernelGetSystemTimeWide() };
                        accumulated = 0;
                    }
                }
            }
            // s35 map35: 'new on the map' text (retail: phone calls after tss01a / tss02), on foot and in a car
            if let Some(m) = mission.as_mut() {
                let busy = m.story_running() || acts.as_ref().is_some_and(|a| a.running()) || crate::interior::inside();
                m.map_notice(dt, busy);
            }
            // s18 act18: activities (Hitman, Chop Shop): start markers, target / wanted car, the drop-off, splash
            if let Some(a) = acts.as_mut() {
                let story_busy = cars.is_none() || peds.as_ref().is_some_and(|p| p.mission && !a.running()) || mission.as_ref().is_some_and(|m| m.fighting() || m.next.as_ref().is_some_and(|n| n.running()) || m.next2.as_ref().is_some_and(|n| n.running()) || m.next3.as_ref().is_some_and(|n| n.running()) /* s21 story21 */ || m.next4.as_ref().is_some_and(|n| n.running()) || m.next5.as_ref().is_some_and(|n| n.running()) /* s28 lc28 */);
                let f = a.frame(&world, peds.as_mut(), cars.as_mut(), &mut game, story_busy, driving, dt);
                if f.dmg > 0.0 {
                    fx.blood(game.player + Vec3::Y * 1.45, crate::sr1::forward(game.facing) * -1.0);
                    sounds.impact(false);
                }
                if f.left_car {
                    driving = None;
                }
                if f.failed.is_some() {
                    melee.active = None;
                    radio.hold(); // full-screen failure screen ahead
                    a.fail_screen(&mut renderer);
                    step("activity failed");
                    last = unsafe { sceKernelGetSystemTimeWide() };
                    accumulated = 0;
                }
                if f.won.is_some() {
                    melee.active = None;
                    radio.hold(); // full-screen splash ahead
                    a.complete(&mut renderer);
                    a.after_win(peds.as_mut());
                    step("activity complete");
                    last = unsafe { sceKernelGetSystemTimeWide() };
                    accumulated = 0;
                }
            }
            if entered {
                last = now;
            }
        }
        // s35 map35: activities (icon, marker, start) open with the story; without mission.txt they stay open
        if let Some(a) = acts.as_mut() {
            a.gate(mission.as_ref().is_none_or(|m| m.activities_open()), mission.as_ref().is_some_and(|m| m.story_running()));
        }
        // s27 map27: radar / pause-map mission starts, cribs, stores derived from story state every frame (no alloc
        // unless the list changes): mission win / fail / retry, LOAD GAME, NEW GAME, activities ending
        if let Some(m) = mission.as_ref() {
            let mut st = [("", 0.0f32, 0.0f32); 8];
            let n = m.story_starts(&mut st);
            let act_run = acts.as_ref().is_some_and(|a| a.running());
            let changed = crate::hud::refresh_story_blips(&st[..n], m.story_running(), act_run, crate::save::crib_mask() /* s35 map35 */);
            if QA_MAP27 && changed {
                QA_MAP27_AT.store(frame + 60, core::sync::atomic::Ordering::Relaxed); // settled state 60 frames later
            }
        }
        crate::watchdog::stage(crate::watchdog::S_CARS); // s15 freeze15
        // s7: parked cars around the player (s13 int13: frozen while in a store)
        if let Some(cs) = cars.as_mut().filter(|_| !crate::interior::inside()) {
            cs.update(&world, game.player, peds.as_ref(), dt);
            // s12 traf12: moving traffic (spawn out of view, follow the retail lanes, brake for what is ahead)
            cs.traffic_on = pause.options.traffic;
            let t_tr = unsafe { sceKernelGetSystemTimeWide() };
            // s13 car13: &world = traffic cars stand on the height map
            cs.traffic(&world, game.player, !game.in_car, crate::sr1::forward(game.camera_yaw), peds.as_ref(), dt);
            traffic_us = unsafe { sceKernelGetSystemTimeWide() } - t_tr;
            // s14 hit14: traffic / loose cars vs peds; impact sound + camera shake; hit QA
            cs.hit_peds(peds.as_mut());
            if QA_HIT && (100..QA_HIT_END).contains(&frame) {
                if let Some(l) = cs.qa_hit(frame, &world, peds.as_mut(), &mut driving, &mut game.debug_cam, (frame_us, traffic_us)) {
                    log(&l);
                }
                game.in_car = driving.is_some();
                if let Some(c) = driving.and_then(|i| cs.car(i)) {
                    game.player = c.pos;
                }
            }
            if QA_HIT && frame == QA_HIT_END {
                game.debug_cam = None;
                cs.qa_hold = false;
            }
            if let Some((kind, strength, _at)) = cs.take_impact() {
                sounds.impact(kind == 1 || kind == 2 || strength > 0.5); // radio14 may swap in a crash cue (kind, strength)
            }
            if game.in_car && cs.shake > 0.0 {
                let w = (frame as f32 * 2.7).sin() * cs.shake;
                game.camera_yaw += w * 0.035;
                game.player.y += w * 0.08;
            }
            if QA_TRAFFIC && (100..1000).contains(&frame) {
                let near = cs.list.iter().filter(|c| c.traffic.is_some() && !c.driven).min_by(|a, b| a.pos.distance(game.player).total_cmp(&b.pos.distance(game.player))).copied();
                if (250..=420).contains(&frame) {
                    game.debug_cam = Some((game.player + Vec3::new(0.0, 50.0, -22.0), game.player + Vec3::new(0.0, 0.0, 6.0)));
                }
                if (470..=560).contains(&frame) {
                    if let Some(c) = near {
                        let f = Vec3::new(c.yaw.sin(), 0.0, c.yaw.cos());
                        game.debug_cam = Some((c.pos - f * 9.0 + Vec3::Y * 4.0, c.pos + f * 4.0));
                    }
                }
                if frame == 600 || frame == 780 {
                    // 780: a moving one (the stop-for-the-player check)
                    let pick = if frame == 600 { near } else { cs.list.iter().filter(|c| c.traffic.is_some() && !c.driven && c.speed > 4.0).min_by(|a, b| a.pos.distance(game.player).total_cmp(&b.pos.distance(game.player))).copied() };
                    if let Some(c) = pick {
                        let f = Vec3::new(c.yaw.sin(), 0.0, c.yaw.cos());
                        let left = Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin());
                        // 600: beside it (hijack at 601); 780: 14 m ahead of it on its lane (it must stop)
                        let at = if frame == 600 { c.pos + left * 1.7 + f * 0.3 } else { c.pos + f * 14.0 };
                        let at = crate::game::place(&world, at);
                        game.teleport(at, c.yaw + core::f32::consts::PI);
                        log(&format!("traffic QA f{frame}: player put at {at:?} by the traffic car at {:?} speed {:.1}", c.pos, c.speed));
                    }
                }
                if (790..=900).contains(&frame) {
                    let f = crate::sr1::forward(game.camera_yaw);
                    game.debug_cam = Some((game.player - f * 6.0 + Vec3::new(-6.0, 9.0, 0.0), game.player));
                }
                if frame % 50 == 0 || (601..=612).contains(&frame) || frame == 711 {
                    log(&format!("traffic QA f{frame}: {} traffic cars ({} cars), {} us, driving {:?} in car {}, free {} KiB, largest {} KiB, player {:?}, cars {:?}", cs.traffic_count(), cs.list.len(), traffic_us, driving, game.in_car, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024, game.player, cs.traffic_state()));
                }
            }
            if driving.is_some() {
                driving = cs.list.iter().position(|c| c.driven); // indices shift when far cars go
            }
            // QA: walk up to the nearest parked car (then the route presses Triangle, drives, stops, gets out)
            if QA && qa_main(frame) && frame == 1560 {
                let near = cs.list.iter().filter(|c| !c.driven && c.traffic.is_none()).min_by(|a, b| a.pos.distance(game.player).total_cmp(&b.pos.distance(game.player))).copied();
                match near {
                    Some(c) => {
                        let side = Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin());
                        game.player = c.pos + side * 1.9;
                        game.camera_yaw = c.yaw + core::f32::consts::PI * 0.5;
                        log(&format!("cars QA: {} parked, standing beside the car at {:?}", cs.list.len(), c.pos));
                    }
                    None => log(&format!("cars QA: no parked car ({} cars)", cs.list.len())),
                }
            }
            if QA && qa_main(frame) && (1561..=1567).contains(&frame) {
                if let Some(c) = cs.list.iter().filter(|c| !c.driven && c.traffic.is_none()).min_by(|a, b| a.pos.distance(game.player).total_cmp(&b.pos.distance(game.player))) {
                    let f = Vec3::new(c.yaw.sin(), 0.0, c.yaw.cos());
                    game.debug_cam = Some((c.pos + f * 4.5 + Vec3::new(f.z, 0.0, -f.x) * 3.0 + Vec3::Y * 1.8, c.pos + Vec3::Y * 0.5));
                }
            }
            if QA && qa_main(frame) && frame == 1568 {
                game.debug_cam = None;
            }
            if QA && frame % 200 == 0 {
                log(&format!("cars frame {frame}: {} cars, driving {:?} speed {:.1}", cs.list.len(), driving, driving.and_then(|i| cs.car(i)).map_or(0.0, |c| c.speed)));
            }
        }
        crate::watchdog::stage(crate::watchdog::S_RADIO); // s15 freeze15
        // s14 radio14: car radio + car sounds (engine layers, horn, skid, nearest traffic engine)
        {
            if QA_RADIO && frame == 150 {
                if let Some(cs) = cars.as_ref() {
                    match cs.list.iter().filter(|c| !c.driven && c.traffic.is_none()).min_by(|a, b| a.pos.distance(game.player).total_cmp(&b.pos.distance(game.player))).copied() {
                        Some(c) => {
                            let side = Vec3::new(c.yaw.cos(), 0.0, -c.yaw.sin());
                            game.player = c.pos + side * 1.9;
                            game.camera_yaw = c.yaw + core::f32::consts::PI * 0.5;
                            log(&format!("radio QA: beside parked car at {:?}", c.pos));
                        }
                        None => log("radio QA: no parked car"),
                    }
                }
            }
            let cin = driving.and_then(|i| cars.as_ref().and_then(|cs| cs.car(i))).map(|c| crate::radio::CarIn {
                speed: c.speed,
                gas: held.contains(CtrlButtons::CROSS),
                brake: held.contains(CtrlButtons::SQUARE),
                handbrake: held.contains(CtrlButtons::RTRIGGER),
                steer: if stick.x.abs() > 0.15 { stick.x } else { 0.0 },
                horn: held.contains(CtrlButtons::CIRCLE),
                next: pressed.contains(CtrlButtons::RIGHT),
                prev: pressed.contains(CtrlButtons::LEFT),
                ride: driving.and_then(|i| cars.as_ref()?.ride(i)).map(|r| (r.0, r.1)), // s35 drive35
            });
            let traffic = cars.as_ref().and_then(|cs| cs.list.iter().filter(|c| c.traffic.is_some()).map(|c| (c.pos.distance(game.player), c.speed)).min_by(|a, b| a.0.total_cmp(&b.0)));
            let audible = !pause.open && !shop.as_ref().is_some_and(|s| s.is_open());
            radio.volume = pause.options.radio_volume;
            let t_r = unsafe { sceKernelGetSystemTimeWide() };
            radio.update(cin.as_ref(), None, audible, traffic, dt); // model: None = random car set (no cars.rs model accessor yet)
            let radio_us = unsafe { sceKernelGetSystemTimeWide() } - t_r;
            if QA {
                for l in radio.qa_log.drain(..) {
                    log(&format!("f{frame} {l}"));
                }
            } else {
                radio.qa_log.clear();
            }
            if (QA_RADIO && (100..1000).contains(&frame) && frame % 30 == 0) || frame % 900 == 450 {
                log(&format!("radio QA f{frame}: {} | update {radio_us} us, frame {} ms, speed {:.1}, player {:?}, free {} KiB, largest {} KiB", radio.stats(), frame_us / 1000, cin.as_ref().map_or(0.0, |c| c.speed), game.player, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s8 QA: stand 7 m in front of the mission marker, facing it
        // s11 miss11: out of the car first (the cars QA can leave the player driving: cine11 job 11202)
        if QA && qa_main(frame) && frame == 1850 && game.in_car {
            if let (Some(cs), Some(ci)) = (cars.as_mut(), driving) {
                let _ = cs.exit(ci, &world);
            }
            driving = None;
            game.in_car = false;
            log("mission QA: left the car for the mission route");
        }
        if QA && qa_main(frame) && frame == 1850 {
            if let Some((m, at)) = mission.as_ref().and_then(|m| m.qa_approach(7.0)) {
                let at = crate::game::place(&world, at);
                let d = m - at;
                game.teleport(at, (-d.x).atan2(-d.z));
                log(&format!("mission QA: at the marker approach {at:?} (marker {m:?})"));
            }
        }
        // s11 miss11 QA: after a failed try (leash), back in front of the marker for the retry
        if QA && qa_main(frame) && frame > 1900 && !game.in_car {
            if let Some((m, at)) = mission.as_ref().filter(|m| m.state == crate::mission::State::Ready).and_then(|m| m.qa_approach(7.0)) {
                if Vec3::new(game.player.x - m.x, 0.0, game.player.z - m.z).length() > 12.0 {
                    let at = crate::game::place(&world, at);
                    let d = m - at;
                    game.teleport(at, (-d.x).atan2(-d.z));
                    log(&format!("mission QA f{frame}: retry, back at the marker approach {at:?}, free {} KiB, largest {} KiB", unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                }
            }
        }
        // s17 miss17 QA (STILWATER_QA_TSS01A only): a parked car can block the walk into the tss01 marker (job 17501:
        // stuck 3.5 m short for 5 min) -> every 300 frames from 2150 put the player ON the marker (logged)
        if (QA_TSS01A || QA_TSS02 /* s18 miss18 */) && frame >= 2150 && frame % 300 == 50 && !game.in_car {
            if let Some((m, _)) = mission.as_ref().filter(|m| m.state == crate::mission::State::Ready).and_then(|m| m.qa_approach(7.0)) {
                let at = crate::game::place(&world, m);
                game.teleport(at, game.facing);
                log(&format!("mission QA f{frame}: (QA_TSS01A) put on the tss01 marker {at:?}"));
            }
        }
        // s11 miss11 QA: 250 frames after the mission, go 130 m west of the church: street peds + cars come back
        if QA && !QA_TSS01A /* s17 miss17 */ && !QA_TSS02 /* s18 miss18 */ && qa_done.is_some_and(|d| frame == d + 250) && mission.as_ref().is_some_and(|m| m.state == crate::mission::State::Done) {
            let at = crate::game::place(&world, Vec3::new(622.0, -4.0, 80.0));
            game.teleport(at, game.facing);
            log(&format!("mission QA: away from the church at {at:?}, free {} KiB, largest {} KiB", unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        // s17 miss17 QA: street peds + parked / traffic cars after the mission, near the church (d+60, d+200) and 130 m away (d+500)
        if QA && qa_done.is_some_and(|d| frame == d + 60 || frame == d + 200 || frame == d + 500) {
            log(&format!(
                "miss17 QA street f{frame}: peds {} (looks {}, mission {}), cars {:?} (parked {}, traffic {}), player {:?}, free {} KiB, largest {} KiB",
                peds.as_ref().map_or(0, |p| p.list.len()),
                peds.as_ref().map_or(0, |p| p.looks()),
                peds.as_ref().is_some_and(|p| p.mission),
                cars.as_ref().map(|c| c.models()),
                cars.as_ref().map_or(0, |c| c.list.iter().filter(|c| c.traffic.is_none()).count()),
                cars.as_ref().map_or(0, |c| c.list.iter().filter(|c| c.traffic.is_some()).count()),
                game.player,
                unsafe { sceKernelTotalFreeMemSize() } / 1024,
                unsafe { sceKernelMaxFreeMemSize() } / 1024
            ));
        }
        // s11 miss11 QA (STILWATER_QA_LEASH): stuck running away for 25 s = put 40 m west (the fail itself is tested)
        if QA && QA_LEASH {
            if let Some(m) = mission.as_ref().filter(|m| m.fighting() && m.tries <= 3 && m.frames == 420) {
                if let Some(c) = m.qa_centre() {
                    let at = crate::game::place(&world, c + Vec3::new(-40.0, 0.0, 2.0));
                    log(&format!("mission QA leash: still in range after 7 s at {:?}, moved to {at:?}", game.player));
                    game.teleport(at, game.facing);
                }
            }
        }
        if QA_SHOP {
            if let Some(s) = shop.as_mut() {
                s.qa_step(frame, &mut world, &mut game, &mut shop_back); // s12 shop12
            }
        }
        if crate::save::QA_SAVE {
            crate::save::qa_step(frame, qa_done, &mut world, &mut game, &mut hud, player.as_mut(), mission.as_ref()); // s18 save18
        }
        if core::mem::take(&mut restart) {
            game.update(&world, Input { reset: true, ..Input::default() });
        }
        let tracing = mission.as_ref().is_some_and(|m| m.fighting() && m.trace > 0); // s11 miss11
        if tracing {
            psp::alloc_impl::blackbox(b"trace: stream");
        }
        // streaming walks every cell record: city and props on alternate frames
        crate::graphics::VIEW_FAR.store(crate::graphics::drive_gov(game.in_car, frame_us, if pause.options.view_far { if crate::graphics::GFX_OLD { 200 } else { 160 } } else { 110 }), core::sync::atomic::Ordering::Relaxed); // s21 gfx21 G1: driving LOD governor // s16 gfx16: was 200 / 120 (GE cost on a real PSP)
        crate::perf16::lap(crate::perf16::GAME); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_STREAM); // s15 freeze15
        let t_stream = unsafe { sceKernelGetSystemTimeWide() };
        if crate::interior::inside() {
            // s13 int13: in a store the city stays released (the interior uses its arena space)
        } else if frame % 2 == 0 {
            world.stream(game.focus(), STREAM_RADIUS, 2);
        } else if let Some(p) = props.as_mut() {
            p.stream(game.focus(), PROP_RADIUS, 2);
        }
        world.stream_fine(game.player, !game.in_car); // s10 coll10: fine collision tiles round the player
        // s33 car33: the driven car has them too, streamed ahead of it
        if let Some(c) = driving.filter(|_| game.in_car).and_then(|ci| cars.as_ref()?.car(ci)) {
            world.stream_fine_car(c.pos, c.velocity());
        }
        let stream_us = unsafe { sceKernelGetSystemTimeWide() } - t_stream;
        fx.update(dt);
        renderer.fx_cards = fx.cards();
        if let Some(m) = mission.as_ref() {
            if !acts.as_ref().is_some_and(|a| a.running()) /* s35 map35: no start glow during an activity (it cannot start) */ {
                m.cards(game.time, peds.as_ref(), &mut renderer.fx_cards);
            }
        }
        crate::save::cards(&world, &game, game.time, &mut renderer.fx_cards); // s27 save27: save spot glow
        if let Some(a) = acts.as_ref() {
            a.cards(game.time, peds.as_ref(), cars.as_ref(), &mut renderer.fx_cards); // s18 act18
        }
        crate::perf16::lap(crate::perf16::STREAM); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_POSE); // s15 freeze15
        let skin_t0 = unsafe { sceKernelGetSystemTimeWide() };
        if let Some(p) = player.as_mut() {
            if let Some(f) = bat_swing.take() {
                p.set_upper(Some(f), false, true);
            }
            if hud.selected == Some(0) {
                p.equipped = p.weapons.iter().position(|w| w.name.eq_ignore_ascii_case("baseball_bat"));
            }
            let fdt = (now - last_frame) as f32 / 1_000_000.0;
            match &melee.active {
                Some(a) => {
                    let name = p.clips[p.melee[a.mv].clip].name.clone();
                    p.animate(&name, a.t, false, fdt);
                }
                None => p.animate(&game.anim, game.anim_time, game.anim_looping, fdt),
            }
        }
        last_frame = now;
        let pose_us = unsafe { sceKernelGetSystemTimeWide() } - skin_t0;
        quads.clear();
        crate::perf16::lap(crate::perf16::POSE); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_HUD); // s15 freeze15
        // s17 cloth17: store preview / purchase -> the player's clothes; front camera while a clothing store is open
        if let (Some(s), Some(p)) = (shop.as_mut(), player.as_mut()) {
            let (pv, wr) = s.take_cloth();
            if let Some(e) = wr {
                crate::cloth::wear(p, e);
                s.cloth_worn = crate::cloth::worn_list(p);
            }
            if let Some(pv) = pv {
                crate::cloth::preview(p, pv);
            }
            if s.cloth_open() {
                game.debug_cam = Some(crate::cloth::front_cam(&game));
                cloth_cam = true;
            } else if cloth_cam {
                game.debug_cam = None;
                cloth_cam = false;
            }
        }
        hud.visible = pause.options.hud && !pause.open;
        if shop.as_ref().is_some_and(|s| s.is_open()) {
            hud.visible = false; // s12 shop12
        }
        hud.set_party(&mission.as_ref().map_or_else(Default::default, |m| m.party35(peds.as_ref()))); // s35 homie35
        hud.build(&game, pause.options.radar_rotates, dt, &mut quads);
        if let Some(m) = mission.as_mut() {
            if !pause.open && !acts.as_ref().is_some_and(|a| a.msg.is_some()) /* s19 play19: activity text on screen -> the story line waits (both used the same spot) */ {
                m.overlay(dt, &mut quads, hud.hud.font_big.as_ref());
            }
        }
        if let Some(a) = acts.as_mut().filter(|_| !pause.open) {
            a.overlay(dt, &mut quads, hud.hud.font_big.as_ref()); // s18 act18
        }
        // crosshair while a gun is out
        if hud.gun().is_some() && !pause.open && pause.options.hud {
            let c = [1.0, 1.0, 1.0, 0.85];
            for (x, y, w, h) in [(238.0, 128.0, 4.0, 1.5), (238.0, 141.0, 4.0, 1.5), (233.0, 135.0, 1.5, 3.0), (246.5, 135.0, 1.5, 3.0)] {
                quads.push(crate::sr_ui::UiQuad::solid(x - 0.0, y - 0.0, w, h, c));
            }
        }
        if pause.options.show_fps && !pause.open {
            if let Some(f) = hud.hud.font_big.as_ref() {
                let fps = if frame_us > 0 { 1_000_000.0 / frame_us as f32 } else { 0.0 };
                let s = renderer.stats;
                // perf meter: where the frame goes on the real PSP (the emulator can't tell)
                use core::fmt::Write as _;
                perf_line.clear(); // s16 act16: no new String per frame
                let line = &mut perf_line;
                let _ = write!(
                    line,
                    "{fps:.1} FPS {:.0}ms | game {:.1} strm {:.1} list {:.1} GE {:.1} | {}k tris {} draws {} tex",
                    frame_us as f32 / 1000.0,
                    update_us as f32 / 1000.0,
                    stream_us as f32 / 1000.0,
                    s.build_us as f32 / 1000.0,
                    s.ge_us as f32 / 1000.0,
                    s.tris / 1000,
                    s.batches,
                    s.tex_binds
                );
                crate::sr_ui::text(&mut quads, f, &perf_line, 6.0, 258.0, 11.0, [1.0, 1.0, 0.6, 1.0], crate::sr_ui::Align::Left);
            }
        }
        if QA {
            if let Some(f) = hud.hud.font_big.as_ref() {
                crate::sr_ui::text(&mut quads, f, "TEST BUILD - scripted, ignores the pad", 6.0, 4.0, 11.0, [1.0, 0.3, 0.3, 1.0], crate::sr_ui::Align::Left);
            }
        }
        if let Some(s) = shop.as_ref() {
            s.build(&mut quads, ui_pak.as_ref(), &hud, &game, pause.open); // s12 shop12
        }
        if !pause.open {
            radio.build(&mut quads, hud.hud.font_big.as_ref()); // s14 radio14: station name
        }
        // s13 int13: store door prompt + fade
        if let (Some(s), Some(name)) = (shop.as_ref(), crate::interior::prompt()) {
            if !pause.open {
                s.build_door(&mut quads, ui_pak.as_ref(), name);
            }
        }
        // s18 save18: save point prompt + "Game Saved"
        if !pause.open {
            if let (Some(s), Some(a)) = (shop.as_ref(), crate::save::prompt()) {
                s.build_prompt(&mut quads, ui_pak.as_ref(), a);
            }
            crate::save::build(&mut quads, hud.hud.font_big.as_ref());
            // s35 homie35: "Press [D-pad up] to rescue the girls."
            if let Some(s) = shop.as_ref().filter(|s| crate::homie35::prompt() && !s.is_open()) {
                s.build_recruit(&mut quads, ui_pak.as_ref());
            }
        }
        let a = crate::interior::fade();
        if a > 0.0 {
            quads.push(crate::sr_ui::UiQuad::solid(0.0, 0.0, 480.0, 272.0, [0.0, 0.0, 0.0, a]));
        }
        if pause.open {
            let f = crate::sr1::forward(game.facing);
            pause.build(&mut quads, [game.player.x, game.player.z], [f.x, f.z]);
        }
        if QA {
            crate::graphics::TOP_DOWN.store((1310..1500).contains(&frame) && !crate::qa33::ON && !crate::qa36::ON && !QA_COLL && !QA_INT && !QA_DRIVE && !QA_WALL /* s20 wall20 */ && !QA_FENCE /* s20 fence20 */ && !QA_LIQ /* s22 liq22 */, core::sync::atomic::Ordering::Relaxed); // s8: not in the mission part (1850+) // s7: not during the peds / car checks
        }
        if tracing {
            psp::alloc_impl::blackbox(b"trace: church update");
        }
        crate::perf16::lap(crate::perf16::HUD); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_CHURCH); // s15 freeze15
        // s10 church10 (s13 int13: freed while in a store)
        if !crate::interior::city_kept() { // s36 perf36: + kept like the city when there is room
            crate::church::update(if crate::interior::inside() { Vec3::new(1.0e5, 0.0, 1.0e5) } else { game.focus() }, &world);
        }
        // s35 build35: moved to another place in one frame (mission start / restart, respawn, load): the city there first,
        // never a street with half its buildings; and never the closed far church round the player
        if !crate::interior::inside() {
            let (at, was) = (game.focus(), focus35);
            let jump = (at.x - was.x).hypot(at.z - was.z) > 40.0;
            if jump || crate::church::missing(at) && frame >= church35 {
                let t0 = unsafe { sceKernelGetSystemTimeWide() };
                church_wait35(&mut world, props.as_mut(), at);
                if jump {
                    city_wait35(&mut world, props.as_mut(), at);
                }
                if crate::church::missing(at) {
                    church35 = frame + 300; // no memory at all: not every frame
                }
                log(&format!("build35 f{frame}: {} to {at:?}: city + church there after {} ms, church missing {}", if jump { "moved" } else { "church" }, (unsafe { sceKernelGetSystemTimeWide() } - t0) / 1000, crate::church::missing(at)));
                last = unsafe { sceKernelGetSystemTimeWide() };
                accumulated = 0;
            }
            focus35 = game.focus();
        }
        // s13 int13: store doors (teleport interiors, interior.rs): Triangle at a door fades out,
        // the city cells go, the store is loaded and drawn alone; walking out fades back to the street
        {
            let allowed = !game.in_car && driving.is_none() && !pause.open && !shop.as_ref().is_some_and(|s| s.is_open()) && !mission.as_ref().is_some_and(|m| m.fighting()) && !hud.wheel_held();
            match crate::interior::tick(dt, game.player, allowed) {
                crate::interior::Step::Enter(d) => {
                    melee.active = None;
                    match crate::interior::enter(&mut world, props.as_mut(), d) {
                        Some((at, facing)) => {
                            while world.stream_fine(at, true) > 0 {}
                            let at = crate::interior::settle_spawn(&world, at);
                            game.teleport(at, facing);
                            while world.stream_fine(game.player, true) > 0 {}
                            if let Some(y) = world.player_ground(at.x, at.z, at.y + 0.5) {
                                game.player.y = y;
                            }
                        }
                        None => int13_restore(&mut world, props.as_mut(), &mut game),
                    }
                    crate::world::ram_log("int13 inside", &world, props.as_ref());
                    last = unsafe { sceKernelGetSystemTimeWide() };
                    accumulated = 0;
                }
                crate::interior::Step::Exit => {
                    if let Some((at, facing)) = crate::interior::leave(game.player) {
                        game.teleport(at, facing);
                    }
                    let t0 = unsafe { sceKernelGetSystemTimeWide() };
                    int13_restore(&mut world, props.as_mut(), &mut game);
                    log(&format!("interior: EXIT at {:?}, city back in {} ms, ground {:?}, fine_at {}", game.player, (unsafe { sceKernelGetSystemTimeWide() } - t0) / 1000, world.player_ground(game.player.x, game.player.z, game.player.y + 0.5), world.fine_at(game.player.x, game.player.z)));
                    crate::world::ram_log("int13 outside", &world, props.as_ref());
                    last = unsafe { sceKernelGetSystemTimeWide() };
                    accumulated = 0;
                }
                crate::interior::Step::None => {}
            }
            if let Some(s) = shop.as_mut() {
                s.interior_only = crate::interior::inside();
            }
        }
        if QA_INT {
            crate::interior::qa_step(frame, &world, &mut game, shop.as_ref().is_some_and(|s| s.is_open()), frame_us); // s13 int13
        }
        if QA {
            if let Some(c) = crate::church::qa_cam(frame) {
                game.debug_cam = c; // s10 church10
            }
        }
        if QA_LINE && (100..420).contains(&frame) {
            game.debug_cam = qa_line_cam(frame); // s13 line13
        }
        if QA_CLOTH {
            crate::cloth::qa_step(frame, &world, &mut game, shop.as_ref(), player.as_ref()); // s17 cloth17 (after the church/line QA cameras)
        }
        // s16 gfx16: QA_GFX spots (player held at the spot, fixed cameras)
        let gfx_qa = if QA_GFX { qa_gfx(frame) } else { None };
        // s22 liq22: liquor store views
        let liq_qa = if QA_LIQ { qa_liq(frame) } else { None };
        if let Some((p, eye, at, _)) = liq_qa.as_ref() {
            game.player = *p;
            game.debug_cam = Some((*eye, *at));
        } else if QA_LIQ && frame == QA_LIQ_END {
            game.debug_cam = None;
        }
        if let Some((p, eye, at, cull, _)) = gfx_qa.as_ref() {
            game.player = *p;
            game.debug_cam = Some((*eye, *at));
            crate::graphics::CULL.store(*cull, core::sync::atomic::Ordering::Relaxed);
        } else if QA_GFX && frame == QA_GFX_END {
            game.debug_cam = None;
            crate::graphics::CULL.store(crate::graphics::CULL_DEFAULT, core::sync::atomic::Ordering::Relaxed);
        }
        // s20 fence20: QA_FENCE raised side camera at t 200..215 of each walk
        if QA_FENCE && (100..QA_FENCE_END).contains(&frame) {
            let (k, t) = ((frame - 100) / QA_FENCE_EACH, (frame - 100) % QA_FENCE_EACH);
            let (a, b) = QA_FENCE_SEGS[k as usize];
            let d = Vec3::new(b[0] - a[0], 0.0, b[1] - a[1]).normalize_or_zero();
            let side = Vec3::new(-d.z, 0.0, d.x);
            game.debug_cam = (350..366).contains(&t).then(|| (game.player + d * 0.6 + side * 4.5 + Vec3::Y * 1.6, game.player + d * 0.9 + Vec3::Y * 0.6));
        }
        // s20 wall20: QA_WALL spots (game camera next to building walls, A/B variants)
        let wall_qa = if QA_WALL { qa_wall(frame) } else { None };
        if let Some((p, yaw, v, car, _)) = wall_qa.as_ref() {
            game.player = *p;
            game.camera_yaw = *yaw;
            game.debug_cam = None;
            crate::graphics::CULL.store(crate::graphics::CULL_DEFAULT, core::sync::atomic::Ordering::Relaxed); // s21 gfx21: v3 was CULL 0 (wall20 done)
            crate::graphics::PIN_OLD.store(*v == 3, core::sync::atomic::Ordering::Relaxed); // s21 gfx21: v3 = new camera without the pinned over-the-head eye
            crate::graphics::CAM_OLD.store(*v == 0 || *v == 2, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::QA_NEAR_CM.store(if *v == 2 { 30 } else { 0 }, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::QA_CAR_CAM.store(*car, core::sync::atomic::Ordering::Relaxed);
        } else if QA_WALL && frame == QA_WALL_END {
            crate::graphics::CULL.store(crate::graphics::CULL_DEFAULT, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::QA_NEAR_CM.store(0, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::QA_CAR_CAM.store(false, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::CAM_OLD.store(false, core::sync::atomic::Ordering::Relaxed);
            crate::graphics::PIN_OLD.store(false, core::sync::atomic::Ordering::Relaxed); // s21 gfx21
        }
        if tracing {
            psp::alloc_impl::blackbox(b"trace: draw start");
        }
        crate::perf16::lap(crate::perf16::CHURCH); // s16 act16
        crate::watchdog::stage(crate::watchdog::S_DRAW); // s15 freeze15
        let int_in = crate::interior::inside(); // s13 int13: in a store only the store + player are drawn
        let shown = renderer.draw(&game, &world, props.as_ref().filter(|_| pause.options.props && !int_in), player.as_mut().filter(|_| !game.in_car), peds.as_mut().filter(|_| !int_in), cars.as_ref().filter(|_| !int_in), Some((&mut ui_draw, ui_pak.as_ref(), quads.as_slice())));
        crate::perf16::lap(crate::perf16::DRAW); // s16 act16
        crate::log35::start(); // s35 look35: from here on log lines are written by their own thread
        crate::perf16::set_mode(game.in_car, int_in); // s35 look35
        crate::perf16::frame(frame, renderer.stats.build_us, renderer.stats.ge_us, renderer.stats.tris, renderer.stats.batches); // s16 act16
        // s30 slow30 (USER HW: ~0.1 fps with nothing in the log): one line per game-loop frame slower than 250 ms (at most
        // SLOW30_MAX lines per boot): where the frame went (perf16 slots), Memory Stick reads since the last frame, RAM.
        {
            let (fdt, sl) = crate::perf16::last_frame();
            let io = (crate::world::IO_READS.load(core::sync::atomic::Ordering::Relaxed), crate::world::IO_BYTES.load(core::sync::atomic::Ordering::Relaxed), crate::world::IO_US.load(core::sync::atomic::Ordering::Relaxed), crate::world::IO_ERRORS.load(core::sync::atomic::Ordering::Relaxed));
            if fdt > 250_000 && fdt <= 1_000_000_000 && slow30_n < SLOW30_MAX && frame > 1 {
                slow30_n += 1;
                let a = crate::world::arena_stats();
                let speed = driving.and_then(|i| cars.as_ref().and_then(|cs| cs.car(i))).map_or(0.0, |c| c.speed);
                log(&format!("slow30 f{frame}: frame {} ms [game {} strm {} pose {} hud {} church {} draw {} end {}] list {} GE {} ms, {} tris {} draws | io +{} reads +{} KiB +{} ms (max read {} ms since boot, errors {}) | view {} gov {} | arena {}/{} KiB compactions {} | free {} KiB largest {} KiB | car {} speed {:.1} at ({:.0},{:.1},{:.0}) mixer {} radio {:?}",
                    fdt / 1000, sl[0] / 1000, sl[1] / 1000, sl[2] / 1000, sl[3] / 1000, sl[4] / 1000, sl[5] / 1000, sl[6] / 1000,
                    renderer.stats.build_us / 1000, renderer.stats.ge_us / 1000, renderer.stats.tris, renderer.stats.batches,
                    io.0.wrapping_sub(slow30_io.0), io.1.wrapping_sub(slow30_io.1) / 1024, io.2.wrapping_sub(slow30_io.2) / 1000,
                    crate::world::IO_MAX_US.load(core::sync::atomic::Ordering::Relaxed) / 1000, io.3,
                    crate::graphics::VIEW_FAR.load(core::sync::atomic::Ordering::Relaxed), crate::graphics::drive_lvl(),
                    a.used / 1024, a.size / 1024, a.compactions,
                    unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024,
                    game.in_car, speed, game.player.x, game.player.y, game.player.z,
                    crate::audio::mixer_loops(), crate::audio::radio_stats()));
            }
            slow30_io = io;
        }
        if tracing {
            log(&format!("trace: draw ok, tris {} draws {} binds {}, frame {} ms, church {:?}", renderer.stats.tris, renderer.stats.batches, renderer.stats.tex_binds, frame_us / 1000, crate::church::stats()));
            if let Some(m) = mission.as_mut() {
                m.trace -= 1;
            }
        }
        // s27 map27: QA radar + pause-map shots after a story map change
        if QA_MAP27 {
            let at = QA_MAP27_AT.load(core::sync::atomic::Ordering::Relaxed);
            let k = QA_MAP27_N.load(core::sync::atomic::Ordering::Relaxed) as usize;
            if at != 0 && (frame == at || (frame == at + 1 && pause.open)) && k < QA_MAP27_SHOTS.len() {
                let p = if frame == at { QA_MAP27_SHOTS[k].0 } else { QA_MAP27_SHOTS[k].1 };
                unsafe { renderer.capture(p, shown) };
                log(&format!("map27 QA shot {p:?} frame {frame}: player {:?} in car {} paused {} | {}", game.player, game.in_car, pause.open, crate::hud::qa_blip_summary()));
            }
        }
        // s35 map35: QA shots
        if let Some(p) = qa35.shot.take().filter(|_| crate::qa35::ON) {
            unsafe { renderer.capture(&p, shown) };
            log(&format!("map35 QA shot {p:?} frame {frame}: player {:?} | {}", game.player, crate::hud::qa_blip_summary()));
        }
        // s28 lc28: lc01 QA shots
        if QA_LC01 {
            if let Some(p) = qa28.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("lc QA shot {p:?} frame {frame}: player {:?} health {:.2} cash {} peds {} (looks {}, mission {}) tris {} draws {} free {} KiB largest {} KiB", game.player, game.health, game.cash, peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s21 story21: vk02 QA shots
        if QA_VK02 {
            if let Some(p) = qa22.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("v2 QA shot {p:?} frame {frame}: player {:?} in car {} health {:.2} cash {} peds {} (looks {}, mission {}) cars {} tris {} draws {} free {} KiB largest {} KiB", game.player, game.in_car, game.health, game.cash, peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len()), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s21 story21: vk01 QA shots
        if QA_VK01 {
            if let Some(p) = qa21.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("vk QA shot {p:?} frame {frame}: player {:?} in car {} health {:.2} cash {} peds {} (looks {}, mission {}) cars {} tris {} draws {} free {} KiB largest {} KiB", game.player, game.in_car, game.health, game.cash, peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len()), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s18 miss18: tss02 QA shots
        if QA_TSS02 {
            if let Some(p) = qa18.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("t2 QA shot {p:?} frame {frame}: player {:?} in car {} health {:.2} cash {} peds {} (looks {}, mission {}) cars {} (traffic {}) tris {} draws {} free {} KiB largest {} KiB", game.player, game.in_car, game.health, game.cash, peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len()), cars.as_ref().map_or(0, |c| c.list.iter().filter(|c| c.traffic.is_some()).count()), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s17 miss17: tss01a QA shots
        if QA_TSS01A || QA_TSS02 /* s18 miss18 */ {
            if let Some(p) = qa17.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("t1a QA shot {p:?} frame {frame}: player {:?} in car {} health {:.2} cash {} peds {} (looks {}, mission {}) cars {} (traffic {}) tris {} draws {} free {} KiB largest {} KiB", game.player, game.in_car, game.health, game.cash, peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len()), cars.as_ref().map_or(0, |c| c.list.iter().filter(|c| c.traffic.is_some()).count()), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s18 act18: activities QA shots
        if QA_ACT {
            if let Some(p) = qa_act.shot.take() {
                unsafe { renderer.capture(p, shown) };
                log(&format!("act QA shot {p:?} frame {frame}: player {:?} in car {} health {:.2} cash {} state {:?} peds {} (looks {}, mission {}) cars {} tris {} draws {} free {} KiB largest {} KiB", game.player, game.in_car, game.health, game.cash, acts.as_ref().map(|a| a.state), peds.as_ref().map_or(0, |p| p.list.len()), peds.as_ref().map_or(0, |p| p.looks()), peds.as_ref().is_some_and(|p| p.mission), cars.as_ref().map_or(0, |c| c.list.len()), renderer.stats.tris, renderer.stats.batches, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        if QA {
            if let Some(p) = crate::church::qa_shot(frame) {
                unsafe { renderer.capture(p, shown) }; // s10 church10
                log(&format!("church QA {p:?} frame {frame}: tris {} draws {} binds {} church {:?} free {} KiB largest {} KiB", renderer.stats.tris, renderer.stats.batches, renderer.stats.tex_binds, crate::church::stats(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s21 gfx21 G1: same-spot A/B before each drive shot: 590 = level 0 (old settings), 596 = level 4, 600 = governor
        if QA_DRIVE && (100..QA_DRIVE_END).contains(&frame) {
            let f = frame % 600;
            crate::graphics::QA_GOV.store(match f { 586..=591 => 1, 592..=597 => 2, _ => 0 }, core::sync::atomic::Ordering::Relaxed);
            if f == 590 || f == 596 || f == 0 {
                let tag = match f { 590 => 'o', 596 => 'm', _ => 'g' };
                if f != 0 {
                    let name = alloc::format!("ms0:/PSP/stilwater-qa-drive{:02}{tag}.bmp\0", frame / 600 + 1);
                    if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                        unsafe { renderer.capture(path, shown) };
                    }
                }
                log(&format!("gfx21 drive {} {tag}: in car {} lvl {} far {} tris {} (fine {} props {} coll {} peds {} cars {}) draws {} binds {} build {} us ge {} us frame {} ms | gfx27 tex {:?}", if f == 0 { frame / 600 } else { frame / 600 + 1 }, game.in_car, crate::graphics::drive_lvl(), crate::graphics::VIEW_FAR.load(core::sync::atomic::Ordering::Relaxed), renderer.stats.tris, renderer.stats.fine_tris, renderer.stats.prop_tris, renderer.stats.coll_tris, renderer.stats.ped_tris, renderer.stats.car_tris, renderer.stats.batches, renderer.stats.tex_binds, renderer.stats.build_us, renderer.stats.ge_us, frame_us / 1000, world.tex_diag)); // s27 gfx27
            }
        }
        // s24 oom24: governor ramp to level 4 + low-RAM ballast (see QA_GOV4 / QA_LOWRAM)
        if QA_GOV4 && (160..QA_DRIVE_END).contains(&frame) {
            crate::graphics::QA_GOV.store(3 + ((frame - 160) / 60).min(3) as u8, core::sync::atomic::Ordering::Relaxed);
        }
        if QA_SLOW30 && (QA_SLOW30_FROM..QA_SLOW30_FROM + 40).contains(&frame) {
            unsafe { sceKernelDelayThread(700_000) }; // s30 slow30 QA: 40 frames of 0.7 s (slow30 + WATCHDOG SLOW lines)
        }
        if QA_SLOW && frame >= 120 {
            unsafe { sceKernelDelayThread(65_000) };
        }
        if QA_LOWRAM && frame >= 150 && frame % 150 == 0 {
            use core::sync::atomic::Ordering::Relaxed;
            for _ in 0..6 {
                let (free, largest) = unsafe { (sceKernelTotalFreeMemSize() as usize, sceKernelMaxFreeMemSize() as usize) };
                if largest <= 480 * 1024 || free < 700 * 1024 {
                    break;
                }
                let take = (largest - 450 * 1024).min(free - 650 * 1024) & !0xfff;
                let id = unsafe { sceKernelAllocPartitionMemory(SceSysMemPartitionId::SceKernelPrimaryUserPartition, &b"oom24qa\0"[0], SceSysMemBlockTypes::Low, take as u32, core::ptr::null_mut()) };
                if id.0 < 0 || take == 0 {
                    break;
                }
                QA_BALLAST_KB.fetch_add((take / 1024) as u32, Relaxed);
            }
            log(&format!("oom24 QA f{frame}: lvl {} in car {} ballast {} KiB, free {} KiB, largest {} KiB", crate::graphics::drive_lvl(), game.in_car, QA_BALLAST_KB.load(Relaxed), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        // s33 car33: route shots
        if QA_CAR33 || QA_DEMO35 || QA_CAM35 {
            let n = QA33_SHOT.swap(0, core::sync::atomic::Ordering::Relaxed);
            if n > 0 {
                let name = alloc::format!("ms0:/PSP/stilwater-qa-car33_{:02}.bmp\0", n - 1);
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
            }
        }
        // s24 ramp24: QA_RAMP shots
        if QA_RAMP && frame >= QA_RAMP_START && ((frame - QA_RAMP_START) / QA_RAMP_EACH) < QA_RAMP_SPOTS.len() as u32 {
            let (k, t) = ((frame - QA_RAMP_START) / QA_RAMP_EACH, (frame - QA_RAMP_START) % QA_RAMP_EACH);
            if t == 150 || t == 285 {
                let name = alloc::format!("ms0:/PSP/stilwater-qa-ramp{k}{}.bmp\0", if t == 150 { 'a' } else { 'b' });
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
            }
        }
        // s16 crash16: drive shots (STILWATER_QA_DRIVE) every 600 frames
        if QA_DRIVE && (100..QA_DRIVE_END).contains(&frame) && frame % 600 == 0 {
            let name = alloc::format!("ms0:/PSP/stilwater-qa-drive{:02}.bmp\0", frame / 600);
            if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                unsafe { renderer.capture(path, shown) };
            }
            log(&format!("drive QA shot {} frame {frame}: in car {} player {:?} tris {} draws {} frame {} ms, free {} KiB, largest {} KiB, arena {:?}", frame / 600, game.in_car, game.player, renderer.stats.tris, renderer.stats.batches, frame_us / 1000, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024, { let a = crate::world::arena_stats(); (a.used / 1024, a.compactions, a.moved_kib) }));
        }
        // s14 hit14: car impact shots (STILWATER_QA_HIT)
        if QA_HIT {
            if let Some(name) = cars.as_ref().and_then(|c| c.qa_shot(frame)) {
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
                log(&format!("hit QA shot {} frame {frame}: tris {} draws {} frame {} ms, free {} KiB, largest {} KiB", name.trim_end_matches('\0'), renderer.stats.tris, renderer.stats.batches, frame_us / 1000, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s20 wall20: QA_WALL shots
        if let Some((p, yaw, v, _, Some(name))) = wall_qa.as_ref() {
            if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                unsafe { renderer.capture(path, shown) };
            }
            let s = renderer.stats;
            let t_cam = unsafe { sceKernelGetSystemTimeWide() };
            let (eye, _) = crate::graphics::Renderer::camera(&game, &world);
            let cam_us = unsafe { sceKernelGetSystemTimeWide() } - t_cam;
            let near_qa = crate::graphics::QA_NEAR_CM.load(core::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
            log(&format!("wall QA {} at {p:?} yaw {yaw:.2} v {v} eye {eye:?} near {:.2} cam {cam_us} us: tris {} (fine {} props {} church {}) draws {} | frame {} ms list {} us GE {} us | free {} KiB largest {} KiB", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), near_qa, s.tris, s.fine_tris, s.prop_tris, s.church_tris, s.batches, frame_us / 1000, s.build_us, s.ge_us, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        // s20 fence20: QA_FENCE shots
        if QA_FENCE && (100..QA_FENCE_END).contains(&frame) {
            let (k, t) = ((frame - 100) / QA_FENCE_EACH, (frame - 100) % QA_FENCE_EACH);
            if t == 345 || t == 362 {
                let name = alloc::format!("ms0:/PSP/stilwater-qa-fence{k}{}.bmp\0", if t == 345 { 'g' } else { 'c' });
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
                let (a, b) = QA_FENCE_SEGS[k as usize];
                let left = Vec2::new(b[0] - game.player.x, b[1] - game.player.z).length();
                let walked = Vec2::new(a[0] - game.player.x, a[1] - game.player.z).length();
                let s = renderer.stats;
                let p300 = Vec2::new(f32::from_bits(QA_FENCE_P[0].load(core::sync::atomic::Ordering::Relaxed)), f32::from_bits(QA_FENCE_P[1].load(core::sync::atomic::Ordering::Relaxed)));
                let stuck = (p300 - Vec2::new(game.player.x, game.player.z)).length() < 0.3;
                log(&format!("fence QA {} seg {k}: player {:?} walked {walked:.1} m, {left:.1} m to target{} | tris {} props {} colliders {} in {} records, draws {} | frame {} ms | free {} KiB largest {} KiB", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), game.player, if left <= 1.0 { " reached" } else if stuck { " BLOCKED" } else { " still moving (time out)" }, s.tris, s.prop_tris, s.coll_tris, s.coll_cells, s.batches, frame_us / 1000, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
                crate::world::ram_log("fence20", &world, props.as_ref());
            }
        }
        // s16 gfx16: QA_GFX shots + draw cost per spot / heading
        if let Some((p, eye, _, Some(name))) = liq_qa.as_ref() {
            if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                unsafe { renderer.capture(path, shown) };
            }
            let s = renderer.stats;
            log(&format!("wall34 cost {}: draws {} binds {} list {} us, marks {:?}, tex pages {:?} streamed", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), s.batches, s.tex_binds, s.build_us, crate::box34::times(), world.texture_slots())); // s34 wall34
            log(&format!("liq22 {} at {p:?} eye {eye:?}: tris {} fine {} props {} colliders {} in {} records, draws {} | frame {} ms | free {} KiB largest {} KiB | gfx27 tex {:?}", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), s.tris, s.fine_tris, s.prop_tris, s.coll_tris, s.coll_cells, s.batches, frame_us / 1000, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024, world.tex_diag));
        }
        if let Some((p, eye, _, cull, Some(name))) = gfx_qa.as_ref() {
            if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                unsafe { renderer.capture(path, shown) };
            }
            let s = renderer.stats;
            if crate::ge36::CENSUS {
                // s36 perf36: the same frame again: o = s35 loops, n = new, l = new + lighter bodies (lod.pak); each list
                // counted, the draw time of each as the best of 4
                let short = name.trim_start_matches("ms0:/PSP/stilwater-qa-").trim_end_matches(".bmp\0");
                let mut best = [u32::MAX; 4];
                for k in 0..16 {
                    let m = [0, 3, 1, 2][k % 4]; // (c = new loops, every piece drawn)
                    crate::ge36::QA_OLD.store(m == 0, core::sync::atomic::Ordering::Relaxed);
                    crate::lod36::QA_FULL.store(m != 2, core::sync::atomic::Ordering::Relaxed);
                    crate::ge36::QA_NOCUT.store(m == 3, core::sync::atomic::Ordering::Relaxed);
                    crate::graphics::SKY_DRIFT.store(777, core::sync::atomic::Ordering::Relaxed);
                    let shown = renderer.draw(&game, &world, props.as_ref().filter(|_| pause.options.props && !int_in), player.as_mut().filter(|_| !game.in_car), peds.as_mut().filter(|_| !int_in), cars.as_ref().filter(|_| !int_in), Some((&mut ui_draw, ui_pak.as_ref(), quads.as_slice())));
                    best[m] = best[m].min(renderer.stats.build_us);
                    if k < 4 {
                        crate::gfx35::fence();
                        unsafe { crate::ge36::census(&format!("{short} {}", ["OLD", "NEW", "LOD", "ALL"][m]), crate::gfx35::last_list()) };
                        if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(alloc::format!("ms0:/PSP/stilwater-qa-{short}{}.bmp\0", ['o', 'n', 'l', 'c'][m]).as_bytes()) {
                            unsafe { renderer.capture(path, shown) };
                        }
                    }
                }
                if short == "gfx212" {
                    use core::sync::atomic::Ordering::Relaxed;
                    use crate::ge36::find;
                    crate::lod36::QA_FULL.store(true, Relaxed);
                    for k in 0..49u32 {
                        find::P.store(if k == 48 { u32::MAX } else { k / 16 }, Relaxed);
                        find::D.store(k % 16, Relaxed);
                        find::N.store(0, Relaxed);
                        find::SAY.store((k == 48) as u32, Relaxed);
                        crate::graphics::SKY_DRIFT.store(777, Relaxed);
                        let shown = renderer.draw(&game, &world, props.as_ref().filter(|_| pause.options.props && !int_in), player.as_mut().filter(|_| !game.in_car), peds.as_mut().filter(|_| !int_in), cars.as_ref().filter(|_| !int_in), Some((&mut ui_draw, ui_pak.as_ref(), quads.as_slice())));
                        if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(alloc::format!("ms0:/PSP/stilwater-qa-find{k:02}.bmp\0").as_bytes()) {
                            unsafe { renderer.capture(path, shown) };
                        }
                    }
                    find::P.store(u32::MAX, Relaxed);
                    find::SAY.store(0, Relaxed);
                }
                crate::lod36::QA_FULL.store(false, core::sync::atomic::Ordering::Relaxed);
                log(&format!("list36 {short}: best list us old {} new {} lod {}, all-frame marks {:?}", best[0], best[1], best[2], crate::box34::times()));
            }
            log(&format!("gfx QA {} at {p:?} eye {eye:?} cull {cull}: tris {} (props {}) draws {} binds {} cells {} | frame {} ms list {} us GE {} us | church {:?} | bld31 {:?} {:?} | free {} KiB largest {} KiB | gfx27 tex {:?}", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), s.tris, s.prop_tris, s.batches, s.tex_binds, s.cells, frame_us / 1000, s.build_us, s.ge_us, crate::church::stats(), crate::walls::stats(), crate::walls::loaded(), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024, world.tex_diag));
            // s18 perf18: triangle breakdown
            log(&format!("perf18 tris {}: total {} fine {} coarse {} props {} church {} player {} peds {} cars {}", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), s.tris, s.fine_tris, s.tris.saturating_sub(s.fine_tris + s.prop_tris + s.church_tris + s.player_tris + s.ped_tris + s.car_tris), s.prop_tris, s.church_tris, s.player_tris, s.ped_tris, s.car_tris));
            log(&format!("wall34 list us {}: cells walls sort city player peds cars hud = {:?}", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), crate::box34::times())); // s34 wall34
            log(&format!("gfx21 coll {}: colliders {} tris in {} records, props {}, draws {}, lod off {}", name.trim_start_matches("ms0:/PSP/").trim_end_matches('\0'), s.coll_tris, s.coll_cells, s.prop_tris, s.batches, crate::world::LOD_QA_OFF.load(core::sync::atomic::Ordering::Relaxed))); // s21 gfx21
        }
        // s13 line13: consecutive-frame road-line shots
        if QA_LINE && qa_line_cam(frame).is_some() {
            let k = match frame { 200..=215 => frame - 200, 300..=315 => frame - 284, _ => frame - 368 };
            let name = alloc::format!("ms0:/PSP/stilwater-qa-line{k:02}.bmp\0");
            if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                unsafe { renderer.capture(path, shown) };
            }
            log(&format!("line QA shot {k} frame {frame}: tris {} draws {} binds {} frame {} ms, eye {:?}", renderer.stats.tris, renderer.stats.batches, renderer.stats.tex_binds, frame_us / 1000, game.debug_cam.map(|c| c.0)));
        }
        // s10 coll10: collision walk shots (mid-way and at the end of each segment)
        if QA_COLL {
            if let Some((i, seg)) = QA_SEGS.iter().enumerate().find(|(_, s)| frame == s.0 + 100 || frame == s.0 + 275) {
                let path = QA_SHOTS[i * 2 + if frame == seg.0 + 100 { 0 } else { 1 }];
                unsafe { renderer.capture(path, shown) };
                log(&format!("coll QA shot {path:?} seg {i} {}: player {:?} tris {} free {} KiB", seg.5, game.player, renderer.stats.tris, unsafe { sceKernelTotalFreeMemSize() } / 1024));
            }
        }
        // s36 play36: shots
        if crate::qa36::ON {
            if let Some(n) = qa36.shot.take() {
                let name = alloc::format!("ms0:/PSP/stilwater-qa-p36_{n:02}.bmp\0");
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
            }
        }
        // s33 walk33: route shots
        if crate::qa33::ON {
            if let Some(n) = qa33.shot.take() {
                let name = alloc::format!("ms0:/PSP/stilwater-qa-walk33_{n:02}.bmp\0");
                if let Ok(path) = core::ffi::CStr::from_bytes_with_nul(name.as_bytes()) {
                    unsafe { renderer.capture(path, shown) };
                }
            }
        }
        // s17 cloth17: clothing route shots (STILWATER_QA_CLOTH)
        if QA_CLOTH {
            if let Some(path) = crate::cloth::qa_shot() {
                unsafe { renderer.capture(path, shown) };
                log(&format!("cloth17 QA shot {path:?} frame {frame}: tris {} draws {} cloth {:?} free {} KiB, largest {} KiB", renderer.stats.tris, renderer.stats.batches, player.as_ref().map(crate::cloth::stats), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s18 save18: save / load route shots (STILWATER_QA_SAVE)
        if let Some(path) = crate::save::qa27_shot() {
            unsafe { renderer.capture(path, shown) }; // s27 save27
            log(&format!("save27 QA shot {path:?} frame {frame}: player {:?} tris {} free {} KiB, largest {} KiB", game.player, renderer.stats.tris, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        if let Some(path) = crate::save::qa_shot(frame, qa_done) {
            unsafe { renderer.capture(path, shown) };
            log(&format!("save18 QA shot {path:?} frame {frame}: player {:?} cash {} tris {} free {} KiB, largest {} KiB", game.player, game.cash, renderer.stats.tris, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        // s12 int12: store interior shots (STILWATER_QA_INT)
        if QA_INT {
            if let Some(path) = crate::interior::qa_shot(frame) {
                unsafe { renderer.capture(path, shown) };
                log(&format!("int QA shot {path:?} frame {frame}: tris {} draws {} binds {} interior {:?} frame {} ms, player {:?} fine_at {}, free {} KiB, largest {} KiB", renderer.stats.tris, renderer.stats.batches, renderer.stats.tex_binds, crate::interior::stats(), frame_us / 1000, game.player, world.fine_at(game.player.x, game.player.z), unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        // s12 traf12: traffic watch shots (STILWATER_QA_TRAFFIC)
        if QA_TRAFFIC && matches!(frame, 300 | 360 | 420 | 500 | 560 | 630 | 740 | 820 | 880) {
            let path = match frame {
                300 => c"ms0:/PSP/stilwater-qa-tr1.bmp",
                360 => c"ms0:/PSP/stilwater-qa-tr2.bmp",
                420 => c"ms0:/PSP/stilwater-qa-tr3.bmp",
                500 => c"ms0:/PSP/stilwater-qa-tr4.bmp",
                560 => c"ms0:/PSP/stilwater-qa-tr5.bmp",
                630 => c"ms0:/PSP/stilwater-qa-tr6.bmp",
                740 => c"ms0:/PSP/stilwater-qa-tr7.bmp",
                820 => c"ms0:/PSP/stilwater-qa-tr8.bmp",
                _ => c"ms0:/PSP/stilwater-qa-tr9.bmp",
            };
            unsafe { renderer.capture(path, shown) };
            log(&format!("traffic QA shot {path:?} frame {frame}: tris {} draws {} frame {} ms update {} us traffic {} us, free {} KiB, largest {} KiB", renderer.stats.tris, renderer.stats.batches, frame_us / 1000, update_us, traffic_us, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        }
        // s14 radio14: radio QA shots (in the car with the station name, after switches, back in)
        if QA_RADIO && matches!(frame, 155 | 302 | 395 | 522 | 793) {
            let path = match frame {
                155 => c"ms0:/PSP/stilwater-qa-radio1.bmp",
                302 => c"ms0:/PSP/stilwater-qa-radio2.bmp",
                395 => c"ms0:/PSP/stilwater-qa-radio3.bmp",
                522 => c"ms0:/PSP/stilwater-qa-radio4.bmp",
                _ => c"ms0:/PSP/stilwater-qa-radio5.bmp",
            };
            unsafe { renderer.capture(path, shown) };
            log(&format!("radio QA shot {path:?} frame {frame}: {}", radio.stats()));
        }
        if QA && matches!(frame, 1565 | 1600 | 1660 | 1695 | 1790) {
            let path = match frame {
                1565 => c"ms0:/PSP/stilwater-car-qa1.bmp",
                1600 => c"ms0:/PSP/stilwater-car-qa2.bmp",
                1660 => c"ms0:/PSP/stilwater-car-qa3.bmp",
                1695 => c"ms0:/PSP/stilwater-car-qa4.bmp",
                _ => c"ms0:/PSP/stilwater-car-qa5.bmp",
            };
            unsafe { renderer.capture(path, shown) };
        }
        // s8 QA: mission shots (marker, fight with the spectators, later fight, complete)
        if QA {
            let mf = mission.as_ref().map_or(0, |m| if m.fighting() { m.frames } else { 0 });
            let path = if frame == 3 {
                Some(c"ms0:/PSP/stilwater-qa-spawn.bmp") // s11 miss11: the new-game start
            } else if frame == 420 {
                Some(c"ms0:/PSP/stilwater-qa-help.bmp") // s11 miss11: 'Go meet the Saints' (6 s)
            } else if frame == 1858 {
                Some(c"ms0:/PSP/stilwater-qa-m1.bmp")
            } else if mf == 150 {
                Some(c"ms0:/PSP/stilwater-qa-m2.bmp")
            } else if mf == 300 {
                Some(c"ms0:/PSP/stilwater-qa-m6.bmp")
            } else if mf == 700 {
                Some(c"ms0:/PSP/stilwater-qa-m3.bmp")
            } else if qa_done.is_some_and(|d| frame == d + 30) {
                Some(c"ms0:/PSP/stilwater-qa-m4.bmp")
            } else if qa_done.is_some_and(|d| frame == d + 200) {
                Some(c"ms0:/PSP/stilwater-qa-m5.bmp")
            } else {
                None
            };
            if let Some(path) = path {
                unsafe { renderer.capture(path, shown) };
                log(&format!("mission QA shot {path:?} frame {frame}: state {:?} health {:.2} cash {} player {:?} tris {} free {} KiB", mission.as_ref().map(|m| m.state), game.health, game.cash, game.player, renderer.stats.tris, unsafe { sceKernelTotalFreeMemSize() } / 1024));
            }
        }
        if QA_SHOP {
            if let Some(p) = crate::shop::qa_shot(frame) {
                unsafe { renderer.capture(p, shown) }; // s12 shop12
                log(&format!("shop12 QA shot {p:?} f{frame}: cash {} health {:.2} owned {:?} ammo {:?} selected {:?} free {} KiB largest {} KiB", game.cash, game.health, hud.owned, hud.ammo, hud.selected, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
            }
        }
        if QA && (frame == 1505 || frame == 1525) {
            let path = if frame == 1505 { c"ms0:/PSP/stilwater-peds-qa1.bmp" } else { c"ms0:/PSP/stilwater-peds-qa2.bmp" };
            unsafe { renderer.capture(path, shown) };
        }
        let skin_us = unsafe { sceKernelGetSystemTimeWide() } - skin_t0;
        frame += 1;
        crate::watchdog::stage(crate::watchdog::S_LOOP_END); // s15 freeze15
        crate::watchdog::frame(frame_us.clamp(0, u32::MAX as i64) as u32, mission.as_ref().map_or(0, |m| (match m.state { crate::mission::State::Ready => 1, crate::mission::State::Fight => 2, _ => 3 }) | (m.frames.min(0xff_ffff) << 8))); // s15 freeze15
        if (QA && frame % 150 == 0) || frame % 900 == 0 {
            crate::world::ram_log(&format!("f{frame}"), &world, props.as_ref()); // s12 ram12
        }
        // s9 (coord9): black box for freezes on the user's PSP - memory + state every ~15 s
        // (an out-of-memory or a panic is logged by the vendored psp crate, then the game exits)
        if frame % 900 == 0 {
            log(&format!(
                "heartbeat f{frame}: free {} KiB, largest {} KiB, pools {} KiB, mission {:?}, in car {}, player {:?}, fine {:?}, list peak {} KiB, frame {} ms, kernel blocks {} (peak {}, allocs {}), io {} reads {} KiB {} ms max {} ms errors {}", // s30 slow30: io
                unsafe { sceKernelTotalFreeMemSize() } / 1024,
                unsafe { sceKernelMaxFreeMemSize() } / 1024,
                unsafe { psp::alloc_impl::POOL_BYTES } / 1024,
                mission.as_ref().map(|m| m.state),
                game.in_car,
                game.player,
                world.fine_stats(),
                crate::watchdog::list_peak() / 1024, // s15 freeze15
                frame_us / 1000,
                psp::alloc_impl::LIVE_BLOCKS.load(core::sync::atomic::Ordering::Relaxed), // s15 freeze15
                psp::alloc_impl::PEAK_BLOCKS.load(core::sync::atomic::Ordering::Relaxed),
                psp::alloc_impl::ALLOCS.load(core::sync::atomic::Ordering::Relaxed),
                crate::world::IO_READS.load(core::sync::atomic::Ordering::Relaxed),
                crate::world::IO_BYTES.load(core::sync::atomic::Ordering::Relaxed) / 1024,
                crate::world::IO_US.load(core::sync::atomic::Ordering::Relaxed) / 1000,
                crate::world::IO_MAX_US.load(core::sync::atomic::Ordering::Relaxed) / 1000,
                crate::world::IO_ERRORS.load(core::sync::atomic::Ordering::Relaxed)
            ));
        }
        if frame % 900 == 0 || (game.in_car && frame % 150 == 0) {
            // s16 crash16: FPU flags (invalid / div-by-zero / overflow happened since the last line; were fatal traps before s16) + in-car breadcrumb
            let f = crate::watchdog::fpu_take_flags();
            crate::watchdog::crumb(&format!("fpu flags {} (since boot {}), in car {}, player {:?}, frame {} ms", crate::watchdog::fpu_flag_text(f), crate::watchdog::fpu_flag_text(crate::watchdog::fpu_seen()), game.in_car, game.player, frame_us / 1000));
        }
        if QA && frame % 900 == 0 {
            log(&format!("allocs per stage (last 900 frames): {}", crate::watchdog::take_profile())); // s15 freeze15
        }
        if QA {
            let shot = match frame {
                26 => Some(c"ms0:/PSP/stilwater-qa21.bmp"),
                40 => Some(c"ms0:/PSP/stilwater-qa22.bmp"),
                55 => Some(c"ms0:/PSP/stilwater-qa23.bmp"),
                78 => Some(c"ms0:/PSP/stilwater-qa24.bmp"),
                636 => Some(c"ms0:/PSP/stilwater-qa25.bmp"),
                649 => Some(c"ms0:/PSP/stilwater-qa26.bmp"),
                80 => Some(c"ms0:/PSP/stilwater-qa1.bmp"),
                150 => Some(c"ms0:/PSP/stilwater-qa2.bmp"),
                240 => Some(c"ms0:/PSP/stilwater-qa3.bmp"),
                310 => Some(c"ms0:/PSP/stilwater-qa4.bmp"),
                345 => Some(c"ms0:/PSP/stilwater-qa5.bmp"),
                480 => Some(c"ms0:/PSP/stilwater-qa6.bmp"),
                575 => Some(c"ms0:/PSP/stilwater-qa7.bmp"),
                615 => Some(c"ms0:/PSP/stilwater-qa20.bmp"),
                650 => Some(c"ms0:/PSP/stilwater-qa8.bmp"),
                745 => Some(c"ms0:/PSP/stilwater-qa9.bmp"),
                800 => Some(c"ms0:/PSP/stilwater-qa10.bmp"),
                870 => Some(c"ms0:/PSP/stilwater-qa11.bmp"),
                960 => Some(c"ms0:/PSP/stilwater-qa12.bmp"),
                1040 => Some(c"ms0:/PSP/stilwater-qa13.bmp"),
                1090 => Some(c"ms0:/PSP/stilwater-qa14.bmp"),
                1140 => Some(c"ms0:/PSP/stilwater-qa15.bmp"),
                1190 => Some(c"ms0:/PSP/stilwater-qa16.bmp"),
                1240 => Some(c"ms0:/PSP/stilwater-qa17.bmp"),
                1290 => Some(c"ms0:/PSP/stilwater-qa18.bmp"),
                1330 => Some(c"ms0:/PSP/stilwater-qa19.bmp"),
                _ => None,
            };
            if QA {
                // close-up of the right hand at shot 20 (frame 615): is the gun in it?
                game.debug_cam = None;
                if (612..=616).contains(&frame) {
                    if let Some(h) = player.as_ref().and_then(|p| p.hand()) {
                        let hp = (crate::graphics::Renderer::player_model(&game) * h).w_axis.truncate();
                        let rt = crate::sr1::right(crate::sr1::forward(game.camera_yaw));
                        game.debug_cam = Some((hp + rt * 0.9 + Vec3::Y * 0.25 - crate::sr1::forward(game.camera_yaw) * 0.3, hp));
                    }
                }
            }
            if QA && frame == 615 {
                if let Some(p) = player.as_ref() {
                    let model = crate::graphics::Renderer::player_model(&game);
                    log(&format!(
                        "gun: weapons {} equipped {:?} hand {:?} upper {:?} | {:?}",
                        p.weapons.len(),
                        p.equipped.map(|i| (&p.weapons[i].name, p.weapons[i].idx_count, p.weapons[i].vert_off, p.weapons[i].tex, p.weapons[i].muzzle)),
                        p.hand().map(|h| (model * h).w_axis),
                        p.upper_clip().map(|c| &p.clips[c].name),
                        game.player
                    ));
                }
            }
            if let Some(path) = shot {
                unsafe { renderer.capture(path, shown) };
                let s = renderer.stats;
                log(&format!(
                    "frame {frame}: melee {:?} fx {} | hud quads {}, weapon {:?}, paused {} | clip {} t {:.2} state {} | pose (CPU) {} us, pose+draw+vsync {} us | {:.1} ms, cells {}, batches {}, tris {} (props {}), tex binds {}, player {:?}, streamed {} KiB, props streamed {} KiB, tex cached {}, height {} KiB, free {} KiB",
                    melee.active.as_ref().and_then(|a| player.as_ref().map(|p| (p.melee[a.mv].name.clone(), (a.t * 100.0) as u32))),
                    fx.len(),
                    quads.len(),
                    hud.weapon(),
                    pause.open,
                    game.anim,
                    game.anim_time,
                    game.state,
                    pose_us,
                    skin_us,
                    frame_us as f32 / 1000.0,
                    s.cells,
                    s.batches,
                    s.tris,
                    s.prop_tris,
                    s.tex_binds,
                    game.player,
                    world.streamed_bytes / 1024,
                    props.as_ref().map_or(0, |p| p.streamed_bytes / 1024),
                    world.tex_loaded,
                    world.height_bytes() / 1024,
                    unsafe { sceKernelTotalFreeMemSize() } / 1024
                ));
            }
        }
    }
}

/// QA route (STILWATER_QA_BITMAP builds): stand, walk, run, sprint, jump, turn the
/// camera, then open the weapon wheel (R + nub to 1 o'clock = Pistol), release,
/// pause (map), R to HELP, R to OPTIONS, down, resume.
/// s13 int13: the default QA route's teleports / cameras (cars 1560, mission 1850+, peds cam
/// 1500) wait while the STILWATER_QA_INT store cycles run (they take ~QA_END frames).
fn qa_main(frame: u32) -> bool {
    !(QA_INT && frame < crate::interior::QA_END) && !(QA_DRIVE && frame < QA_DRIVE_END) /* s16 crash16 */ && !(QA_CLOTH && frame < crate::cloth::QA_END) // s17 cloth17
        && !(QA_ACT && frame >= crate::activity::QA_START) // s18 act18
        && !(QA_WALL && frame < QA_WALL_END) // s20 wall20
        && !(QA_FENCE && frame < QA_FENCE_END) // s20 fence20
        && !(QA_LIQ && frame < QA_LIQ_END + 200) // s22 liq22
        && !crate::save::QA_SAVE27 // s27 save27
        && !crate::qa33::ON // s33 walk33
        && !crate::qa35::ON // s35 map35
        && !crate::qa36::ON // s36 play36
        && !crate::save::QA_LOAD // s35 map35: a loaded game: the default new-game route would teleport the player about
        && !((QA_VK01 || QA_VK02) && frame >= 1800) // s21 story21: the vk routes own the run (j21507: the f1850 mission teleport pulled the player out of Aisha's car)
}

/// s35 build35: every city and props cell round `at` (at most 200 passes), nothing drawn meanwhile.
fn city_wait35(world: &mut World, mut props: Option<&mut World>, at: Vec3) {
    // s36 perf36: sharp textures only within 40 m before the picture (STILWATER_PERF36_IO_OLD build: all within 110 m)
    let limit = if option_env!("STILWATER_PERF36_IO_OLD").is_some() { u32::MAX } else { 40 * 16 };
    crate::world::TEX_LIMIT.store(limit, core::sync::atomic::Ordering::Relaxed);
    for _ in 0..200 {
        let a = world.stream(at, STREAM_RADIUS, 8);
        let b = props.as_mut().map_or(0, |p| p.stream(at, PROP_RADIUS, 8));
        if a + b == 0 {
            break;
        }
    }
    crate::world::TEX_LIMIT.store(u32::MAX, core::sync::atomic::Ordering::Relaxed);
    crate::world::ram_log("build35 city", world, props.as_deref());
}

/// s35 build35: the player stands at the church: church.pak read to the end before the next picture. Far cells give way first,
/// then nearer ones (church.rs `hurry`); the cells dropped for it are freed by a stream pass.
fn church_wait35(world: &mut World, mut props: Option<&mut World>, at: Vec3) {
    if !crate::church::missing(at) {
        return;
    }
    let mut n = 0u32;
    while crate::church::missing(at) && n < 80 {
        crate::church::hurry(Some(n));
        crate::church::update(at, world);
        if n % 4 == 3 {
            world.stream(at, STREAM_RADIUS, 1);
            if let Some(p) = props.as_mut() {
                p.stream(at, PROP_RADIUS, 1);
            }
        }
        n += 1;
    }
    crate::church::hurry(None);
    log(&format!("build35: church.pak {} after {n} steps", if crate::church::missing(at) { "NOT ready" } else { "ready" }));
}

/// s13 int13: back on the street after a store: city + props cells, height and fine tiles round
/// the player (like the boot), before the fade-in: no falling through an empty street.
fn int13_restore(world: &mut World, mut props: Option<&mut World>, game: &mut Game) {
    crate::church::update(game.focus(), world);
    church_wait35(world, props.as_deref_mut(), game.focus()); // s35 build35
    // city and props in turns (small budgets): the arena dooms the farther cells of either for
    // nearer ones, each pak frees its doomed cells at its next pass -> near cells of both come in
    city_wait35(world, props.as_deref_mut(), game.focus());
    while world.stream_fine(game.player, true) > 0 {}
    if let Some(y) = world.player_ground(game.player.x, game.player.z, game.player.y + 0.5) {
        game.player.y = y;
    }
}

fn qa_input(f: u32) -> (CtrlButtons, Vec2) {
    let mut b = CtrlButtons::empty();
    let stick = match f {
        0..=90 => Vec2::ZERO,
        91..=170 => Vec2::new(0.0, -0.45),
        171..=500 => Vec2::new(0.0, -1.0),
        540..=600 => Vec2::new(0.7, -0.7),
        1640..=1680 => Vec2::new(0.6, 0.0),
        _ => Vec2::ZERO,
    };
    if (261..=500).contains(&f) {
        b |= CtrlButtons::CROSS;
    }
    // fists before the walk: punch combo (Triangle x3), then a kick (D-pad down)
    if f == 20 || f == 34 || f == 48 {
        b |= CtrlButtons::TRIANGLE;
    }
    if f == 72 {
        b |= CtrlButtons::DOWN;
    }
    if f == 330 {
        b |= CtrlButtons::SQUARE;
    }
    if (420..470).contains(&f) {
        b |= CtrlButtons::RIGHT;
    }
    if (520..=600).contains(&f) {
        b |= CtrlButtons::RTRIGGER;
    }
    if f == 700 || f == 900 {
        b |= CtrlButtons::START;
    }
    if (730..=745).contains(&f) {
        b |= CtrlButtons::UP; // zoom the pause map in
    }
    if f == 770 || f == 830 {
        b |= CtrlButtons::RTRIGGER;
    }
    if f == 850 {
        b |= CtrlButtons::DOWN;
    }
    // fire the pistol (equipped at 600) right before shot 8 (frame 650)
    // s7 cars: get in (1570), gas, steer right, brake, get out (1760)
    if f == 1570 || f == 1760 {
        b |= CtrlButtons::TRIANGLE;
    }
    if (1580..1700).contains(&f) {
        b |= CtrlButtons::CROSS;
    }
    if (1700..1755).contains(&f) {
        b |= CtrlButtons::SQUARE;
    }
    if f == 620 || f == 635 || f == 648 {
        b |= CtrlButtons::TRIANGLE;
    }
    if (606..=660).contains(&f) {
        b |= CtrlButtons::LTRIGGER; // aim
    }
    // look all round (props / graveyard check): 6 views, ~60 deg apart
    if (1000..1290).contains(&f) && (f - 1000) % 50 < 18 {
        b |= CtrlButtons::RIGHT;
    }
    (b, stick)
}

/// s8 QA route, mission part (1850+): stand, walk into the marker, then fight: Triangle when
/// a thug is within reach (the soft lock turns to it), otherwise wait for them.
fn qa_mission(f: u32, m: Option<&crate::mission::Mission>, peds: Option<&crate::peds::Peds>, game: &Game) -> (CtrlButtons, Vec2) {
    let mut b = CtrlButtons::empty();
    let Some(m) = m else { return (b, Vec2::ZERO) };
    match m.state {
        crate::mission::State::Ready if f > 1860 => (b, Vec2::new(0.0, -0.55)),
        crate::mission::State::Fight if QA_LEASH && m.tries <= 3 => {
            // s11: run out of the graveyard by the west gate (coll10 sim path) until the leash fails
            let p = game.player;
            let to = if p.x > 726.0 && p.z > 100.0 {
                Vec3::new(727.3, 0.0, 97.4)
            } else if p.x > 720.5 && p.z < 106.0 {
                Vec3::new(719.9, 0.0, 107.0)
            } else if p.x > 713.0 {
                Vec3::new(711.0, 0.0, 105.0)
            } else {
                Vec3::new(680.0, 0.0, 106.0)
            };
            let w = Vec3::new(to.x - p.x, 0.0, to.z - p.z).normalize_or_zero();
            let view = crate::sr1::forward(game.camera_yaw);
            (CtrlButtons::CROSS, Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view)))
        }
        crate::mission::State::Fight => {
            // STILWATER_QA_LOSE builds: never punch back (the beaten path: tss01_scene02)
            let lose = option_env!("STILWATER_QA_LOSE").is_some();
            let near = peds.and_then(|p| p.nearest_enemy(game.player, 1.8)).is_some();
            if near && f % 12 == 0 && !lose {
                b |= CtrlButtons::TRIANGLE;
            }
            // nobody in reach: walk to the nearest attacking thug (camera-relative stick)
            let target = peds.and_then(|p| p.enemies().min_by(|a, c| a.distance(game.player).total_cmp(&c.distance(game.player))));
            let stick = match target {
                Some(t) if !near && t.distance(game.player) > 2.5 => {
                    let w = Vec3::new(t.x - game.player.x, 0.0, t.z - game.player.z).normalize_or_zero();
                    let view = crate::sr1::forward(game.camera_yaw);
                    Vec2::new(w.dot(crate::sr1::right(view)), -w.dot(view)) * 0.6
                }
                _ => Vec2::ZERO,
            };
            (b, stick)
        }
        _ => (b, Vec2::ZERO),
    }
}

/// s10 coll10 QA_COLL segments: (start frame, from x, z, to x, z, what). Paths from the python
/// sim on the retail collision (_engine_scratch/psp/s10/coll): open in the fine map, blocked
/// in the old 2 m map.
const QA_SEGS: [(u32, f32, f32, f32, f32, &str); 5] = [
    (100, 707.6, 103.4, 719.0, 108.2, "west graveyard gate, in"),
    (380, 737.9, 118.0, 747.3, 121.2, "east graveyard gate, out"),
    (660, 727.26, 97.44, 719.95, 106.96, "between the gravestone rows (west)"),
    (940, 747.61, 106.91, 743.01, 118.0, "between the gravestone rows (east)"),
    (1220, 730.25, 68.9, 738.2, 72.7, "church front steps + door, inside"),
];
const QA_SHOTS: [&core::ffi::CStr; 10] = [
    c"ms0:/PSP/stilwater-coll-0a.bmp",
    c"ms0:/PSP/stilwater-coll-0b.bmp",
    c"ms0:/PSP/stilwater-coll-1a.bmp",
    c"ms0:/PSP/stilwater-coll-1b.bmp",
    c"ms0:/PSP/stilwater-coll-2a.bmp",
    c"ms0:/PSP/stilwater-coll-2b.bmp",
    c"ms0:/PSP/stilwater-coll-3a.bmp",
    c"ms0:/PSP/stilwater-coll-3b.bmp",
    c"ms0:/PSP/stilwater-coll-4a.bmp",
    c"ms0:/PSP/stilwater-coll-4b.bmp",
];
