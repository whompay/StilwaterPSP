// SPDX-License-Identifier: Apache-2.0
//! Unarmed melee, the desktop melee.rs MeleeState on the retail move book that
//! psp-pack bakes into player.pak (melee.xtbl + the GML1 `Default` group triggers):
//! - openers: primary `punch1r`, secondary `punch1l`, special `kick1`; moving:
//!   `punch_move_r` / `punch_move_l`;
//! - a press from (combo window start - 2 frames) is buffered and starts the next
//!   move of the current move's list at `start combo` (the list rotates with a
//!   counter, like the desktop);
//! - movement input cancels a move once its `start combo` / impact end passed and
//!   nothing is buffered (desktop melee18).
//! No targets yet (no peds), so no hits; the body plays the move's clip and
//! follows its root motion.

use alloc::string::String;
use alloc::vec::Vec;

const FRAME: f32 = 1.0 / 30.0;

pub struct Move {
    pub name: String,
    /// Index into the player's clips.
    pub clip: usize,
    pub flags: u16,
    pub range: f32,
    pub radius: f32,
    pub impact: (f32, f32),
    pub combo_open: f32,
    pub combo_start: f32,
    pub next: [[u8; 4]; 3],
}

pub struct Active {
    pub mv: usize,
    pub t: f32,
    pub len: f32,
    queued: Option<usize>,
}

#[derive(Default)]
pub struct Melee {
    pub active: Option<Active>,
    counter: u32,
    pub swings: u32,
}

/// Buttons: 0 primary, 1 secondary, 2 special.
pub const PRIMARY: usize = 0;
pub const SECONDARY: usize = 1;
pub const SPECIAL: usize = 2;

impl Melee {
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    fn duration(moves: &[Move], clip_len: &dyn Fn(usize) -> f32, m: usize) -> f32 {
        let mv = &moves[m];
        clip_len(mv.clip).max(mv.impact.1 + FRAME).max(mv.combo_start + 0.05)
    }

    fn find(moves: &[Move], name: &str) -> Option<usize> {
        moves.iter().position(|m| m.name == name)
    }

    fn opener(moves: &[Move], b: usize, moving: bool) -> Option<usize> {
        let name = match (b, moving) {
            (PRIMARY, false) => "punch1r",
            (SECONDARY, false) => "punch1l",
            (PRIMARY, true) => "punch_move_r",
            (SECONDARY, true) => "punch_move_l",
            _ => "kick1",
        };
        Self::find(moves, name).or_else(|| Self::find(moves, "punch1r"))
    }

    fn start(&mut self, moves: &[Move], clip_len: &dyn Fn(usize) -> f32, m: usize) {
        self.swings += 1;
        self.counter = self.counter.wrapping_add(1);
        self.active = Some(Active { mv: m, t: 0.0, len: Self::duration(moves, clip_len, m), queued: None });
    }

    /// Movement input: end the move if its cancel window is open and nothing is queued.
    pub fn cancel_to_move(&mut self, moves: &[Move]) -> bool {
        let Some(a) = &self.active else { return false };
        let m = &moves[a.mv];
        if a.queued.is_none() && a.t >= m.combo_start.max(m.impact.1) {
            self.active = None;
            return true;
        }
        false
    }

    /// One frame; returns the move started this frame.
    pub fn step(&mut self, moves: &[Move], clip_len: &dyn Fn(usize) -> f32, dt: f32, press: Option<usize>, moving: bool) -> Option<usize> {
        if moves.is_empty() {
            return None;
        }
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let mut next = None;
        let mut done = false;
        if let Some(a) = self.active.as_mut() {
            a.t += dt;
            let m = &moves[a.mv];
            if let Some(b) = press {
                if a.queued.is_none() && a.t >= m.combo_open.min(m.combo_start) - 2.0 * FRAME {
                    a.queued = Some(b);
                }
            }
            if let Some(b) = a.queued {
                if a.t >= m.combo_start {
                    let list: Vec<u8> = m.next[b].iter().copied().filter(|&i| (i as usize) < moves.len()).collect();
                    if !list.is_empty() {
                        next = Some(list[self.counter as usize % list.len()] as usize);
                    }
                }
            }
            done = next.is_none() && a.t >= a.len;
        }
        if let Some(n) = next {
            self.start(moves, clip_len, n);
            return Some(n);
        }
        if done {
            self.active = None;
        }
        if self.active.is_none() {
            if let Some(b) = press {
                if let Some(m) = Self::opener(moves, b, moving) {
                    self.start(moves, clip_len, m);
                    return Some(m);
                }
            }
        }
        None
    }
}
