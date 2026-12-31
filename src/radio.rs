// SPDX-License-Identifier: Apache-2.0
//! s14 radio14: car radio + car sounds.
//!
//! Radio: the retail SR1 stations psp-pack `radio` wrote to `sfx/radio_<k>.rad` (IMA ADPCM, see
//! audio.rs); `sfx/radio.txt` lists them. In a car a station plays (each car starts on a random
//! station until the player picks one; that choice - OFF included - holds for the session); D-pad
//! right / left = next / previous station (last entry = OFF); the station name shows for 3 s. Songs
//! are shuffled per station, a commercial after every 3 songs; tuning in lands mid-song (live radio).
//! Off on foot, paused in the pause menu / shop / cutscenes.
//!
//! Car sounds (psp-pack `car-audio` -> `sfx/carsnd.txt` + PCM): the retail foley_engine.xtbl RPM
//! layers (voices 0-2, pitch + volume from the RPM table, RPM from speed through 5 fake gears +
//! throttle), engine start on entering, horn loop (Circle, voice 4), skid loop (voice 3) on hard
//! turns / braking / handbrake, the nearest traffic car's engine quietly (voice 5), crash / ped hits
//! through `impact()` (hit14). Files missing = silent.

use alloc::{format, string::String, vec::Vec};
use core::sync::atomic::{AtomicPtr, Ordering};
use psp::sys::*;
#[allow(unused_imports)]
use crate::float::FloatExt as _;

const DIR: &str = "sfx/";
const V_SKID: usize = 3;
const V_HORN: usize = 4;
const V_TRAFFIC: usize = 5;
/// Engine layers under the radio (GUESSED mix: engine clearly audible, music on top when cruising).
const ENGINE_MIX: f32 = 0.55;
const ENGINE_MIX_OFF: f32 = 0.8;

struct Seg {
    off: u32,
    blocks: u32,
    kind: u32,
    name: String,
}
struct Station {
    name: String,
    file: String,
    segs: Vec<Seg>,
    order: Vec<usize>,
    at: usize,
}

type Pcm = &'static [i16];
type Tab = Vec<(f32, f32, f32)>;
/// carsnd.txt entry of one car model (files are loaded when the player gets in).
struct CarSet {
    name: String,
    layers: Vec<(String, Tab)>,
    start: String,
    horn: String,
}
/// The car set in RAM (only the one being driven; ~55 KiB).
struct Loaded {
    idx: usize,
    layers: Vec<(alloc::boxed::Box<[i16]>, Tab)>,
    start: alloc::boxed::Box<[i16]>,
    horn: alloc::boxed::Box<[i16]>,
}
impl Loaded {
    fn bytes(&self) -> usize {
        (self.layers.iter().map(|l| l.0.len()).sum::<usize>() + self.start.len() + self.horn.len()) * 2
    }
}
/// Borrow owned PCM as the mixer's `&'static`: the owner stops the voices before dropping it
/// (and drops it a few frames later, after the mixer's next blocks).
fn pcm(b: &[i16]) -> Pcm {
    unsafe { core::slice::from_raw_parts(b.as_ptr(), b.len()) }
}
struct Shared {
    crash_lite: Pcm,
    crash_hard: Pcm,
    ped_hit: Pcm,
}
static SHARED: AtomicPtr<Shared> = AtomicPtr::new(core::ptr::null_mut());
/// car sounds rate / 22050 (f32 bits)
static CAR_STEP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f00_0000); // 0.5
static ONESHOT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const V_ONE: usize = 6; // 6 + 7: one-shots at the car-sound rate

fn car_step() -> f32 {
    f32::from_bits(CAR_STEP.load(Ordering::Acquire))
}
/// One-shot car sound (voices 6 / 7 round robin, car-sound rate).
fn oneshot(p: Pcm, vol: f32) {
    if p.is_empty() {
        return;
    }
    let k = V_ONE + (ONESHOT.fetch_add(1, Ordering::AcqRel) as usize & 1);
    crate::audio::voice_play(k, p, None, car_step(), vol);
}

/// hit14: crash / hit sound. kind 0 ped, 1 car, 2 wall, 3 run-over; strength 0..1; dist_m from the player.
pub fn impact(kind: u8, strength: f32, dist_m: f32) {
    let p = SHARED.load(Ordering::Acquire);
    if p.is_null() {
        return;
    }
    let s = unsafe { &*p };
    let att = (1.0 - dist_m / 40.0).clamp(0.0, 1.0);
    let vol = (0.35 + 0.65 * strength.clamp(0.0, 1.0)) * att * att;
    if vol < 0.03 {
        return;
    }
    let pcm = match kind {
        0 | 3 if !s.ped_hit.is_empty() => s.ped_hit,
        _ if strength > 0.55 => s.crash_hard,
        _ => s.crash_lite,
    };
    oneshot(pcm, vol);
}

/// What the car loop tells the radio each frame.
pub struct CarIn {
    pub speed: f32,
    pub gas: bool,
    pub brake: bool,
    pub handbrake: bool,
    pub steer: f32,
    pub horn: bool,
    pub next: bool,
    pub prev: bool,
    /// s35 drive35: engine speed 0..1 (idle..highest) and tyre skid 0..1 from the car model (None = old guess from the speed)
    pub ride: Option<(f32, f32)>,
}

pub struct Radio {
    stations: Vec<Station>,
    /// station index; == stations.len() = OFF
    pub station: usize,
    picked: bool,
    in_car: bool,
    on_station: Option<usize>,
    segs_seen: u32,
    hud: f32,
    rng: u32,
    pub volume: f32,
    ok: bool,
    cars: Vec<CarSet>,
    car: usize,
    loaded: Option<Loaded>,
    /// a replaced car set, dropped after a few frames (the mixer may still be inside a block)
    old: Option<(Loaded, u32)>,
    skid: Pcm,
    dial: Pcm,
    /// the traffic engine (first car's first layer), resident
    traffic: Option<(Pcm, Tab)>,
    rpm: f32,
    gear: usize,
    engine_at: f32,
    horn_on: bool,
    skid_on: bool,
    held: bool,
    pub kib: usize,
    pub now_playing: String,
    pub qa_log: Vec<String>,
}

fn rd_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn cstr(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}
fn open_fd(path: &str) -> i32 {
    let mut p = [0u8; 160];
    let n = path.len().min(159);
    p[..n].copy_from_slice(&path.as_bytes()[..n]);
    unsafe { sceIoOpen(p.as_ptr(), IoOpenFlags::RD_ONLY, 0).0 }
}
fn read_head(path: &str) -> Option<(String, Vec<Seg>)> {
    let fd = open_fd(path);
    if fd < 0 {
        return None;
    }
    let mut h = [0u8; 64];
    let ok = unsafe { sceIoRead(SceUid(fd), h.as_mut_ptr().cast(), 64) } == 64 && &h[..4] == b"RAD1";
    let n = rd_u32(&h, 4) as usize;
    let mut segs = Vec::new();
    if ok && n > 0 && n < 4096 {
        let mut t = alloc::vec![0u8; n * 48];
        if unsafe { sceIoRead(SceUid(fd), t.as_mut_ptr().cast(), (n * 48) as u32) } == (n * 48) as i32 {
            for i in 0..n {
                let e = &t[i * 48..i * 48 + 48];
                segs.push(Seg { off: rd_u32(e, 0), blocks: rd_u32(e, 4), kind: rd_u32(e, 12), name: cstr(&e[16..48]) });
            }
        }
    }
    unsafe { sceIoClose(SceUid(fd)) };
    (!segs.is_empty()).then(|| (cstr(&h[16..48]), segs))
}
fn load(name: &str) -> Pcm {
    if name.is_empty() {
        return &[];
    }
    crate::audio::load_sfx(&format!("{DIR}{name}.pcm"))
}
fn interp(t: &[(f32, f32, f32)], rpm: f32) -> (f32, f32) {
    if t.is_empty() {
        return (0.0, 0.0);
    }
    if rpm <= t[0].0 {
        return (t[0].1, t[0].2);
    }
    for w in t.windows(2) {
        if rpm <= w[1].0 {
            let k = (rpm - w[0].0) / (w[1].0 - w[0].0).max(1.0);
            return (w[0].1 + (w[1].1 - w[0].1) * k, w[0].2 + (w[1].2 - w[0].2) * k);
        }
    }
    let l = t[t.len() - 1];
    (l.1, l.2)
}
/// Gear tops (m/s) for the fake gearbox.
const GEARS: [f32; 5] = [7.0, 13.0, 20.0, 28.0, 60.0];

impl Radio {
    pub fn open() -> Self {
        let mut r = Self {
            stations: Vec::new(),
            station: 0,
            picked: false,
            in_car: false,
            on_station: None,
            segs_seen: 0,
            hud: 0.0,
            rng: unsafe { sceKernelGetSystemTimeLow() } | 1,
            volume: 0.8,
            ok: false,
            cars: Vec::new(),
            car: 0,
            loaded: None,
            old: None,
            traffic: None,
            skid: &[],
            dial: &[],
            rpm: 900.0,
            gear: 0,
            engine_at: 0.0,
            horn_on: false,
            skid_on: false,
            held: false,
            kib: 0,
            now_playing: String::new(),
            qa_log: Vec::new(),
        };
        // stations
        if let Some(txt) = crate::video::read_all(&format!("{DIR}radio.txt")) {
            for l in core::str::from_utf8(&txt).unwrap_or("").lines() {
                let Some(file) = l.split_whitespace().next() else { continue };
                let path = format!("{DIR}{file}");
                if let Some((name, segs)) = read_head(&path) {
                    r.stations.push(Station { name, file: path, segs, order: Vec::new(), at: 0 });
                }
            }
        }
        // fail soft: no radio when RAM is short (ring 64 KiB + decoder 4 KiB)
        r.ok = !r.stations.is_empty() && unsafe { sceKernelMaxFreeMemSize() } > 200 * 1024 && crate::audio::radio_init();
        // car sounds
        let mut kib = 0usize;
        if let Some(txt) = crate::video::read_all(&format!("{DIR}carsnd.txt")) {
            let txt = core::str::from_utf8(&txt).unwrap_or("");
            let mut shared = Shared { crash_lite: &[], crash_hard: &[], ped_hit: &[] };
            let mut in_shared = false;
            for l in txt.lines() {
                let mut it = l.split_whitespace();
                let (Some(k), v) = (it.next(), it.next().unwrap_or("")) else { continue };
                match (k, in_shared) {
                    ("rate", _) => {
                        if let Ok(r) = v.parse::<f32>() {
                            CAR_STEP.store((r / crate::audio::RATE as f32).to_bits(), Ordering::Release);
                        }
                    }
                    ("car", _) => r.cars.push(CarSet { name: v.into(), layers: Vec::new(), start: String::new(), horn: String::new() }),
                    ("shared", _) => in_shared = true,
                    ("layer", false) => {
                        let tab: Tab = it
                            .next()
                            .unwrap_or("")
                            .split(',')
                            .filter_map(|e| {
                                let mut p = e.split(':').map(|x| x.parse::<f32>().ok());
                                Some((p.next()??, p.next()??, p.next()??))
                            })
                            .collect();
                        if let (Some(c), false) = (r.cars.last_mut(), tab.is_empty()) {
                            c.layers.push((v.into(), tab));
                        }
                    }
                    ("start", false) => {
                        if let Some(c) = r.cars.last_mut() {
                            c.start = v.into();
                        }
                    }
                    ("horn", false) => {
                        if let Some(c) = r.cars.last_mut() {
                            c.horn = v.into();
                        }
                    }
                    ("skid", true) => r.skid = load(v),
                    ("radio_dial", true) => r.dial = load(v),
                    ("crash_lite", true) => shared.crash_lite = load(v),
                    ("crash_hard", true) => shared.crash_hard = load(v),
                    ("ped_hit", true) => shared.ped_hit = load(v),
                    _ => {}
                }
            }
            if let Some((f, tab)) = r.cars.first().and_then(|c| c.layers.first()).cloned() {
                let p = load(&f);
                if !p.is_empty() {
                    r.traffic = Some((p, tab));
                }
            }
            kib += r.traffic.as_ref().map_or(0, |t| t.0.len());
            kib += r.skid.len() + r.dial.len() + shared.crash_lite.len() + shared.crash_hard.len() + shared.ped_hit.len();
            SHARED.store(alloc::boxed::Box::leak(alloc::boxed::Box::new(shared)), Ordering::Release);
        }
        r.kib = kib * 2 / 1024 + if r.ok { 64 + 6 } else { 0 } + 60; // + the driven car's set (~55 KiB)
        r
    }

    pub fn info(&self) -> String {
        format!(
            "radio: {} stations {:?} (ok {}), car sets {:?}, {} KiB resident",
            self.stations.len(),
            self.stations.iter().map(|s| (s.name.as_str(), s.segs.len())).collect::<Vec<_>>(),
            self.ok,
            self.cars.iter().map(|c| (c.name.as_str(), c.layers.len())).collect::<Vec<_>>(),
            self.kib
        )
    }

    fn rand(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }

    pub fn station_name(&self) -> &str {
        self.stations.get(self.station).map_or("RADIO OFF", |s| s.name.as_str())
    }

    /// Shuffle a station's songs; DJ talk / sweeper before half of them, a commercial after every 3 songs.
    fn shuffle(&mut self, s: usize) {
        let mut songs: Vec<usize> = (0..self.stations[s].segs.len()).filter(|&i| self.stations[s].segs[i].kind == 0).collect();
        let ads: Vec<usize> = (0..self.stations[s].segs.len()).filter(|&i| self.stations[s].segs[i].kind == 1).collect();
        let talk: Vec<usize> = (0..self.stations[s].segs.len()).filter(|&i| self.stations[s].segs[i].kind == 2).collect();
        for i in (1..songs.len()).rev() {
            let j = self.rand() as usize % (i + 1);
            songs.swap(i, j);
        }
        let mut order = Vec::new();
        for (n, &x) in songs.iter().enumerate() {
            if !talk.is_empty() && self.rand() % 2 == 0 {
                order.push(talk[self.rand() as usize % talk.len()]); // DJ / sweeper before the song
            }
            order.push(x);
            if n % 3 == 2 && !ads.is_empty() {
                order.push(ads[self.rand() as usize % ads.len()]);
            }
        }
        if order.is_empty() {
            order = ads;
        }
        let st = &mut self.stations[s];
        st.order = order;
        st.at = 0;
    }

    fn next_seg(&mut self, s: usize) -> usize {
        if self.stations[s].at >= self.stations[s].order.len() {
            self.shuffle(s);
        }
        let st = &mut self.stations[s];
        let i = st.order[st.at];
        st.at += 1;
        i
    }

    /// Tune in: open the station file, start mid-song (live radio), queue the next segment.
    fn tune(&mut self) {
        let s = self.station;
        if !self.ok || s >= self.stations.len() {
            crate::audio::radio_open(-1, 0, 0);
            self.on_station = None;
            self.now_playing.clear();
            return;
        }
        if self.stations[s].order.is_empty() {
            self.shuffle(s);
            let n = self.stations[s].order.len().max(1);
            self.stations[s].at = self.rand() as usize % n;
        }
        let i = self.next_seg(s);
        let fd = open_fd(&self.stations[s].file);
        let (off, blocks, kind) = (self.stations[s].segs[i].off, self.stations[s].segs[i].blocks, self.stations[s].segs[i].kind);
        // songs over a minute: land 5..70 % in, on a block boundary
        let skip = if kind == 0 && blocks > 650 { blocks * (5 + self.rand() % 65) / 100 } else { 0 };
        crate::audio::radio_open(fd, off + skip * crate::audio::RBLOCK as u32, blocks - skip);
        self.now_playing = self.stations[s].segs[i].name.clone();
        self.on_station = Some(s);
        self.segs_seen = 1;
        self.queue();
        self.qa_log.push(format!("radio QA: tune '{}' fd {} seg {} '{}' ({} blocks, skip {})", self.stations[s].name, fd, i, self.now_playing, blocks, skip));
    }

    fn queue(&mut self) {
        let Some(s) = self.on_station else { return };
        let i = self.next_seg(s);
        let (off, blocks) = (self.stations[s].segs[i].off, self.stations[s].segs[i].blocks);
        if crate::audio::radio_queue(off, blocks) {
            self.qa_log.push(format!("radio QA: queued '{}' ({} blocks)", self.stations[s].segs[i].name, blocks));
        } else {
            self.stations[s].at -= 1; // still one queued: retry later
        }
    }

    /// Cutscene / blocking call ahead: pause the radio, mute the car (the next `update` restores).
    pub fn hold(&mut self) {
        crate::audio::radio_pause(true);
        crate::audio::voices_mute();
        self.held = true;
    }

    /// Once per frame. `car` = Some while driving; `audible` = no pause menu / store menu;
    /// `traffic` = nearest traffic car (distance m, speed m/s).
    pub fn update(&mut self, car: Option<&CarIn>, model: Option<usize>, audible: bool, traffic: Option<(f32, f32)>, dt: f32) {
        self.held = false;
        if let Some((_, n)) = self.old.as_mut() {
            *n += 1;
            if *n > 4 {
                self.old = None; // the mixer has moved on: free the replaced set
            }
        }
        crate::audio::set_radio_volume(self.volume * 0.9);
        let entered = car.is_some() && !self.in_car;
        let left = car.is_none() && self.in_car;
        self.in_car = car.is_some();
        if left {
            crate::audio::radio_open(-1, 0, 0);
            self.on_station = None;
            for k in 0..crate::audio::VOICES {
                crate::audio::voice_stop(k);
            }
            crate::audio::set_stream_volume(0.45); // sound.rs AMBIENCE back on foot
            self.horn_on = false;
            self.skid_on = false;
            self.qa_log.push(String::from("radio QA: out of the car, radio + engine off"));
        }
        let Some(c) = car else {
            self.traffic_engine(traffic, audible);
            return;
        };
        if entered {
            if !self.picked && !self.stations.is_empty() {
                self.station = self.rand() as usize % self.stations.len();
            }
            self.hud = 3.5;
            self.car = if self.cars.is_empty() { 0 } else { model.unwrap_or(self.rand() as usize) % self.cars.len() };
            self.load_car();
            if let Some(l) = self.loaded.as_ref() {
                oneshot(pcm(&l.start), 0.8);
            }
            self.engine_at = 0.6;
            self.rpm = 900.0;
            self.gear = 0;
            crate::audio::set_stream_volume(0.15); // city ambience under the car
            self.tune();
        }
        if audible && (c.next || c.prev) {
            let n = self.stations.len() + 1;
            self.station = if c.next { (self.station + 1) % n } else { (self.station + n - 1) % n };
            self.picked = true;
            self.hud = 3.5;
            oneshot(self.dial, 0.7);
            self.tune();
        }
        crate::audio::radio_pause(!audible);
        // gapless: the reader took the queued segment -> queue the one after
        let segs = crate::audio::radio_segments();
        if self.on_station.is_some() && segs != self.segs_seen {
            self.segs_seen = segs;
            if let Some(s) = self.on_station {
                // the one now being read is the last queued: what plays soon
                let st = &self.stations[s];
                if st.at > 0 {
                    self.now_playing = st.segs[st.order[st.at - 1]].name.clone();
                }
            }
            self.queue();
        }
        if self.hud > 0.0 {
            self.hud -= dt;
        }
        self.engine(c, audible, dt);
        self.traffic_engine(traffic, audible);
    }

    /// RPM from speed through a fake 5-gear box (+ revving with the gas when slow) -> layer pitch / volume.
    fn engine(&mut self, c: &CarIn, audible: bool, dt: f32) {
        let Some(l) = self.loaded.as_ref() else { return };
        let horn_pcm = pcm(&l.horn);
        let (idle, top) = (900.0f32, l.layers.iter().flat_map(|l| l.1.iter().map(|t| t.0)).fold(3000.0f32, f32::max).min(7000.0));
        let v = c.speed.abs();
        while self.gear + 1 < GEARS.len() && v > GEARS[self.gear] {
            self.gear += 1;
        }
        while self.gear > 0 && v < GEARS[self.gear - 1] * 0.8 {
            self.gear -= 1;
        }
        let lo = if self.gear == 0 { 0.0 } else { GEARS[self.gear - 1] * 0.8 };
        let k = ((v - lo) / (GEARS[self.gear] - lo)).clamp(0.0, 1.0);
        let mut target = idle + (top - idle) * (0.3 + 0.65 * k) * if v < 0.5 { 0.0 } else { 1.0 };
        if c.gas {
            target = target.max(idle + (top - idle) * 0.55 * (1.0 - (v / 8.0).min(1.0))).max(idle + (top - idle) * 0.35);
        }
        if let Some((k, _)) = c.ride {
            target = idle + (top - idle) * k; // s35 drive35: the model's gears
        }
        let a = (dt * if c.ride.is_some() { 12.0 } else if target > self.rpm { 5.0 } else { 3.0 }).min(1.0);
        self.rpm += (target - self.rpm) * a;
        let mix = if self.on_station.is_some() { ENGINE_MIX } else { ENGINE_MIX_OFF } * if audible { 1.0 } else { 0.0 };
        if self.engine_at > 0.0 {
            self.engine_at -= dt;
        } else {
            let step = car_step();
            if let Some(l) = self.loaded.as_ref() {
                for (li, (p, tab)) in l.layers.iter().enumerate().take(3) {
                    let (vol, rate) = interp(tab, self.rpm);
                    let (vol, rate) = (vol * mix, (1.0 + rate).max(0.3) * step);
                    if crate::audio::voice_playing(li) {
                        crate::audio::voice_set(li, rate, vol);
                    } else {
                        crate::audio::voice_play(li, pcm(p), Some(0), rate, vol);
                    }
                }
            }
        }
        // horn (Circle held)
        let horn = c.horn && audible && !horn_pcm.is_empty();
        if horn && !self.horn_on {
            crate::audio::voice_play(V_HORN, horn_pcm, Some(0), car_step(), 0.75);
        } else if !horn && self.horn_on {
            crate::audio::voice_stop(V_HORN);
        }
        self.horn_on = horn;
        // skid: hard turn at speed, hard braking, handbrake
        let lat = c.steer.abs() * v;
        let amount = if v > 4.0 { ((lat - 9.0) / 10.0).max(if c.handbrake && v > 6.0 { 0.7 } else { 0.0 }).max(if c.brake && v > 11.0 { 0.5 } else { 0.0 }) } else { 0.0 };
        let amount = match c.ride {
            Some((_, s)) if v > 3.0 => ((s - 0.15) * 1.3).max(if c.handbrake { 0.4 } else { 0.0 }), // s35 drive35: what the tyres really do
            Some(_) => 0.0,
            None => amount,
        };
        let skid = amount > 0.0 && audible && !self.skid.is_empty();
        if skid && !self.skid_on {
            crate::audio::voice_play(V_SKID, self.skid, Some(0), car_step(), 0.0);
        }
        if skid {
            crate::audio::voice_set(V_SKID, car_step(), (0.35 + amount).min(0.9) * 0.8);
        } else if self.skid_on {
            crate::audio::voice_stop(V_SKID);
        }
        self.skid_on = skid;
    }

    /// The nearest traffic car's engine (layer 0 of the first car set), quiet, by distance.
    fn traffic_engine(&mut self, traffic: Option<(f32, f32)>, audible: bool) {
        let Some((p, tab)) = self.traffic.as_ref() else { return };
        match traffic.filter(|t| t.0 < 30.0 && audible) {
            Some((d, v)) => {
                let att = 1.0 - d / 30.0;
                let rpm = 900.0 + v.abs() * 120.0;
                let (vol, rate) = interp(tab, rpm);
                let (vol, rate) = (vol * 0.45 * att * att, (1.0 + rate).max(0.3) * car_step());
                if crate::audio::voice_playing(V_TRAFFIC) {
                    crate::audio::voice_set(V_TRAFFIC, rate, vol);
                } else {
                    crate::audio::voice_play(V_TRAFFIC, p, Some(0), rate, vol);
                }
            }
            None => crate::audio::voice_stop(V_TRAFFIC),
        }
    }

    /// Load the driven car's engine layers / start / horn (replacing another model's set).
    fn load_car(&mut self) {
        if self.loaded.as_ref().is_some_and(|l| l.idx == self.car) || self.car >= self.cars.len() {
            return;
        }
        if let Some(l) = self.loaded.take() {
            for k in [0, 1, 2, V_HORN, V_ONE, V_ONE + 1] {
                crate::audio::voice_stop(k);
            }
            self.old = Some((l, 0));
        }
        // fail soft: no engine sounds when RAM is short (the set is ~55 KiB)
        if unsafe { sceKernelMaxFreeMemSize() } < 192 * 1024 {
            self.qa_log.push(format!("radio QA: car set skipped, largest free {} KiB", unsafe { sceKernelMaxFreeMemSize() } / 1024));
            return;
        }
        let rd = |n: &str| -> alloc::boxed::Box<[i16]> {
            if n.is_empty() {
                return alloc::boxed::Box::new([]);
            }
            let v = crate::video::read_all(&format!("{DIR}{n}.pcm")).unwrap_or_default();
            v.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
        };
        let cs = &self.cars[self.car];
        let l = Loaded { idx: self.car, layers: cs.layers.iter().take(3).map(|(f, t)| (rd(f), t.clone())).filter(|l| l.0.len() > 2).collect(), start: rd(&cs.start), horn: rd(&cs.horn) };
        self.qa_log.push(format!("radio QA: car set '{}' loaded, {} layers, {} KiB, free {} KiB, largest {} KiB", cs.name, l.layers.len(), l.bytes() / 1024, unsafe { sceKernelTotalFreeMemSize() } / 1024, unsafe { sceKernelMaxFreeMemSize() } / 1024));
        self.loaded = Some(l);
    }

    /// Station name line (top centre, 3 s + 0.5 s fade) while in a car.
    pub fn build(&self, out: &mut Vec<crate::sr_ui::UiQuad>, font: Option<&crate::sr_ui::FontAtlas>) {
        if !self.in_car || self.hud <= 0.0 || self.held {
            return;
        }
        let Some(f) = font else { return };
        let a = self.hud.min(0.5) * 2.0;
        let t = self.station_name().to_ascii_uppercase();
        let px = 16.0;
        let w = f.font.measure(&t) * px / f.font.height().max(1) as f32;
        let x = (240.0 - w * 0.5).min(crate::homie35::left_edge() - w); // s35 homie35: clear of the followers' faces
        crate::sr_ui::text(out, f, &t, x + 1.0, 31.0, px, [0.0, 0.0, 0.0, 0.8 * a], crate::sr_ui::Align::Left);
        crate::sr_ui::text(out, f, &t, x, 30.0, px, [1.0, 0.82, 0.25, a], crate::sr_ui::Align::Left);
    }

    /// QA / log line: station, track, ring fill, underruns, decode + read cost, rpm.
    pub fn stats(&self) -> String {
        let s = crate::audio::radio_stats();
        let dec = if s[2] > 0 { s[1] as f32 / s[2] as f32 } else { 0.0 };
        let mix = if s[9] > 0 { s[8] as f32 / s[9] as f32 } else { 0.0 };
        let rd = if s[3] > 0 { s[4] as f32 / s[3] as f32 / 1000.0 } else { 0.0 };
        format!(
            "station '{}' track '{}' fill {} KiB underruns {} | decode {:.0} us/block ({:.1} us/frame@60) mixer {:.0} us/23ms block | reads {} avg {:.1} ms max {:.1} ms | played {} blocks | rpm {:.0} gear {} horn {} skid {} voices {}",
            if self.in_car { self.station_name() } else { "-" },
            self.now_playing,
            s[6] / 1024,
            s[0],
            dec,
            dec * 22050.0 / 2040.0 / 60.0,
            mix,
            s[3],
            rd,
            s[5] as f32 / 1000.0,
            s[7],
            self.rpm,
            self.gear + 1,
            self.horn_on,
            self.skid_on,
            (0..crate::audio::VOICES).filter(|&k| crate::audio::voice_playing(k)).count()
        )
    }
}

/// QA route (STILWATER_QA_RADIO, frames 100-1000; console.rs puts the player beside a parked car at 150):
/// in (152), gas with a slow weave, next station 300 / 520 / 850, previous 420, horn 380-410,
/// brake 690-744, out 745, back in 790, gas again.
pub fn qa_input(f: u32) -> (CtrlButtons, glam::Vec2) {
    let mut b = CtrlButtons::empty();
    let mut st = glam::Vec2::ZERO;
    if f == 152 || f == 745 || f == 790 {
        b |= CtrlButtons::TRIANGLE;
    }
    if (160..690).contains(&f) || (800..1000).contains(&f) {
        b |= CtrlButtons::CROSS;
        st.x = match (f / 45) % 4 {
            1 => 0.6,
            3 => -0.6,
            _ => 0.0,
        };
    }
    if (690..745).contains(&f) {
        b |= CtrlButtons::SQUARE;
    }
    if f == 300 || f == 520 || f == 850 {
        b |= CtrlButtons::RIGHT;
    }
    if f == 420 {
        b |= CtrlButtons::LEFT;
    }
    if (380..410).contains(&f) {
        b |= CtrlButtons::CIRCLE;
    }
    (b, st)
}
