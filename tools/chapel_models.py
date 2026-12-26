#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Write the chapel organ models (Models/chapel/<name>.oorgan-model/model.json) from their stop lists.

    chapel_models.py

The stop lists, couplers and, where the maker or the church published them, the General pistons are transcribed from the
sources docs/chapel-organs.md names. The voicing is our own, by rule, from recordings of other pipes: none of these consoles was recorded or measured. A stop's
slot is its place in the list and saved sounds follow it, so a stop is never moved, only added at the end.
"""
import json
import math
import os
import re
import unicodedata

REPO = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
PREFIX = 'org.oscairn.classical-organ.'
DIVISIONS = ('great', 'swell', 'pedal')


def derived(base, step=0.0, even=0.0, odd=0.0):
    """`base` with each next harmonic `step` dB softer still, and the even ones and the odd ones above the first moved. What
    ends up under -70 dB at the top is left out: it is not heard, and longer waves cost cache."""
    out = {}
    for pitch, levels in base.items():
        levels = [round(db - step * h + ((even if h % 2 else odd) if h else 0), 1) for h, db in enumerate(levels)]
        while levels[-1] < -70:
            levels.pop()
        out[pitch] = levels
    return out


def between(a, b):
    """Halfway from one family to another, as far as both have harmonics."""
    return {pitch: [round((x + y) / 2, 1) for x, y in zip(a[pitch], b[pitch])] for pitch in a}


# Each harmonic's level in dB, by the pitch the pipe sounds (as a key of an 8' rank), so a 2' pipe has the voice of the 8'
# pipe two octaves up. Measured on recorded pipes and smoothed over neighbouring pipes and harmonics; docs/chapel-organs.md
# names the recordings and says which families and pitches are ours.
PRINCIPAL = {
    42: [0, -1, -15, -18, -25, -29, -32, -34, -36, -39, -42, -45, -48, -52, -56, -59, -62, -65],
    54: [0, -6, -18, -21, -25, -28, -31, -34, -39, -44, -48, -52, -55, -58, -61, -63, -66],
    66: [0, -8, -15, -20, -27, -29, -33, -38, -43, -48, -53, -56, -59, -61, -63, -66],
    78: [0, -11, -18, -22, -30, -35, -40, -45, -50, -54, -58, -62, -66],
    90: [0, -18, -22, -32, -43, -50, -57, -64],
    102: [0, -23, -28, -40, -53, -62],
}
FLUTE = {
    42: [0, -14, -19, -26, -32, -38, -44, -49, -54, -58, -62],
    54: [0, -16, -21, -27, -33, -40, -46, -51, -55, -59, -63],
    66: [0, -23, -24, -31, -37, -43, -50, -55, -60, -65],
    78: [0, -21, -24, -32, -41, -48, -55, -60, -64],
    90: [0, -20, -26, -37, -47, -56, -62],
    102: [0, -20, -32, -47, -60],
}
STOPPED = {
    42: [0, -38, -9, -38, -24, -42, -32, -42, -48, -53, -50, -54, -54, -58],
    54: [0, -46, -14, -48, -33, -52, -47, -58, -62, -66],
    66: [0, -42, -22, -50, -50, -56, -62, -66],
    78: [0, -38, -20, -46, -50, -50, -60, -62, -66],
    90: [0, -34, -24, -47, -46, -60, -64],
    102: [0, -38, -24, -52, -46],
}
STRING = {
    54: [0, 4, 2, -4, -10, -15, -18, -21, -23, -24, -26, -29, -32, -36, -40, -44, -47, -50, -54, -57, -59, -61, -63, -65],
    66: [0, -1, -4, -10, -16, -21, -25, -28, -31, -35, -38, -40, -43, -46, -48, -50, -52, -54, -56, -57, -59, -61, -63, -65],
    78: [0, -6, -15, -19, -25, -29, -33, -37, -41, -45, -49, -53, -58, -62, -65],
    90: [0, -9, -19, -22, -27, -33, -41, -48, -55, -62],
    102: [0, -12, -24, -32, -41, -52],
}
TRUMPET = {
    42: [0, 10, 10, 9, 7, 7, 8, 6, 3, 0, -3, -6, -7, -9, -10, -12, -13, -15, -17, -19, -21, -22, -23, -24, -24, -24, -25, -25, -26,
         -26, -27, -28, -29, -30, -31, -32, -33, -34, -35, -36, -38, -40, -42, -44, -46, -48],
    54: [0, -4, -3, -6, -5, -5, -7, -10, -13, -17, -21, -24, -27, -29, -31, -33, -35, -37, -39, -41, -42, -43, -44, -45, -46, -47,
         -48, -49, -50, -51, -52, -53, -54, -55, -56, -57, -58],
    66: [0, -6, -6, -9, -9, -11, -16, -23, -29, -34, -36, -38, -40, -42, -44, -46, -48, -50, -52, -54, -56, -58, -60],
    78: [0, -2, -4, -9, -15, -23, -31, -37, -43, -48, -52, -55, -58, -61],
    90: [0, -1, -15, -24, -30, -35, -41, -47, -53, -60],
    102: [0, -3, -21, -32, -40, -48],
}
OBOE = {
    42: [0, 6, 10, 7, 4, 0, -1, -2, -4, -7, -12, -15, -18, -20, -21, -23, -24, -25, -26, -27, -28, -29, -30, -31, -32, -33, -34, -35,
         -36, -37, -38, -39, -40, -42, -44, -46, -48],
    54: [0, 2, 8, 4, 1, -3, -8, -13, -19, -25, -28, -30, -32, -34, -36, -38, -40, -42, -44, -46, -48, -50, -52, -54, -56, -58],
    66: [0, 5, 8, 5, 0, -7, -15, -24, -30, -35, -37, -39, -41, -43, -45, -47, -49, -51, -53, -55, -57, -59],
    78: [0, 3, 8, -2, -14, -22, -29, -35, -40, -44, -47, -50, -53, -56, -59],
    90: [0, -2, -9, -20, -29, -35, -43, -51, -58],
    102: [0, -5, -18, -30, -42],
}
HARMONICS = {
    'principal': PRINCIPAL, 'flute': FLUTE, 'stopped': STOPPED, 'string': STRING, 'trumpet': TRUMPET, 'oboe': OBOE,
    # by rule: a chimney lets more of the harmonics through, a tapered pipe stands between a flute and a string
    'chimney': derived(STOPPED, even=8, odd=3),
    'hybrid': between({k: v for k, v in FLUTE.items() if k in STRING}, STRING),
    'trombone': derived(TRUMPET, 0.4), 'tuba': derived(TRUMPET, 1.5), 'horn': derived(TRUMPET, 3),
    # a cylindrical tube, stopped at the reed, favours the odd harmonics
    'cromorne': derived(TRUMPET, 0.5, even=-14),
    'vox': {36: [-6, -3, 0, 0, -2, -6, -10, -12, -12, -13, -16, -20, -24, -28, -33, -38], 66: [0, 0, -4, -10, -14, -18, -20, -24, -28, -34], 96: [0, -8, -16, -26]},
    # an octave below the note (16'), whose second harmonic it is: a tube's partials are near 2 : 3 : 4 : 5
    'chime': {24: [-34, 0, -3, -8, -13, -20, -19, -28], 54: [-36, 0, -6, -13, -20, -30], 84: [-40, 0, -14]},
    'harp': {36: [0, -18, -14, -30, -28], 66: [0, -24, -22], 96: [0, -34]},
}
REEDS = {'trumpet', 'trombone', 'tuba', 'horn', 'oboe', 'cromorne', 'vox'}
# family: level dB, speaking ms at key 36 and 96 (8'), chiff dB and ms, breath dB
SPEECH = {
    'principal': (0, (70, 12), (-26, 60, 15), -58), 'flute': (-1, (90, 18), (-21, 80, 20), -54),
    'stopped': (-1, (90, 18), (-19, 80, 20), -54), 'chimney': (-1, (85, 17), (-19, 80, 20), -54),
    'hybrid': (-4, (110, 22), (-25, 90, 20), -57), 'string': (-6, (150, 30), (-28, 110, 25), -56),
    'trumpet': (-1, (35, 8), None, None), 'trombone': (0, (35, 8), None, None), 'tuba': (3, (35, 8), None, None),
    'horn': (-1, (45, 10), None, None), 'oboe': (-5, (35, 8), None, None), 'cromorne': (-5, (30, 8), None, None),
    'vox': (-6, (30, 8), None, None), 'chime': (-2, (3, 2), None, None), 'harp': (-4, (6, 3), None, None),
}
# dB by footage for a flue in a chorus
PITCH = {32: 0, 16: 0, 8: 0, 4: -3, 8 / 3: -8, 2: -6, 8 / 5: -11, 4 / 3: -10}
STYLES = {
    # steady wind, a clean attack
    'american': {'dark': 0.0, 'chiff': 0, 'drift': 0.8, 'variation': 0.4, 'air': 1.4, 'tremulant': (5.6, 0.10)},
    # fundamental before brightness, an audible chiff, wind that gives
    'dutch': {'dark': 0.7, 'chiff': 5, 'drift': 1.2, 'variation': 0.6, 'air': 0.8, 'tremulant': (5.0, 0.13)},
}
# The courses of a mixture, from the lowest; it breaks back one course at each C.
COURSES = [4, 8 / 3, 2, 4 / 3, 1, 2 / 3, 1 / 2, 1 / 3]


def slug(name):
    name = name.replace('ø', 'o').replace('ß', 'ss').replace("'", '').replace('/', '-')
    name = unicodedata.normalize('NFKD', name).encode('ascii', 'ignore').decode()
    return re.sub('[^a-z0-9]+', '-', name.lower()).strip('-')


def footage(name):
    """The feet in a stop's name: "Nazard 2 2/3'" is 2.6667."""
    m = re.search(r"(?:(\d+) )?(\d+)(?:/(\d+))?'$", name)
    whole, a, b = m.groups()
    return int(whole or 0) + int(a) / int(b or 1)


class Organ:
    def __init__(self, maker, name, style, about, pedals=32, boxes=(('Swell', ('swell',)),), names=('Great', 'Swell', 'Pedal')):
        self.maker, self.name, self.style, self.about = maker, name, STYLES[style], about
        self.high = {'great': 96, 'swell': 96, 'pedal': 35 + pedals}
        self.boxes, self.names = boxes, names
        self.ranks, self.stops, self.couplers, self.tremulants = [], [], [], []
        self.generals, self.initial = [], None

    def rank(self, id_, division, family, feet, level=0.0, low=36, high=None, detune=0):
        base, (slow, fast), chiff, breath = SPEECH[family]
        scale = (feet / 8) ** 0.5
        over = lambda a, b: [[36, round(max(1.0, a * scale), 1)], [96, round(max(1.0, b * scale), 1)]]
        dark = self.style['dark'] * (0.5 if family in REEDS else 1)
        shift = round(12 * math.log2(8 / feet))
        curves = [[pitch - shift, levels] for pitch, levels in derived(HARMONICS[family], dark).items() if pitch >= shift]
        pipe = {'kind': 'reed' if family in REEDS else 'flue', 'harmonics': curves,
                'speaking': {'ms': over(slow, fast), 'tilt': -3 if family in REEDS else -6}}
        if chiff:
            pipe['chiff'] = {'level': chiff[0] + self.style['chiff'], 'ms': over(*chiff[1:])}
        if breath:
            pipe['breath'] = breath
        if detune:
            pipe['detune'] = detune
        struck = {'chime': [[36, 5000], [96, 2500]], 'harp': [[36, 2500], [96, 700]]}.get(family)
        pipe['drift'] = 0 if struck else self.style['drift'] * (0.6 if family in REEDS else 1)
        pipe['variation'] = self.style['variation']
        pipe['release'] = struck or (over(90, 30) if family in REEDS else over(160, 50))
        if struck:
            pipe['struck'] = True
        pipe['drift'] = round(pipe['drift'], 2)
        level += base + (3 if division == 'pedal' else 0)
        self.ranks.append({'id': id_, 'source': 'modeled', 'footage': round(feet, 7), 'low': low,
                           'high': high or self.high[division], 'chest': division, 'level': round(level, 1), 'spread': 0.5,
                           'wind': {'airflow': 0 if struck else 1, 'pitch': 40, 'level': 12}, 'pipe': pipe})
        return id_

    def stop(self, division, name, family, level=0.0, mark='', borrow=None):
        """One stop. `borrow`: the id of the stop of another division whose pipes it plays."""
        id_ = f'{division}-{slug(name)}'
        if borrow:
            ranks = next(s['ranks'] for s in self.stops if s['id'] == borrow)
        elif family.startswith('mixture'):
            count, first = map(int, family.split()[1:])
            ranks = self.mixture(id_, division, count, first, level)
        elif family.startswith('of '):  # flutes or principals at several pitches: a cornet, a sesquialtera
            _, kind, *feet = family.split()
            ranks = [self.rank(f'{id_}-{i + 1}', division, kind, eval_feet(f), level + PITCH[eval_feet(f)])
                     for i, f in enumerate(feet)]
        elif family.endswith(' II'):  # two ranks that beat
            kind, feet = family[:-3], footage(name)
            ranks = [self.rank(f'{id_}-{i + 1}', division, kind, feet, level - 3 + PITCH[feet], detune=d)
                     for i, d in enumerate((0, 8 if feet >= 8 else 6))]
        elif family == 'celeste':
            ranks = [self.rank(id_, division, 'string', footage(name), level, detune=8)]
        elif family == 'chime':
            ranks = [self.rank(id_, division, family, 16, level)]
        else:
            feet = 8 if family == 'harp' else footage(name)
            level += 0 if family in REEDS or family == 'harp' else PITCH[feet]
            ranks = [self.rank(id_, division, family, feet, level)]
        ranks = [r if isinstance(r, dict) else {'rank': r} for r in ranks]
        self.stops.append({'slot': len(self.stops), 'id': id_, 'name': name + mark, 'division': division, 'ranks': ranks})

    def mixture(self, id_, division, count, first, level):
        # silvery over the chorus, not on top of it: under the Principals, the courses above the 1' still softer
        out = []
        blocks = [(36, self.high[division])] if division == 'pedal' else [(36, 47), (48, 59), (60, 71), (72, 83), (84, 96)]
        for i, feet in enumerate(COURSES):
            sounds = [b for n, b in enumerate(blocks) if max(first - n, 0) <= i < max(first - n, 0) + count]
            if sounds:
                out.append(self.rank(f'{id_}-{len(out) + 1}', division, 'principal', feet, level - (10 if feet >= 1 else 11.5) - 1.5 * count, sounds[0][0], sounds[-1][1]))
        return out

    def find(self, division, name):
        """The id of what a registration sheet calls `name` in the column of `division`."""
        id_ = f'{division}-{slug(name)}'
        ids = [x['id'] for x in self.stops + self.couplers + self.tremulants]
        if id_ not in ids:
            raise SystemExit(f'{self.name}: no {division} {name!r}')
        return id_

    def general(self, pedal, swell, great):
        """The next piston, as a sheet writes it: "+ X" adds to the piston before, "~ X" is without."""
        before = self.generals[-1] if self.generals else {d: [] for d in DIVISIONS}
        now = {}
        for division, text in (('great', great), ('swell', swell), ('pedal', pedal)):
            words = [w.strip() for w in re.split(r'([+~]) |, ', text) if w and w.strip()]
            ids = list(before[division]) if text == '=' or (words and words[0] in '+~') else []
            adding = True
            for word in words if text != '=' else []:
                if word in '+~':
                    adding = word == '+'
                elif adding:
                    ids.append(self.find(division, word))
                else:
                    ids.remove(self.find(division, word))
            now[division] = list(dict.fromkeys(ids))
        self.generals.append(now)

    def write(self, hymns=range(10), start=4):
        """`hymns`: the pistons that build up, which the crescendo follows; `start`: the one the organ comes up on."""
        chests, enclosures = [], []
        for name, divisions in self.boxes:
            enclosures.append({'id': f'{slug(name)}-box', 'name': name, 'closed': {'level': -18, 'shelf_hz': 900, 'shelf': -14}})
        for division, capacity, supply in zip(DIVISIONS, (300, 260, 450), (2000, 1800, 2400)):
            chest = {'id': division, 'capacity': round(capacity * self.style['air']), 'supply': round(supply * self.style['air'])}
            box = [f'{slug(n)}-box' for n, d in self.boxes if division in d]
            chests.append({**chest, **({'enclosure': box[0]} if box else {})})
        generals = [g['great'] + g['swell'] + g['pedal'] for g in self.generals]
        tremulants = {t['id'] for t in self.tremulants}
        beats = {s['id'] for s in self.stops if any('detune' in r['pipe'] for r in self.ranks for x in s['ranks'] if x['rank'] == r['id'])}
        crescendo, drawn = [], set()
        for i in hymns:
            step = [x for x in generals[i] if x not in drawn | beats | tremulants]
            drawn.update(step)
            crescendo += [step] if step else []
        doc = {'format': PREFIX + 'model', 'version': 1,
               'info': {'id': f'{PREFIX}{slug(self.maker)}-{slug(self.name)}', 'name': f'{self.maker} {self.name}', 'description': self.about},
               'chests': chests, 'enclosures': enclosures,
               'divisions': [{'id': d, 'name': n, 'channel': i + 1} for i, (d, n) in enumerate(zip(DIVISIONS, self.names))],
               'ranks': self.ranks, 'stops': self.stops, 'couplers': self.couplers, 'tremulants': self.tremulants,
               'bassCouplerTop': 59,  # B3, the lowest two octaves (docs/chapel-organs.md)
               'initial': generals[start], 'crescendo': crescendo, 'generals': generals}
        folder = os.path.join(REPO, 'Models', 'chapel', f'{self.maker} {self.name}.oorgan-model')
        os.makedirs(folder, exist_ok=True)
        # one rank, stop or piston a line
        lines = []
        for key, value in doc.items():
            if isinstance(value, list) and key != 'initial':
                rows = ',\n'.join('    ' + json.dumps(v, ensure_ascii=False) for v in value)
                lines.append(f'  {json.dumps(key)}: [\n{rows}\n  ]')
            else:
                lines.append(f'  {json.dumps(key)}: {json.dumps(value, ensure_ascii=False)}')
        with open(os.path.join(folder, 'model.json'), 'w', encoding='utf-8') as f:
            f.write('{\n' + ',\n'.join(lines) + '\n}\n')

    def console(self, sw_gt="Swell to Great 8'", gt_pd="Great to Pedal 8'", sw_pd="Swell to Pedal 8'", unison_off=False):
        """Couplers and tremulants, in the slots the built-in organ has them in."""
        for slot, at, name, from_, to in ((0, 'great', sw_gt, 'great', 'swell'), (3, 'pedal', gt_pd, 'pedal', 'great'), (4, 'pedal', sw_pd, 'pedal', 'swell')):
            self.couplers.append({'slot': slot, 'id': f'{at}-{slug(name)}', 'name': name, 'from': from_, 'to': to})
        if unison_off:
            self.couplers.append({'slot': 7, 'id': 'swell-unison-off', 'name': 'Swell Unison Off', 'from': 'swell', 'unison_off': True})
        rate, depth = self.style['tremulant']
        for slot, division, name in ((0, 'swell', self.names[1]), (1, 'great', self.names[0])):
            self.tremulants.append({'slot': slot, 'id': f'{division}-tremulant', 'name': f'{name} Tremulant', 'chests': [division], 'rate': rate, 'depth': depth})


def eval_feet(text):
    a, _, b = text.partition('/')
    return int(a) / int(b or 1)


TWO_BOXES = (('Swell', ('swell',)), ('Great and Pedal', ('great', 'pedal')))
OURS = 'The stop list is transcribed from published documents; the voicing is our own, by rule, from recorded pipes of other organs: this instrument was not recorded or measured. Not made, endorsed or checked by {}.'


def rodgers_790c():
    o = Organ('Rodgers', '790C', 'american', 'Two manuals and pedal, American Classic. Voice Palette voices are stops of their own, marked (VP). General 1-5: prelude and choir; 6-10: hymns, soft to full (the factory Memory 1). ' + OURS.format('Rodgers'), boxes=TWO_BOXES)
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Diapason 8'", 'principal'); g("Harmonic Flute 8'", 'flute', 1); g("Gemshorn 8'", 'hybrid'); g("Flûte Celeste II 8'", 'flute II', -4)
    g("Octave 4'", 'principal'); g("Spitzflöte 4'", 'hybrid', 1); g("Fifteenth 2'", 'principal'); g('Fourniture IV', 'mixture 4 3')
    g("Cromorne 8'", 'cromorne'); g('Chimes', 'chime')
    s("Bourdon Doux 16'", 'stopped', -3); s("Geigen Principal 8'", 'principal', -2); s("Viole Celeste II 8'", 'string II'); s("Bourdon 8'", 'stopped')
    s("Principal 4'", 'principal', -1); s("Flauto Traverso 4'", 'flute'); s("Nazard 2 2/3'", 'stopped'); s("Flûte à Bec 2'", 'flute', -2)
    s("Tierce 1 3/5'", 'flute'); s('Plein Jeu IV', 'mixture 4 4', -1); s("Basson 16'", 'oboe', 1); s("Trompette 8'", 'trumpet'); s("Oboe 8'", 'oboe')
    p("Violone 32'", 'string', 3); p("Principal 16'", 'principal'); p("Subbass 16'", 'stopped', 1); p("Bourdon Doux 16'", '', borrow='swell-bourdon-doux-16')
    p("Octave 8'", 'principal', -2); p("Gedackt 8'", 'stopped', -1); p("Choralbass 4'", 'principal', -1); p("Posaune 16'", 'trombone'); p("Trompete 8'", 'trumpet', -2)
    p("Rohrschalmei 4'", 'cromorne')
    vp = {'mark': ' (VP)'}
    g("Principal 8'", 'principal', -1, **vp); g("Rohrflöte 8'", 'chimney', **vp); g("Erzähler Celeste II 8'", 'hybrid II', -2, **vp); g("Prestant 4'", 'principal', -1, **vp)
    g("Superoctave 2'", 'principal', -1, **vp); g("Waldflöte 2'", 'flute', -2, **vp); g("Trompete 8'", 'trumpet', **vp)
    s("Viole 8'", 'string', **vp); s("Fagot 16'", 'cromorne', 1, **vp)
    p("Bordun 16'", 'stopped', **vp); p("Nachthorn 4'", 'flute', -1, **vp); p("Basson 16'", 'oboe', 1, **vp); p('Mixture IV', 'mixture 4 1', **vp)
    o.console(unison_off=True)
    # owner's manual, "Memory 1 General Preset Registrations"
    o.general("Bourdon Doux 16', Great to Pedal 8'", "Viole Celeste II 8'", "Erzähler Celeste II 8'")
    o.general("Bourdon Doux 16', Gedackt 8'", "Viole 8', Viole Celeste II 8'", "Harmonic Flute 8'")
    o.general("Bourdon Doux 16', Gedackt 8'", "Bourdon 8'", "Harmonic Flute 8', Spitzflöte 4'")
    o.general("Subbass 16', Gedackt 8'", "Bourdon 8', Flauto Traverso 4'", "Diapason 8', Harmonic Flute 8', Gemshorn 8'")
    o.general("Violone 32', Subbass 16', Bourdon Doux 16', Gedackt 8', Swell to Pedal 8'", "Viole 8', Viole Celeste II 8', Bourdon 8', Flauto Traverso 4'",
              "Diapason 8', Harmonic Flute 8', Gemshorn 8', Erzähler Celeste II 8', Spitzflöte 4', Swell to Great 8'")
    o.general("Subbass 16', Bourdon Doux 16', Gedackt 8', Swell to Pedal 8'", "Geigen Principal 8', Bourdon 8'", "Diapason 8', Harmonic Flute 8', Gemshorn 8'")
    o.general("Subbass 16', Octave 8', Swell to Pedal 8'", "Bourdon 8', Flauto Traverso 4', Flûte à Bec 2'", "+ Octave 4'")
    o.general("+ Principal 16', Gedackt 8'", "+ Geigen Principal 8', Principal 4'", "+ Fifteenth 2'")
    o.general("+ Choralbass 4'", "+ Oboe 8'", "+ Fourniture IV")
    o.general("+ Violone 32', Posaune 16'", "+ Plein Jeu IV, Basson 16', Trompette 8'", "+ Swell to Great 8'")
    o.write(hymns=range(5, 10), start=6)


def rodgers_788l():
    o = Organ('Rodgers', '788L', 'american', 'Two manuals and pedal, American Classic. Voice Palette voices are stops of their own, marked (VP). General 1-10: hymns, soft to full (the factory Memory 1). ' + OURS.format('Rodgers'), boxes=TWO_BOXES)
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Violone 16'", 'string', -1); g("Diapason 8'", 'principal'); g("Gemshorn 8'", 'hybrid'); g("Chimney Flute 8'", 'chimney'); g("Harmonic Flute 8'", 'flute', 1)
    g("Flute Celeste II 8'", 'flute II', -4); g("Octave 4'", 'principal'); g("Spitzflöte 4'", 'hybrid', 1); g("Super Octave 2'", 'principal'); g('Fourniture IV', 'mixture 4 3')
    g("Trumpet 8'", 'trumpet'); g("Cromorne 8'", 'cromorne'); g('Chimes', 'chime')
    s("Bourdon Doux 16'", 'stopped', -3); s("Geigen Principal 8'", 'principal', -2); s("Viole 8'", 'string'); s("Viole Celeste 8'", 'celeste'); s("Bourdon 8'", 'stopped')
    s("Prestant 4'", 'principal', -1); s("Flûte 4'", 'flute'); s("Nazard 2 2/3'", 'stopped'); s("Piccolo 2'", 'flute', -2); s("Tierce 1 3/5'", 'flute')
    s('Plein Jeu IV', 'mixture 4 4', -1); s("Contre Trompette 16'", 'trumpet', -1); s("Trompette 8'", 'trumpet'); s("Oboe 8'", 'oboe')
    p("Contre Bourdon 32'", 'stopped', 1); p("Principal 16'", 'principal'); p("Subbass 16'", 'stopped', 1); p("Bourdon Doux 16'", '', borrow='swell-bourdon-doux-16')
    p("Octave 8'", 'principal', -2); p("Gedeckt 8'", 'stopped', -1); p("Choralbass 4'", 'principal', -1); p('Mixture IV', 'mixture 4 1'); p("Bombarde 16'", 'trombone')
    p("Trumpet 8'", 'trumpet', -2)
    vp = {'mark': ' (VP)'}
    g("Dulciana 16'", 'hybrid', -3, **vp); g("Principal 8'", 'principal', -1, **vp); g("Rohrflöte 8'", 'chimney', -1, **vp); g("Erzähler Celeste II 8'", 'hybrid II', -2, **vp)
    g("Principal 4'", 'principal', -1, **vp); g("Unda Maris II 4'", 'hybrid II', -3, **vp); g("Waldflöte 2'", 'flute', -2, **vp); g("Quintflöte 1 1/3'", 'flute', **vp)
    g("English Tuba 8'", 'tuba', **vp); g("Clarinet 8'", 'cromorne', -1, **vp); g('Harp', 'harp', **vp)
    s("Contra Gamba 16'", 'string', -1, **vp); s("Muted Violes II 4'", 'string II', -3, **vp); s("Principal 2'", 'principal', -1, **vp); s("Basson 16'", 'oboe', 1, **vp)
    s("Royal Trumpet 8'", 'trumpet', 3, **vp); s("French Horn 8'", 'horn', **vp); s("English Horn 8'", 'oboe', **vp); s("Clarion 4'", 'trumpet', -2, **vp)
    p("Contre Bombarde 32'", 'trombone', -1, **vp); p("Violone 16'", 'string', 1, **vp); p("Bourdon 16'", 'stopped', **vp)
    p("Dulciana 16'", '', borrow='great-dulciana-16', **vp); p("Nachthorn 4'", 'flute', -1, **vp); p("Rohrschalmei 4'", 'cromorne', **vp)
    p("Basson 16'", '', borrow='swell-basson-16', **vp)
    o.console()
    # the church's registration sheet, "Memory 1: General Combinations 1-10"
    o.general("Bourdon Doux 16', Gedeckt 8'", "Bourdon 8', Flûte 4'", "Gemshorn 8', Spitzflöte 4'")
    o.general("Subbass 16', Gedeckt 8'", "Viole 8', Bourdon 8', Flûte 4'", "Gemshorn 8', Chimney Flute 8', Spitzflöte 4'")
    o.general("Subbass 16', Gedeckt 8'", "Bourdon 8', Piccolo 2'", "Diapason 8', Gemshorn 8', Chimney Flute 8', Harmonic Flute 8'")
    o.general("Subbass 16', Gedeckt 8'", "Viole 8', Viole Celeste 8', Muted Violes II 4'", "Diapason 8', Gemshorn 8', Chimney Flute 8', Harmonic Flute 8', Spitzflöte 4'")
    o.general("Violone 16', Subbass 16', Octave 8', Nachthorn 4'", "Geigen Principal 8', Viole 8', Prestant 4', Piccolo 2'", "Diapason 8', Gemshorn 8', Chimney Flute 8', Octave 4', Spitzflöte 4'")
    o.general("Violone 16', Subbass 16', Octave 8', Choralbass 4'", "Geigen Principal 8', Viole 8', Bourdon 8', Prestant 4', Flûte 4', Principal 2'", "+ Super Octave 2'")
    o.general("Principal 16', Subbass 16', Octave 8', Choralbass 4'", "+ Oboe 8'", "+ Fourniture IV")
    o.general("+ Basson 16'", "+ Plein Jeu IV", "+ Trumpet 8'")
    o.general("~ Basson 16' + Bombarde 16'", '=', "+ Swell to Great 8'")
    o.general("+ Contre Bombarde 32', Mixture IV", "~ Oboe 8' + Contre Trompette 16', Trompette 8', Clarion 4'", '=')
    o.write()


def rodgers_imagine_235():
    o = Organ('Rodgers', 'Imagine 235', 'american', 'Two manuals and pedal: the American Eclectic stops its tabs are engraved with. General 1-10: hymns, soft to full, our own registrations. ' + OURS.format('Rodgers'), boxes=TWO_BOXES)
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Violone 16'", 'string', -1); g("Principal 8'", 'principal'); g("Chimney Flute 8'", 'chimney'); g("Gemshorn 8'", 'hybrid'); g("Octave 4'", 'principal'); g("Spitzflute 4'", 'hybrid', 1)
    g("Quint 2 2/3'", 'principal'); g("Super Octave 2'", 'principal'); g('Cornet V', 'of flute 8 4 8/3 2 8/5', -1); g('Fourniture IV', 'mixture 4 3'); g("Trumpet 8'", 'trumpet'); g('Chimes', 'chime')
    s("Bourdon Doux 16'", 'stopped', -3); s("Geigen Principal 8'", 'principal', -2); s("Bourdon 8'", 'stopped'); s("Viola Céleste II 8'", 'string II'); s("Octave 4'", 'principal', -1)
    s("Flute Traverse 4'", 'flute'); s("Nazard 2 2/3'", 'stopped'); s("Octavin 2'", 'flute', -2); s("Tierce 1 3/5'", 'flute'); s('Plein Jeu IV', 'mixture 4 4', -1)
    s("Double Trumpet 16'", 'trumpet', -1); s("Trumpet 8'", 'trumpet'); s("Oboe 8'", 'oboe')
    p("Contra Bourdon 32'", 'stopped', 1); p("Principal 16'", 'principal'); p("Subbass 16'", 'stopped', 1); p("Octave 8'", 'principal', -2); p("Bass Flute 8'", 'flute', -1); p("Choral Bass 4'", 'principal', -1)
    p('Mixture IV', 'mixture 4 1'); p("Bombarde 16'", 'trombone'); p("Trumpet 8'", 'trumpet', -2)
    o.console("Swell to Great", "Great to Pedal", "Swell to Pedal")
    o.general("Subbass 16', Bass Flute 8'", "Bourdon 8', Flute Traverse 4'", "Gemshorn 8', Spitzflute 4'")
    o.general('=', "+ Octavin 2'", "+ Chimney Flute 8'")
    o.general('=', "Geigen Principal 8', Bourdon 8', Flute Traverse 4'", "Principal 8', Gemshorn 8', Chimney Flute 8'")
    o.general("+ Octave 8'", "+ Octavin 2'", "+ Spitzflute 4'")
    o.general("+ Principal 16'", "+ Octave 4'", "+ Octave 4'")
    o.general("+ Choral Bass 4'", '=', "+ Super Octave 2'")
    o.general('=', "+ Oboe 8'", '+ Fourniture IV')
    o.general('+ Mixture IV', '+ Plein Jeu IV', "+ Trumpet 8'")
    o.general("+ Bombarde 16'", '=', '+ Swell to Great')
    o.general("+ Contra Bourdon 32', Trumpet 8'", "+ Double Trumpet 16', Trumpet 8'", "+ Violone 16', Quint 2 2/3'")
    o.write()


def allen(name):
    """The church's sheets for the two name the same stops, second voices and pistons, so they are one voicing here."""
    o = Organ('Allen', name, 'american', 'Two manuals and pedal, American Classic. Second voices are stops of their own, marked (2nd). General 1-10: hymns, soft to full (the factory Memory 16). ' + OURS.format('Allen'), boxes=TWO_BOXES)
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Violone 16'", 'string', -1); g("Diapason 8'", 'principal'); g("Gemshorn 8'", 'hybrid'); g("Harmonic Flute 8'", 'flute', 1); g("Erzähler Celeste II 8'", 'hybrid II', -2)
    g("Octave 4'", 'principal'); g("Spitzflöte 4'", 'hybrid', 1); g("Fifteenth 2'", 'principal'); g('Mixture IV', 'mixture 4 3'); g("Tromba 8'", 'trumpet'); g("Krummhorn 8'", 'cromorne'); g('Chimes', 'chime')
    s("Lieblichgedeckt 16'", 'stopped', -3); s("Gedeckt 8'", 'stopped'); s("Viola 8'", 'string'); s("Viola Celeste 8'", 'celeste'); s("Octave 4'", 'principal', -1); s("Nachthorn 4'", 'flute')
    s("Nasard 2 2/3'", 'stopped'); s("Piccolo 2'", 'flute', -2); s("Tierce 1 3/5'", 'flute'); s('Fourniture IV', 'mixture 4 4', -1); s("Waldhorn 16'", 'horn', 1); s("French Trumpet 8'", 'trumpet'); s("Oboe 8'", 'oboe')
    p("Contre Bourdon 32'", 'stopped', 1); p("Diapason 16'", 'principal'); p("Bourdon 16'", 'stopped', 1); p("Lieblichgedeckt 16'", '', borrow='swell-lieblichgedeckt-16'); p("Octave 8'", 'principal', -2)
    p("Flute 8'", 'stopped', -1); p("Choralbass 4'", 'principal', -1); p('Mixture III', 'mixture 3 1'); p("Contre Posaune 32'", 'trombone', -1); p("Posaune 16'", 'trombone')
    p("Waldhorn 16'", '', borrow='swell-waldhorn-16'); p("Trumpet 8'", 'trumpet', -2); p("Clairon 4'", 'trumpet', -4)
    second = {'mark': ' (2nd)'}
    g("Flute Celeste II 8'", 'flute II', -4, **second); g("Flute Celeste II 4'", 'flute II', -4, **second); g("Flute 2'", 'flute', -2, **second); g("Solo Tuba 8'", 'tuba', **second); g("Clarinet 8'", 'cromorne', -1, **second)
    s("Viola 16'", 'string', -1, **second); s("Viola Celeste II 4'", 'string II', -3, **second); s("French Horn 8'", 'horn', **second); s("Solo Tuba 8'", 'tuba', **second); s("English Horn 8'", 'oboe', **second); s("Clairon 4'", 'trumpet', -2, **second)
    p("Violone 16'", 'string', 1, **second); p("Gemshorn 8'", 'hybrid', **second); p("Flute 4'", 'flute', -1, **second)
    o.console("Swell to Great", "Great to Pedal", "Swell to Pedal")
    # the church's registration sheet, "Memory 16: General Combinations 1-10"
    o.general("Lieblichgedeckt 16', Flute 8'", "Gedeckt 8', Nachthorn 4'", "Gemshorn 8', Spitzflöte 4'")
    o.general("Bourdon 16', Flute 8'", "Gedeckt 8', Viola 8', Nachthorn 4'", "Gemshorn 8', Harmonic Flute 8', Spitzflöte 4'")
    o.general("Bourdon 16', Flute 8'", "Gedeckt 8', Piccolo 2'", "Diapason 8', Gemshorn 8', Harmonic Flute 8'")
    o.general("Bourdon 16', Gemshorn 8'", "Viola 8', Viola Celeste 8', Viola Celeste II 4'", "Diapason 8', Gemshorn 8', Harmonic Flute 8', Spitzflöte 4'")
    o.general("Violone 16', Bourdon 16', Octave 8', Gemshorn 8', Flute 4'", "Gedeckt 8', Octave 4', Nachthorn 4', Piccolo 2'", "+ Octave 4'")
    o.general("Diapason 16', Octave 8', Flute 8', Choralbass 4'", "+ Viola 8'", "+ Fifteenth 2'")
    o.general("+ Bourdon 16'", "+ Nasard 2 2/3', Oboe 8'", '+ Mixture IV')
    o.general('=', '+ Fourniture IV', "+ Tromba 8'")
    o.general("+ Mixture III, Waldhorn 16'", '=', '+ Swell to Great')
    o.general("~ Waldhorn 16' + Contre Posaune 32', Posaune 16', Trumpet 8', Clairon 4'", "Gedeckt 8', Viola 8', Octave 4', Fourniture IV, Waldhorn 16', French Trumpet 8', Clairon 4'", '=')
    o.write()


def johannus_studio_170():
    o = Organ('Johannus', 'Studio 170', 'dutch', 'Two manuals and pedal, Dutch Romantic. General 1-10: hymns, soft to full, our own registrations. ' + OURS.format('Johannus'), pedals=30)
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Bourdon 16'", 'stopped', -2); g("Principal 8'", 'principal'); g("Rohrflute 8'", 'chimney'); g("Octave 4'", 'principal'); g("Open Flute 4'", 'flute'); g("Twelfth 2 2/3'", 'principal'); g("Octave 2'", 'principal')
    g('Cornet IV', 'of flute 4 8/3 2 8/5', -1); g('Mixture IV', 'mixture 4 2'); g("Trumpet 8'", 'trumpet')
    s("Stopped Flute 8'", 'stopped'); s("Viola di Gamba 8'", 'string'); s("Vox Celeste 8'", 'celeste'); s("Principal 4'", 'principal', -1); s("Koppelflute 4'", 'chimney'); s("Flute Twelfth 2 2/3'", 'flute')
    s("Waldflute 2'", 'flute', -2); s("Tierce 1 3/5'", 'flute'); s('Scharff III', 'mixture 3 4', -1); s("Fagotto 16'", 'oboe', 1); s("Oboe 8'", 'oboe')
    p("Principal 16'", 'principal'); p("Subbass 16'", 'stopped', 1); p("Octavebass 8'", 'principal', -2); p("Gedackt 8'", 'stopped', -1); p("Choralbass 4'", 'principal', -1); p("Contra Trumpet 16'", 'trombone'); p("Trumpet 8'", 'trumpet', -2)
    o.console('Swell - Great', 'Great - Pedal', 'Swell - Pedal')
    o.general("Subbass 16'", "Stopped Flute 8'", "Rohrflute 8'")
    o.general("+ Gedackt 8'", "+ Koppelflute 4'", "+ Open Flute 4'")
    o.general('=', "+ Viola di Gamba 8'", "Principal 8', Rohrflute 8'")
    o.general("+ Octavebass 8'", "+ Waldflute 2'", "+ Open Flute 4'")
    o.general("+ Principal 16'", "+ Principal 4'", "+ Octave 4'")
    o.general("+ Choralbass 4'", '=', "+ Octave 2'")
    o.general('=', "+ Oboe 8'", "+ Twelfth 2 2/3', Mixture IV")
    o.general("+ Trumpet 8'", '+ Scharff III', "+ Trumpet 8'")
    o.general("+ Contra Trumpet 16'", '=', '+ Swell - Great')
    o.general('+ Great - Pedal', "+ Fagotto 16'", "+ Bourdon 16', Cornet IV")
    o.write()


def johannus_opus_250():
    o = Organ('Johannus', 'Opus 250', 'dutch', 'Two manuals and pedal, Dutch Romantic: Hoofdwerk (the lower manual), Zwelwerk and Pedaal. General 1-10: hymns, soft to full, our own registrations. ' + OURS.format('Johannus'), pedals=30, boxes=TWO_BOXES, names=('Hoofdwerk', 'Zwelwerk', 'Pedaal'))
    g, s, p = (lambda *a, d=d, **k: o.stop(d, *a, **k) for d in DIVISIONS)
    g("Bourdon 16'", 'stopped', -2); g("Prestant 8'", 'principal'); g("Holpijp 8'", 'stopped'); g("Gamba 8'", 'string'); g("Octaaf 4'", 'principal'); g("Open Fluit 4'", 'flute'); g("Quint 2 2/3'", 'principal'); g("Octaaf 2'", 'principal')
    g('Cornet IV', 'of flute 4 8/3 2 8/5', -1); g('Sesquialter II', 'of principal 8/3 8/5', 1); g('Mixtuur V', 'mixture 5 2'); g("Trompet 16'", 'trumpet', -1); g("Trompet 8'", 'trumpet'); g("Vox Humana 8'", 'vox')
    s("Prestant 8'", 'principal', -2); s("Roerfluit 8'", 'chimney'); s("Viola di Gamba 8'", 'string'); s("Vox Celeste 8'", 'celeste'); s("Octaaf 4'", 'principal', -1); s("Koppelfluit 4'", 'chimney'); s("Quintfluit 2 2/3'", 'flute')
    s("Woudfluit 2'", 'flute', -2); s("Terts 1 3/5'", 'flute'); s("Nasard 1 1/3'", 'flute'); s('Scherp III', 'mixture 3 4', -1); s("Fagot 16'", 'oboe', 1); s("Dulciaan 8'", 'cromorne'); s("Hobo 8'", 'oboe')
    p("Prestant 16'", 'principal'); p("Subbas 16'", 'stopped', 1); p("Octaafbas 8'", 'principal', -2); p("Gedekt 8'", 'stopped', -1); p("Koraalbas 4'", 'principal', -1); p('Ruispijp III', 'mixture 3 1'); p("Bazuin 16'", 'trombone'); p("Trompet 8'", 'trumpet', -2)
    o.console('Zwelwerk - Hoofdwerk', 'Hoofdwerk - Pedaal', 'Zwelwerk - Pedaal')
    o.general("Subbas 16'", "Roerfluit 8'", "Holpijp 8'")
    o.general("+ Gedekt 8'", "+ Koppelfluit 4'", "+ Open Fluit 4'")
    o.general('=', "+ Viola di Gamba 8'", "Prestant 8', Holpijp 8'")
    o.general("+ Octaafbas 8'", "+ Prestant 8', Woudfluit 2'", "+ Open Fluit 4'")
    o.general("+ Prestant 16'", "+ Octaaf 4'", "+ Octaaf 4'")
    o.general("+ Koraalbas 4'", '=', "+ Octaaf 2'")
    o.general('=', "+ Hobo 8'", "+ Quint 2 2/3', Mixtuur V")
    o.general("+ Ruispijp III, Trompet 8'", '+ Scherp III', "+ Trompet 8'")
    o.general("+ Bazuin 16'", '=', '+ Zwelwerk - Hoofdwerk')
    o.general('+ Hoofdwerk - Pedaal', "+ Fagot 16'", "+ Bourdon 16', Cornet IV, Trompet 16'")
    o.write()


if __name__ == '__main__':
    rodgers_790c()
    rodgers_788l()
    rodgers_imagine_235()
    allen('LD-34')
    allen('AP-22')
    johannus_studio_170()
    johannus_opus_250()
