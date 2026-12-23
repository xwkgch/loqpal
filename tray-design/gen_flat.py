#!/usr/bin/env python3
"""Flat liquid-glass tray icons. Clean: squircle body, thin rim, floating glyph.
No 3D bevels, no specular blobs, no sun/sparkle decorations.
Variants: 'frosted' (translucent tint + accent glyph) and 'solid' (flat tile + white glyph)."""
import os, math, subprocess

OUT = os.path.dirname(os.path.abspath(__file__))
N = 4.0

STATES = {
    "stopped":  "#aeb6c4",
    "starting": "#ffd60a",
    "idle":     "#4ade9e",
    "busy":     "#ff9500",
}
GLYPHS = {
    "stopped":  '<path d="M64 41 V63"/><path d="M51 51 a20 20 0 1 0 26 0"/>',
    "starting": '<circle cx="64" cy="64" r="20" stroke-dasharray="94 32" transform="rotate(-90 64 64)"/>',
    "idle":     '<path d="M51 65 l9 10 l18 -22"/>',
    "busy":     '<path d="M50 58 V70"/><path d="M64 51 V77"/><path d="M78 56 V68"/>',
}

def squircle(cx, cy, a, b, n=N, steps=96):
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        c, s = math.cos(t), math.sin(t)
        x = cx + a * math.copysign(abs(c) ** (2 / n), c)
        y = cy + b * math.copysign(abs(s) ** (2 / n), s)
        pts.append(f"{x:.2f} {y:.2f}")
    return "M" + " L".join(pts) + " Z"

BODY = squircle(64, 64, 50, 50)

def svg(state, variant):
    accent = STATES[state]
    if variant == "frosted":
        body = f'<path d="{BODY}" fill="{accent}" fill-opacity="0.18"/>'
        rim = f'<path d="{BODY}" fill="none" stroke="#ffffff" stroke-opacity="0.38" stroke-width="1.5"/>'
        glow = f'<path d="{BODY}" fill="none" stroke="{accent}" stroke-opacity="0.30" stroke-width="3" filter="url(#b3)"/>'
        glyph_color = accent
    else:
        body = f'<path d="{BODY}" fill="{accent}" fill-opacity="0.92"/>'
        rim = f'<path d="{BODY}" fill="none" stroke="#ffffff" stroke-opacity="0.25" stroke-width="1"/>'
        glow = ""
        glyph_color = "#ffffff"
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
<defs><filter id="b3" x="-60%" y="-60%" width="220%" height="220%"><feGaussianBlur stdDeviation="3"/></filter></defs>
{glow}
{body}
{rim}
<g stroke="{glyph_color}" stroke-width="8" stroke-linecap="round" stroke-linejoin="round" fill="none">{GLYPHS[state]}</g>
</svg>'''

for variant in ("frosted", "solid"):
    for state in STATES:
        p = os.path.join(OUT, f"{state}-{variant}.svg")
        open(p, "w").write(svg(state, variant))
        subprocess.run(["rsvg-convert", "-w", "128", "-h", "128", p, "-o", os.path.join(OUT, f"{state}-{variant}.png")], check=True)
        subprocess.run(["rsvg-convert", "-w", "44", "-h", "44", p, "-o", os.path.join(OUT, f"{state}-{variant}-44.png")], check=True)

from PIL import Image, ImageDraw
names = ["stopped", "starting", "idle", "busy"]
W, H = 4 * 160 + 40, 2 * 160 + 60
bg = Image.new("RGBA", (W, H))
d = ImageDraw.Draw(bg)
for y in range(H):
    t = y / H
    d.line([(0, y), (W, y)], fill=(int(20 + 12 * t), int(18 + 10 * t), int(32 + 16 * t), 255))
for row, variant in enumerate(("frosted", "solid")):
    for i, nme in enumerate(names):
        im = Image.open(os.path.join(OUT, f"{nme}-{variant}.png")).convert("RGBA")
        bg.alpha_composite(im, (20 + i * 160, 30 + row * 160))
bg.convert("RGB").save(os.path.join(OUT, "sheet-flat.png"))
print("clean flat designs generated")