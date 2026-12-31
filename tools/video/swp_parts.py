# SPDX-License-Identifier: Apache-2.0
"""s8 (cine8): encode a cutscene in parts (each run of the device shell is time-limited) and join them.
  python3 swp_parts.py part <frames dir> <out part.swp> <first> <count> <step s>
  python3 swp_parts.py join <out.swp> <part.swp> [<part.swp> ...]
Every part starts with a palette key frame (frame 0 of an SWP1 segment is all literals), so the
joined file is a valid SWP1 (one extra key frame per part)."""
import sys, os, struct
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import swp, numpy as np
from PIL import Image

def fmt(t):
    s = ('%.2f' % t).rstrip('0').rstrip('.'); return s or '0'

if sys.argv[1] == 'part':
    src, out, a, n, step = sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]), float(sys.argv[6])
    def frames():
        for k in range(a, a + n):
            im = Image.open(os.path.join(src, 'f_%s.png' % fmt(k * step))).convert('RGB').crop((0, 30, 480, 242))
            yield np.asarray(im)
    swp.encode_sequence(out, frames(), 480, 212, int(round(step * 1e6)))
elif sys.argv[1] == 'join':
    out, parts = sys.argv[2], sys.argv[3:]
    recs = []
    frame_us = None
    for p in parts:
        b = open(p, 'rb').read()
        magic, w, h, fus, n, io, flags = struct.unpack_from('<4sHHIIII', b, 0)
        assert magic == b'SWP1'
        frame_us = fus
        for k in range(n):
            o, s = struct.unpack_from('<II', b, io + k * 8)
            recs.append(b[o:o + s])
    f = open(out, 'wb'); f.write(b'\0' * 32); index = []
    for r in recs:
        index.append((f.tell(), len(r))); f.write(r); f.write(b'\0' * ((-len(r)) % 4))
    io = f.tell()
    for o, s in index: f.write(struct.pack('<II', o, s))
    f.seek(0); f.write(struct.pack('<4sHHIIII8x', b'SWP1', 480, 212, frame_us, len(index), io, 0)); f.close()
    print('%s: %d frames, %.2f MiB, max record %d B' % (out, len(index), os.path.getsize(out) / 1048576, max(s for _, s in index)))
