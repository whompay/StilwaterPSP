// SPDX-License-Identifier: Apache-2.0
//! s35 look35: `psp-pack <packs> strip35 <in dir> <out dir>` turns the triangle lists of the FINISHED paks (stilwater props walls
//! church, after `relight`) into triangle strips. Same triangles, windings, vertices, tables, offsets and file sizes: only the
//! order of the indices inside every separately drawn group (batch, batch x quadrant, batch x LOD segment) changes.
//! Why: the PSP's GE fetches and transforms every index of a list (3 a triangle; no vertex cache is documented); strips need
//! ~1.7. A strip leaves room behind it in the group's range, so the lengths are kept there. Group of n indices:
//!   [strip indices ..][indices of single triangles ..] .. [one word per PRIM ..][0xF000 | number of PRIM words]
//! PRIM word = strip length, or 0x8000 | index count for the single triangles. A group whose last index is < 0xF000 is still a
//! plain list (too small to gain; records have far fewer vertices). Header flag FLAG replaces light34's.
use std::collections::HashMap;

pub const FLAG: u32 = 0x3533_4c31;
const MARK: u16 = 0xf000;

fn u32at(b: &[u8], a: usize) -> u32 {
    u32::from_le_bytes(b[a..a + 4].try_into().unwrap())
}
fn u16at(b: &[u8], a: usize) -> u16 {
    u16::from_le_bytes(b[a..a + 2].try_into().unwrap())
}

#[derive(Default)]
struct Stat {
    groups: usize,
    stripped: usize,
    tris: usize,
    verts: usize,
    prims: usize,
}

pub(crate) fn strips(tris: &[[u16; 3]]) -> (Vec<Vec<u16>>, Vec<u16>) {
    let mut ed: HashMap<(u16, u16), Vec<u32>> = HashMap::with_capacity(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            ed.entry((t[k], t[(k + 1) % 3])).or_default().push(i as u32);
        }
    }
    let mut used = vec![false; tris.len()];
    let mut seen = vec![0u32; tris.len()];
    let mut stamp = 0u32;
    let free = |a: u16, b: u16, used: &[bool], seen: &[u32], stamp: u32| -> usize { ed.get(&(a, b)).map_or(0, |v| v.iter().filter(|&&i| !used[i as usize] && seen[i as usize] != stamp).count()) };
    // of the free triangles behind an edge: the one with the fewest free neighbours of its own
    let next = |a: u16, b: u16, used: &[bool], seen: &[u32], stamp: u32| -> Option<(u32, u16)> {
        ed.get(&(a, b))?
            .iter()
            .filter(|&&i| !used[i as usize] && seen[i as usize] != stamp)
            .map(|&i| {
                let t = &tris[i as usize];
                let c = if t[0] == a && t[1] == b { t[2] } else if t[1] == a && t[2] == b { t[0] } else { t[1] };
                (i, c)
            })
            .min_by_key(|&(_, c)| free(c, b, used, seen, stamp) + free(a, c, used, seen, stamp))
    };
    // start where the fewest neighbours are left (buckets, refreshed lazily)
    let mut heap = std::collections::BinaryHeap::new();
    let seen0 = vec![0u32; tris.len()];
    let nb = |i: usize, used: &[bool]| (0..3).filter(|&k| free(tris[i][(k + 1) % 3], tris[i][k], used, &seen0, 1) > 0).count();
    for i in 0..tris.len() {
        heap.push(std::cmp::Reverse((nb(i, &used), i)));
    }
    let (mut out, mut tail) = (Vec::new(), Vec::new());
    while let Some(std::cmp::Reverse((n, i))) = heap.pop() {
        if used[i] {
            continue;
        }
        let now = nb(i, &used);
        if now < n {
            heap.push(std::cmp::Reverse((now, i)));
            continue;
        }
        let t = tris[i];
        let mut best: (Vec<u16>, Vec<u32>) = (Vec::new(), Vec::new());
        for r in 0..3 {
            stamp += 1;
            let mut s = vec![t[r], t[(r + 1) % 3], t[(r + 2) % 3]];
            let mut us = vec![i as u32];
            seen[i] = stamp;
            loop {
                let n = s.len();
                let (a, b) = if n % 2 == 0 { (s[n - 2], s[n - 1]) } else { (s[n - 1], s[n - 2]) };
                let Some((j, c)) = next(a, b, &used, &seen, stamp) else { break };
                seen[j as usize] = stamp;
                s.push(c);
                us.push(j);
            }
            if s.len() > best.0.len() {
                best = (s, us);
            }
        }
        for j in &best.1 {
            used[*j as usize] = true;
        }
        if best.0.len() == 3 {
            tail.extend_from_slice(&best.0);
        } else {
            out.push(best.0);
        }
    }
    (out, tail)
}

/// Triangles of a group (list or packed), as the PSP decodes them.
pub(crate) fn decode(g: &[u16]) -> Vec<[u16; 3]> {
    let last = *g.last().unwrap();
    if last < MARK {
        return g.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    }
    let l = (last & 0xfff) as usize;
    let (mut at, mut out) = (0, Vec::new());
    for &w in &g[g.len() - 1 - l..g.len() - 1] {
        let n = (w & 0x7fff) as usize;
        let s = &g[at..at + n];
        if w & 0x8000 != 0 {
            out.extend(s.chunks_exact(3).map(|t| [t[0], t[1], t[2]]));
        } else {
            out.extend((0..n - 2).map(|k| if k % 2 == 0 { [s[k], s[k + 1], s[k + 2]] } else { [s[k + 1], s[k], s[k + 2]] }));
        }
        at += n;
    }
    out
}
pub(crate) fn canon(mut v: Vec<[u16; 3]>) -> Vec<[u16; 3]> {
    v.retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    for t in &mut v {
        while t[0] > t[1] || t[0] > t[2] {
            t.rotate_left(1);
        }
    }
    v.sort_unstable();
    v
}

fn group(b: &mut [u8], at: usize, n: usize, st: &mut Stat) {
    if n < 3 {
        return;
    }
    let g: Vec<u16> = (0..n).map(|k| u16at(b, at + k * 2)).collect();
    assert!(g.iter().all(|&i| i < MARK), "strip35: index >= 0xF000 (already stripped, or a record with too many vertices)");
    st.groups += 1;
    st.tris += n / 3;
    let tris: Vec<[u16; 3]> = g.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
    if tris.len() >= 2 {
        let (s, tail) = strips(&tris);
        let sent = s.iter().map(Vec::len).sum::<usize>() + tail.len();
        let l = s.len() + (!tail.is_empty()) as usize;
        if !s.is_empty() && sent + l + 1 <= n && l < 0xfff && tail.len() < 0x7fff && s.iter().all(|x| x.len() < 0x7fff) {
            let mut o: Vec<u16> = s.iter().flatten().copied().chain(tail.iter().copied()).collect();
            o.resize(n - 1 - l, g[0]);
            o.extend(s.iter().map(|x| x.len() as u16));
            if !tail.is_empty() {
                o.push(0x8000 | tail.len() as u16);
            }
            o.push(MARK | l as u16);
            assert_eq!(o.len(), n);
            assert_eq!(canon(decode(&o)), canon(decode(&g)), "strip35: not the same triangles");
            for (k, v) in o.iter().enumerate() {
                b[at + k * 2..at + k * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
            st.stripped += 1;
            st.verts += sent;
            st.prims += l;
            return;
        }
    }
    st.verts += n;
    st.prims += 1;
}

fn swp1(b: &mut [u8], city: bool) -> Stat {
    let mut st = Stat::default();
    let v2 = u32at(b, 4) >= 2;
    let (cn, co, bo) = (u32at(b, 16) as usize, u32at(b, 20) as usize, u32at(b, 28) as usize);
    for i in 0..cn {
        let a = co + i * if v2 { 64 } else { 48 };
        let io = u32at(b, a + 32) as usize;
        let (fb, bc) = (u32at(b, a + 36) as usize, u32at(b, a + 40) as usize);
        let (near, grp, ql) = if v2 { (f32::from_bits(u32at(b, a + 52)), u32at(b, a + 56), u32at(b, a + 60) as usize) } else { (0.0, 0, 0) };
        if bc == 0 {
            continue;
        }
        let bat: Vec<(usize, usize)> = (fb..fb + bc).map(|x| (u32at(b, bo + x * 16 + 8) as usize, u32at(b, bo + x * 16 + 12) as usize)).collect();
        let last = bat[bc - 1];
        let table = (io + (last.0 + last.1) * 2 + 3) & !3;
        // the same tables the PSP looks at (world.rs quads / lod_table)
        let (seg, t0) = if city && ql >= 48 + 16 * bc { (4, table + 48) } else if !city && near > 0.0 && grp == 0 && ql >= crate::pak::LOD_SEGS * 4 * bc { (crate::pak::LOD_SEGS, table) } else { (0, 0) };
        for (k, &(first, count)) in bat.iter().enumerate() {
            if seg == 0 {
                group(b, io + first * 2, count, &mut st);
                continue;
            }
            let c: Vec<usize> = (0..seg).map(|s| u32at(b, t0 + (k * seg + s) * 4) as usize).collect();
            assert_eq!(c.iter().sum::<usize>(), count, "strip35: segment table");
            let mut at = first;
            for n in c {
                group(b, io + at * 2, n, &mut st);
                at += n;
            }
        }
    }
    st
}

fn walls(b: &mut [u8]) -> Stat {
    let mut st = Stat::default();
    let (nc, co) = (u32at(b, 16) as usize, u32at(b, 20) as usize);
    for i in 0..nc {
        let t = u32at(b, co + i * 16 + 4) as usize;
        let (nb, idx, tris) = (u32at(b, t + 28) as usize, u32at(b, t + 32) as usize, u32at(b, t + 36) as usize);
        let bat = (idx + tris * 6 + 3) & !3;
        for k in 0..nb {
            let a = t + bat + k * 16;
            let (first, count) = (u32at(b, a + 8) as usize, u32at(b, a + 12) as usize);
            group(b, t + idx + first * 2, count, &mut st);
        }
    }
    st
}

pub fn run(dir_in: &str, dir_out: &str) {
    let t0 = std::time::Instant::now();
    std::fs::create_dir_all(dir_out).unwrap();
    for n in ["stilwater", "props", "church", "walls"] {
        let mut b = std::fs::read(format!("{dir_in}/{n}.pak")).unwrap();
        let (sw, flag_at) = (&b[..4] == b"SWP1", if n == "walls" { 28 } else { 56 });
        assert!(sw || &b[..4] == b"SWW1", "{n}.pak: magic");
        assert_eq!(u32at(&b, flag_at), crate::light34::FLAG, "{n}.pak is not a relit pak (or already stripped)");
        let len = b.len();
        let st = if n == "walls" { walls(&mut b) } else { swp1(&mut b, n == "stilwater") };
        b[flag_at..flag_at + 4].copy_from_slice(&FLAG.to_le_bytes());
        assert_eq!(b.len(), len);
        std::fs::write(format!("{dir_out}/{n}.pak"), &b).unwrap();
        println!("strip35 {n}: {} groups ({} stripped), {} tris, vertices sent {} -> {} ({:.2} a tri), {} PRIMs, {:.1}s", st.groups, st.stripped, st.tris, st.tris * 3, st.verts, st.verts as f32 / st.tris.max(1) as f32, st.prims, t0.elapsed().as_secs_f32());
    }
}
