// SPDX-License-Identifier: Apache-2.0
//! s35 homie35: the recruit button for mission followers + their portraits at the health / weapon ring.
//! (USER: "we can't recruit the ladies that are supposed to follow us", "I need the faces to show up next to the hud in the
//! right corner at least, when a homie is following".)
//!
//! Retail (desktop recruit167.rs / homie30.md, VERIFIED there): D-pad up = recruit; ONE press recruits everyone recruitable in
//! range, nearest first; SFX_RECRUIT_WHISTLE on the press; portrait = follower_heads.xtbl [persona of the character] ->
//! hud_sheet_11 cell, no row -> recruit_wb_f_asian; an empty circle for every free slot (vk01's lua allows 3).
//! PSP: D-pad up stays 'camera behind the player' while nobody can be recruited. The sheet is part of hud.pak since s5, so the
//! faces cost no pak change and no RAM. The party is read from the mission state every frame (Mission::party35): no second
//! list that could go stale after a win, a fail, a retry or LOAD.
//! NOT here: free-roam recruiting (not asked for). In free roam retail shows one empty circle after tss01; it can't be filled on
//! the PSP, so it is not drawn.
//! GUESSED: range 6 m (like the desktop), 9 m from a car.

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::Relaxed};
use glam::Vec3;
use psp::sys::CtrlButtons;

const RANGE: f32 = 6.0;
const RANGE_CAR: f32 = 9.0;

pub const TROY: &str = "recruit_story_troy"; // SP_TROY
pub const JULIUS: &str = "recruit_story_julius"; // SP_JULIUS
pub const AISHA: &str = "recruit_story_aisha"; // SP_AISHA
/// vk01_$c_hostage1 / hostage2 = PD_W_F_HO-01 variant 0 'White Ho' = WF_HO1; vk01_$c_ho_in_car = PD_X_F_GenericYoung-03 =
/// WF_YNG: no follower_heads row -> the retail default portrait
pub const VK01_GIRLS: [&str; 3] = ["recruit_ho_white", "recruit_ho_white", "recruit_wb_f_asian"];

/// Who follows the player now: (hud_sheet_11 portrait, health 0..1), `max` = circles drawn (live + empty).
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Party {
    pub list: [(&'static str, f32); 3],
    pub n: usize,
    pub max: usize,
}

impl Party {
    pub fn add(&mut self, head: &'static str, health: f32) {
        if self.n < 3 {
            self.list[self.n] = (head, health.clamp(0.0, 1.0));
            self.n += 1;
        }
    }
}

static CIRCLES: AtomicUsize = AtomicUsize::new(0);

/// hud.rs: how many circles are on the screen now.
pub fn shown(circles: usize) {
    CIRCLES.store(circles, Relaxed);
}

/// Screen x that text at the height of the circles must end before.
pub fn left_edge() -> f32 {
    [480.0, 342.0, 316.0, 291.0][CIRCLES.load(Relaxed).min(3)]
}

/// In reach of the recruit button?
pub fn in_range(game: &crate::game::Game, p: Vec3) -> bool {
    let d = p - game.player;
    let r = if game.in_car { RANGE_CAR } else { RANGE };
    d.x * d.x + d.z * d.z < r * r && d.y.abs() < 3.0
}

static NEAR: AtomicBool = AtomicBool::new(false);
static PRESS: AtomicBool = AtomicBool::new(false);

/// Every game frame before the controls: someone to recruit in range + D-pad up -> the press is kept for the mission's frame
/// (take_press) and does not turn the camera.
pub fn press(pressed: CtrlButtons, edges: &mut CtrlButtons, waiting: bool, wheel: bool) -> CtrlButtons {
    NEAR.store(waiting && !wheel, Relaxed);
    let hit = waiting && !wheel && pressed.contains(CtrlButtons::UP);
    PRESS.store(hit, Relaxed);
    if hit {
        *edges &= !CtrlButtons::UP;
        return pressed & !CtrlButtons::UP;
    }
    pressed
}

/// The mission takes the press (once).
pub fn take_press() -> bool {
    PRESS.swap(false, Relaxed)
}

/// Show "Press [D-pad up] to rescue the girls."?
pub fn prompt() -> bool {
    NEAR.load(Relaxed)
}

// ---- the player's whistle (sfx/whistle.pcm, psp-pack homie-audio; no file = silent), loaded when it is needed first
static WHISTLE: AtomicPtr<i16> = AtomicPtr::new(core::ptr::null_mut());
static WHISTLE_N: AtomicUsize = AtomicUsize::new(0);
static LOADED: AtomicBool = AtomicBool::new(false);

pub fn load_whistle() {
    if !LOADED.swap(true, Relaxed) {
        let s = crate::audio::load_sfx("sfx/whistle.pcm");
        WHISTLE_N.store(s.len(), Relaxed);
        WHISTLE.store(s.as_ptr() as *mut i16, Relaxed);
        crate::frontend::log(&alloc::format!("homie35: whistle {} KiB", s.len() / 512));
    }
}

pub fn whistle() {
    let n = WHISTLE_N.load(Relaxed);
    if n > 0 {
        // SAFETY: load_sfx leaks the samples ('static), pointer + length are stored together on the same thread
        crate::audio::play_sfx_vol(unsafe { core::slice::from_raw_parts(WHISTLE.load(Relaxed), n) }, 0.5); // foley.xtbl volume
    }
}

/// Where follower `k` stands when the player got out of his car (`facing` = along the car): on the player's side, at the rear
/// door / behind it / at the front wheel. Was 1.6 m to the player's right = the middle of the car.
pub fn beside_car(k: usize, player: Vec3, facing: f32) -> Vec3 {
    player + crate::sr1::forward(facing) * [-1.3, -2.5, 1.4][k.min(2)]
}
