// SPDX-License-Identifier: Apache-2.0
//! s36 perf36: `psp-pack <packs> chunk36 <in dir> <out dir>`, the LAST step, on the paks strip35 wrote (stilwater props walls church).
//! Half of the static triangles the GE was given never reached the picture (21 % outside it, 29 % facing away): a group (batch x
//! quadrant / LOD segment) is drawn whole or not at all, and the big ones reach round corners. Here the strips INSIDE a group are
//! sorted into pieces of about 20 triangles that lie together and face the same way; the PSP (ge36.rs) leaves out pieces outside
//! the view or facing away. Same triangles, windings, vertices, tables, offsets, file sizes and header flag: the piece table
//! uses the room the strips left free, and the s35 EBOOT draws these paks as before. A group of n indices is now
//!   [piece 1: strips, singles][piece 2: ..] .. [pieces x 8 words][0xF000 | pieces][PRIM words, piece by piece][0xF000 | PRIM words]
//! (the word before the PRIM words is an index < 0xF000 in a group without pieces). One piece, 16 bytes:
//!   u8 PRIM words, u8 triangles (255 = 255 or more), u16 indices, i8 x 6 box (1/127 of the record's half size, rounded outwards),
//!   i8 x 3 facing axis a (1/127), u8 s, i16 m: every corner p (metres from the record's centre) has a.p >= m / 64, and all
//!   triangles face away from an eye e when m / 64 - a.e > s / 255 x (largest distance e .. piece). a = 0: never (cut-outs).
use glam::Vec3;

const MARK: u16 = 0xf000;
const WORDS: usize = 8;

fn u32at(b: &[u8], a: usize) -> u32 {
    u32::from_le_bytes(b[a..a + 4].try_into().unwrap())
}
fn u16at(b: &[u8], a: usize) -> u16 {
    u16::from_le_bytes(b[a..a + 2].try_into().unwrap())
}
fn f32at(b: &[u8], a: usize) -> f32 {
    f32::from_bits(u32at(b, a))
}
fn vec3(b: &[u8], a: usize) -> Vec3 {
    Vec3::new(f32at(b, a), f32at(b, a + 4), f32at(b, a + 8))
}

/// One strip, or one single triangle.
#[derive(Clone)]
struct Atom {
    idx: Vec<u16>,
    tris: Vec<[u16; 3]>,
    lo: Vec3,
    hi: Vec3,
    /// main direction it faces (0..6)
    side: usize,
}

struct Rec<'a> {
    b: &'a [u8],
    verts: usize,
    half: Vec3,
}
impl Rec<'_> {
    fn raw(&self, i: u16) -> [i16; 3] {
        let a = self.verts + i as usize * 12 + 6;
        [0, 2, 4].map(|k| u16at(self.b, a + k) as i16)
    }
    fn pos(&self, i: u16) -> Vec3 {
        let r = self.raw(i);
        Vec3::new(r[0] as f32, r[1] as f32, r[2] as f32) / 32767.0 * self.half
    }
    fn normal(&self, t: &[u16; 3]) -> Vec3 {
        let [a, b, c] = t.map(|i| self.pos(i));
        (b - a).cross(c - a)
    }
}

fn atoms(g: &[u16], r: &Rec) -> Vec<Atom> {
    let l = (g[g.len() - 1] & 0xfff) as usize;
    let mut at = 0;
    let mut out = Vec::new();
    let mut add = |idx: Vec<u16>, tris: Vec<[u16; 3]>| {
        let (mut lo, mut hi, mut n) = (Vec3::MAX, Vec3::MIN, Vec3::ZERO);
        for t in &tris {
            n += r.normal(t);
        }
        for &i in &idx {
            lo = lo.min(r.pos(i));
            hi = hi.max(r.pos(i));
        }
        let k = if n.x.abs() >= n.y.abs() && n.x.abs() >= n.z.abs() { 0 } else if n.y.abs() >= n.z.abs() { 1 } else { 2 };
        out.push(Atom { idx, tris, lo, hi, side: k * 2 + (n[k] < 0.0) as usize });
    };
    for &w in &g[g.len() - 1 - l..g.len() - 1] {
        let n = (w & 0x7fff) as usize;
        let s = &g[at..at + n];
        if w & 0x8000 != 0 {
            for t in s.chunks_exact(3) {
                add(t.to_vec(), vec![[t[0], t[1], t[2]]]);
            }
        } else {
            add(s.to_vec(), (0..n - 2).map(|k| if k % 2 == 0 { [s[k], s[k + 1], s[k + 2]] } else { [s[k + 1], s[k], s[k + 2]] }).collect());
        }
        at += n;
    }
    out
}

/// Pieces of at most `size` triangles (unless one strip is longer): by side, then halved along their longest direction.
fn pieces(at: &[Atom], size: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    for side in 0..6 {
        let mut todo = vec![(0..at.len()).filter(|&i| at[i].side == side).collect::<Vec<_>>()];
        while let Some(mut x) = todo.pop() {
            if x.is_empty() {
                continue;
            }
            let sum: usize = x.iter().map(|&i| at[i].tris.len()).sum();
            if x.len() == 1 || sum <= size {
                out.push(x);
                continue;
            }
            let c = |i: usize| (at[i].lo + at[i].hi) * 0.5;
            let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
            for &i in &x {
                lo = lo.min(c(i));
                hi = hi.max(c(i));
            }
            let e = hi - lo;
            let k = if e.x >= e.y && e.x >= e.z { 0 } else if e.y >= e.z { 1 } else { 2 };
            x.sort_by(|&a, &b| c(a)[k].total_cmp(&c(b)[k]).then(a.cmp(&b)));
            let (mut n, mut m) = (0, 0);
            while m < x.len() - 1 && n * 2 < sum {
                n += at[x[m]].tris.len();
                m += 1;
            }
            let rest = x.split_off(m.max(1));
            todo.push(rest);
            todo.push(x);
        }
    }
    out
}

/// The 16 bytes of a piece, checked against every corner and triangle.
fn table(x: &[Atom], prims: usize, count: usize, two_sided: bool, r: &Rec) -> Option<[u16; WORDS]> {
    let tris: Vec<[u16; 3]> = x.iter().flat_map(|a| a.tris.iter().copied()).collect();
    let (mut lo, mut hi) = ([127i32; 3], [-127i32; 3]);
    for t in &tris {
        for &i in t {
            let v = r.raw(i);
            for k in 0..3 {
                let f = v[k] as f64 * 127.0 / 32767.0;
                lo[k] = lo[k].min((f - 1e-6).floor() as i32).max(-128);
                hi[k] = hi[k].max((f + 1e-6).ceil() as i32).min(127);
                assert!(lo[k] as f64 <= f && hi[k] as f64 >= f - 0.004);
            }
        }
    }
    let ns: Vec<Vec3> = tris.iter().map(|t| r.normal(t)).filter(|n| n.length() > 1e-7).map(|n| n.normalize()).collect();
    let (mut a, mut s, mut m) = ([0i32; 3], 255u32, 0i32);
    let mean = ns.iter().fold(Vec3::ZERO, |p, n| p + *n);
    if !two_sided && mean.length() > 1e-3 {
        let q = (mean.normalize() * 127.0).round();
        let ax = q / 127.0;
        // sin of the widest angle between the axis and a triangle's normal
        let sin = ns.iter().map(|n| if n.dot(ax) <= 0.0 { 2.0 } else { n.cross(ax).length() }).fold(0.0f32, f32::max);
        let low = tris.iter().flatten().map(|&i| r.pos(i).dot(ax)).fold(f32::MAX, f32::min);
        let (si, mi) = ((sin * 255.0).ceil() + 1.0, (low * 64.0).floor() - 1.0);
        if si < 230.0 && mi > -32000.0 && mi < 32000.0 {
            (a, s, m) = ([q.x as i32, q.y as i32, q.z as i32], si as u32, mi as i32);
        }
    }
    if prims > 255 || count > 0xffff {
        return None;
    }
    let by = |lo: i32, hi: i32| (lo & 0xff) as u16 | ((hi & 0xff) as u16) << 8;
    Some([
        prims as u16 | (tris.len().min(255) as u16) << 8,
        count as u16,
        by(lo[0], lo[1]),
        by(lo[2], hi[0]),
        by(hi[1], hi[2]),
        by(a[0], a[1]),
        by(a[2], s as i32),
        m as i16 as u16,
    ])
}

#[derive(Default)]
struct Stat {
    groups: usize,
    cut: usize,
    pieces: usize,
    tris: usize,
    cut_tris: usize,
    faced: usize,
    full: usize,
}

const MIN_TRIS: usize = 16;
const SIZES: [usize; 6] = [20, 26, 34, 48, 72, 120];

fn group(g: &mut Vec<u16>, two_sided: bool, r: &Rec, st: &mut Stat) {
    let n = g.len();
    if n < 3 {
        return;
    }
    st.groups += 1;
    let was = super::strip35::decode(g);
    st.tris += was.len();
    if g[n - 1] < MARK || was.len() < MIN_TRIS {
        return;
    }
    let l = (g[n - 1] & 0xfff) as usize;
    assert!(g[n - 2 - l] < MARK, "chunk36: this pak has pieces already");
    let at = atoms(g, r);
    let mut last = 0;
    for size in SIZES {
        let ps = pieces(&at, size);
        if ps.len() == last {
            continue;
        }
        last = ps.len();
        let (mut idx, mut words, mut tab) = (Vec::new(), Vec::new(), Vec::new());
        let mut ok = true;
        for p in &ps {
            let (i0, w0) = (idx.len(), words.len());
            let (single, strip): (Vec<&usize>, Vec<&usize>) = p.iter().partition(|&&i| at[i].idx.len() == 3);
            for &&i in &strip {
                idx.extend_from_slice(&at[i].idx);
                words.push(at[i].idx.len() as u16);
            }
            for &&i in &single {
                idx.extend_from_slice(&at[i].idx);
            }
            if !single.is_empty() {
                words.push(0x8000 | (single.len() * 3) as u16);
            }
            let x: Vec<Atom> = p.iter().map(|&i| at[i].clone()).collect();
            match table(&x, words.len() - w0, idx.len() - i0, two_sided, r) {
                Some(t) => tab.push(t),
                None => ok = false,
            }
        }
        let faced = tab.iter().filter(|t| t[5] != 0 || t[6] & 0xff != 0).count();
        if ps.len() == 1 && faced == 0 {
            return; // nothing to gain
        }
        let used = idx.len() + ps.len() * WORDS + 1 + words.len() + 1;
        if !ok || used > n || words.len() >= 0xfff || ps.len() >= 0xfff {
            continue; // bigger pieces need less room
        }
        let fill = idx[0];
        let mut o = idx;
        o.resize(n - (used - o.len()), fill);
        o.extend(tab.iter().flatten());
        o.push(MARK | ps.len() as u16);
        o.extend(&words);
        o.push(MARK | words.len() as u16);
        assert_eq!(o.len(), n);
        assert_eq!(super::strip35::canon(super::strip35::decode(&o)), super::strip35::canon(was.clone()), "chunk36: not the same triangles");
        *g = o;
        st.cut += 1;
        st.pieces += ps.len();
        st.cut_tris += was.len();
        st.faced += faced;
        return;
    }
    st.full += 1;
}

fn edit(b: &mut [u8], at: usize, n: usize, verts: usize, half: Vec3, two_sided: bool, st: &mut Stat) {
    let mut g: Vec<u16> = (0..n).map(|k| u16at(b, at + k * 2)).collect();
    group(&mut g, two_sided, &Rec { b, verts, half }, st);
    for (k, v) in g.iter().enumerate() {
        b[at + k * 2..at + k * 2 + 2].copy_from_slice(&v.to_le_bytes());
    }
}

/// The same walk as strip35.rs swp1 / walls.
fn swp1(b: &mut [u8], city: bool) -> Stat {
    let mut st = Stat::default();
    let v2 = u32at(b, 4) >= 2;
    let (cn, co, bo) = (u32at(b, 16) as usize, u32at(b, 20) as usize, u32at(b, 28) as usize);
    for i in 0..cn {
        let a = co + i * if v2 { 64 } else { 48 };
        let (vo, nv, io) = (u32at(b, a + 24) as usize, u32at(b, a + 28) as usize, u32at(b, a + 32) as usize);
        let (fb, bc) = (u32at(b, a + 36) as usize, u32at(b, a + 40) as usize);
        let (near, grp, ql) = if v2 { (f32at(b, a + 52), u32at(b, a + 56), u32at(b, a + 60) as usize) } else { (0.0, 0, 0) };
        if bc == 0 {
            continue;
        }
        assert!(vo + nv * 12 <= io, "chunk36: vertices are not 12 bytes");
        let half = vec3(b, a + 12);
        let bat: Vec<(usize, usize, bool)> = (fb..fb + bc).map(|x| (u32at(b, bo + x * 16 + 8) as usize, u32at(b, bo + x * 16 + 12) as usize, u16at(b, bo + x * 16 + 2) & 1 != 0)).collect();
        let last = bat[bc - 1];
        let table = (io + (last.0 + last.1) * 2 + 3) & !3;
        let (seg, t0) = if city && ql >= 48 + 16 * bc { (4, table + 48) } else if !city && near > 0.0 && grp == 0 && ql >= crate::pak::LOD_SEGS * 4 * bc { (crate::pak::LOD_SEGS, table) } else { (0, 0) };
        for (k, &(first, count, alpha)) in bat.iter().enumerate() {
            let c: Vec<usize> = if seg == 0 { vec![count] } else { (0..seg).map(|s| u32at(b, t0 + (k * seg + s) * 4) as usize).collect() };
            assert_eq!(c.iter().sum::<usize>(), count, "chunk36: segment table");
            let mut at = first;
            for n in c {
                edit(b, io + at * 2, n, vo, half, alpha, &mut st);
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
        let half = vec3(b, t + 12);
        let (nb, idx, tris) = (u32at(b, t + 28) as usize, u32at(b, t + 32) as usize, u32at(b, t + 36) as usize);
        let bat = (idx + tris * 6 + 3) & !3;
        for k in 0..nb {
            let a = t + bat + k * 16;
            let (first, count, alpha) = (u32at(b, a + 8) as usize, u32at(b, a + 12) as usize, u16at(b, a + 2) & 1 != 0);
            edit(b, t + idx + first * 2, count, t + 48, half, alpha, &mut st);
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
        assert_eq!(u32at(&b, flag_at), super::strip35::FLAG, "{n}.pak: run strip35 first");
        let len = b.len();
        let st = if n == "walls" { walls(&mut b) } else { swp1(&mut b, n == "stilwater") };
        assert_eq!(b.len(), len);
        std::fs::write(format!("{dir_out}/{n}.pak"), &b).unwrap();
        println!("chunk36 {n}: {} groups, {} in {} pieces ({} faced), {} of {} tris in them, no room {}, {:.1}s", st.groups, st.cut, st.pieces, st.faced, st.cut_tris, st.tris, st.full, t0.elapsed().as_secs_f32());
    }
}
