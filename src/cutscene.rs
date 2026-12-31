// SPDX-License-Identifier: Apache-2.0
//! s8 (cine8): in-game cutscenes (tss01_scene01 / 02 / 03, ...) as pre-rendered SWP1 videos
//! with their retail soundtrack (`fe/<name>.swp` + `fe/<name>.pcm`, made like tss_intro:
//! desktop `--cutscene <name> --cs-times` renders -> tools/video/make_cutscene.py; audio =
//! psp-pack fe-audio, the CUTSCENES bank stems mixed to mono 22050 Hz).
//!
//! `play` is blocking and runs while the city is loaded: it only needs the video buffers
//! (~0.3 MB for 480x212) and frees them before it returns. The stream that played before
//! (the city ambience) is restarted afterwards. Start or Cross skips (after 0.5 s; a button
//! that is already held when the cutscene starts does not count until released).

use alloc::format;
use psp::sys::*;

use crate::frontend::log;
use crate::graphics::Renderer;
use crate::video::Video;

// s11 cine11: real-time cutscenes (cs/<name>.pak) - the video below is the fallback.
mod rt;

/// s11 cine11: what the real-time player draws in (set by the caller around the mission's
/// cutscene calls; the pointers are only used inside `play`).
pub struct Scene {
    world: *const crate::world::World,
    props: *const crate::world::World,
    player: *mut crate::player::Player,
    ui: *const crate::ui::UiPak,
    /// s15 cine15: set by set_scene_mut: rt may stream city / props round the camera (radii in m; 0 = never)
    stream_r: f32,
    prop_r: f32,
}

struct Slot(core::cell::UnsafeCell<Option<Scene>>);
unsafe impl Sync for Slot {}
static SCENE: Slot = Slot(core::cell::UnsafeCell::new(None));

/// s11 cine11: register the loaded city / props / in-game player / hud.pak for the next `play`.
pub fn set_scene(world: &crate::world::World, props: Option<&crate::world::World>, player: Option<&mut crate::player::Player>, ui: Option<&crate::ui::UiPak>) {
    let sc = Scene {
        world,
        props: props.map_or(core::ptr::null(), |p| p as *const _),
        player: player.map_or(core::ptr::null_mut(), |p| p as *mut _),
        ui: ui.map_or(core::ptr::null(), |u| u as *const _),
        stream_r: 0.0,
        prop_r: 0.0,
    };
    unsafe { *SCENE.0.get() = Some(sc) };
}

/// s15 cine15 (USER: background 'just a skybox'): like set_scene, but the caller hands over the city and props
/// MUTABLY for the duration of `play` (it must not touch them until clear_scene), so the real-time player streams
/// cells round the cutscene camera (each frame + the next shot ahead of every cut) within these radii.
pub fn set_scene_mut(world: &mut crate::world::World, props: Option<&mut crate::world::World>, player: Option<&mut crate::player::Player>, ui: Option<&crate::ui::UiPak>, stream_r: f32, prop_r: f32) {
    let sc = Scene {
        world,
        props: props.map_or(core::ptr::null(), |p| p as *mut _ as *const _),
        player: player.map_or(core::ptr::null_mut(), |p| p as *mut _),
        ui: ui.map_or(core::ptr::null(), |u| u as *const _),
        stream_r,
        prop_r,
    };
    unsafe { *SCENE.0.get() = Some(sc) };
}

// CINE11_RT_OFF (until the first cine11 build compiles rt.rs)
fn rt_play(_r: &mut Renderer, _n: &str, _s: &Scene) -> Option<bool> {
    None
}

/// s15 cine15: true when `cs/<name>.pak` is a readable SWCS v2 pak (real time will be tried; the caller
/// then plays it in the loaded city, e.g. tss_intro after props.pak instead of before stilwater.pak).
pub fn has_rt(name: &str) -> bool {
    rt::centre(name).is_some()
}

/// s15 cine15: where `cs/<name>.pak` plays (stream the city + props round it before `play`).
pub fn centre(name: &str) -> Option<glam::Vec3> {
    rt::centre(name)
}

/// s11 cine11: forget the registered scene (call after the mission's cutscene calls).
pub fn clear_scene() {
    unsafe { *SCENE.0.get() = None };
}

const QA: bool = option_env!("STILWATER_QA_BITMAP").is_some();
/// RAM kept free on top of the video buffers (GE lists, audio, the game's own small allocations).
const RESERVE: usize = 96 * 1024;
/// QA builds: skip after this many display frames (~7 s) so the scripted route goes on.
const QA_SKIP_FRAME: u32 = 420;

fn free_kib() -> (usize, usize) {
    unsafe { (sceKernelTotalFreeMemSize() / 1024, sceKernelMaxFreeMemSize() / 1024) }
}

fn now_us() -> u64 {
    unsafe { sceKernelGetSystemTimeWide() as u64 }
}

fn buttons() -> CtrlButtons {
    let mut pad = SceCtrlData::default();
    unsafe { sceCtrlPeekBufferPositive(&mut pad, 1) };
    pad.buttons
}

/// Play `fe/<name>.swp` with `fe/<name>.pcm`. Returns false (and draws nothing) when the video
/// is missing or does not fit in RAM; true when it played (to the end or skipped).
pub fn play(renderer: &mut Renderer, name: &str) -> bool {
    // s15 cine15: QA only (env STILWATER_QA_CSALL at build): after scene01 also play scene02 + scene03 here (the
    // QA fight route can deadlock before the closing scenes; RAM state = mission actors not loaded, as in finish())
    static CSALL_DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if QA && option_env!("STILWATER_QA_CSALL").is_some() && name == "tss01_scene01" && !CSALL_DONE.swap(true, core::sync::atomic::Ordering::Relaxed) {
        let r = play(renderer, name);
        for n in ["tss01_scene02", "tss01_scene03", "tss_main_story_intro"].into_iter().take(if option_env!("STILWATER_QA_CS31AB").is_some() { 3 } else { 2 }) {
            let ok = play(renderer, n);
            log(&format!("cutscene QA_CSALL: {n} played {ok}"));
        }
        return r;
    }
    // s11 cine11: real time first (cs/<name>.pak + a registered scene + RAM), else the video
    if let Some(sc) = unsafe { (*SCENE.0.get()).as_ref() } {
        let (fa, ma) = free_kib();
        if let Some(played) = rt::play(renderer, name, sc) {
            let (fb, mb) = free_kib();
            log(&format!("cutscene {name}: real-time done, free {fb} KiB (largest {mb} KiB) (before {fa} / {ma})"));
            return played;
        }
        log(&format!("cutscene {name}: real-time not available, trying the video"));
    } else {
        log(&format!("cutscene {name}: no scene registered (set_scene), video"));
    }
    let (f0, m0) = free_kib();
    log(&format!("cutscene {name}: start, free {f0} KiB (largest {m0} KiB)"));
    let resume = crate::audio::current_stream();
    let played = {
        let Some(mut v) = Video::open_within(&format!("fe/{name}.swp"), RESERVE) else {
            log(&format!("cutscene {name}: fe/{name}.swp missing or no RAM - skipped"));
            return false;
        };
        let audio_ok = crate::audio::init();
        crate::audio::set_stream_volume(1.0);
        crate::audio::play_stream(&format!("fe/{name}.pcm"), false);
        let (f1, m1) = free_kib();
        log(&format!("cutscene {name}: {} frames {}x{} @ {:.1} fps, playing, free {f1} KiB (largest {m1} KiB), audio {audio_ok}", v.frames, v.w, v.h, 1e6 / v.frame_us.max(1) as f32));
        let t0 = now_us();
        let mut prev = buttons();
        let mut frames = 0u32;
        let mut late = 0u32;
        let mut decode_max = 0u64;
        let mut shot = 0u32;
        loop {
            let held = if QA { CtrlButtons::empty() } else { buttons() };
            let pressed = held & !prev;
            prev = held;
            let wall = now_us() - t0;
            let samples = crate::audio::stream_samples() as u64;
            let audio = samples * 1_000_000 / crate::audio::RATE as u64;
            // the soundtrack is the clock; the system clock until it starts (or without audio)
            // s9 (coord9, USER: freezes in the first mission): if the soundtrack stalls (Memory
            // Stick busy, audio thread starved) the video used to wait on it forever; never let
            // the clock fall more than 1.5 s behind the wall clock
            let clock = if samples > 0 || (audio_ok && wall < 1_000_000 && !crate::audio::stream_finished()) { audio.max(wall.saturating_sub(1_500_000)) } else { wall };
            let skip = (pressed.contains(CtrlButtons::START) || pressed.contains(CtrlButtons::CROSS)) && wall > 500_000;
            if skip || (QA && frames == QA_SKIP_FRAME) {
                log(&format!("cutscene {name}: skipped at {:.2} s", clock as f32 / 1e6));
                break;
            }
            if clock >= v.duration_us() || wall > v.duration_us() + 3_000_000 || (crate::audio::stream_finished() && wall > v.duration_us() + 2_000_000) {
                log(&format!("cutscene {name}: ended at {:.2} s", clock as f32 / 1e6));
                break;
            }
            let target = v.frame_at(clock);
            if target as i32 > v.cur + 1 {
                late += 1;
            }
            let t_dec = now_us();
            v.seek(target, 3);
            decode_max = decode_max.max(now_us() - t_dec);
            let y = ((272 - v.h.min(272)) / 2) as f32;
            let shown = renderer.frame_2d(0xff00_0000, || unsafe { v.draw(0.0, y, 1.0, 0xffff_ffff) });
            unsafe { sceDisplayWaitVblankStart() };
            frames += 1;
            if QA && (frames == 120 || frames == 300) {
                shot += 1;
                let (f, m) = free_kib();
                log(&format!("cutscene {name}: frame {} at {:.2} s (audio {:.2} s), late {late}, decode max {decode_max} us, read {} KiB, errors {}, free {f} KiB (largest {m} KiB)", v.cur, clock as f32 / 1e6, audio as f32 / 1e6, v.bytes_read / 1024, v.errors));
                let path = format!("ms0:/PSP/stilwater-qa-cs-{name}-{shot}.bmp\0");
                if let Ok(c) = core::ffi::CStr::from_bytes_with_nul(path.as_bytes()) {
                    unsafe { renderer.capture(c, shown) };
                }
                decode_max = 0;
            }
        }
        crate::audio::stop_stream();
        log(&format!("cutscene {name}: {frames} display frames, last video frame {}/{}, late {late}, read {} KiB, errors {}", v.cur, v.frames, v.bytes_read / 1024, v.errors));
        true
        // `v` (all video buffers) is dropped here
    };
    if let Some((path, true)) = resume {
        crate::audio::play_stream(&path, true);
    }
    let (f2, m2) = free_kib();
    log(&format!("cutscene {name}: done, free {f2} KiB (largest {m2} KiB) (before {f0} / {m0})"));
    played
}
