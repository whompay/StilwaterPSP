// SPDX-License-Identifier: Apache-2.0
//! s35 map35 QA (env STILWATER_QA_MAP35 with STILWATER_QA_BITMAP + STILWATER_QA_MAP27): which icons / markers / starts
//! exist at each story step. ms0:/PSP/stilwater-qa35-phase.txt counts the boots:
//! * boot 0 (no file): NEW GAME, then the story steps tss01, tss01a, tss02, lc01, vk01, vk02 are marked done one after
//!   the other IN the running game (no reload). QA_MAP27 takes the radar + pause map after each change; at the first three
//!   steps the player is also put ON the Hitman start (closed = nothing may happen; open = it must start).
//! * boot n >= 1: ms0:/PSP/stilwater-qa35-save<n>.txt is copied over the save and LOADed, then the same start test.

use alloc::{ffi::CString, format};
use glam::Vec3;

use crate::activity::{Activities, State};
use crate::game::Game;
use crate::mission::Mission;

pub const ON: bool = option_env!("STILWATER_QA_BITMAP").is_some() && option_env!("STILWATER_QA_MAP35").is_some();
const PHASE: &str = "ms0:/PSP/stilwater-qa35-phase.txt";
const STEPS: [(&str, &[&str]); 7] = [("new game", &[]), ("tss01", &["00_city", "tss01"]), ("tss01a", &["tss01a"]), ("tss02", &[]), ("lc01", &[]), ("vk01", &[]), ("vk02", &[])];
/// street by the church (console.rs QA_GFX spot)
/// pavement next to the Saints Row Loft's save spot
const LOFT: Vec3 = Vec3::new(658.6, -3.75, -162.4);
const YARD: Vec3 = Vec3::new(700.18, -3.92, 90.39);

static BOOT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
use core::sync::atomic::Ordering::Relaxed;

fn log(s: &str) {
    crate::frontend::log(s);
}

/// Before the main menu reads the save (save::probe): which boot this is; puts that boot's save in place.
pub fn boot() {
    if !ON || BOOT.load(Relaxed) != u32::MAX {
        return;
    }
    let n = crate::video::read_all(PHASE).and_then(|r| core::str::from_utf8(&r).ok().and_then(|t| t.trim().parse::<u32>().ok())).unwrap_or(0);
    BOOT.store(n, Relaxed);
    crate::save::write_file(PHASE, format!("{}", n + 1).as_bytes());
    if n > 0 {
        let src = format!("ms0:/PSP/stilwater-qa35-save{n}.txt");
        let ok = crate::video::read_all(&src).is_some_and(|r| crate::save::write_file("ms0:/PSP/stilwater-save.txt", &r));
        log(&format!("map35 QA boot {n}: {src} -> stilwater-save.txt: {ok}"));
    } else {
        log("map35 QA boot 0: new game");
    }
}

/// true = this boot LOADs (save::qa_fe presses LOAD GAME)
pub fn loads() -> bool {
    ON && !matches!(BOOT.load(Relaxed), 0 | u32::MAX)
}

#[derive(Default)]
pub struct Qa {
    step: usize,
    /// 0 = story step shown at the church, 1 = Hitman start, 2 = Chop Shop start, 3 = done
    part: u8,
    t: u32,
    notes: u8,
    note_t: u32,
    stopped: bool,
    pub shot: Option<CString>,
}

impl Qa {
    fn go(&mut self, part: u8) {
        self.part = part;
        self.t = 0;
        self.stopped = false;
    }

    fn snap(&mut self, what: &str) {
        self.shot = CString::new(format!("ms0:/PSP/stilwater-qa-map35_b{}_{}{what}.bmp", BOOT.load(Relaxed), self.step)).ok();
    }

    /// Every frame from 120 on; Some = teleport (position, facing) + restream.
    pub fn frame(&mut self, frame: u32, m: &mut Mission, a: &mut Activities, game: &mut Game) -> Option<(Vec3, f32)> {
        if frame < 120 {
            return None;
        }
        self.t += 1;
        let (t, new_game) = (self.t, !loads());
        // the 'new activities / missions' text: a shot half a second after it comes up
        if m.notices != self.notes {
            self.notes = m.notices;
            self.note_t = 30;
        } else if self.note_t > 0 {
            self.note_t -= 1;
            if self.note_t == 0 {
                self.snap(&format!("note{}", self.notes));
            }
        }
        match self.part {
            0 => {
                if t == 1 {
                    if new_game && self.step > 0 {
                        let (name, unlocks) = STEPS[self.step];
                        crate::save::qa_done(name, unlocks);
                        m.sync_saved();
                        log(&format!("map35 QA f{frame}: === {name} marked done in the running game"));
                    } else {
                        log(&format!("map35 QA f{frame}: === {}", if new_game { "new game" } else { "loaded game" }));
                    }
                    return Some((YARD, 0.0));
                }
                // tss02 opens two missions, whose calls come 10 s and 15 s later
                let wait = if new_game && self.step == 3 { self.notes < 3 && t < 2400 } else { false };
                // the Loft: saving there only once tss01a unlocked it
                if t == 95 {
                    return Some((LOFT, 0.7));
                }
                if t == 135 {
                    let (open, near) = (crate::save::crib_mask() & 1 != 0, crate::save::prompt().is_some());
                    log(&format!("map35 QA f{frame}: Loft crib, unlocked {open}: player {:?}, save prompt {near} -> {}", game.player, if open == near { "PASS" } else { "FAIL" }));
                    self.snap("loft");
                }
                if t > 140 && !wait && self.note_t == 0 {
                    if self.step <= 2 {
                        self.go(1);
                    } else {
                        self.next();
                    }
                }
            }
            1 | 2 => {
                let hit = self.part == 1;
                let (name, other) = if hit { ("Hitman", "hit_start") } else { ("Chop Shop", "lc_chop01_start") };
                let Some(at) = a.qa_nav(other) else {
                    log(&format!("map35 QA f{frame}: FAIL no {name} nav"));
                    self.go(3);
                    return None;
                };
                let open = m.activities_open();
                if t == 1 {
                    let d = Vec3::new(6.0, 0.0, 0.0);
                    return Some((at + d, core::f32::consts::FRAC_PI_2));
                }
                if t == 50 {
                    self.snap(if hit { "hit" } else { "chop" });
                }
                if t == 56 {
                    return Some((at, core::f32::consts::FRAC_PI_2));
                }
                if t == 150 {
                    let started = a.state != State::Idle;
                    let d = Vec3::new(game.player.x - at.x, 0.0, game.player.z - at.z).length();
                    log(&format!("map35 QA f{frame}: {name} start, story says open {open}: player {d:.2} m from it (dy {:.2}), state {:?} -> {}", game.player.y - at.y, a.state, if started == open { "PASS" } else { "FAIL" }));
                    if started {
                        self.snap(if hit { "hitrun" } else { "choprun" });
                    }
                }
                if t == 240 && a.running() && new_game {
                    a.qa_stop(game);
                }
                if t > 330 {
                    // an open Chop Shop is only started on a loaded game (its car model stays in)
                    if hit && (!open || !new_game) {
                        if a.running() {
                            a.qa_stop(game);
                        }
                        self.go(2);
                    } else {
                        self.next();
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn next(&mut self) {
        if loads() || self.step + 1 >= STEPS.len() {
            log("map35 QA: ROUTE DONE");
            self.go(3);
        } else {
            self.step += 1;
            self.go(0);
        }
    }
}
