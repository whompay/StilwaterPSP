// SPDX-License-Identifier: Apache-2.0
//! s35 drive35 (USER: 'rework driving so it's a bit more like the real game, it's veeery arcadey now'): the car model.
//! One body on two axles with the retail numbers of each car (vehicles.xtbl): engine torque curve, automatic gearbox with
//! a shift gap, front / rear tyres with a slip angle and a grip limit, load transfer, steering speed, handbrake slide,
//! body roll and dive. Flat 2D only: ground, walls, cars and peds stay in cars.rs. Works on numbers only (no world, no
//! drawing), so the same file also runs in the PC test bench (_engine_scratch/psp/s35/drive35/bench).
//!
//! From retail (tables / exe facts in the desktop notes drive53 / 127 / 135 / 178): the SPECS values, the torque curve form,
//! clutch slip at the start, grip = AI_Max_Radial_Accel (18-30 m/s2: retail cars weigh 3 g), yaw inertia = mass x
//! Unit_Inertia / Yaw_Torque_Factor, brake = torque / radius, drift gives back Drifting_Conserve_Speed_Factor.
//! GUESSED: every constant below. STILWATER_DRIVE35_OLD build = the old model (cars.rs), which
//! also still moves the scripted story cars: their steering scripts are tuned to it.
//!
//! Frame rate: the tyres are solved implicitly (they can stop a slide, never throw it back), in steps of at most STEP s.

#[allow(unused_imports)]
use crate::float::FloatExt as _;

/// longest inner step (s): 2 steps a frame at 20-25 fps, 3 at 15
const STEP: f32 = 0.0255;
/// all tyre grip x this (1 = retail's measured cornering), engine pull, brakes
const GRIP: f32 = 1.0;
const POWER: f32 = 0.85;
const BRAKES: f32 = 1.0;
/// tyre slip angle (tan) where the grip limit is reached; more slip than 3x that keeps only SLIDE of the grip
const SLIP: f32 = 0.105;
const SLIDE: f32 = 0.9;
/// a tyre that also pulls / brakes keeps at least this much of its sideways grip
const SIDE_KEEP: f32 = 0.75;
/// handbrake: rear wheels locked, they slide with this much of their grip; seconds until full grip after the release
const HB_SLIDE: f32 = 0.42;
const HB_BACK: f32 = 0.2;
/// weight moved forward / back per m/s2 (x the height of the mass): 1 = flat retail body
const LOAD: f32 = 1.6;
/// rolling drag (m/s2), engine drag at least this much of the full torque
const ROLL: f32 = 0.5;
const ENGINE_DRAG: f32 = 0.06;
/// every gear change cuts the pull for at least this long (s)
const SHIFT: f32 = 0.14;
/// front wheels: lock to lock speed x this (the table's 540-1080 deg/s belong to a key press), slower with speed
const STEER_RATE: f32 = 0.30;
/// full nub at speed = this much of the grip limit (more would only plough)
const NUB: f32 = 1.15;
/// the last fifth of the nub turns the front wheels up to this much further: they slide and take speed off, so a corner taken too fast
/// tightens (retail's full lock does that, without it the car kept its speed and ran wide)
const CORNER_GAS: f32 = 0.5;
const SCRUB: f32 = 0.7;
/// tail out more than 8 deg: the driver steers this much of it back by himself
const CATCH: f32 = 1.1;
/// spin damping x the table's value (1/s)
const SPIN: f32 = 1.0;
/// reversing: part of the grip the steering may use, extra spin damping (a car driven backwards wants to swap ends)
const BACK_LOCK: f32 = 0.45;
const BACK_SPIN: f32 = 4.0;
/// after a hard hit the tyres have only HIT_GRIP of their grip, back to full in HIT_T s (hit14: cars must be thrown about)
const HIT_GRIP: f32 = 0.35;
const HIT_T: f32 = 0.6;
/// body: nose per m/s2 (rad), roll per m/s2, spring speed (rad/s), damping (1 = no bounce)
const DIVE: f32 = 0.0050;
const LEAN: f32 = 0.0034;
const BODY_W: f32 = 9.0;
const BODY_D: f32 = 0.5;
/// slope pull (m/s2) at 100 % slope
const HILL: f32 = 9.81;

pub struct Spec {
    name: &'static str,
    mass: f32,
    /// m/s
    top: f32,
    torque: f32,
    /// idle, best, highest rpm; torque factor at idle / at the highest rpm; engine drag factor at the three
    rpm: [f32; 3],
    curve: [f32; 2],
    drag: [f32; 3],
    gears: [f32; 5],
    n: u8,
    down: [f32; 4],
    up: f32,
    diff: f32,
    rev: f32,
    /// extra rpm the clutch allows at the start, seconds a shift takes
    clutch: f32,
    shift: f32,
    /// full steering lock (deg), up to this speed (m/s), wheel speed out / back (deg/s)
    lock: f32,
    v_lock: f32,
    wheel: [f32; 2],
    /// share of the engine on the front axle
    front: f32,
    mu: [f32; 2],
    /// cornering limit (m/s2)
    grip: f32,
    /// Nm per wheel, front / rear
    brake: [f32; 2],
    /// centre of mass: height offset, forward offset (m)
    com: [f32; 2],
    /// how much the tyres roll / pitch / yaw the body
    turn: [f32; 3],
    spin: f32,
    drift: f32,
    follow: f32,
}

const SPECS: [Spec; 8] = [
    Spec { name: "car_4dr_standard08", mass: 1587.0, top: 29.06, torque: 300.0, rpm: [1000.0, 5700.0, 6500.0], curve: [0.9, 0.9], drag: [0.0, 0.0, 0.2],
        gears: [3.38, 2.25, 1.5, 1.05, 1.05], n: 4, down: [2500.0, 2700.0, 2900.0, 2900.0], up: 6000.0, diff: 4.0, rev: 3.5, clutch: 1750.0, shift: 0.0,
        lock: 40.0, v_lock: 17.88, wheel: [540.0, 720.0], front: 1.0, mu: [0.425, 0.485], grip: 23.0, brake: [1400.0, 1400.0],
        com: [-0.2, 0.0], turn: [0.6, 0.5, 0.85], spin: 2.0, drift: 0.25, follow: 6.5 },
    Spec { name: "car_2dr_compact01", mass: 950.0, top: 31.29, torque: 200.0, rpm: [900.0, 3500.0, 6500.0], curve: [0.8, 0.95], drag: [0.01, 0.01, 0.01],
        gears: [3.2, 2.18, 1.5, 1.0, 1.0], n: 4, down: [2000.0, 2500.0, 3000.0, 3500.0], up: 6250.0, diff: 5.0, rev: 3.38, clutch: 3200.0, shift: 0.0,
        lock: 35.0, v_lock: 17.88, wheel: [1080.0, 1080.0], front: 1.0, mu: [0.46, 0.51], grip: 20.7, brake: [1100.0, 1100.0],
        com: [-0.15, -0.1], turn: [0.5, 0.4, 0.85], spin: 1.75, drift: 0.25, follow: 7.0 },
    Spec { name: "car_4dr_taxi01", mass: 1500.0, top: 33.53, torque: 350.0, rpm: [1000.0, 5200.0, 6000.0], curve: [0.8, 0.8], drag: [0.05, 0.1, 0.3],
        gears: [3.38, 2.3, 1.6, 1.2, 1.2], n: 4, down: [2000.0, 2500.0, 3000.0, 3500.0], up: 5800.0, diff: 3.9, rev: 3.38, clutch: 3000.0, shift: 0.35,
        lock: 35.0, v_lock: 19.00, wheel: [1080.0, 1080.0], front: 1.0, mu: [0.5, 0.6], grip: 23.4, brake: [2000.0, 1500.0],
        com: [-0.3, 0.75], turn: [0.75, 0.4, 0.7], spin: 2.0, drift: 0.25, follow: 7.0 },
    Spec { name: "car_4dr_std01", mass: 1587.0, top: 31.29, torque: 300.0, rpm: [1000.0, 5700.0, 6500.0], curve: [0.9, 0.9], drag: [0.0, 0.0, 0.2],
        gears: [3.38, 2.25, 1.5, 1.05, 1.05], n: 4, down: [2500.0, 2700.0, 2900.0, 2900.0], up: 5900.0, diff: 4.2, rev: 3.5, clutch: 1750.0, shift: 0.0,
        lock: 40.0, v_lock: 16.76, wheel: [1080.0, 1080.0], front: 0.0, mu: [0.5, 0.55], grip: 19.6, brake: [1630.0, 1630.0],
        com: [-0.2, 0.0], turn: [0.65, 0.4, 0.75], spin: 2.0, drift: 0.25, follow: 7.5 },
    Spec { name: "car_4dr_police01", mass: 1500.0, top: 38.00, torque: 500.0, rpm: [1000.0, 4000.0, 6500.0], curve: [0.8, 0.8], drag: [0.05, 0.05, 0.1],
        gears: [3.38, 2.25, 1.5, 1.1, 1.1], n: 4, down: [2000.0, 2500.0, 3000.0, 3500.0], up: 6300.0, diff: 4.2, rev: 3.38, clutch: 2500.0, shift: 0.0,
        lock: 35.0, v_lock: 19.00, wheel: [1080.0, 1080.0], front: 0.0, mu: [0.7, 0.85], grip: 29.6, brake: [2000.0, 1500.0],
        com: [-0.3, 0.3], turn: [0.7, 0.4, 0.4], spin: 1.0, drift: 0.25, follow: 8.0 },
    Spec { name: "car_4dr_luxury01", mass: 1587.0, top: 35.76, torque: 360.0, rpm: [1000.0, 4500.0, 7000.0], curve: [0.9, 0.9], drag: [0.0, 0.0, 0.2],
        gears: [3.38, 2.25, 1.5, 1.05, 1.05], n: 4, down: [2500.0, 2700.0, 2900.0, 2900.0], up: 6250.0, diff: 4.5, rev: 3.5, clutch: 3000.0, shift: 0.2,
        lock: 35.0, v_lock: 19.00, wheel: [1080.0, 1080.0], front: 0.0, mu: [0.55, 0.66], grip: 23.1, brake: [1700.0, 1600.0],
        com: [-0.2, 0.25], turn: [0.85, 0.5, 0.6], spin: 2.0, drift: 0.25, follow: 7.25 },
    Spec { name: "van_4dr_news01", mass: 1752.0, top: 38.00, torque: 380.0, rpm: [1000.0, 4400.0, 6000.0], curve: [0.8, 0.8], drag: [0.05, 0.1, 0.3],
        gears: [3.38, 2.3, 1.6, 1.2, 1.2], n: 4, down: [2000.0, 2500.0, 3000.0, 3500.0], up: 5500.0, diff: 4.25, rev: 3.38, clutch: 1000.0, shift: 0.0,
        lock: 35.0, v_lock: 17.88, wheel: [1080.0, 1080.0], front: 0.0, mu: [0.5, 0.55], grip: 19.7, brake: [1950.0, 1950.0],
        com: [-0.25, 0.75], turn: [0.45, 0.5, 0.45], spin: 2.0, drift: 0.0, follow: 10.5 },
    Spec { name: "sp_hearse01", mass: 2800.0, top: 31.29, torque: 400.0, rpm: [800.0, 2500.0, 5200.0], curve: [0.8, 0.8], drag: [0.05, 0.01, 0.05],
        gears: [3.38, 2.25, 1.5, 1.0, 1.0], n: 4, down: [2000.0, 2500.0, 3000.0, 3500.0], up: 5000.0, diff: 4.0, rev: 3.38, clutch: 1000.0, shift: 0.35,
        lock: 35.0, v_lock: 17.88, wheel: [540.0, 720.0], front: 0.0, mu: [0.5, 0.6], grip: 16.1, brake: [3500.0, 3000.0],
        com: [-0.1, 0.0], turn: [0.4, 0.4, 0.4], spin: 3.5, drift: 0.25, follow: 7.0 },
];

/// A car as the model uses it (worked out once when the pak is loaded).
#[derive(Clone, Copy)]
pub struct Car35 {
    s: &'static Spec,
    pub top: f32,
    /// distance of the front / rear axle from the centre of mass, 1 / wheelbase, centre of mass ahead of the car's middle
    a: f32,
    b: f32,
    il: f32,
    cz: f32,
    /// 1 / (radius of gyration squared)
    ik: f32,
    /// weight per kg on the front / rear axle at rest, grip per weight, weight moved per m/s2
    load: [f32; 2],
    mu: [f32; 2],
    hl: f32,
    /// rpm per m/s in a gear of 1.0, m/s2 per Nm at the wheel hub
    rpm_v: f32,
    acc: f32,
    brake: [f32; 2],
    tan_lock: f32,
    /// camera distance change against the usual 7 m
    pub follow: f32,
}

/// What the car carries from frame to frame.
#[derive(Clone, Copy)]
pub struct State {
    pub gear: u8,
    pub rpm: f32,
    shift: f32,
    /// smoothed acceleration forward / to the left (m/s2)
    pub ax: f32,
    pub ay: f32,
    /// smoothed slope (kerbs and map steps must not jerk the car)
    slope: f32,
    /// 1 = rear wheels locked, fades after the release
    hb: f32,
    /// seconds the tyres still slide after a hit
    pub hit: f32,
    /// turn rate from slow wall contact, straight on the body (cars.rs)
    pub push: f32,
    /// body: pitch, roll and their speeds
    pub lean: [f32; 2],
    lean_v: [f32; 2],
    /// how much the tyres slide, 0..1 (skid sound)
    pub skid: f32,
}

impl State {
    pub const NEW: Self = Self { gear: 1, rpm: 900.0, shift: 0.0, ax: 0.0, ay: 0.0, slope: 0.0, hb: 0.0, hit: 0.0, push: 0.0, lean: [0.0; 2], lean_v: [0.0; 2], skid: 0.0 };
    pub fn finite(&self) -> bool {
        (self.rpm + self.shift + self.ax + self.ay + self.slope + self.hb + self.hit + self.push + self.lean[0] + self.lean[1] + self.lean_v[0] + self.lean_v[1] + self.skid).is_finite()
    }
}

/// Speed along the car, to its left, turn rate (+ = left), tangent of the front wheel angle (+ = right).
#[derive(Clone, Copy)]
pub struct Motion {
    pub u: f32,
    pub v: f32,
    pub r: f32,
    pub steer: f32,
}

pub struct Input {
    /// -1..1, + = right
    pub steer: f32,
    pub gas: f32,
    pub brake: f32,
    pub handbrake: bool,
    /// sine of the slope, + = uphill
    pub slope: f32,
    /// wheels on the ground
    pub ground: bool,
}

/// Movement over the whole frame in the car's axes at its start: forward, left, turned by.
pub struct Moved {
    pub fwd: f32,
    pub left: f32,
    pub yaw: f32,
}

impl Car35 {
    /// `radius` / `wheelbase` / `mass` / `top` from the pak; the rest from the car's row (unknown car: the closest one by weight).
    pub fn new(name: &str, mass: f32, top: f32, wheelbase: f32, radius: f32) -> Self {
        let s = SPECS.iter().find(|s| s.name == name).unwrap_or_else(|| {
            let mut best = &SPECS[0];
            for s in &SPECS {
                if (s.mass - mass).abs() < (best.mass - mass).abs() {
                    best = s;
                }
            }
            best
        });
        let l = wheelbase.max(1.5);
        let radius = if radius > 0.15 && radius < 1.0 { radius } else { 0.34 };
        let mass = if mass > 300.0 { mass } else { s.mass };
        let cz = s.com[1].clamp(-0.2 * l, 0.2 * l);
        let (a, b) = (0.5 * l - cz, 0.5 * l + cz);
        // retail cars are pressed down with 3 g; the grip is set so that both axles together reach the measured cornering
        let g = 29.8;
        let load = [g * b / l, g * a / l];
        let k = s.grip * GRIP / (s.mu[0] * load[0] + s.mu[1] * load[1]);
        let mu = [s.mu[0] * k, s.mu[1] * k];
        let h = (radius + 0.2 + s.com[0]).max(0.2);
        Self {
            s,
            top: if s.name == name { s.top } else { top },
            a,
            b,
            il: 1.0 / l,
            cz,
            ik: s.turn[2],
            load,
            mu,
            hl: h / l * LOAD,
            rpm_v: 60.0 / core::f32::consts::TAU / radius,
            acc: 1.0 / (radius * mass),
            brake: [2.0 * s.brake[0] * BRAKES / (radius * mass), 2.0 * s.brake[1] * BRAKES / (radius * mass)],
            tan_lock: s.lock.to_radians().tan(),
            follow: s.follow - 7.0,
        }
    }

    /// idle / highest rpm (sound)
    pub fn rpm_range(&self) -> (f32, f32) {
        (self.s.rpm[0], self.s.rpm[2])
    }

    /// Engine pull and drag (m/s2 at the wheels, forward) for the speed, gear and gas; moves the gearbox.
    fn engine(&self, st: &mut State, u: f32, gas: f32, back: f32, h: f32) -> (f32, f32) {
        let s = self.s;
        st.shift = (st.shift - h).max(0.0);
        if back > 0.0 && u < 0.8 {
            st.gear = 0;
        } else if st.gear == 0 && (gas > 0.0 || u > 0.8) {
            st.gear = 1;
        }
        let ratio = |g: u8| if g == 0 { s.rev * s.diff } else { s.gears[(g as usize - 1).min(4)] * s.diff };
        let wheel = u.abs() * self.rpm_v;
        let mut k = ratio(st.gear);
        if st.gear >= 1 && st.shift <= 0.0 {
            let was = st.gear;
            if wheel * k > s.up && st.gear < s.n {
                st.gear += 1;
            } else if st.gear > 1 && wheel * k < s.down[(st.gear as usize - 2).min(3)] {
                st.gear -= 1;
            }
            if st.gear != was {
                st.shift = s.shift.max(SHIFT);
                k = ratio(st.gear);
            }
        }
        let on = if st.gear == 0 { back } else { gas };
        // below idle the clutch slips: the engine already turns faster than the wheels
        let real = wheel * k;
        let rpm = if real < s.rpm[0] { s.rpm[0] + s.clutch * on } else { real };
        st.rpm = rpm.min(s.rpm[2]);
        if st.shift > 0.0 {
            return (0.0, 0.0);
        }
        let low = rpm < s.rpm[1];
        let x = if low { (rpm - s.rpm[1]) / (s.rpm[1] - s.rpm[0]).max(1.0) } else { (rpm - s.rpm[1]) / (s.rpm[2] - s.rpm[1]).max(1.0) };
        let x2 = (x * x).min(1.0);
        let full = s.torque * k * self.acc * POWER;
        let cap = if st.gear == 0 { self.top * 0.35 } else { self.top };
        let room = ((cap - u.abs()) * 2.0).clamp(0.0, 1.0);
        let pull = if rpm > s.rpm[2] * 1.02 { 0.0 } else { full * (1.0 + (s.curve[!low as usize] - 1.0) * x2) * on * room };
        let d = if low { s.drag[1] + (s.drag[0] - s.drag[1]) * x.abs().min(1.0) } else { s.drag[1] + (s.drag[2] - s.drag[1]) * x.min(1.0) };
        let drag = if real > s.rpm[0] { full * d.max(ENGINE_DRAG) * (1.0 - on) } else { 0.0 };
        (if st.gear == 0 { -pull } else { pull }, drag)
    }

    /// One frame.
    pub fn frame(&self, m: &mut Motion, st: &mut State, i: &Input, dt: f32) -> Moved {
        let mut out = Moved { fwd: 0.0, left: 0.0, yaw: 0.0 };
        if !(dt > 1e-5) {
            return out;
        }
        let n = (dt / STEP).ceil().clamp(1.0, 12.0) as u32;
        let h = dt / n as f32;
        let s = self.s;
        st.slope += (i.slope.clamp(-0.4, 0.4) - st.slope) * ease(5.0 * dt);
        // standing still with nothing pressed: parked
        if i.gas == 0.0 && i.brake == 0.0 && m.u.abs() < 0.25 && m.v.abs() < 0.25 && m.r.abs() < 0.1 && st.slope.abs() < 0.3 {
            m.u = 0.0;
            m.v = 0.0;
            m.r = 0.0;
        }
        // brake pedal: brakes while rolling forward, else reverse gear; gas brakes a car that rolls back
        let (mut pedal, mut back, mut gas) = (0.0, 0.0, i.gas);
        if i.brake > 0.0 {
            if m.u > 0.5 {
                pedal = i.brake;
                gas = 0.0;
            } else if gas == 0.0 {
                back = i.brake;
            }
        }
        if gas > 0.0 && m.u < -0.5 {
            pedal = gas;
            gas = 0.0;
        }
        // steering: the table's lock, its high-speed cut, and never much more than the grip limit can use
        let sp2 = m.u * m.u;
        let sp = m.u.abs();
        let mut lock = if sp > s.v_lock { self.tan_lock * s.v_lock * s.v_lock / sp2 } else { self.tan_lock };
        let use_ = (s.grip * GRIP / (sp2.max(1.0) * self.il) + SLIP) * NUB;
        if use_ < lock && !i.handbrake {
            let hard = ((i.steer.abs() - 0.8) * 5.0).clamp(0.0, 1.0);
            lock = lock.min(use_ * (1.0 + SCRUB * hard));
        }
        let spin = if m.u < -1.0 {
            lock = lock.min(s.grip * GRIP * BACK_LOCK / (sp2 * self.il));
            BACK_SPIN
        } else {
            (s.spin * SPIN).min(2.0)
        };
        let mut want = i.steer.clamp(-1.0, 1.0) * lock;
        if m.u > 4.0 {
            // tail out: the front wheels follow the slide
            let tail = (m.v - self.b * m.r) / m.u;
            let over = tail - tail.clamp(-0.14, 0.14);
            want = (want - over * CATCH).clamp(-self.tan_lock, self.tan_lock);
        }
        let mut t = m.steer.clamp(-1.2, 1.2);
        let rate = {
            let w = if want.abs() < t.abs() || want * t < 0.0 { s.wheel[1] } else { s.wheel[0] };
            w.min(900.0).to_radians() * STEER_RATE * (1.0 - 0.45 * (sp / 30.0).min(1.0))
        };
        // to the wanted angle at most `rate`, easing in at the end
        let d = want - t;
        t += d.signum() * (d.abs() * ease(14.0 * dt)).min(rate * dt);
        let cd = 1.0 / (1.0 + t * t).sqrt();
        let sd = -t * cd; // wheel angle + = left from here on

        let (mut u, mut v, mut r) = (m.u, m.v + self.cz * m.r, m.r); // at the centre of mass
        // tyres that hold a hard corner have little grip left for the engine
        let cut = 1.0 - CORNER_GAS * i.steer * i.steer * ((m.u - 5.0) * 0.2).clamp(0.0, 1.0);
        let (mut c, mut sn) = (1.0f32, 0.0f32); // heading since the frame began
        let mut slid = 0.0f32;
        let damp = 1.0 / (1.0 + h * spin);
        let lp = ease(10.0 * h);
        for _ in 0..n {
            let (u0, v0) = (u, v);
            let (pull, drag) = self.engine(st, u, gas, back, h);
            let pull = pull * cut;
            st.hit = (st.hit - h).max(0.0);
            st.hb = if i.handbrake { 1.0 } else { (st.hb - h / HB_BACK).max(0.0) };
            let hold = if st.hit > 0.0 { 1.0 - (1.0 - HIT_GRIP) * (st.hit / HIT_T).min(1.0) } else { 1.0 };
            let hold = if i.ground { hold } else { 0.0 };
            // load on the axles
            let dl = (st.ax * self.hl).clamp(-0.45 * self.load[0], 0.45 * self.load[1]);
            let (gf, gr) = ((self.load[0] - dl) * self.mu[0] * hold, (self.load[1] + dl) * self.mu[1] * hold);
            // along the car: engine, brakes, drags
            let sg = if u > 0.0 { 1.0 } else if u < 0.0 { -1.0 } else { 0.0 };
            let mut ff = (pull * s.front).clamp(-gf, gf);
            let mut fr = (pull * (1.0 - s.front)).clamp(-gr, gr);
            let (mut bf, mut br) = (0.0, 0.0);
            if pedal > 0.0 {
                bf = (self.brake[0] * pedal).min(gf);
                br = (self.brake[1] * pedal).min(gr);
            }
            let lazy = if i.ground { ROLL + drag + 0.0003 * u * u } else { 0.0 };
            if i.handbrake {
                fr = 0.0;
                br = 0.0;
            }
            u += (ff + fr) * h - if i.ground { HILL * st.slope * h } else { 0.0 };
            // (brakes stop the car, they do not push it back)
            let stop = (bf + br + lazy) * h;
            u = if u * sg > stop { u - sg * stop } else if sg == 0.0 { u } else if u * sg > 0.0 { 0.0 } else { u };
            ff -= sg * bf;
            fr -= sg * br;
            // front tyres
            let side = |g: f32, f: f32| {
                let q = g * g - f * f;
                let lim = g * SIDE_KEEP;
                if q > lim * lim { q.sqrt() } else { lim }
            };
            let tyre = |vs: f32, vl: f32, g: f32, e: f32, keep: f32, slid: &mut f32| {
                let full = (vl.abs() * SLIP).max(0.4);
                let x = vs.abs() / full;
                if x > 1.6 {
                    *slid = slid.max((x - 1.6) * 0.3 * (vs.abs() * 0.4).min(1.0));
                }
                let g = if x > 3.0 { g * keep } else { g };
                let k = g / full;
                // implicit: the push is worked out at the end of the step
                (-k * vs / (1.0 + h * k * e)).clamp(-g, g)
            };
            let vf = v + self.a * r;
            let lat = tyre(vf * cd - u * sd, u * cd + vf * sd, side(gf, ff), 1.0 + self.a * self.a * self.ik, 1.0, &mut slid);
            u -= lat * sd * h;
            v += lat * cd * h;
            r += lat * cd * self.a * self.ik * h;
            // rear tyres
            let vr = v - self.b * r;
            let e = 1.0 + self.b * self.b * self.ik;
            if st.hb >= 1.0 {
                // locked: they slide against their own movement
                let l = (u * u + vr * vr).sqrt();
                if l > 0.05 {
                    let f = (gr * HB_SLIDE).min(l / h);
                    u -= f * u / l * h;
                    let dv = -f.min(l / (h * e)) * vr / l * h;
                    v += dv;
                    r -= dv * self.b * self.ik;
                    slid = slid.max((l * 0.15).min(1.0));
                }
            } else {
                let g = side(gr, fr) * (1.0 - (1.0 - HB_SLIDE) * st.hb);
                let lat = tyre(vr, u, g, e, SLIDE, &mut slid);
                v += lat * h;
                r -= lat * self.b * self.ik * h;
            }
            r *= damp;
            // a slide under gas keeps part of the speed the tyres took (retail Drifting_Conserve_Speed_Factor)
            if gas > 0.0 && pedal == 0.0 && u > 4.0 && vr.abs() > 0.25 * u {
                let (l0, l1) = ((u0 * u0 + v0 * v0).sqrt(), (u * u + v * v).sqrt());
                if l1 < l0 && l1 > 1.0 {
                    let k = 1.0 + (l0 - l1) * s.drift / l1;
                    u *= k;
                    v *= k;
                }
            }
            // what the body feels
            st.ax += ((u - u0) / h - st.ax) * lp;
            st.ay += ((v - v0) / h - st.ay) * lp;
            for (k, (acc, per)) in [(st.ax, DIVE * (0.5 + s.turn[1])), (st.ay, LEAN * (0.4 + s.turn[0]))].into_iter().enumerate() {
                let want = (acc * per).clamp(-0.075, 0.075);
                st.lean_v[k] += ((want - st.lean[k]) * BODY_W * BODY_W - st.lean_v[k] * 2.0 * BODY_D * BODY_W) * h;
                st.lean[k] += st.lean_v[k] * h;
            }
            // turn, move
            let th = r * h;
            let (dc, ds) = (1.0 - th * th * 0.5, th - th * th * th * (1.0 / 6.0));
            let (hc, hs) = (1.0 - th * th * 0.125, th * 0.5);
            // velocity stays, the car turns under it: half before, half after the move
            let (uh, vh) = (u * hc + v * hs, v * hc - u * hs);
            let (ch, sh) = (c * hc - sn * hs, sn * hc + c * hs);
            out.fwd += (uh * ch - vh * sh) * h;
            out.left += (uh * sh + vh * ch) * h;
            (u, v) = (u * dc + v * ds, v * dc - u * ds);
            (c, sn) = (c * dc - sn * ds, sn * dc + c * ds);
            out.yaw += th;
        }
        // back to the middle of the car
        out.fwd -= self.cz * (c - 1.0);
        out.left -= self.cz * sn;
        m.u = u;
        m.v = v - self.cz * r;
        m.r = r;
        m.steer = t;
        st.skid += (slid.min(1.0) - st.skid) * ease(12.0 * dt);
        let ([l0, l1], [lv0, lv1]) = (&mut st.lean, &mut st.lean_v);
        for x in [&mut m.v, &mut m.r, l0, l1, lv0, lv1, &mut st.ax, &mut st.ay, &mut st.slope, &mut st.skid] {
            if x.abs() < 1e-4 {
                *x = 0.0; // no decay into denormals (crash16)
            }
        }
        out
    }
}

/// seconds the tyres slide after a hit that changed the speed by `dv` m/s
pub fn hit_time(dv: f32) -> f32 {
    if dv > 1.5 { (dv * 0.1).min(HIT_T) } else { 0.0 }
}

/// 1 - exp(-x) without the slow library call (0..2 % off for x < 1.5)
fn ease(x: f32) -> f32 {
    1.0 - 1.0 / (1.0 + x + 0.5 * x * x + 0.1667 * x * x * x)
}

/// Nub -> steering: dead zone (worn PSP nubs rest up to ~20 % off), full at 92 %, soft around the middle.
pub fn nub(x: f32) -> f32 {
    let s = ((x.abs() - 0.18) / 0.74).clamp(0.0, 1.0);
    x.signum() * s * (0.45 + 0.55 * s)
}
