# SPDX-License-Identifier: Apache-2.0
"""legal.ppm / title.ppm (psp-pack fe-audio) -> one-frame SWP images, 480x272, cropped like the
desktop frontend.rs Painter::cover (centre crop to the screen aspect)."""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import swp, numpy as np
from PIL import Image
src, out = sys.argv[1], sys.argv[2]
for name in ['legal', 'title']:
    im = Image.open(os.path.join(src, name + '.ppm')).convert('RGB')
    w, h = im.size; sa = 480 / 272
    if w / h > sa:
        nw = int(h * sa); im = im.crop(((w - nw) // 2, 0, (w - nw) // 2 + nw, h))
    else:
        nh = int(w / sa); im = im.crop((0, (h - nh) // 2, w, (h - nh) // 2 + nh))
    im = im.resize((480, 272), Image.LANCZOS)
    swp.encode_sequence(os.path.join(out, name + '.swp'), iter([np.asarray(im)]), 480, 272, 1000000)
    im.save(os.path.join(src, name + '_psp.png'))
