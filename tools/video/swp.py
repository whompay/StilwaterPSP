# SPDX-License-Identifier: Apache-2.0
"""SWP1 video encoder for the PSP front end (src/video.rs decodes it).

File layout (little endian):
  header 32 B: b"SWP1", u16 w, u16 h (w multiple of 16 = texture buffer width),
               u32 frame_us, u32 frames, u32 index_off, u32 flags, 8 B pad
  frames: kind u8 (bit0 = 512 B RGB565 palette follows, bit1 = ops are raw-deflated),
          u8 pad, u16 pad, u32 ops_len (stored bytes), [palette], ops
  index at index_off: frames x (u32 offset, u32 size of the whole frame record)
Ops (applied to the previous frame's 8-bit index image, row major, w x h):
  byte b: type = b >> 6 (0 literal, 1 keep previous, 2 fill), n = (b & 63) + 1,
          if (b & 63) == 63: n = following u16 + 64
  literal: n index bytes follow; fill: one index byte follows.
"""
import struct, zlib
import numpy as np
from PIL import Image

def rgb565(pal):
    p = np.asarray(pal, dtype=np.uint16).reshape(-1, 3)
    v = (p[:, 0] >> 3) | ((p[:, 1] >> 2) << 5) | ((p[:, 2] >> 3) << 11)
    out = np.zeros(256, np.uint16); out[:len(v)] = v
    return out.astype('<u2').tobytes()

def _len(t, n, out):
    if n - 1 < 63:
        out.append((t << 6) | (n - 1))
    else:
        out.append((t << 6) | 63); out += struct.pack('<H', n - 64)

def encode_ops(cur, prev):
    """cur, prev: flat uint8 arrays (prev None = no previous)."""
    out = bytearray()
    n = len(cur)
    if prev is None:
        same = np.zeros(n, bool)
    else:
        same = cur == prev
    # runs of same / changed
    edges = np.flatnonzero(np.diff(same.astype(np.int8))) + 1
    starts = np.concatenate(([0], edges)); ends = np.concatenate((edges, [n]))
    # merge short keep-runs (<3) into literals
    segs = []
    for s, e in zip(starts, ends):
        keep = bool(same[s])
        if keep and e - s < 3 and segs:
            keep = False
        if segs and segs[-1][2] == keep:
            segs[-1][1] = e
        else:
            segs.append([s, e, keep])
    for s, e, keep in segs:
        while s < e:
            m = min(e - s, 65535 + 64)
            if keep:
                _len(1, m, out)
            else:
                chunk = cur[s:s + m]
                # fills inside the literal span
                _lit(chunk, out)
            s += m
    return bytes(out)

def _lit(chunk, out):
    n = len(chunk)
    if n == 0: return
    edges = np.flatnonzero(np.diff(chunk.astype(np.int16)) != 0) + 1
    starts = np.concatenate(([0], edges)); ends = np.concatenate((edges, [n]))
    lit_s = None
    def flush(a, b):
        while a < b:
            m = min(b - a, 65535 + 64)
            _len(0, m, out); out.extend(chunk[a:a + m].tobytes()); a += m
    pos = 0
    for s, e in zip(starts, ends):
        if e - s >= 6:
            flush(pos, s)
            r = e - s
            while r > 0:
                m = min(r, 65535 + 64); _len(2, m, out); out.append(int(chunk[s])); r -= m
            pos = e
    flush(pos, n)

class Writer:
    def __init__(self, path, w, h, frame_us, loop=False):
        assert w % 16 == 0
        self.f = open(path, 'wb'); self.w, self.h = w, h
        self.f.write(b'\0' * 32); self.index = []; self.frame_us = frame_us; self.loop = loop
        self.prev = None; self.pal = None; self.prev_rgb = None
    def add(self, idx, pal, new_pal):
        cur = idx.reshape(-1)
        ops = encode_ops(cur, None if new_pal else self.prev)
        z = zlib.compressobj(9, zlib.DEFLATED, -15); d = z.compress(ops) + z.flush()
        deflate = len(d) < len(ops)
        body = d if deflate else ops
        kind = (1 if new_pal else 0) | (2 if deflate else 0)
        rec = struct.pack('<BBHI', kind, 0, 0, len(body)) + (rgb565(pal) if new_pal else b'') + body
        off = self.f.tell(); self.f.write(rec); pad = (-len(rec)) % 4; self.f.write(b'\0' * pad)
        self.index.append((off, len(rec)))
        self.prev = cur
        return len(rec)
    def close(self):
        io = self.f.tell()
        for o, s in self.index: self.f.write(struct.pack('<II', o, s))
        self.f.seek(0)
        self.f.write(struct.pack('<4sHHIIII8x', b'SWP1', self.w, self.h, self.frame_us, len(self.index), io, 1 if self.loop else 0))
        self.f.close()

def make_palette(frames_rgb, colors=256):
    """Palette image from a mosaic of frames (PIL median cut)."""
    mos = np.concatenate([f[::2, ::2] for f in frames_rgb], axis=0)
    im = Image.fromarray(mos).quantize(colors, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
    return im

def quantize(rgb, palimg, prev_idx=None, pal_arr=None, thr=0):
    im = Image.fromarray(rgb).quantize(palette=palimg, dither=Image.Dither.NONE)
    idx = np.asarray(im, dtype=np.uint8).copy()
    if prev_idx is not None and thr > 0:
        # temporal stability: keep the previous index where the colour barely changed
        prev_col = pal_arr[prev_idx]
        d = np.abs(prev_col.astype(np.int16) - rgb.astype(np.int16)).sum(axis=2)
        keep = d <= thr
        idx[keep] = prev_idx[keep]
    return idx

def encode_sequence(path, frames_iter, w, h, frame_us, seg_len=25, cut_thr=40.0, thr=24, loop=False, log=print):
    """frames_iter yields RGB uint8 arrays (h, w, 3). Palette per segment (scene cut or seg_len frames)."""
    wr = Writer(path, w, h, frame_us, loop)
    buf = []
    total = 0
    def flush_segment(seg):
        nonlocal total
        palimg = make_palette(seg)
        pal = palimg.getpalette()[:768]
        pal_arr = np.asarray(pal, np.uint8).reshape(-1, 3)
        prev = None
        for k, f in enumerate(seg):
            idx = quantize(f, palimg, prev, pal_arr, thr)
            total += wr.add(idx, pal, k == 0)
            prev = idx
    last = None
    for f in frames_iter:
        if buf:
            diff = np.abs(f.astype(np.int16) - last.astype(np.int16)).mean()
            if diff > cut_thr or len(buf) >= seg_len:
                flush_segment(buf); buf = []
        buf.append(f); last = f
    if buf: flush_segment(buf)
    wr.close()
    log('%s: %d frames, %.1f KiB/frame avg, total %.1f MiB' % (path, len(wr.index), total / max(1, len(wr.index)) / 1024, total / 1048576))
    return total

def decode(path, want):
    """Reference decoder (checks the format): returns RGB arrays of frame indices in `want`."""
    b = open(path, 'rb').read()
    magic, w, h, fus, n, io, flags = struct.unpack_from('<4sHHIIII', b, 0)
    idx = np.zeros(w * h, np.uint8); pal = np.zeros((256, 3), np.uint8); out = {}
    for k in range(n):
        off, size = struct.unpack_from('<II', b, io + 8 * k)
        kind, _, _, ln = struct.unpack_from('<BBHI', b, off); p = off + 8
        if kind & 1:
            v = np.frombuffer(b, '<u2', 256, p).astype(np.uint32); p += 512
            pal = np.stack([(v & 31) << 3, ((v >> 5) & 63) << 2, (v >> 11) << 3], 1).astype(np.uint8)
        ops = b[p:p + ln]
        if kind & 2: ops = zlib.decompress(ops, -15)
        i = 0; o = 0
        while i < len(ops):
            c = ops[i]; i += 1; t = c >> 6; m = (c & 63) + 1
            if (c & 63) == 63: m = struct.unpack_from('<H', ops, i)[0] + 64; i += 2
            if t == 0: idx[o:o + m] = np.frombuffer(ops, np.uint8, m, i); i += m
            elif t == 2: idx[o:o + m] = ops[i]; i += 1
            o += m
        assert o == w * h, (k, o)
        if k in want: out[k] = pal[idx].reshape(h, w, 3)
    return out
