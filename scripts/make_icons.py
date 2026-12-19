#!/usr/bin/env python3
"""Render the Glimt icon (a page with an amber glint) to PNG/ICO/ICNS.

Stdlib only. Geometry mirrors assets/icon/glimt.svg. Outputs are committed;
rerun after changing the design:

    python3 scripts/make_icons.py          # PNGs + glimt.ico
    (macOS) also builds glimt.icns via iconutil
"""

import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "icon"

TILE = (0x2B, 0x2D, 0x31)
PAGE = (0xF3, 0xF1, 0xEC)
FOLD = (0xD4, 0xCF, 0xC4)
LINE = (0xB4, 0xAF, 0xA5)
AMBER = (0xE8, 0xA3, 0x3D)


def rrect(x, y, x0, y0, x1, y1, r):
    """Inside test for a rounded rectangle."""
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def spark(x, y, cx, cy, r):
    """Four-pointed astroid star |dx|^.5 + |dy|^.5 <= r^.5."""
    dx, dy = abs(x - cx), abs(y - cy)
    if dx > r or dy > r:
        return False
    return dx**0.5 + dy**0.5 <= r**0.5


PX0, PY0, PX1, PY1 = 0.31, 0.22, 0.69, 0.80  # page
FOLD_S = 0.10  # folded corner size (top right)


def colour_at(x, y):
    """Colour (RGB) or None (transparent) at unit coordinates, y down."""
    c = None
    if rrect(x, y, 0.10, 0.10, 0.90, 0.90, 0.18):
        c = TILE
    if rrect(x, y, PX0, PY0, PX1, PY1, 0.025):
        # Cut the folded corner: above the diagonal from (PX1-FOLD_S, PY0)
        # to (PX1, PY0+FOLD_S) is outside the page.
        u, v = x - (PX1 - FOLD_S), y - PY0
        if u > 0 and v < FOLD_S and u > v:
            pass
        elif u > 0 and v < FOLD_S:
            c = FOLD
        else:
            c = PAGE
            for i, ly in enumerate((0.47, 0.54, 0.61, 0.68)):
                lx1 = 0.56 if i == 3 else 0.63
                if 0.37 <= x <= lx1 and ly <= y <= ly + 0.022:
                    c = LINE
    if spark(x, y, 0.68, 0.30, 0.16):
        c = AMBER
    if spark(x, y, 0.53, 0.38, 0.055):
        c = AMBER
    return c


def render(size, ss=4):
    rows = []
    n = ss * ss
    for py in range(size):
        row = bytearray([0])  # PNG filter type 0
        for px in range(size):
            r = g = b = a = 0
            for sy in range(ss):
                for sx in range(ss):
                    col = colour_at((px + (sx + 0.5) / ss) / size, (py + (sy + 0.5) / ss) / size)
                    if col:
                        r += col[0]
                        g += col[1]
                        b += col[2]
                        a += 1
            if a:
                row += bytes((r // a, g // a, b // a, 255 * a // n))
            else:
                row += b"\0\0\0\0"
        rows.append(bytes(row))
    return png(size, size, b"".join(rows))


def png(w, h, raw):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico(images):
    """ICO with embedded PNGs (supported since Windows Vista)."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for size, data in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return header + entries + blobs


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    sizes = [16, 32, 48, 64, 128, 256, 512, 1024]
    pngs = {}
    for s in sizes:
        pngs[s] = render(s, ss=4 if s <= 256 else 2)
        print(f"rendered {s}px", file=sys.stderr)
    (OUT / "glimt-256.png").write_bytes(pngs[256])
    (OUT / "glimt.ico").write_bytes(ico([(s, pngs[s]) for s in (16, 32, 48, 64, 128, 256)]))

    if shutil.which("iconutil"):
        iconset = OUT / "glimt.iconset"
        iconset.mkdir(exist_ok=True)
        for base in (16, 32, 128, 256, 512):
            (iconset / f"icon_{base}x{base}.png").write_bytes(pngs[base])
            (iconset / f"icon_{base}x{base}@2x.png").write_bytes(pngs[base * 2])
        subprocess.run(
            ["iconutil", "-c", "icns", str(iconset), "-o", str(OUT / "glimt.icns")], check=True
        )
        shutil.rmtree(iconset)
    else:
        print("iconutil not found (not macOS); glimt.icns not rebuilt", file=sys.stderr)
    print("done", file=sys.stderr)


if __name__ == "__main__":
    main()
