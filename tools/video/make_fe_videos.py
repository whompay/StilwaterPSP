# SPDX-License-Identifier: Apache-2.0
"""Retail boot logos + main-menu backdrop for the PSP front end, from the desktop's baked
Bink caches (extracted/videos_baked/*.swv = SWV1, menu_movie.rs; *.pcm = s16le mono 44.1 kHz):
  logo_thq_hd / logo_volition_hd -> fe/<name>.swp (480x272, 15 fps) + fe/<name>.pcm (22050 Hz)
  sr_nite_01 (menu backdrop, loops) -> fe/sr_nite_01.swp (480x272, 15 fps)
usage: make_fe_videos.py <videos_baked dir> <out dir> <name> [step]"""
import sys, os, struct, zlib
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import swp, numpy as np
from PIL import Image

def swv_frames(path, step):
    b = open(path, 'rb').read()
    magic, w, h, fps, n = struct.unpack_from('<4s4I', b, 0)
    o = 20; prev = None
    for k in range(n):
        kind = b[o]; ln = struct.unpack_from('<I', b, o + 1)[0]; o += 5
        d = np.frombuffer(zlib.decompress(b[o:o + ln]), np.uint8); o += ln
        cur = d.copy() if kind == 0 else (prev + d).astype(np.uint8)
        prev = cur
        if k % step: continue
        y = cur[:w * h].reshape(h, w).astype(np.float32)
        u = cur[w * h:w * h + w * h // 4].reshape(h // 2, w // 2).repeat(2, 0).repeat(2, 1).astype(np.float32) - 128
        v = cur[w * h + w * h // 4:].reshape(h // 2, w // 2).repeat(2, 0).repeat(2, 1).astype(np.float32) - 128
        r = y + 1.402 * v; g = y - 0.344136 * u - 0.714136 * v; bl = y + 1.772 * u
        rgb = np.clip(np.stack([r, g, bl], 2), 0, 255).astype(np.uint8)
        im = Image.fromarray(rgb).resize((480, 270), Image.LANCZOS)
        full = np.zeros((272, 480, 3), np.uint8); full[1:271] = np.asarray(im)
        yield full, fps

def main():
    src, out, name = sys.argv[1], sys.argv[2], sys.argv[3]
    step = int(sys.argv[4]) if len(sys.argv) > 4 else 2
    os.makedirs(out, exist_ok=True)
    gen = swv_frames(os.path.join(src, name + '.swv'), step)
    first, fps = next(gen)
    def all_frames():
        yield first
        for f, _ in gen: yield f
    swp.encode_sequence(os.path.join(out, name + '.swp'), all_frames(), 480, 272, int(round(1e6 * step / fps)), loop=name.startswith('sr_nite'))
    pcm = os.path.join(src, name + '.pcm')
    if os.path.exists(pcm):
        a = np.frombuffer(open(pcm, 'rb').read(), '<i2').astype(np.float32)
        a = a[:len(a) // 2 * 2].reshape(-1, 2).mean(1)  # 44.1k -> 22.05k (box)
        open(os.path.join(out, name + '.pcm'), 'wb').write(np.clip(a, -32768, 32767).astype('<i2').tobytes())
        print('audio', name, len(a) / 22050.0, 's')
main()
