#!/usr/bin/env python3
"""Render ASCII 32..126 of DejaVu Sans Mono (Bitstream Vera licence) into a 12x24 8-bit coverage
bitmap font for the kernel's HDMI console: kernel/src/font.bin (95 glyphs x 24 rows x 12 bytes)."""
import sys
from PIL import Image, ImageDraw, ImageFont
W, H = 12, 24
font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSansMono.ttf", 20)
asc, desc = font.getmetrics()
out = bytearray()
for c in range(32, 127):
    img = Image.new("L", (W, H), 0)
    d = ImageDraw.Draw(img)
    d.text((0, (H - asc - desc) // 2), chr(c), font=font, fill=255)
    out += img.tobytes()
open(sys.argv[1], "wb").write(out)
print(len(out), "bytes")
