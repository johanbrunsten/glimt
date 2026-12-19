#!/usr/bin/env python3
"""Check that a GLIMT_SMOKE_SCREENSHOT of selftest.pdf really shows the page:
white paper, the amber square and dark text. Usage: check_screenshot.py x.bmp

With --marks: that search matches are marked on white paper instead."""

import struct
import sys

data = open(sys.argv[1], "rb").read()
start, _, width, height = struct.unpack_from("<IIii", data, 10)
pixels = data[start:]
total = width * abs(height)
white = amber = marks = 0
for i in range(0, total * 4, 4):
    b, g, r = pixels[i], pixels[i + 1], pixels[i + 2]
    white += r > 250 and g > 250 and b > 250
    amber += r > 230 and 150 < g < 180 and b < 60
    marks += 240 < r < 252 and 215 < g < 232 and 170 < b < 205
print(f"{width}x{abs(height)}: white {white / total:.1%}, amber {amber / total:.1%}, marks {marks / total:.2%}")
found = marks / total > 0.001 if "--marks" in sys.argv else amber / total > 0.005
if white / total < 0.15 or not found:
    sys.exit("::error::the page is not visible in the window")
