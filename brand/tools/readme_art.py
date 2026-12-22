"""Draws the README's banner and the card links show: outlined SVG, no font needed. The banner
moves once, when it loads.

    pip install fonttools brotli uharfbuzz
    python brand/tools/readme_art.py

GitHub wants the card as a picture. Any browser makes one:

    chrome --headless --window-size=1280,640 --screenshot=wingmode-social.png wingmode-social.svg
"""
import io
import math
import pathlib

import uharfbuzz as hb
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = pathlib.Path(__file__).resolve().parents[2]
VOID, INK, VOLT, ICE, DOT = "#07090d", "#f2f5f9", "#c8ff3d", "#a8d8ff", "#1b2230"


def typeface(file):
    font = TTFont(ROOT / "crates/wingmode-theme/fonts" / file)
    raw = io.BytesIO()
    font.save(raw)
    shaper = hb.Font(hb.Face(raw.getvalue()))
    return shaper, font.getGlyphSet(), font.getGlyphOrder(), font["head"].unitsPerEm


DISPLAY, TEXT = typeface("ArchivoExpanded-ExtraBold.ttf"), typeface("Archivo-SemiBold.ttf")


def words(s, size, x, y, track=0.0, face=DISPLAY):
    """The outline of `s` with its ink starting at `x`, and the box of its last glyph."""
    shaper, glyphs, order, upem = face
    buf = hb.Buffer()
    buf.add_str(s)
    buf.guess_segment_properties()
    hb.shape(shaper, buf, {"kern": True})
    first = BoundsPen(glyphs)
    glyphs[order[buf.glyph_infos[0].codepoint]].draw(first)
    k, at, d, box = size / upem, -first.bounds[0], [], None
    for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
        g = glyphs[order[info.codepoint]]
        ox = x + (at + pos.x_offset) * k
        pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.1f}".rstrip("0").rstrip("."))
        g.draw(TransformPen(pen, (k, 0, 0, -k, ox, y)))
        d.append(pen.getCommands())
        b = BoundsPen(glyphs)
        g.draw(b)
        if b.bounds:
            box = (ox + b.bounds[0] * k, y - b.bounds[3] * k, ox + b.bounds[2] * k, y - b.bounds[1] * k)
        at += pos.x_advance + track * upem
    return "".join(d), box


def dart(o):
    return f"M{o} {o}L{o + 58} {o + 23.2}L{o + 35.96} {o + 35.96}L{o + 23.2} {o + 58}Z"


LEAD, WING = dart(7), dart(35)


def mark(x, y, k):
    """The logo, its darts named so that the style can fly them in."""
    lead, wing, name = 'class="lead" ', 'class="wing" ', "gap"
    return (
        f'<g transform="translate({x:g} {y:g}) scale({k:g})">'
        f'<mask id="{name}" maskUnits="userSpaceOnUse" x="-400" y="-400" width="900" height="900">'
        f'<path d="M-400-400h900v900h-900z" fill="#fff"/><path {wing}d="{WING}" fill="#000" '
        f'stroke="#000" stroke-width="10" stroke-linejoin="round"/></mask>'
        f'<g mask="url(#{name})"><path {lead}d="{LEAD}" fill="{INK}" stroke="{INK}" '
        f'stroke-width="2" stroke-linejoin="round"/></g>'
        f'<path {wing}d="{WING}" fill="{VOLT}" stroke="{VOLT}" stroke-width="2" stroke-linejoin="round"/></g>'
    )


def cubic(p, a, b, c, d):
    q = 1 - p
    return tuple(q**3 * a[i] + 3 * q * q * p * b[i] + 3 * q * p * p * c[i] + p**3 * d[i] for i in (0, 1))


def route(legs, gap):
    """Points `gap` apart along a chain of cubic curves."""
    out, last, left = [], legs[0][0], 0.0
    for leg in legs:
        for i in range(1, 801):
            now = cubic(i / 800, *leg)
            left += math.dist(last, now)
            if left >= gap:
                out.append(now)
                left -= gap
            last = now
    return out


def scene(w, h, line="", moves=True):
    """The headline, the route that starts at its full stop, and the formation it ends at.
    `line` goes under the headline."""
    grid = "".join(f"M{x} {y}h0" for x in range(40, w, 40) for y in range(30, h, 40))
    size, left, down = 178, 80, 48 if line else 0
    top, _ = words("LET IT", size, left, 262 + down, -0.012)
    low, stop = words("FLY.", size, left, 412 + down, -0.012)
    name, _ = words("WINGMODE", 30, left, 90 + down // 3, 0.02)
    if line:
        low += words(line, 34, left, 412 + down + 98, face=TEXT)[0]
    # The full stop of the headline is where the flight starts; it ends at the wingman's tail.
    sx, sy = (stop[0] + stop[2]) / 2, (stop[1] + stop[3]) / 2
    mx, my, k = 884, 62 + down, 2.95
    tail = (mx + (35 + 47) * k, my + (35 + 47) * k)
    legs = [
        ((sx, sy), (sx + 170, sy), (900, sy + 20), (1030, sy - 6)),
        ((1030, sy - 6), (1130, sy - 26), (1178, sy - 70), tail),
    ]
    dots = route(legs, 18)[1:-1]
    trail = "".join(
        f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{2.5 + 6 * math.exp(-i / 2.4):.2f}" '
        f'style="animation-delay:{0.15 + i * 0.022:.2f}s"/>'
        for i, (x, y) in enumerate(dots)
    )
    m, arm = 26, 34
    corners = "".join(
        f"M{x} {y + dy * arm}V{y}H{x + dx * arm}"
        for x, y, dx, dy in ((m, m, 1, 1), (w - m, m, -1, 1), (m, h - m, 1, -1), (w - m, h - m, -1, -1))
    )
    style = (
        ".trail circle{animation:on .2s ease-out backwards}"
        "@keyframes on{from{opacity:0}}"
        ".lead{animation:lead .9s cubic-bezier(.16,1,.3,1) .7s backwards}"
        "@keyframes lead{from{transform:translate(70px,92px);opacity:0}}"
        ".wing{animation:wing 1.05s cubic-bezier(.16,1,.3,1) .86s backwards}"
        "@keyframes wing{from{transform:translate(104px,120px);opacity:0}}"
        ".corners{transform-origin:50% 50%;animation:hold .16s ease-out 1.7s backwards}"
        "@keyframes hold{from{transform:scale(1.04);opacity:0}}"
        "@media (prefers-reduced-motion:reduce){*{animation:none!important}}"
    )
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
        f'role="img" aria-label="Wingmode. Let it fly.">'
        + (f"<style>{style}</style>" if moves else "")
        + f'<clipPath id="r"><rect width="{w}" height="{h}" rx="{28 if moves else 0}"/></clipPath>'
        f'<g clip-path="url(#r)">'
        f'<rect width="{w}" height="{h}" fill="{VOID}"/>'
        f'<path d="{grid}" stroke="{DOT}" stroke-width="3" stroke-linecap="round"/>'
        f'<g class="trail" fill="{ICE}">{trail}</g>'
        f'<path d="{name}{top}{low}" fill="{INK}"/>'
        f"{mark(mx, my, k)}"
        f'<path class="corners" d="{corners}" fill="none" stroke="{VOLT}" stroke-width="5"/>'
        f"</g></svg>\n"
    )


card = scene(1280, 640, "The open-source agent that flies your desktop.", moves=False)
for file, art in (("brand/readme/banner.svg", scene(1280, 480)),
                  ("brand/assets/Logos/wingmode-social.svg", card)):
    (ROOT / file).write_text(art, encoding="utf-8", newline="\n")
    print(file, len(art), "bytes")
