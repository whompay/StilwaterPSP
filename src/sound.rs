// SPDX-License-Identifier: Apache-2.0
//! In-game sounds (s7): the retail cues psp-pack `game-audio` writes to `sfx/` (raw PCM,
//! mono s16le 22050 Hz) played through audio.rs: one-shots from RAM (guns, reloads,
//! bullet impacts, the rocket blast, footsteps, landing) and the city ambience streamed
//! from the Memory Stick in a loop (desktop sfx.rs: AMB_EXT_WALLA_CITY1_1 on foot by day).
//! Missing files are silent.

use alloc::{format, string::String, vec::Vec};
use glam::Vec3;

const DIR: &str = "sfx/";
/// Desktop audio15: retail ambient emitter volume.
const AMBIENCE: f32 = 0.45;

pub struct Sounds {
    fire: Vec<(String, &'static [i16])>,
    reload: Vec<(String, &'static [i16])>,
    imp_hg: &'static [i16],
    imp_rf: &'static [i16],
    explosion: &'static [i16],
    /// walk left / right, run left / right
    steps: [&'static [i16]; 4],
    land: &'static [i16],
    step_dist: f32,
    left: bool,
    air: f32,
    last: Option<Vec3>,
}

fn load(name: &str) -> &'static [i16] {
    crate::audio::load_sfx(&format!("{DIR}{name}.pcm"))
}

impl Sounds {
    pub fn load(weapons: &[&str]) -> Self {
        crate::audio::init();
        let fire = weapons.iter().map(|w| (String::from(*w), load(&format!("fire_{w}")))).collect();
        let reload = weapons.iter().map(|w| (String::from(*w), load(&format!("reload_{w}")))).collect();
        Self {
            fire,
            reload,
            imp_hg: load("imp_hg"),
            imp_rf: load("imp_rf"),
            explosion: load("explosion"),
            steps: [load("step_walk_l"), load("step_walk_r"), load("step_run_l"), load("step_run_r")],
            land: load("land"),
            step_dist: 0.0,
            left: false,
            air: 0.0,
            last: None,
        }
    }

    /// KiB of sound data in RAM.
    pub fn kib(&self) -> usize {
        let one = |s: &[i16]| s.len() * 2;
        (self.fire.iter().chain(&self.reload).map(|(_, s)| one(s)).sum::<usize>()
            + one(self.imp_hg)
            + one(self.imp_rf)
            + one(self.explosion)
            + self.steps.iter().map(|s| one(s)).sum::<usize>()
            + one(self.land))
            / 1024
    }

    pub fn start_ambience(&self) {
        crate::audio::set_stream_volume(AMBIENCE);
        crate::audio::play_stream(&format!("{DIR}amb_day.pcm"), true);
    }

    fn by_name(list: &[(String, &'static [i16])], weapon: &str) -> &'static [i16] {
        list.iter().find(|(n, _)| n.eq_ignore_ascii_case(weapon)).map_or(&[], |(_, s)| *s)
    }

    /// weapons.xtbl Fire_Sound (the bat's = its swing).
    pub fn fire(&self, weapon: &str) {
        crate::audio::play_sfx(Self::by_name(&self.fire, weapon));
    }
    pub fn reload(&self, weapon: &str) {
        crate::audio::play_sfx(Self::by_name(&self.reload, weapon));
    }
    /// Bullet on concrete (rifles have their own).
    pub fn impact(&self, rifle: bool) {
        crate::audio::play_sfx(if rifle { self.imp_rf } else { self.imp_hg });
    }
    pub fn explosion(&self) {
        crate::audio::play_sfx(self.explosion);
    }

    /// Footsteps / landing from the player's motion (desktop sfx.rs foot_frame: stride
    /// 0.45 + 0.16 x speed m, run cues above 4.2 m/s, land after > 0.35 s in the air).
    pub fn feet(&mut self, pos: Vec3, grounded: bool, dt: f32) {
        let moved = self.last.map_or(0.0, |l| Vec3::new(pos.x - l.x, 0.0, pos.z - l.z).length());
        self.last = Some(pos);
        if dt <= 0.0 || moved > 5.0 {
            return; // teleport (restart)
        }
        if !grounded {
            self.air += dt;
            return;
        }
        if self.air > 0.35 {
            crate::audio::play_sfx(self.land);
            self.step_dist = 0.0;
        }
        self.air = 0.0;
        let speed = moved / dt;
        if speed < 0.4 {
            self.step_dist = self.step_dist.min(0.3);
            return;
        }
        let stride = (0.45 + speed * 0.16).clamp(0.6, 1.5);
        self.step_dist += moved;
        if self.step_dist >= stride {
            self.step_dist -= stride;
            self.left = !self.left;
            let k = usize::from(speed > 4.2) * 2 + usize::from(!self.left);
            crate::audio::play_sfx(self.steps[k]);
        }
    }
}
