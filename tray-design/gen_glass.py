#!/usr/bin/env python3
"""Modern Liquid-Glass tray icons: clear squircle body, Fresnel rim, specular dot,
subtle chromatic fringe, frosted body, floating glyph. SVG -> PNG."""
import os, math, subprocess

OUT = os.path.dirname(os.path.abspath(__file__))
N = 4.0  # superellipse exponent (squircle)

# state: (glyph color, faint tint rgb)
STATES = {
    "stopped":  ("#aeb6c4", (174, 182, 196)),
    "starting": ("#ffb340", (255, 179, 64)),
    "idle":     ("#4ade9e", (74, 222, 158)),
    "busy":     ("#7aa2ff", (122, 162, 255)),
}

GLYPHS = {
    "stopped":  '<path d="M64 41 V63"/><path d="M51 51 a20 20 0 1 0 26 0"/>',
    "starting": '<circle cx="64" cy="64" r="20" stroke-dasharray="94 32" transform="rotate(-90 64 64)"/>',
    "idle":     '<path d="M51 65 l9 10 l18 -22"/>',
    "busy":     '<path d="M43 64 h10 l6 -14 l9 28 l6 -14 h11"/>',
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

def svg(state):
    accent, (r, g, b) = STATES[state]
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
<defs>
  <clipPath id="clip"><path d="{BODY}"/></clipPath>
  <linearGradient id="rim" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.95"/>
    <stop offset="0.35" stop-color="#ffffff" stop-opacity="0.35"/>
    <stop offset="0.7" stop-color="#ffffff" stop-opacity="0.10"/>
    <stop offset="1" stop-color="#ffffff" stop-opacity="0.30"/>
  </linearGradient>
  <linearGradient id="body" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.36"/>
    <stop offset="0.5" stop-color="#ffffff" stop-opacity="0.14"/>
    <stop offset="1" stop-color="#ffffff" stop-opacity="0.20"/>
  </linearGradient>
  <radialGradient id="frost" cx="0.5" cy="0.42" r="0.75">
    <stop offset="0" stop-color="rgb({r},{g},{b})" stop-opacity="0.10"/>
    <stop offset="1" stop-color="rgb({r},{g},{b})" stop-opacity="0.03"/>
  </radialGradient>
  <filter id="b2" x="-60%" y="-60%" width="220%" height="220%"><feGaussianBlur stdDeviation="2"/></filter>
  <filter id="b3" x="-60%" y="-60%" width="220%" height="220%"><feGaussianBlur stdDeviation="3"/></filter>
  <filter id="sh" x="-60%" y="-60%" width="220%" height="220%"><feGaussianBlur stdDeviation="4"/></filter>
</defs>

<!-- soft depth shadow -->
<path d="{BODY}" transform="translate(0 3)" fill="#000" opacity="0.28" filter="url(#sh)"/>

<g clip-path="url(#clip)">
  <!-- frosted, mostly-clear tinted body -->
  <path d="{BODY}" fill="url(#frost)"/>
  <path d="{BODY}" fill="url(#body)"/>

  <!-- refracted edge lensing: darker inward bend near rim -->
  <path d="{BODY}" fill="none" stroke="#0a0c14" stroke-opacity="0.10" stroke-width="5" filter="url(#b3)"/>

  <!-- bottom bounce light -->
  <ellipse cx="64" cy="112" rx="34" ry="10" fill="#ffffff" opacity="0.22" filter="url(#b3)"/>

  <!-- specular dot (virtual light, top-left) -->
  <ellipse cx="45" cy="34" rx="21" ry="7" fill="#ffffff" opacity="0.55" filter="url(#b3)" transform="rotate(-20 45 34)"/>
  <ellipse cx="40" cy="30" rx="5" ry="3.5" fill="#ffffff" opacity="0.85" filter="url(#b2)"/>

  <!-- subtle chromatic fringe -->
  <path d="{BODY}" fill="none" stroke="#ff5ad5" stroke-opacity="0.10" stroke-width="1.6" transform="translate(-0.6 0)"/>
  <path d="{BODY}" fill="none" stroke="#41c8ff" stroke-opacity="0.10" stroke-width="1.6" transform="translate(0.6 0)"/>
</g>

<!-- Fresnel rim light -->
<path d="{BODY}" fill="none" stroke="url(#rim)" stroke-width="2"/>

<!-- floating glyph: glow + crisp stroke -->
<g filter="url(#b2)" stroke="{accent}" stroke-width="8" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.7">{GLYPHS[state]}</g>
<g stroke="{accent}" stroke-width="7" stroke-linecap="round" stroke-linejoin="round" fill="none">{GLYPHS[state]}</g>
</svg>'''

for state in STATES:
    p = os.path.join(OUT, f"{state}.svg")
    open(p, "w").write(svg(state))
    subprocess.run(["rsvg-convert", "-w", "128", "-h", "128", p, "-o", os.path.join(OUT, f"{state}.png")], check=True)
    subprocess.run(["rsvg-convert", "-w", "44", "-h", "44", p, "-o", os.path.join(OUT, f"{state}-44.png")], check=True)

from PIL import Image, ImageDraw
names = ["stopped", "starting", "idle", "busy"]
W, H = 4 * 160 + 40, 220
bg = Image.new("RGBA", (W, H))
d = ImageDraw.Draw(bg)
for y in range(H):
    t = y / H
    d.line([(0, y), (W, y)], fill=(int(20 + 12 * t), int(18 + 10 * t), int(32 + 16 * t), 255))
for i, nme in enumerate(names):
    im = Image.open(os.path.join(OUT, f"{nme}.png")).convert("RGBA")
    bg.alpha_composite(im, (20 + i * 160, 46))
bg.convert("RGB").save(os.path.join(OUT, "sheet.png"))
print("glass designs generated")