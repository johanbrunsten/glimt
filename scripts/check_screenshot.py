#!/usr/bin/env python3
"""Check that a GLIMT_SMOKE_SCREENSHOT of selftest.pdf really shows the page:
white paper, the amber square and dark text. Usage: check_screenshot.py x.bmp

With --marks: that search matches are marked on white paper instead.
With --inverted: that the paper is dark and the text on it light."""

import struct
import sys

data = open(sys.argv[1], "rb").read()
start, _, width, height = struct.unpack_from("<IIii", data, 10)
pixels = data[start:]
total = width * abs(height)
white = amber = marks = paper = ink = 0
for i in range(0, total * 4, 4):
    b, g, r = pixels[i], pixels[i + 1], pixels[i + 2]
    white += r > 250 and g > 250 and b > 250
    amber += r > 230 and 150 < g < 180 and b < 60
    # Not the interface's own light amber, FBE6C2.
    marks += 240 < r < 250 and 215 < g < 232 and 170 < b < 205
    paper += abs(r - 0x1B) < 3 and abs(g - 0x1C) < 3 and abs(b - 0x1F) < 3
    ink += r > 200 and g > 200 and b > 200
if "--inverted" in sys.argv:
    print(f"{width}x{abs(height)}: dark paper {paper / total:.1%}, light {ink / total:.2%}")
    if paper / total < 0.15 or not 0.0005 < ink / total < 0.15:
        sys.exit("::error::the page is not shown inverted")
    sys.exit()
print(f"{width}x{abs(height)}: white {white / total:.1%}, amber {amber / total:.1%}, marks {marks / total:.2%}")
found = marks / total > 0.001 if "--marks" in sys.argv else amber / total > 0.005
if white / total < 0.15 or not found:
    sys.exit("::error::the page is not visible in the window")
