// SPDX-License-Identifier: Apache-2.0
//! s7: the retail SR1 sidewalk graph for the PSP peds. Parsing = desktop
//! ped_spawn/sidewalk.rs `parse` (peds34: sr_city.bbcity_xbox2 section 2, big endian,
//! game x mirrored to engine x). `psp-pack <packfiles> sidewalk <out file>` writes
//! `sidewalk.bin` (little endian):
//!   "SWS1", u32 nodes, u32 edges,
//!   node: f32 x, y, z (engine space),
//!   edge: u32 a, u32 b, u32 flags (1 = linked to a traffic lane: a road crossing,
//!         retail never spawns there), f32 quad[4][2] (x, z: c0->c1 one side A->B,
//!         c3->c2 the other side).

// s12 traf12: `sidewalk <dir>\\roads.pak` writes the retail traffic lane network (roads.rs)
// instead (dispatched here so psp-pack main.rs stays untouched).
#[path = "roads.rs"]
mod roads;

fn be32(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn bef(d: &[u8], o: usize) -> f32 {
    f32::from_bits(be32(d, o))
}

pub fn build(packs: &sr_formats::vpp::PackSet, out: &str) {
    let d = packs.read("sr_city.bbcity_xbox2").expect("sr_city.bbcity_xbox2");
    if out.to_ascii_lowercase().ends_with("roads.pak") {
        let (b, report) = roads::convert(&d).expect("roads");
        std::fs::write(out, &b).expect("write roads.pak");
        println!("{report} -> {out}");
        return;
    }
    assert_eq!(be32(&d, 0), 0xBBC1_7EEE, "not a bbcity file");
    let s1 = be32(&d, 0x2100) as usize;
    let cur = (0x2104 + s1).div_ceil(64) * 64;
    let size = be32(&d, cur) as usize;
    let s = cur + 4;
    let (n, no, e, eo) = (be32(&d, s) as usize, be32(&d, s + 4) as usize, be32(&d, s + 8) as usize, be32(&d, s + 12) as usize);
    assert!(n > 0 && e > 0 && no + n * 60 <= size && eo + e * 48 <= size, "bad sidewalk section");
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(b"SWS1");
    b.extend_from_slice(&(n as u32).to_le_bytes());
    b.extend_from_slice(&(e as u32).to_le_bytes());
    for i in 0..n {
        let o = s + no + 60 * i;
        for v in [-bef(&d, o + 32), bef(&d, o + 44), bef(&d, o + 36)] {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut lanes = 0;
    let mut km = 0.0f32;
    for i in 0..e {
        let o = s + eo + 48 * i;
        let (ra, rb) = (be32(&d, o) as usize, be32(&d, o + 4) as usize);
        let lane = be32(&d, o + 44) != u32::MAX;
        lanes += lane as u32;
        for v in [(ra / 60) as u32, (rb / 60) as u32, lane as u32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let mut q = [[0.0f32; 2]; 4];
        for k in 0..4 {
            q[k] = [-bef(&d, o + 8 + k * 8), bef(&d, o + 12 + k * 8)];
            for v in q[k] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        km += ((q[0][0] - q[1][0]).hypot(q[0][1] - q[1][1])) / 1000.0;
    }
    std::fs::write(out, &b).expect("write sidewalk.bin");
    println!("sidewalk: {n} nodes, {e} edges ({lanes} lane-linked), ~{km:.1} km, {} KiB -> {out}", b.len() / 1024);
}

/// s33 bake33: points every ~1 m on the retail traffic lanes (feet height = lane - 1.0 m, the lanes lie
/// 1 m above the road) and on the sidewalk ribbons (3 across): known walkable, the seeds of bake33.rs.
pub fn seeds(packs: &sr_formats::vpp::PackSet) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    let d = packs.read("sr_city.bbcity_xbox2").expect("sr_city.bbcity_xbox2");
    let (r, _) = roads::convert(&d).expect("roads");
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let f = |o: usize| f32::from_bits(u32_at(&r, o)) as f64;
    let (n, qu, org) = (u32_at(&r, 4) as usize, f(16), [f(20), f(24), f(28)]);
    let mut lanes = Vec::new();
    for i in 0..n {
        let o = 32 + i * 8;
        let (p0, np) = (u16::from_le_bytes([r[o], r[o + 1]]) as usize, r[o + 2] as usize);
        let p: Vec<[f64; 3]> = (0..np)
            .map(|k| {
                [0, 1, 2].map(|c| {
                    let a = 32 + n * 8 + (p0 + k) * 6 + c * 2;
                    org[c] + i16::from_le_bytes([r[a], r[a + 1]]) as f64 * qu
                })
            })
            .collect();
        for w in p.windows(2) {
            let v = [0, 1, 2].map(|c| w[1][c] - w[0][c]);
            let m = ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as usize).max(1);
            for k in 0..m {
                let q = [0, 1, 2].map(|c| (w[0][c] + v[c] * k as f64 / m as f64) as f32);
                lanes.push([q[0], q[1] - 1.0, q[2]]);
            }
        }
    }
    let s1 = be32(&d, 0x2100) as usize;
    let s = (0x2104 + s1).div_ceil(64) * 64 + 4;
    let (no, e, eo) = (be32(&d, s + 4) as usize, be32(&d, s + 8) as usize, be32(&d, s + 12) as usize);
    let mut sides = Vec::new();
    for i in 0..e {
        let o = s + eo + 48 * i;
        let y = |k: usize| bef(&d, s + no + be32(&d, o + k * 4) as usize / 60 * 60 + 44) as f64;
        let q = [0, 1, 2, 3].map(|k| [-bef(&d, o + 8 + k * 8) as f64, bef(&d, o + 12 + k * 8) as f64]);
        let (y0, y1) = (y(0), y(1));
        let m = ((q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1]) as usize).max(1);
        for k in 0..=m {
            let t = k as f64 / m as f64;
            let a = [0, 1].map(|c| q[0][c] + (q[1][c] - q[0][c]) * t);
            let b = [0, 1].map(|c| q[3][c] + (q[2][c] - q[3][c]) * t);
            for w in [0.1, 0.5, 0.9] {
                sides.push([(a[0] + (b[0] - a[0]) * w) as f32, (y0 + (y1 - y0) * t) as f32, (a[1] + (b[1] - a[1]) * w) as f32]);
            }
        }
    }
    println!("bake33: seeds {} lane, {} sidewalk points", lanes.len(), sides.len());
    (lanes, sides)
}
