"""The two still pictures of the README, on the same ice ground as the animation.

    cargo run -p wingmode-overlay --example island_still -- hold.png
    wingmode-app --demo settings --monitor 1 --zoom 1.55   (with WINGMODE_SHOW_IN_CAPTURE=1)
    wingmode shot --monitor 1 --out settings.png
    pip install skia-python
    python brand/tools/readme_shots.py hold.png settings.png 402,149,1518,931

The last argument is where the window is in the screenshot: left, top, right, bottom.
A demo shows made-up tasks and a made-up key.
"""
import pathlib
import sys

import skia

ROOT = pathlib.Path(__file__).resolve().parents[2]
W, ICE, VOID = 1280, 0xFFA8D8FF, 0xFF07090D
FINE = skia.SamplingOptions(skia.CubicResampler.Mitchell())


def panel(height):
    """An ice ground with round, see-through corners: it sits well on light and dark pages."""
    surface = skia.Surface(W, height)
    cv = surface.getCanvas()
    cv.clipRRect(skia.RRect.MakeRectXY(skia.Rect.MakeWH(W, height), 28, 28), doAntiAlias=True)
    cv.drawColor(ICE)
    return surface, cv


def save(surface, name):
    out = ROOT / "brand/readme" / name
    surface.makeImageSnapshot().save(str(out), skia.kPNG)
    print(out, out.stat().st_size // 1024, "KB")


def question(path):
    """The Island asking, with its own shadow, in the middle."""
    card = skia.Image.open(path).convert(alphaType=skia.kUnpremul_AlphaType)
    k = 760 / (440 * 3.2)
    w, h = card.width() * k, card.height() * k
    top = 12 * 3.2 * k
    tall = 136.6 * 3.2 * k
    surface, cv = panel(380)
    cv.drawImageRect(card, skia.Rect.MakeXYWH((W - w) / 2, (380 - tall) / 2 - top, w, h), FINE)
    save(surface, "hold.png")


def settings(path, box):
    """The settings window, rising from the lower edge."""
    left, top, right, bottom = box
    shot = skia.Image.open(path)
    # A little inside the window: what is behind its round corners is not ours to show.
    seen = skia.Rect.MakeLTRB(left + 2, top + 2, right - 2, bottom - 2)
    w = 1000
    k = w / seen.width()
    at = skia.Rect.MakeXYWH((W - w) / 2, 64, w, seen.height() * k)
    surface, cv = panel(704)
    shape = skia.RRect.MakeRectXY(at, 20, 20)
    for blur, drop, a in ((34, 26, 0.34), (6, 4, 0.2)):
        cv.drawRRect(shape.makeOffset(0, drop), skia.Paint(
            Color=skia.ColorSetA(VOID, int(255 * a)), AntiAlias=True,
            MaskFilter=skia.MaskFilter.MakeBlur(skia.kNormal_BlurStyle, blur)))
    cv.save()
    cv.clipRRect(shape, doAntiAlias=True)
    cv.drawImageRect(shot, seen, at, FINE)
    cv.restore()
    save(surface, "settings.png")


if __name__ == "__main__":
    question(sys.argv[1])
    settings(sys.argv[2], [int(v) for v in sys.argv[3].split(",")])
