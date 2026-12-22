"""The README animation: one flight on a made-up desktop, as a loop.

The Island at the top is the product's own, drawn by its renderer. Around it the app icon
opens into a desktop, the wingman flies, the lead gives the OK, and both land in the icon.

    cargo run -p wingmode-overlay --example island_film -- island
    pip install skia-python numpy
    python brand/tools/film.py island frames            (all frames)
    python brand/tools/film.py island frames 2.4 6.9    (only these moments, in seconds)
    ffmpeg -framerate 100/3 -i frames/%04d.png -filter_complex \
      "split[a][b];[a]palettegen=max_colors=160:stats_mode=full[p];[b][p]paletteuse=dither=none" \
      -loop 0 brand/readme/flight.gif
"""
import math
import pathlib
import sys

import numpy as np
import skia

W, H, FRAME = 1200, 675, 0.03
ROOT = pathlib.Path(__file__).resolve().parents[2]
FONTS = ROOT / "crates/wingmode-theme/fonts"

VOID, PANEL, FIELD, LINE = 0xFF07090D, 0xFF0F131A, 0xFF181E28, 0xFF222A37
INK, MUTED, VOLT, ICE = 0xFFF2F5F9, 0xFF8B95A7, 0xFFC8FF3D, 0xFFA8D8FF
NIGHT, FAINT = 0xFF151B26, 0xFF2C3646

face = {n: skia.Typeface.MakeFromFile(str(FONTS / f)) for n, f in
        (("sans", "Archivo-Regular.ttf"), ("bold", "Archivo-SemiBold.ttf"))}


# ---------- time ----------

def span(t, a, b):
    return min(1.0, max(0.0, (t - a) / (b - a)))


def bezier(p, x1, y1, x2, y2):
    """CSS's cubic-bezier(x1, y1, x2, y2) at p."""
    if p <= 0 or p >= 1:
        return float(p >= 1)
    lo, hi = 0.0, 1.0
    for _ in range(24):
        m = (lo + hi) / 2
        x = 3 * (1 - m) ** 2 * m * x1 + 3 * (1 - m) * m * m * x2 + m ** 3
        lo, hi = (m, hi) if x < p else (lo, m)
    return 3 * (1 - m) ** 2 * m * y1 + 3 * (1 - m) * m * m * y2 + m ** 3


def glide(p):
    return bezier(p, 0.65, 0, 0.2, 1)


def sweep(p):
    return bezier(p, 0.75, 0, 0.12, 1)


def settle(p):
    return 1 - (1 - p) ** 4


def pop(t, at, secs=0.42):
    """0 to 1 with a small overshoot."""
    p = span(t, at, at + secs)
    return 0.0 if p <= 0 else 1 - math.exp(-7 * p) * math.cos(8.5 * p) * (1 - p)


def mix(a, b, p):
    return a + (b - a) * p


def blend(c, d, p):
    return sum(int(round(mix(c >> s & 255, d >> s & 255, p))) << s for s in (0, 8, 16, 24))


# ---------- shapes ----------

def fill(c, a=1.0):
    p = skia.Paint(AntiAlias=True, Color=c)
    p.setAlphaf(a)
    return p


def line(c, w, a=1.0):
    p = fill(c, a)
    p.setStyle(skia.Paint.kStroke_Style)
    p.setStrokeWidth(w)
    p.setStrokeCap(skia.Paint.kRound_Cap)
    p.setStrokeJoin(skia.Paint.kRound_Join)
    return p


def box(cv, x, y, w, h, r, paint):
    cv.drawRoundRect(skia.Rect.MakeXYWH(x, y, w, h), r, r, paint)


def text(cv, s, x, y, size, c, bold=False, a=1.0):
    f = skia.Font(face["bold" if bold else "sans"], size)
    f.setSubpixel(True)
    f.setEdging(skia.Font.Edging.kAntiAlias)
    cv.drawString(s, x, y, f, fill(c, a))
    return f.measureText(s)


def dart_path(tip, k):
    """One dart of the mark (58 of its 100 units), its point at `tip`."""
    p = skia.Path()
    for i, (x, y) in enumerate(((0, 0), (58, 23.2), (35.96, 35.96), (23.2, 58))):
        (p.lineTo if i else p.moveTo)(tip[0] + x * k, tip[1] + y * k)
    p.close()
    return p


def darts(cv, lead, wing):
    """Lead and wingman with the gap the logo has between them."""
    (lt, lk), (wt, wk) = lead, wing
    cv.saveLayer()
    path = dart_path(lt, lk)
    cv.drawPath(path, fill(INK))
    cv.drawPath(path, line(INK, 2 * lk))
    cut = dart_path(wt, wk)
    for paint in (fill(VOID), line(VOID, 10 * wk)):
        paint.setBlendMode(skia.BlendMode.kDstOut)
        cv.drawPath(cut, paint)
    cv.restore()
    cv.drawPath(cut, fill(VOLT))
    cv.drawPath(cut, line(VOLT, 2 * wk))


# ---------- the icon that opens into a desktop ----------

TILE, CENTRE = 214.0, (600.0, 482.0)
MARK = TILE * 160 / 256
HOME = (CENTRE[0] - MARK / 2, CENTRE[1] - MARK / 2)
CURSOR = 0.74
OPEN, SHUT = (1.95, 2.6), (8.72, 9.36)


def opened(t):
    return sweep(span(t, *OPEN)) * (1 - sweep(span(t, *SHUT)))


def home(unit):
    k = MARK / 100
    return (HOME[0] + unit * k, HOME[1] + unit * k)


# ---------- flights ----------

FILES, MAIL = (92, 150, 396, 372), (528, 150, 500, 446)
ROW = 60
REPORT = (FILES[0] + 318, FILES[1] + 82 + 2 * ROW + 27)
TO = (MAIL[0] + 124, MAIL[1] + 92)
SUBJECT = (MAIL[0] + 124, MAIL[1] + 146)
SLOT = (MAIL[0] + 28, MAIL[1] + 292)
SEND = (MAIL[0] + 28, MAIL[1] + 372, 104, 48)
PARK = (1092.0, 486.0)
YES = (776.0, 206.0)

# (from, to, start, end, bend): the bend is how far the path bows out to one side.
WING = [
    (home(35), REPORT, 2.16, 2.88, 70),
    (REPORT, (SLOT[0] + 176, SLOT[1] + 30), 3.22, 3.9, 60),
    ((SLOT[0] + 176, SLOT[1] + 30), (TO[0] + 150, TO[1] + 2), 4.05, 4.4, 60),
    ((TO[0] + 150, TO[1] + 2), (SUBJECT[0] + 190, SUBJECT[1] + 6), 4.86, 5.06, -10),
    ((SUBJECT[0] + 190, SUBJECT[1] + 6), (SEND[0] + 82, SEND[1] + 30), 5.72, 6.14, -90),
    ((SEND[0] + 82, SEND[1] + 30), home(35), 8.72, 9.4, 80),
]
LEAD = [
    (home(7), PARK, 1.98, 2.66, -70),
    (PARK, YES, 6.92, 7.46, -110),
    (YES, PARK, 7.92, 8.42, 90),
    (PARK, home(7), 8.66, 9.34, -60),
]
CLICKS = [("wing", 3.0), ("wing", 4.45), ("lead", 7.66), ("wing", 8.08)]


def along(leg, p):
    (x0, y0), (x1, y1), _, _, bend = leg
    dx, dy = x1 - x0, y1 - y0
    d = math.hypot(dx, dy) or 1
    cx, cy = (x0 + x1) / 2 - dy / d * bend, (y0 + y1) / 2 + dx / d * bend
    q = 1 - p
    return (q * q * x0 + 2 * q * p * cx + p * p * x1, q * q * y0 + 2 * q * p * cy + p * p * y1)


def where(legs, t):
    at = legs[0][0]
    for leg in legs:
        if t >= leg[2]:
            at = along(leg, glide(span(t, leg[2], leg[3])))
    return at


def size(legs, t):
    """Logo size at home, cursor size in the air."""
    first, last = legs[0], legs[-1]
    out = glide(span(t, first[2], first[3])) * (1 - glide(span(t, last[2], last[3])))
    k = mix(MARK / 100, CURSOR, out)
    who = "wing" if legs is WING else "lead"
    for w, at in CLICKS:
        if w == who and at - 0.09 < t < at + 0.16:
            k *= 1 - 0.16 * math.sin(math.pi * span(t, at - 0.09, at + 0.16))
    return k


def trail(cv, t):
    # Not the way home: the icon it lands in stays clean.
    for leg in WING[:-1]:
        a, b = leg[2], leg[3]
        if not a < t < b + 0.7:
            continue
        n = int(math.dist(leg[0], leg[1]) / 15)
        for i in range(1, n):
            p = i / n
            # When the wingman passed this dot.
            lo, hi = 0.0, 1.0
            for _ in range(12):
                m = (lo + hi) / 2
                lo, hi = (m, hi) if glide(m) < p else (lo, m)
            passed = mix(a, b, lo)
            if t < passed + 0.02:
                continue
            fade = 1 - span(t, passed + 0.25, passed + 0.75)
            x, y = along(leg, p)
            off = 14 * CURSOR
            cv.drawCircle(x + off, y + off, 2.6, fill(ICE, 0.9 * fade))


def rings(cv, t):
    for who, at in CLICKS:
        p = span(t, at, at + 0.42)
        if 0 < p < 1:
            x, y = where(WING if who == "wing" else LEAD, at)
            c = VOLT if who == "wing" else INK
            cv.drawCircle(x, y, mix(6, 40, settle(p)), line(c, mix(5, 1, p), 1 - p * p))


# ---------- windows ----------

def window(cv, rect, t, at):
    """Opens a layer the window is drawn into; False while it is not there."""
    p = pop(t, at)
    if p <= 0:
        return False
    x, y, w, h = rect
    cv.saveLayerAlpha(None, int(255 * span(t, at, at + 0.14)))
    k = mix(0.9, 1, p)
    cv.translate(x + w / 2, y + h / 2 + (1 - p) * 26)
    cv.scale(k, k)
    cv.translate(-x - w / 2, -y - h / 2)
    box(cv, x, y, w, h, 20, fill(VOID))
    box(cv, x, y, w, h, 20, line(LINE, 1.5))
    return True


def sheet(cv, x, y, c):
    """A small document."""
    p = skia.Path()
    for i, (dx, dy) in enumerate(((0, 0), (15, 0), (22, 7), (22, 28), (0, 28))):
        (p.lineTo if i else p.moveTo)(x + dx, y + dy)
    p.close()
    cv.drawPath(p, fill(c))
    cv.drawPath(p, line(c, 3))


def files(cv, t):
    gone = span(t, 8.3, 8.52)
    if gone >= 1:
        return
    cv.saveLayerAlpha(None, int(255 * (1 - gone)))
    if window(cv, FILES, t, 2.4):
        x, y, w, _ = FILES
        text(cv, "Downloads", x + 28, y + 48, 24, INK, True)
        names = ("Budget.xlsx", "Invoice 0231.pdf", "March report.pdf", "Team photo.jpg")
        for i, name in enumerate(names):
            ry = y + 82 + i * ROW
            mine = i == 2
            on = span(t, 2.8, 2.92) if mine else 0
            if on:
                box(cv, x + 14, ry, w - 28, ROW - 6, 12, fill(FIELD, on))
            sheet(cv, x + 32, ry + 13, blend(FAINT, ICE, on))
            text(cv, name, x + 74, ry + 35, 21, blend(MUTED, INK, on))
        cv.restore()
    cv.restore()


CHIP = (212, 48)


def chip(cv, x, y):
    box(cv, x, y, *CHIP, 14, fill(FIELD))
    box(cv, x, y, *CHIP, 14, line(FAINT, 1.5))
    sheet(cv, x + 16, y + 10, ICE)
    text(cv, "March report.pdf", x + 50, y + 31, 19, INK)


def mail(cv, t):
    leaving = bezier(span(t, 8.14, 8.62), 0.6, 0, 0.9, 0.6)
    if leaving >= 1:
        return
    x, y, w, h = MAIL
    cv.save()
    if leaving > 0:
        k = mix(1, 0.1, min(1.0, leaving * 1.25))
        mx, my = x + w / 2, y + h / 2
        cv.translate(mix(mx, 1290, leaving ** 1.6), mix(my, -60, leaving ** 1.3))
        cv.scale(k, k)
        cv.translate(-mx, -my)
    if window(cv, MAIL, t, 3.2):
        text(cv, "New message", x + 28, y + 48, 24, INK, True)
        for label, ly, value, start, each in (
            ("To", TO[1], "Ana", 4.52, 0.07),
            ("Subject", SUBJECT[1], "March report", 5.08, 0.03),
        ):
            text(cv, label, x + 28, ly + 7, 20, MUTED)
            n = int(min(len(value), max(0, (t - start) / each + 1)))
            # The name turns into a pill once it is whole.
            pill = span(t, 4.8, 4.92) if value == "Ana" else 0
            if pill:
                box(cv, TO[0] - 12, ly - 17, 62, 35, 17.5, fill(FAINT, pill))
            wide = text(cv, value[:n], x + 124, ly + 7, 20, INK) if n else 0
            if start - 0.1 < t < start + each * len(value) + 0.12:
                box(cv, x + 126 + wide, ly - 12, 2.5, 25, 1, fill(VOLT))
            cv.drawLine(x + 28, ly + 26, x + w - 28, ly + 26, line(LINE, 1.5))
        for i, wide in enumerate((404, 268)):
            p = glide(span(t, 5.42 + i * 0.14, 5.72 + i * 0.14))
            if p > 0:
                box(cv, x + 28, y + 200 + i * 30, max(12, wide * p), 12, 6, fill(FAINT))
        if t >= 3.95:
            chip(cv, *SLOT)
        bx, by, bw, bh = SEND
        press = math.sin(math.pi * span(t, 8.0, 8.2)) * 0.06
        cv.save()
        cv.translate(bx + bw / 2, by + bh / 2)
        cv.scale(1 - press, 1 - press)
        box(cv, -bw / 2, -bh / 2, bw, bh, bh / 2, fill(INK))
        text(cv, "Send", -23, 7, 20, VOID, True)
        cv.restore()
        cv.restore()
    cv.restore()


def carried(cv, t):
    """The report on its way from one window to the other."""
    if not 3.04 <= t < 3.95:
        return
    lift = glide(span(t, 3.06, 3.5))
    wx, wy = where(WING, t)
    land = glide(span(t, 3.74, 3.95))
    x = mix(mix(FILES[0] + 18, wx - 176, lift), SLOT[0], land)
    y = mix(mix(REPORT[1] - 27, wy - 30, lift), SLOT[1], land)
    chip(cv, x, y)


def brackets(cv, t):
    """Round the screen while Wingmode has control; they let go at the hold."""
    p = pop(t, 2.5, 0.34) * (1 - span(t, 6.2, 6.32)) + pop(t, 7.86, 0.34)
    p *= 1 - span(t, 8.62, 8.74)
    if p <= 0:
        return
    m, arm = 24 - 14 * (1 - p), 44 * min(p, 1.05)
    paint = line(VOLT, 6, min(1, p * 1.4))
    paint.setStrokeCap(skia.Paint.kButt_Cap)
    paint.setStrokeJoin(skia.Paint.kMiter_Join)
    for x, y, dx, dy in ((m, m, 1, 1), (W - m, m, -1, 1), (m, H - m, 1, -1), (W - m, H - m, -1, -1)):
        path = skia.Path()
        path.moveTo(x, y + dy * arm)
        path.lineTo(x, y)
        path.lineTo(x + dx * arm, y)
        cv.drawPath(path, paint)


def scene(cv, t):
    cv.clear(ICE)
    p = opened(t)
    land = 1 + 0.035 * math.sin(math.pi * span(t, 9.36, 9.6))
    side = TILE * land
    x, y = mix(CENTRE[0] - side / 2, 0, p), mix(CENTRE[1] - side / 2, 0, p)
    w, h = mix(side, W, p), mix(side, H, p)
    r = mix(side * 58 / 256, 0, p ** 3)
    cv.save()
    cv.clipRRect(skia.RRect.MakeRectXY(skia.Rect.MakeXYWH(x, y, w, h), r, r), True)
    cv.clear(blend(VOID, NIGHT, p))
    if p > 0.6:
        dots = fill(LINE, span(p, 0.6, 1))
        for gx in range(40, W, 40):
            for gy in range(35, H, 40):
                cv.drawCircle(gx, gy, 1.5, dots)
    files(cv, t)
    mail(cv, t)
    held = span(t, 6.2, 6.4) * (1 - span(t, 7.86, 8.0))
    if held:
        cv.drawPaint(fill(NIGHT, 0.74 * held))
    carried(cv, t)
    trail(cv, t)
    brackets(cv, t)
    cv.restore()


def cast(cv, t):
    darts(cv, (where(LEAD, t), size(LEAD, t)), (where(WING, t), size(WING, t)))
    rings(cv, t)


def busy(t):
    """Whether something moves far enough in one frame to need its blur."""
    legs = [(l[2], l[3]) for l in WING + LEAD] + [OPEN, SHUT, (8.14, 8.62)]
    return any(a <= t + FRAME and t <= b for a, b in legs)


def picture(surface, t):
    cv = surface.getCanvas()
    scene(cv, t)
    cast(cv, t)
    return surface.toarray(colorType=skia.kRGBA_8888_ColorType).astype(np.float32)


def main():
    island, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    frames = sorted(island.glob("[0-9]*.png"))
    only = [round(float(a) / FRAME) for a in sys.argv[3:]] or range(len(frames))
    surface = skia.Surface(W, H)
    for i in only:
        t = i * FRAME
        # The shutter is open for half of the frame.
        n = 16 if busy(t) else 1
        img = sum(picture(surface, t + FRAME * 0.5 * s / n) for s in range(n)) / n
        base = skia.Image.fromarray(img.round().astype(np.uint8), skia.kRGBA_8888_ColorType)
        cv = surface.getCanvas()
        cv.drawImage(base, 0, 0)
        ui = skia.Image.open(str(frames[i]))
        cv.drawImage(ui, (W - ui.width()) // 2, 9)
        # Your own pointer passes over the Island, as it does on a screen.
        if 6.9 <= t < 8.6:
            tip, k = where(LEAD, t), size(LEAD, t)
            cv.drawPath(dart_path(tip, k), line(VOID, 5))
            cv.drawPath(dart_path(tip, k), fill(INK))
            rings(cv, t if t > 7.6 else 0)
        surface.makeImageSnapshot().save(str(out / f"{i:04}.png"), skia.kPNG)
    print(len(list(only)), "frames in", out)


main()
