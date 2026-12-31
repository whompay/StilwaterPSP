# SPDX-License-Identifier: Apache-2.0
"""tss_intro.swp from the desktop exe's frame renders (see MERGE_NOTES.md):
desk --cutscene tss_intro --screenshot out/fe/tss/f.png --size 480 272 --cs-times 0,0.08,...
-> crop the cinema bars (rows 30..241), 480x212, 12.5 fps, SWP1."""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import swp, numpy as np
from PIL import Image
src, out = sys.argv[1], sys.argv[2]
N = int(sys.argv[3]) if len(sys.argv) > 3 else 1671
# s8 (cine8): optional frame step in seconds (tss_intro 0.08 = 12.5 fps; tss01 scenes 0.1 = 10 fps)
STEP = float(sys.argv[4]) if len(sys.argv) > 4 else 0.08
def fmt(t):
    s = ('%.2f' % t).rstrip('0').rstrip('.'); return s or '0'
def frames():
    for k in range(N):
        im = Image.open(os.path.join(src, 'f_%s.png' % fmt(k * STEP))).convert('RGB').crop((0, 30, 480, 242))
        yield np.asarray(im)
swp.encode_sequence(out, frames(), 480, 212, int(round(STEP * 1e6)))
