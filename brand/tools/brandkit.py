import sys, os, io, math
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.boundsPen import BoundsPen
import uharfbuzz as hb

FS, OUT = sys.argv[1], sys.argv[2]
os.makedirs(OUT, exist_ok=True)
VOID, PANEL, INK, VOLT, ICE, MUTED, BURN = '#07090d', '#0f131a', '#f2f5f9', '#c8ff3d', '#a8d8ff', '#8b95a7', '#ff6b4a'
_cache = {}
def inst(path, axes):
    key = (path, tuple(sorted(axes.items())))
    if key not in _cache:
        f = instancer.instantiateVariableFont(TTFont(path), axes)
        b = io.BytesIO(); f.save(b); d = b.getvalue(); _cache[key] = (TTFont(io.BytesIO(d)), d)
    return _cache[key]

def text(t, fontfile, axes, size, x0, y0, track=0.0, fill=INK, anchor='start'):
    font, data = inst(fontfile, axes)
    upem = font['head'].unitsPerEm
    buf = hb.Buffer(); buf.add_str(t); buf.guess_segment_properties()
    hb.shape(hb.Font(hb.Face(data)), buf, {"kern": True})
    gs = font.getGlyphSet(); order = font.getGlyphOrder(); s = size / upem
    adv = sum(p.x_advance for p in buf.glyph_positions) + track * upem * (len(buf.glyph_positions) - 1)
    if anchor == 'end': x0 -= adv * s
    x = 0; d = []
    for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
        pen = SVGPathPen(gs)
        gs[order[info.codepoint]].draw(TransformPen(pen, (s, 0, 0, -s, x0 + (x + pos.x_offset) * s, y0 - pos.y_offset * s)))
        d.append(pen.getCommands()); x += pos.x_advance + track * upem
    return f'<path d="{" ".join(d)}" fill="{fill}"/>', adv * s

ARCH = os.path.join(FS, 'Archivo.ttf'); MONO = os.path.join(FS, 'GeistMono.ttf')
DISPLAY = {"wght": 800, "wdth": 125}; TEXTW = {"wght": 500, "wdth": 100}; MONOW = {"wght": 500}

# --- The mark: two darts in echelon formation. Lead = you, wingman = Wingmode.
def dart(x, y, s, notch=0.62, spread=0.40):
    return f"M{x:.2f} {y:.2f} L{x+s:.2f} {y+spread*s:.2f} L{x+notch*s:.2f} {y+notch*s:.2f} L{x+spread*s:.2f} {y+s:.2f} Z"
LEAD = dart(7, 7, 58); WING = dart(35, 35, 58)
_mid = [0]
def mark(lead, wing, tx=0, ty=0, sc=1.0):
    _mid[0] += 1; m = f'wm{_mid[0]}'
    return (f'<g transform="translate({tx} {ty}) scale({sc})"><mask id="{m}" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">'
            f'<rect width="100" height="100" fill="#fff"/><path d="{WING}" fill="#000" stroke="#000" stroke-width="10" stroke-linejoin="round"/></mask>'
            f'<path d="{LEAD}" fill="{lead}" stroke="{lead}" stroke-width="2" stroke-linejoin="round" mask="url(#{m})"/>'
            f'<path d="{WING}" fill="{wing}" stroke="{wing}" stroke-width="2" stroke-linejoin="round"/></g>')
def svg(w, h, body): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">{body}</svg>\n'
def save(n, s): open(os.path.join(OUT, n), 'w', encoding='utf-8').write(s)

save('wingmode-mark.svg', svg(100, 100, mark(INK, VOLT)))
save('wingmode-mark-ink.svg', svg(100, 100, mark(VOID, VOID)))
save('wingmode-mark-white.svg', svg(100, 100, mark(INK, INK)))

def lockup(lead, wing, word):
    _mid[0] = 0
    wm, w = text('WINGMODE', ARCH, DISPLAY, 60, 116, 74, track=0.02, fill=word)
    W = math.ceil(116 + w + 2)
    return svg(W, 100, mark(lead, wing) + wm), W
s, W = lockup(INK, VOLT, INK); save('wingmode-lockup-dark.svg', s)
s, W2 = lockup(VOID, VOID, VOID); save('wingmode-lockup-light.svg', s)

# App icon: void tile, hairline, mark.
_mid[0] = 0
save('wingmode-app-icon.svg', svg(256, 256,
    f'<rect width="256" height="256" rx="58" fill="{VOID}"/><rect x="1" y="1" width="254" height="254" rx="57" fill="none" stroke="#232b38" stroke-width="2"/>'
    + mark(INK, VOLT, 48, 48, 1.6)))

# Key visual / GitHub social preview, 1280x640.
def keyvisual(W=1280, H=640):
    _mid[0] = 0
    out = [f'<rect width="{W}" height="{H}" fill="{VOID}"/>']
    # HUD dot grid
    dots = []
    for gx in range(40, W, 40):
        for gy in range(40, H, 40):
            dots.append(f'M{gx} {gy}h0')
    out.append(f'<path d="{" ".join(dots)}" stroke="#1b2230" stroke-width="3" stroke-linecap="round"/>')
    # flight path of the cursor: waypoints with readouts
    wps = [(700, 560), (820, 430), (760, 300), (930, 250), (1010, 150)]
    path = f'M{wps[0][0]} {wps[0][1]} C 780 520, 860 470, {wps[1][0]} {wps[1][1]} S 700 340, {wps[2][0]} {wps[2][1]} S 870 270, {wps[3][0]} {wps[3][1]} S 990 190, {wps[4][0]} {wps[4][1]}'
    out.append(f'<path d="{path}" fill="none" stroke="{ICE}" stroke-width="2" stroke-dasharray="2 8" stroke-linecap="round" opacity=".9"/>')
    labels = ['open  Finder', 'select  14 files', 'rename  by date', 'move  ~/Pictures']
    for i, (x, y) in enumerate(wps[:-1]):
        out.append(f'<circle cx="{x}" cy="{y}" r="9" fill="{VOID}" stroke="{ICE}" stroke-width="2"/><circle cx="{x}" cy="{y}" r="3" fill="{ICE}"/>')
        p, _ = text(f'{i+1:02d}  {labels[i]}', MONO, MONOW, 15, x + 20, y + 5, fill=MUTED)
        out.append(p)
    # the formation, big, at the end of the path
    out.append(mark(INK, VOLT, 990, 60, 1.9))
    # corner brackets (screen ring language)
    b = 28; m = 40; c = VOLT
    for (x, y, dx, dy) in [(m, m, 1, 1), (W-m, m, -1, 1), (m, H-m, 1, -1), (W-m, H-m, -1, -1)]:
        out.append(f'<path d="M{x} {y+dy*b} V{y} H{x+dx*b}" fill="none" stroke="{c}" stroke-width="4"/>')
    # type
    p, _ = text('LET IT', ARCH, DISPLAY, 112, 96, 250, track=-0.01, fill=INK); out.append(p)
    p, _ = text('FLY.', ARCH, DISPLAY, 112, 96, 362, track=-0.01, fill=VOLT); out.append(p)
    p, _ = text('Wingmode is the open-source agent that', ARCH, TEXTW, 26, 96, 446, fill=INK); out.append(p)
    p, _ = text('drives your desktop by voice.', ARCH, TEXTW, 26, 96, 482, fill=INK); out.append(p)
    p, _ = text('WINGMODE.DEV   ·   MACOS  WINDOWS  LINUX', MONO, MONOW, 15, 96, 568, track=0.06, fill=MUTED); out.append(p)
    return svg(W, H, ''.join(out))
save('wingmode-social.svg', keyvisual())
print('lockup width', W)
