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

# The link card (wingmode-social.svg) comes from readme_art.py, with the README's banner.
print('lockup width', W)
