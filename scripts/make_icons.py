"""Renders Flowba's app icon to the raster formats installers need.

The source of truth is assets/flowba-icon.svg (128x128 viewBox). Its shapes
are simple, so they are redrawn here with Pillow (no SVG renderer needed);
keep the two in sync when the icon changes.

Outputs (committed, so builds need no Python):
    assets/icons/flowba.ico        Windows: exe resource and installer
    assets/icons/flowba.icns       macOS: Flowba.app
    assets/icons/flowba-1024.png   release page, README
    assets/icons/flowba-256.png

Usage: python scripts/make_icons.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "icons"
SUPERSAMPLE = 4
BASE = 1024

SURFACE = (0x1A, 0x1C, 0x1F)
OUTLINE = (0x3D, 0x4A, 0x3D)
THREAD = (0xBC, 0xCB, 0xB9)
GREEN = (0x4B, 0xE2, 0x77)
AMBER = (0xFF, 0xBA, 0x61)
PURPLE = (0xDD, 0xB7, 0xFF)

OUTER_HEX = [(64, 22), (100, 43), (100, 85), (64, 106), (28, 85), (28, 43)]
INNER_HEX = [(64, 41), (84, 52.5), (84, 75.5), (64, 87), (44, 75.5), (44, 52.5)]
CENTER = (64, 64)


def render(size: int) -> Image.Image:
    s = size / 128

    def p(x, y):
        return (x * s, y * s)

    def layer():
        return Image.new("RGBA", (size, size), (0, 0, 0, 0))

    def circle(draw, cx, cy, r, **kw):
        draw.ellipse([(cx - r) * s, (cy - r) * s, (cx + r) * s, (cy + r) * s], **kw)

    img = layer()
    d = ImageDraw.Draw(img)
    d.rounded_rectangle(
        [p(2, 2), p(126, 126)],
        radius=28 * s,
        fill=SURFACE + (255,),
        outline=OUTLINE + (255,),
        width=round(2 * s),
    )

    # Soft green glow: radial gradient, 22% opacity at the centre, fading out
    # at 38% of the 84-unit circle's box.
    glow = layer()
    g = ImageDraw.Draw(glow)
    radius = 0.38 * 84
    steps = 120
    for i in range(steps, 0, -1):
        r = radius * i / steps
        alpha = round(255 * 0.22 * (1 - i / steps))
        circle(g, *CENTER, r, fill=GREEN + (alpha,))
    img.alpha_composite(glow)

    def stroke(points, opacity, width, closed):
        lay = layer()
        ld = ImageDraw.Draw(lay)
        pts = [p(*pt) for pt in points]
        if closed:
            pts.append(pts[0])
        ld.line(pts, fill=THREAD + (round(255 * opacity),), width=round(width * s), joint="curve")
        # round caps/joins at the vertices
        for x, y in pts:
            r = width * s / 2
            ld.ellipse([x - r, y - r, x + r, y + r], fill=THREAD + (round(255 * opacity),))
        img.alpha_composite(lay)

    stroke(OUTER_HEX, 0.4, 3.5, closed=True)
    stroke(INNER_HEX, 0.4, 3, closed=True)
    spokes = layer()
    sd = ImageDraw.Draw(spokes)
    for vx, vy in OUTER_HEX:
        sd.line([p(*CENTER), p(vx, vy)], fill=THREAD + (round(255 * 0.3),), width=round(3 * s))
    img.alpha_composite(spokes)

    d = ImageDraw.Draw(img)
    circle(d, 64, 22, 6.5, fill=GREEN + (255,))
    circle(d, 100, 43, 6.5, fill=AMBER + (255,))
    circle(d, 28, 85, 6.5, fill=GREEN + (255,))
    circle(d, 84, 75.5, 5, fill=PURPLE + (255,))
    # hub: r=10 with a 4-unit stroke centred on the edge
    circle(d, 64, 64, 12, fill=GREEN + (255,))
    circle(d, 64, 64, 8, fill=SURFACE + (255,))
    circle(d, 64, 64, 3.5, fill=GREEN + (255,))
    return img


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    big = render(BASE * SUPERSAMPLE).resize((BASE, BASE), Image.LANCZOS)
    big.save(OUT / "flowba-1024.png")
    big.resize((256, 256), Image.LANCZOS).save(OUT / "flowba-256.png")
    big.save(
        OUT / "flowba.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    big.save(OUT / "flowba.icns")
    for f in sorted(OUT.iterdir()):
        print(f"{f.relative_to(ROOT)}  {f.stat().st_size} bytes")


if __name__ == "__main__":
    main()
