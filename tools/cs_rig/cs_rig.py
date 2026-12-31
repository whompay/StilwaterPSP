#!/usr/bin/env python3
"""s31 cs31: cutscene light rig + mood for the PSP: cs/<scene>_r.txt (read by src/cutscene/rig.rs).
Source: the retail light sets (research/interiors/xtbl/*_lightsets.xtbl = the desktop's lights.rs data), the scene Lua
(light_set_lights per shot) and CTS (CS_$IngamePos). Only lights with LightCharacter=1 (they light the actors).
MOOD below = matched by eye to the desktop renders (GUESSED values).
usage: cs_rig.py <SaintsRow root> <cs dir with the .pak files> <out dir> [scene ...]"""
import re, sys, struct, os
ROOT, CS, OUT = sys.argv[1:4]
# set = light set name; ka/kl = ambient / light gain; kmin = studio key kicks in below this key luminance
# tint = city + props multiplier, fog rgb + near/far (m), sky = panorama multiplier, key = studio key colour, rim = rim colour
NIGHT = dict(cap=1.62, sat=0.6, ka=0.90, kl=1.45, warm=(1.12,0.97,0.84), kmin=0.55, tint=(1.0,0.94,0.90), fog=(26,22,34), near=16, far=150, sky=(0.15,0.115,0.17), key=(1.0,0.86,0.70), rim=(0.42,0.48,0.72))
YARD = dict(cap=1.5, sat=0.7, ka=1.25, kl=1.35, warm=(1.04,0.97,0.90), kmin=0.70, tint=(0.80,0.74,0.76), fog=(128,118,138), near=35, far=190, sky=(0.74,0.63,0.72), key=(1.0,0.90,0.76), rim=(0.55,0.52,0.70))
SCENES = {
 'tss_intro': dict(xtbl='cutscene_tss_intro_lightsets', set='alltheday', **NIGHT),
 'tss01_scene01': dict(xtbl='tss01_scene01_lightsets', set='Midday10-1459', **YARD),
 'tss01_scene02': dict(xtbl='tss01_scene02_lightsets', set='Midday1', **YARD),
 'tss01_scene03': dict(xtbl='tss01_scene03_lightsets', set='Midday1', **YARD),
 'tss_main_story_intro': dict(xtbl='tss_main_story_intro_lightsets', set='Midnight', **dict(NIGHT, ka=0.70, kl=0.80, cap=1.1, tint=(0.70,0.64,0.57), fog=(20,17,15), near=12, far=90, sky=(0.12,0.10,0.10))),
}
def g(n, t, d=''):
    m = re.search('<%s>(.*?)</%s>' % (n, n), t, re.S); return m[1].strip() if m else d
def origin(scene):
    for s in (scene, 'tss01_scene01'):
        t = open(f'{ROOT}/research/interiors/cts/{s}.cts', errors='replace').read()
        m = re.search(r'CS_\$IngamePos".*?\$Pos:\s*<([^>]*)>', t, re.S)
        if m: return [float(x) for x in m[1].split()]
    raise SystemExit('no origin')
def norm(n):
    n = re.sub('^cs_', '', n.lower().replace('#', '')).replace('_', '').rstrip('0123456789')
    n = {'jnny': 'johnny', 'jul': 'julius'}.get(n, n).replace('sinatsa', 'sainta')
    return re.sub('^(saints|snt|saint)', 'saint', n)
def lua_lights(scene, nshots):
    t = open(f'{ROOT}/research/interiors/lua/{scene}.lua', errors='replace').read()
    out = {}
    for m in re.finditer(r'^function shot(\d+)\(\)(.*?)^end', t, re.S | re.M):
        body = m[2]; tabs = dict(re.findall(r'local (\w+)\s*=\s*\{(.*?)\}', body, re.S)); on, off = [], []
        for n, st in re.findall(r'light_set_lights\((\w+),\s*\d+,\s*(true|false)\)', body):
            (on if st == 'true' else off).extend(re.findall(r'"([^"]*)"', tabs.get(n, '')))
        if on or off: out[int(m[1]) - 1] = [x for x in on if x not in off]
    return out
for scene in (sys.argv[4:] or SCENES):
    c = SCENES[scene]
    d = open(f'{CS}/{scene}.pak', 'rb').read(512 * 1024)
    u = lambda a: struct.unpack_from('<I', d, a)[0]
    na, nshots, aoff = u(8), u(48), u(32)
    names = [d[aoff + i * 64:aoff + i * 64 + 24].split(b'\0')[0].decode() for i in range(na)]
    o = origin(scene)
    t = open(f'{ROOT}/research/interiors/xtbl/{c["xtbl"]}.xtbl', errors='replace').read()
    st = next(b for b in re.findall(r'<LightSet>(.*?)</LightSet>', t, re.S) if g('Name', b) == c['set'])
    ca = g('Character_Ambient', st); amb = [float(g(k, ca, '90')) / 255 * c['ka'] * w for k, w in zip('RGB', c['warm'])]
    out = ['SWCR 1']
    f3 = lambda v: ' '.join('%.4g' % x for x in v)
    # tint 0-2, fog 3-5, near 6, far 7, sky 8-10, ambient 11-13, key 14-16, kmin 17
    out.append('mood %s %s %g %g %s %s %s %g' % (f3(c['tint']), f3(c['fog']), c['near'], c['far'], f3(c['sky']), f3(amb), f3(c['key']), c['kmin']))
    out.append('rim %s' % f3(c['rim'])); out.append('cap %g' % c['cap'])
    ids = {}
    for l in re.findall(r'<LightProperties>(.*?)</LightProperties>', st, re.S):
        if g('LightCharacter', l) != '1': continue
        p = [float(x) for x in g('Position', l).split()]; col = [float(x) * float(g('Multiplier', l, '1')) * c['kl'] * w for x, w in zip(g('Color', l).split(), c['warm'])]
        m = col[0] * .3 + col[1] * .59 + col[2] * .11; col = [m + (x - m) * c['sat'] for x in col]  # GE 8-bit modulate: pure red / blue light looks painted on
        a = [float(x) for x in g('Attenuation', l).split()]
        ex = [norm(x) for x in g('Exclude_List_Original_Names', l).split()]
        mask = sum(1 << i for i, n in enumerate(names) if norm(n) in ex)
        w = (-(o[0] + p[0]), o[1] + p[1], o[2] + p[2])
        ids[g('Name', l)] = len(ids)
        out.append('light %s %s %g %g %d' % (' '.join('%.2f' % x for x in w), f3(col), a[0], max(a), mask))
    ll = lua_lights(scene, nshots)
    for s in range(nshots):
        on = ll[s] if s in ll else (list(ids) if not ll else [])
        out.append('shot %d %s' % (s, ' '.join(str(ids[n]) for n in on if n in ids)))
    open(f'{OUT}/{scene}_r.txt', 'w', newline='\n').write('\n'.join(out) + '\n')
    print(scene, 'lights', len(ids), 'shots', nshots, 'bytes', len('\n'.join(out)), 'actors', [norm(n) for n in names])
