// SPDX-License-Identifier: Apache-2.0
//! setup189: the front end's moving pictures straight from the player's disc, without Python or the desktop's baked caches:
//! `psp-pack <packfiles> fe-video <out dir> <videos dir> <name>`: videos/<name>.bik -> <name>.swp (480 x 272, every 2nd picture) and,
//! for the logos, <name>.pcm (22050 Hz mono); `fe-stills <out dir>`: legal.ppm / title.ppm (fe-audio) -> one-picture .swp files.
//! SWP1 = tools/video/swp.py (the PSP's src/video.rs reads it). Bink is decoded by FFmpeg (ffmpeg/, stilwater-ffmpeg.dll).
use flate2::{Compression, write::DeflateEncoder};
use std::io::{Seek, Write};

#[repr(C)]
struct SwBink { _p: [u8; 0] }
// linked by build.rs
unsafe extern "C" {
    fn swbink_open(w: i32, h: i32, tag: u32, flags: u32) -> *mut SwBink;
    fn swbink_frame(b: *mut SwBink, data: *const u8, n: i32, out: *mut u8) -> i32;
    fn swbink_audio_open(rate: i32, channels: i32, dct: i32, tag: u32) -> *mut SwBink;
    fn swbink_audio(b: *mut SwBink, data: *const u8, n: i32, out: *mut f32, cap: i32) -> i32;
    fn swbink_close(b: *mut SwBink);
}

const W: usize = 480;
const H: usize = 272;
type Rgb = Vec<[u8; 3]>;

struct Swp { f: std::io::BufWriter<std::fs::File>, index: Vec<(u32, u32)>, us: u32, looped: bool, prev: Vec<u8> }
impl Swp {
    fn new(path: &str, us: u32, looped: bool) -> Self {
        let mut f = std::io::BufWriter::new(std::fs::File::create(path).expect("create swp"));
        f.write_all(&[0; 32]).unwrap();
        Self { f, index: Vec::new(), us, looped, prev: Vec::new() }
    }
    fn add(&mut self, cur: Vec<u8>, pal: Option<&[[u8; 3]]>) {
        let ops = ops(&cur, if pal.is_some() { None } else { Some(&self.prev) });
        let mut z = DeflateEncoder::new(Vec::new(), Compression::best());
        z.write_all(&ops).unwrap();
        let z = z.finish().unwrap();
        let (body, deflated) = if z.len() < ops.len() { (z, 2u8) } else { (ops, 0) };
        let mut rec = vec![pal.is_some() as u8 | deflated, 0, 0, 0];
        rec.extend_from_slice(&(body.len() as u32).to_le_bytes());
        if let Some(p) = pal {
            for i in 0..256 {
                let c = p.get(i).copied().unwrap_or_default().map(u16::from);
                rec.extend_from_slice(&((c[0] >> 3) | (c[1] >> 2) << 5 | (c[2] >> 3) << 11).to_le_bytes());
            }
        }
        rec.extend_from_slice(&body);
        self.index.push((self.f.stream_position().unwrap() as u32, rec.len() as u32));
        rec.resize(rec.len().next_multiple_of(4), 0);
        self.f.write_all(&rec).unwrap();
        self.prev = cur;
    }
    fn close(mut self) -> usize {
        let at = self.f.stream_position().unwrap() as u32;
        for (o, n) in &self.index {
            self.f.write_all(&o.to_le_bytes()).unwrap();
            self.f.write_all(&n.to_le_bytes()).unwrap();
        }
        self.f.rewind().unwrap();
        let mut h = b"SWP1".to_vec();
        h.extend_from_slice(&(W as u16).to_le_bytes());
        h.extend_from_slice(&(H as u16).to_le_bytes());
        for v in [self.us, self.index.len() as u32, at, self.looped as u32] { h.extend_from_slice(&v.to_le_bytes()); }
        self.f.write_all(&h).unwrap();
        self.f.flush().unwrap();
        self.index.len()
    }
}

/// b = type << 6 | n - 1 (63: u16 n - 64 follows); 0 literal, 1 keep the previous picture, 2 fill
fn head(t: u8, n: usize, out: &mut Vec<u8>) {
    if n - 1 < 63 { out.push(t << 6 | (n - 1) as u8) } else { out.push(t << 6 | 63); out.extend_from_slice(&((n - 64) as u16).to_le_bytes()); }
}
const MOST: usize = 65535 + 64;
fn literal(c: &[u8], out: &mut Vec<u8>) {
    for p in c.chunks(MOST) { head(0, p.len(), out); out.extend_from_slice(p); }
}
fn ops(cur: &[u8], prev: Option<&[u8]>) -> Vec<u8> {
    let mut segs: Vec<(usize, usize, bool)> = Vec::new();
    let same = |i: usize| prev.is_some_and(|p| p[i] == cur[i]);
    let mut s = 0;
    while s < cur.len() {
        let k = same(s);
        let mut e = s + 1;
        while e < cur.len() && same(e) == k { e += 1; }
        let keep = k && (e - s >= 3 || segs.is_empty());
        match segs.last_mut() { Some(l) if l.2 == keep => l.1 = e, _ => segs.push((s, e, keep)) }
        s = e;
    }
    let mut out = Vec::new();
    for (s, e, keep) in segs {
        if keep {
            let mut n = e - s;
            while n > 0 { let m = n.min(MOST); head(1, m, &mut out); n -= m; }
            continue;
        }
        let c = &cur[s..e];
        let (mut done, mut a) = (0, 0);
        while a < c.len() {
            let mut b = a + 1;
            while b < c.len() && c[b] == c[a] { b += 1; }
            if b - a >= 6 {
                literal(&c[done..a], &mut out);
                let mut n = b - a;
                while n > 0 { let m = n.min(MOST); head(2, m, &mut out); out.push(c[a]); n -= m; }
                done = b;
            }
            a = b;
        }
        literal(&c[done..], &mut out);
    }
    out
}

/// 256 colours for some pictures: median cut over 6 bits a channel
fn palette(seg: &[Rgb]) -> Vec<[u8; 3]> {
    let mut hist = vec![[0u32; 4]; 1 << 18];
    for f in seg {
        for y in (0..H).step_by(2) {
            for x in (0..W).step_by(2) {
                let c = f[y * W + x];
                let h = &mut hist[(c[0] as usize >> 2) << 12 | (c[1] as usize >> 2) << 6 | c[2] as usize >> 2];
                for k in 0..3 { h[k] += c[k] as u32; }
                h[3] += 1;
            }
        }
    }
    let all: Vec<([u8; 3], [u32; 4])> = hist.iter().enumerate().filter(|(_, h)| h[3] > 0).map(|(i, h)| ([(i >> 12) as u8, (i >> 6 & 63) as u8, (i & 63) as u8], *h)).collect();
    let info = |b: &[([u8; 3], [u32; 4])]| {
        let (mut lo, mut hi, mut n) = ([255u8; 3], [0u8; 3], 0u64);
        for (c, h) in b { for k in 0..3 { lo[k] = lo[k].min(c[k]); hi[k] = hi[k].max(c[k]); } n += h[3] as u64; }
        let k = (0..3).max_by_key(|&k| hi[k] - lo[k]).unwrap();
        (k, (hi[k] - lo[k]) as f64 * (n as f64).sqrt())
    };
    let i0 = info(&all);
    let mut boxes = vec![(all, i0)];
    while boxes.len() < 256 {
        let i = (0..boxes.len()).max_by(|&a, &b| boxes[a].1.1.total_cmp(&boxes[b].1.1)).unwrap();
        if boxes[i].1.1 <= 0.0 { break; }
        let (mut b, (k, _)) = boxes.swap_remove(i);
        b.sort_by_key(|c| c.0[k]);
        let total: u64 = b.iter().map(|c| c.1[3] as u64).sum();
        let (mut acc, mut cut) = (0u64, 1);
        for (j, c) in b.iter().enumerate() {
            acc += c.1[3] as u64;
            if acc * 2 >= total { cut = (j + 1).clamp(1, b.len() - 1); break; }
        }
        let r = b.split_off(cut);
        let (ib, ir) = (info(&b), info(&r));
        boxes.push((b, ib));
        boxes.push((r, ir));
    }
    boxes.iter().map(|(b, _)| {
        let mut s = [0u64; 4];
        for (_, h) in b { for k in 0..4 { s[k] += h[k] as u64; } }
        [0, 1, 2].map(|k| (s[k] / s[3].max(1)) as u8)
    }).collect()
}

fn segment(w: &mut Swp, seg: &[Rgb]) {
    let pal = palette(seg);
    let mut near = vec![u16::MAX; 1 << 18];
    let mut prev: Vec<u8> = Vec::new();
    for f in seg {
        let idx: Vec<u8> = f.iter().enumerate().map(|(i, c)| {
            if let Some(&p) = prev.get(i) {
                let q = pal[p as usize]; // hardly changed: keep the old colour (steady picture, small file)
                if (0..3).map(|k| (q[k] as i32 - c[k] as i32).abs()).sum::<i32>() <= 24 { return p; }
            }
            let n = &mut near[(c[0] as usize >> 2) << 12 | (c[1] as usize >> 2) << 6 | c[2] as usize >> 2];
            if *n == u16::MAX {
                let m = c.map(|v| (v & 0xfc) as i32 + 2);
                *n = (0..pal.len()).min_by_key(|&j| (0..3).map(|k| (pal[j][k] as i32 - m[k]).pow(2)).sum::<i32>()).unwrap() as u16;
            }
            *n as u8
        }).collect();
        w.add(idx.clone(), prev.is_empty().then_some(&pal[..]));
        prev = idx;
    }
}

/// Area average of the part (x0, y0, w, h) of an RGB picture -> W x oh, into rows `top`.. of a black W x H picture
fn shrink(src: &dyn Fn(usize, usize) -> [f32; 3], (x0, y0, w, h): (f32, f32, f32, f32), oh: usize, top: usize) -> Rgb {
    let spans = |o: f32, len: f32, n: usize| -> Vec<Vec<(usize, f32)>> {
        let s = len / n as f32;
        (0..n).map(|i| {
            let (a, b) = (o + i as f32 * s, o + (i + 1) as f32 * s);
            (a.floor() as usize..(b - 1e-4).floor() as usize + 1).map(|p| (p, (b.min(p as f32 + 1.0) - a.max(p as f32)) / s)).collect()
        }).collect()
    };
    let (sx, sy) = (spans(x0, w, W), spans(y0, h, oh));
    let mut out = vec![[0u8; 3]; W * H];
    for (y, ys) in sy.iter().enumerate() {
        for (x, xs) in sx.iter().enumerate() {
            let mut a = [0f32; 3];
            for &(py, wy) in ys { for &(px, wx) in xs { let c = src(px, py); for k in 0..3 { a[k] += c[k] * wx * wy; } } }
            out[(y + top) * W + x] = a.map(|v| v.round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

pub fn stills(dir: &str) {
    for name in ["legal", "title"] {
        let path = format!("{dir}/{name}.ppm");
        let d = std::fs::read(&path).expect("still (run fe-audio first)");
        let mut p = d.splitn(4, |c| *c == b'\n');
        let (_, size, _, px) = (p.next(), p.next().unwrap(), p.next(), p.next().unwrap());
        let size = String::from_utf8_lossy(size);
        let v: Vec<usize> = size.split(' ').map(|x| x.parse().unwrap()).collect();
        let (w, h, sa) = (v[0], v[1], W as f32 / H as f32);
        let part = if w as f32 / h as f32 > sa { let n = (h as f32 * sa).floor(); (((w as f32 - n) / 2.0).floor(), 0.0, n, h as f32) } else { let n = (w as f32 / sa).floor(); (0.0, ((h as f32 - n) / 2.0).floor(), w as f32, n) };
        let f = shrink(&|x, y| [0, 1, 2].map(|k| px[(y * w + x) * 3 + k] as f32), part, H, 0);
        let mut s = Swp::new(&format!("{dir}/{name}.swp"), 1_000_000, false);
        segment(&mut s, &[f]);
        s.close();
        std::fs::remove_file(&path).unwrap();
        println!("still {name}: {w}x{h}");
    }
}

pub fn build(out: &str, videos: &str, name: &str) {
    let d = std::fs::read(format!("{videos}/{name}.bik")).expect("video");
    let u = |a: usize| u32::from_le_bytes(d[a..a + 4].try_into().unwrap());
    assert!(&d[..3] == b"BIK" && d[3] != b'k', "{name}: not a Bink 1 video");
    let (tag, frames, w, h, num, den, flags, tracks) = (u(0), u(8) as usize, u(20) as usize, u(24) as usize, u(28), u(32), u(36), u(40) as usize);
    let (rate, af) = if tracks > 0 { (u(44 + 4 * tracks) & 0xffff, u(44 + 4 * tracks) >> 16) } else { (0, 0) };
    let ix = 44 + 12 * tracks;
    let (loops, ch) = (name.eq_ignore_ascii_case("sr_nite_01"), if af & 0x2000 != 0 { 2usize } else { 1 });
    let v = unsafe { swbink_open(w as i32, h as i32, tag, flags) };
    assert!(!v.is_null(), "Bink video decoder");
    let snd = if tracks > 0 && !loops { unsafe { swbink_audio_open(rate as i32, ch as i32, (af & 0x1000 != 0) as i32, tag) } } else { std::ptr::null_mut() };
    let (cw, chh) = (w.div_ceil(2), h.div_ceil(2));
    let mut yuv = vec![0u8; w * h + 2 * cw * chh];
    let (mut buf, mut pcm): (Vec<f32>, Vec<f32>) = (vec![0.0; 1 << 20], Vec::new());
    let us = (2e6 * den as f64 / num as f64).round() as u32;
    let mut swp = Swp::new(&format!("{out}/{}.swp", name.to_ascii_lowercase()), us, loops);
    let mut seg: Vec<Rgb> = Vec::new();
    for k in 0..frames {
        let mut a = (u(ix + 4 * k) & !1) as usize;
        let end = if k + 1 < frames { (u(ix + 4 * k + 4) & !1) as usize } else { (u(4) as usize + 8).min(d.len()) };
        for t in 0..tracks {
            let n = u(a) as usize;
            if t == 0 && n >= 4 && !snd.is_null() {
                let r = unsafe { swbink_audio(snd, d[a + 4..a + 4 + n].as_ptr(), n as i32, buf.as_mut_ptr(), buf.len() as i32) };
                assert!(r >= 0, "{name}: sound packet {k}: {r}");
                pcm.extend_from_slice(&buf[..r as usize]);
            }
            a += 4 + n;
        }
        let r = unsafe { swbink_frame(v, d[a..end].as_ptr(), (end - a) as i32, yuv.as_mut_ptr()) };
        assert!(r == 0, "{name}: picture {k}: {r}");
        if k % 2 != 0 { continue; }
        let f = shrink(&|x, y| {
            let c = y / 2 * cw + x / 2;
            let (l, u, v) = (yuv[y * w + x] as f32, yuv[w * h + c] as f32 - 128.0, yuv[w * h + cw * chh + c] as f32 - 128.0);
            [l + 1.402 * v, l - 0.344136 * u - 0.714136 * v, l + 1.772 * u].map(|v| v.clamp(0.0, 255.0))
        }, (0.0, 0.0, w as f32, h as f32), 270, 1);
        if let Some(l) = seg.last() {
            let diff: u64 = f.iter().zip(l).map(|(a, b)| (0..3).map(|k| (a[k] as i32 - b[k] as i32).unsigned_abs() as u64).sum::<u64>()).sum();
            if diff > 40 * 3 * (W * H) as u64 || seg.len() >= 25 { segment(&mut swp, &seg); seg.clear(); }
        }
        seg.push(f);
    }
    if !seg.is_empty() { segment(&mut swp, &seg); }
    let n = swp.close();
    unsafe { swbink_close(v); swbink_close(snd) };
    if !pcm.is_empty() {
        let mono: Vec<f32> = pcm.chunks_exact(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
        let m = (rate as usize / crate::fe_audio::RATE as usize).max(1);
        let b: Vec<u8> = mono.chunks_exact(m).flat_map(|c| ((c.iter().sum::<f32>() / m as f32 * 32768.0).clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect();
        std::fs::write(format!("{out}/{}.pcm", name.to_ascii_lowercase()), &b).expect("write pcm");
        println!("sound {name}: {rate} Hz {ch} ch, {:.2} s", b.len() as f32 / 2.0 / crate::fe_audio::RATE as f32);
    }
    println!("video {name}: {w}x{h}, {n} pictures of {us} us");
}
