#!/usr/bin/env python3
"""Generate liquid-glass tray icon designs (SVG -> PNG) for the four states."""
import os, subprocess

OUT = os.path.dirname(os.path.abspath(__file__))

# state: (accent, tile-tint rgba)
STATES = {
    "stopped":  ("#9aa3b5", (154, 163, 181)),
    "starting": ("#f6a83c", (246, 168, 60)),
    "idle":     ("#3ecf8e", (62, 207, 142)),
    "busy":     ("#6d8dff", (109, 141, 255)),
}

GLYPHS = {
    # power / off
    "stopped": '<path d="M64 40 V64" /><path d="M50 50 a21 21 0 1 0 28 0" />',
    # 3/4 spinner ring
    "starting": '<circle cx="64" cy="64" r="21" stroke-dasharray="99 33" transform="rotate(-90 64 64)" />',
    # check = ready/idle
    "idle":     '<path d="M50 65 l10 11 l19 -24" />',
    # activity pulse = busy
    "busy":     '<path d="M42 64 h11 l6 -15 l9 30 l6 -15 h12" />',
}

def svg(state):
    accent, (r, g, b) = STATES[state]
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
  <defs>
    <linearGradient id="glass" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffffff" stop-opacity="0.34"/>
      <stop offset="0.5" stop-color="#ffffff" stop-opacity="0.12"/>
      <stop offset="1" stop-color="#ffffff" stop-opacity="0.05"/>
    </linearGradient>
    <linearGradient id="tint" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="rgb({r},{g},{b})" stop-opacity="0.30"/>
      <stop offset="1" stop-color="rgb({r},{g},{b})" stop-opacity="0.14"/>
    </linearGradient>
    <linearGradient id="spec" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffffff" stop-opacity="0.65"/>
      <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
    </linearGradient>
    <filter id="soft" x="-40%" y="-40%" width="180%" height="180%">
      <feGaussianBlur stdDeviation="3"/>
    </filter>
    <filter id="glow" x="-60%" y="-60%" width="220%" height="220%">
      <feGaussianBlur stdDeviation="2.2"/>
    </filter>
  </defs>

  <!-- soft drop shadow -->
  <rect x="14" y="18" width="100" height="100" rx="30" fill="#000000" opacity="0.30" filter="url(#soft)"/>

  <!-- tinted glass body -->
  <rect x="12" y="12" width="104" height="104" rx="30" fill="url(#tint)"/>
  <rect x="12" y="12" width="104" height="104" rx="30" fill="url(#glass)"/>

  <!-- top specular highlight -->
  <ellipse cx="64" cy="30" rx="40" ry="13" fill="url(#spec)" filter="url(#soft)"/>

  <!-- inner rim light -->
  <rect x="12.75" y="12.75" width="102.5" height="102.5" rx="29.5" fill="none"
        stroke="#ffffff" stroke-opacity="0.45" stroke-width="1.5"/>

  <!-- glyph glow + stroke -->
  <g filter="url(#glow)" stroke="{accent}" stroke-width="9" stroke-linecap="round"
     stroke-linejoin="round" fill="none" opacity="0.85">{GLYPHS[state]}</g>
  <g stroke="{accent}" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"
     fill="none">{GLYPHS[state]}</g>
</svg>'''

for state in STATES:
    p = os.path.join(OUT, f"{state}.svg")
    open(p, "w").write(svg(state))
    subprocess.run(["rsvg-convert", "-w", "128", "-h", "128", p,
                    "-o", os.path.join(OUT, f"{state}.png")], check=True)
    # tray-size variant
    subprocess.run(["rsvg-convert", "-w", "44", "-h", "44", p,
                    "-o", os.path.join(OUT, f"{state}-44.png")], check=True)

# contact sheet on a dark glassy backdrop
from PIL import Image, ImageDraw
names = ["stopped", "starting", "idle", "busy"]
W, H = 4 * 160 + 40, 220
bg = Image.new("RGBA", (W, H), (0, 0, 0, 0))
d = ImageDraw.Draw(bg)
for y in range(H):  # vertical dark gradient backdrop
    t = y / H
    d.line([(0, y), (W, y)], fill=(int(24 + 10 * t), int(22 + 9 * t), int(38 + 14 * t), 255))
for i, n in enumerate(names):
    im = Image.open(os.path.join(OUT, f"{n}.png")).convert("RGBA")
    bg.alpha_composite(im, (20 + i * 160, 46))
bg.convert("RGB").save(os.path.join(OUT, "sheet.png"))
print("generated:", ", ".join(STATES))