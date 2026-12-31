// SPDX-License-Identifier: Apache-2.0
//! s12 traf12: the retail SR1 ambient traffic lane network for the PSP street traffic
//! (src/traffic.rs). Parsing = desktop stilwater-traffic2 retail_net.rs `parse_lanes`
//! (sr_city.bbcity_xbox2 directory at 0x2100, 92-byte lane records, cubic Bezier points,
//! big endian, game x mirrored to engine x). Built by `psp-pack <packfiles> sidewalk <dir>\roads.pak`
//! (dispatched from sidewalk.rs so main.rs stays untouched). `roads.pak` (little endian):
//!   header 32 bytes: "SWR1", u32 lanes, u32 points, u32 succ, f32 q (metres per unit, x / z / y),
//!                    f32 ox, f32 oy, f32 oz (origin)
//!   lane 8 bytes:    u16 first point, u8 points, u8 succ count | 0x80 freeway lane,
//!                    u16 first succ, u16 length in dm
//!   point 6 bytes:   i16 x, y, z  (engine = origin + v * q)
//!   succ 2 bytes:    u16 lane (the lanes that start where this one ends)
//! Curves are sampled like the desktop (<= 2 m chords) and then thinned (Douglas-Peucker 0.2 m).

use std::collections::HashMap;

fn be32(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn bef(d: &[u8], o: usize) -> f32 {
    f32::from_bits(be32(d, o))
}
type P = [f32; 3];
fn v3(d: &[u8], o: usize) -> P {
    [-bef(d, o), bef(d, o + 4), bef(d, o + 8)]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: P) -> f32 {
    dot(a, a).sqrt()
}

struct Lane {
    flags: u32,
    points: Vec<P>,
}

fn parse(d: &[u8]) -> Result<Vec<Lane>, String> {
    if be32(d, 0) != 0xBBC1_7EEE {
        return Err("not a bbcity file".into());
    }
    const DIR: usize = 0x2100;
    let n_lanes = be32(d, DIR + 4) as usize;
    let lane_base = DIR + be32(d, DIR + 8) as usize + 16;
    let pt_base = DIR + be32(d, DIR + 0x10) as usize + 4;
    let np = be32(d, DIR + 0x14) as usize;
    if n_lanes == 0 || n_lanes > 60_000 || np == 0 || np > 1_000_000 {
        return Err(format!("bad counts lanes {n_lanes} points {np}"));
    }
    if pt_base + np * 36 > d.len() || lane_base + n_lanes * 92 > d.len() {
        return Err("tables past end of file".into());
    }
    let (h_in, h_out) = (pt_base + np * 12, pt_base + np * 24);
    let mut out = Vec::with_capacity(n_lanes);
    let mut start = 0usize;
    for i in 0..n_lanes {
        let o = lane_base + 92 * i;
        let flags = be32(d, o);
        let end = be32(d, o + 80) as usize / 12;
        let (s, e) = if end > start && end <= np && end - start <= 64 { (start, end) } else { (start, (start + 2).min(np)) };
        start = e.max(start);
        if e < s + 2 {
            out.push(Lane { flags, points: Vec::new() });
            continue;
        }
        let mut points = vec![v3(d, pt_base + 12 * s)];
        for k in s..e - 1 {
            let (b0, b1, b2, b3) = (v3(d, pt_base + 12 * k), v3(d, h_out + 12 * k), v3(d, h_in + 12 * (k + 1)), v3(d, pt_base + 12 * (k + 1)));
            let chord = len(sub(b3, b0));
            let t = {
                let c = sub(b3, b0);
                let l = len(c).max(1e-6);
                [c[0] / l, c[1] / l, c[2] / l]
            };
            let dev = |p: P| {
                let r = sub(p, b0);
                let a = dot(r, t);
                len(sub(r, [t[0] * a, t[1] * a, t[2] * a]))
            };
            let steps = if dev(b1) < 0.05 && dev(b2) < 0.05 { 1 } else { ((chord / 2.0).ceil() as usize).clamp(2, 24) };
            for st in 1..=steps {
                let t = st as f32 / steps as f32;
                let m = 1.0 - t;
                let w = [m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t];
                points.push([0, 1, 2].map(|c| b0[c] * w[0] + b1[c] * w[1] + b2[c] * w[2] + b3[c] * w[3]));
            }
        }
        if !points.iter().all(|p| p.iter().all(|v| v.is_finite())) {
            points.clear();
        }
        out.push(Lane { flags, points });
    }
    Ok(out)
}

fn seg_dist(p: P, a: P, b: P) -> f32 {
    let d = sub(b, a);
    let q = sub(p, a);
    let l2 = dot(d, d);
    let t = if l2 > 1e-8 { (dot(q, d) / l2).clamp(0.0, 1.0) } else { 0.0 };
    len(sub(q, [d[0] * t, d[1] * t, d[2] * t]))
}

fn simplify(points: &[P], eps: f32) -> Vec<P> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let mut best = None;
        let mut max = eps;
        for i in a + 1..b {
            let d = seg_dist(points[i], points[a], points[b]);
            if d > max {
                max = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            keep[i] = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    points.iter().enumerate().filter_map(|(i, p)| keep[i].then_some(*p)).collect()
}

/// The roads.pak bytes and a one-line report.
pub fn convert(d: &[u8]) -> Result<(Vec<u8>, String), String> {
    let raw = parse(d)?;
    let lanes: Vec<(u32, Vec<P>)> = raw.into_iter().filter(|l| l.points.len() >= 2).map(|l| (l.flags, simplify(&l.points, 0.2))).collect();
    if lanes.is_empty() || lanes.len() > 65_000 {
        return Err(format!("{} lanes", lanes.len()));
    }
    let key = |p: P| ((p[0] * 10.0).round() as i32, (p[1] * 2.0).round() as i32, (p[2] * 10.0).round() as i32);
    let mut starts: HashMap<(i32, i32, i32), Vec<u16>> = HashMap::new();
    for (i, (_, pts)) in lanes.iter().enumerate() {
        starts.entry(key(pts[0])).or_default().push(i as u16);
    }
    // bounds -> origin + quantum (i16)
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (_, pts) in &lanes {
        for p in pts {
            for c in 0..3 {
                lo[c] = lo[c].min(p[c]);
                hi[c] = hi[c].max(p[c]);
            }
        }
    }
    let origin = [0, 1, 2].map(|c| ((lo[c] + hi[c]) * 0.5).round());
    let extent = (0..3).map(|c| (hi[c] - origin[c]).max(origin[c] - lo[c])).fold(0.0f32, f32::max);
    let q = ((extent / 32000.0) * 64.0).ceil() / 64.0; // multiple of 1/64 m
    let mut lane_b = Vec::new();
    let mut pt_b = Vec::new();
    let mut succ_b = Vec::new();
    let (mut npts, mut nsucc, mut dead, mut fwy, mut maxerr) = (0u32, 0u32, 0u32, 0u32, 0.0f32);
    let mut hist: HashMap<u32, u32> = HashMap::new();
    for (i, (flags, pts)) in lanes.iter().enumerate() {
        *hist.entry(*flags).or_default() += 1;
        let end = *pts.last().unwrap();
        let next: Vec<u16> = starts.get(&key(end)).map(|v| v.iter().copied().filter(|&j| j as usize != i).take(255).collect()).unwrap_or_default();
        if next.is_empty() {
            dead += 1;
        }
        let length: f32 = pts.windows(2).map(|w| len(sub(w[1], w[0]))).sum();
        let free = flags & 0x10 != 0;
        fwy += free as u32;
        if npts + pts.len() as u32 > 65535 || pts.len() > 255 || next.len() > 127 || nsucc + next.len() as u32 > 65535 {
            return Err(format!("lane {i}: {} points / {} links do not fit (total {npts} points)", pts.len(), next.len()));
        }
        lane_b.extend_from_slice(&(npts as u16).to_le_bytes());
        lane_b.push(pts.len() as u8);
        lane_b.push(next.len() as u8 | if free { 0x80 } else { 0 });
        lane_b.extend_from_slice(&(nsucc as u16).to_le_bytes());
        lane_b.extend_from_slice(&((length * 10.0).round().min(65535.0) as u16).to_le_bytes());
        for p in pts {
            for c in 0..3 {
                let v = ((p[c] - origin[c]) / q).round().clamp(-32767.0, 32767.0);
                maxerr = maxerr.max((origin[c] + v * q - p[c]).abs());
                pt_b.extend_from_slice(&(v as i16).to_le_bytes());
            }
            npts += 1;
        }
        for j in next {
            succ_b.extend_from_slice(&j.to_le_bytes());
            nsucc += 1;
        }
    }
    if nsucc > 65535 {
        return Err(format!("{nsucc} successors > u16"));
    }
    let mut b = Vec::new();
    b.extend_from_slice(b"SWR1");
    for v in [lanes.len() as u32, npts, nsucc] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [q, origin[0], origin[1], origin[2]] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&lane_b);
    b.extend_from_slice(&pt_b);
    b.extend_from_slice(&succ_b);
    let mut h: Vec<_> = hist.into_iter().collect();
    h.sort_by(|a, b| b.1.cmp(&a.1));
    let report = format!(
        "roads: {} lanes ({fwy} freeway, {dead} dead ends), {npts} points, {nsucc} links, q {q} m (max err {maxerr:.3} m), bounds {lo:?}..{hi:?}, {} KiB, flags {:x?}",
        lanes.len(),
        b.len() / 1024,
        &h[..h.len().min(12)]
    );
    Ok((b, report))
}
