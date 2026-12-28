#!/usr/bin/env python3
"""Render the Glimt icon (a blue sheet with its corner folded up over amber)
to PNG, ICO and ICNS.

The icon is designed in Icon Composer: assets/icon/Glimt.icon, which macOS 26
shows as it is (scripts/compile-icon.sh compiles it). Everything else gets
glimt-1024.png, exported from there. At 24 px and below that one turns to
mush, so `small` draws a plain one on whole pixels. Outputs are committed;
rerun after a new export:

    python3 scripts/make_icons.py [path to Chrome or Chromium]

Needs Python and a Chrome to rasterise with, on any system.
"""

import shutil
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "icon"

SHEET, UNDERSIDE, LIGHT = "#46B0E0", "#E4ECEC", "#F0AE4A"

WINDOWS = (16, 20, 24, 32, 40, 48, 64, 128, 256)
MACOS = (16, 32, 64, 128, 256, 512)  # 1024 alone would add 0.7 MB to the app
MARGIN = 100 / 1024  # around the icon on macOS, as Apple's grid has it
SMALL = 24  # the largest size that gets the plain drawing

CHROMES = (
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "chrome",
)


def small(n, macos):
    """The plain drawing. Every edge but the fold lies between two pixels."""
    margin = round(n * MARGIN) if macos else 0
    w = n - 2 * margin
    f = round(w * 0.45)
    r = w * 0.225
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}" width="{n}" height="{n}">
<clipPath id="tile"><rect width="{w}" height="{w}" rx="{r}"/></clipPath>
<g transform="translate({margin} {margin})" clip-path="url(#tile)">
<path d="M0 0H{w}V{f}H{f}V{w}H0Z" fill="{SHEET}"/>
<path d="M{f} {f}H{w}V{w}H{f}Z" fill="{LIGHT}"/>
<path d="M{f} {f}H{w}L{f} {w}Z" fill="{UNDERSIDE}"/>
</g></svg>"""


def rasterise(chrome, name, sizes):
    """RGBA pixels for each size, taken from one screenshot of them all."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        shutil.copy(OUT / "glimt-1024.png", tmp / "large.png")
        images, top, places = "", 0, {}
        for n in sizes:
            source, margin = "large.png", n * MARGIN if name == "macos" else 0
            if n <= SMALL:
                source, margin = f"{n}.svg", 0
                (tmp / source).write_text(small(n, name == "macos"))
            images += (
                f'<img src="{source}" style="position:absolute;left:{margin}px;top:{top + margin}px;'
                f'width:{n - 2 * margin}px;height:{n - 2 * margin}px">'
            )
            places[n] = top
            top += n
        (tmp / "page.html").write_text(f'<body style="margin:0">{images}')
        # Some of the height goes to the frame of the window in newer Chromes.
        subprocess.run(
            [
                chrome,
                "--headless",
                "--no-sandbox",
                "--hide-scrollbars",
                "--force-device-scale-factor=1",
                "--force-color-profile=srgb",
                "--default-background-color=00000000",
                f"--user-data-dir={tmp / 'profile'}",
                f"--window-size={max(max(sizes), 600)},{top + 200}",
                f"--screenshot={tmp / 'page.png'}",
                (tmp / "page.html").as_uri(),
            ],
            check=True,
            stderr=subprocess.DEVNULL,
        )
        rows = read_png((tmp / "page.png").read_bytes())
    out = {}
    for n, y in places.items():
        out[n] = [bytes(row[: n * 4]) for row in rows[y : y + n]]
        # The middle is always covered; if not, the picture never loaded.
        if out[n][n // 2][n // 2 * 4 + 3] != 255:
            sys.exit(f"{name} {n}px came out empty")
    return out


def read_png(data):
    """The rows of an 8-bit RGBA PNG."""
    at, packed, width = 8, b"", 0
    while at < len(data):
        length, tag = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + length]
        if tag == b"IHDR":
            width, _, depth, kind = struct.unpack(">IIBB", body[:10])
            if (depth, kind) != (8, 6):
                sys.exit("the screenshot has no transparency")
        elif tag == b"IDAT":
            packed += body
        at += length + 12
    raw, stride = zlib.decompress(packed), width * 4
    rows, above = [], bytearray(stride)
    for start in range(0, len(raw), stride + 1):
        kind, row = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride if kind else 0):
            a = row[i - 4] if i >= 4 else 0
            b = above[i]
            if kind == 1:
                guess = a
            elif kind == 2:
                guess = b
            elif kind == 3:
                guess = (a + b) // 2
            else:
                c = above[i - 4] if i >= 4 else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                guess = a if pa <= pb and pa <= pc else b if pb <= pc else c
            row[i] = (row[i] + guess) & 255
        rows.append(row)
        above = row
    return rows


def png(rows):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    # Each row as its difference to the one above: far smaller for gradients.
    raw, above = b"", bytes(len(rows[0]))
    for row in rows:
        raw += b"\2" + bytes((x - y) & 255 for x, y in zip(row, above))
        above = row
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", len(rows[0]) // 4, len(rows), 8, 6, 0, 0, 0))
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


def argb(rows):
    """What iconutil writes for 16 and 32 px: four planes, each run-length packed."""
    pixels = b"".join(rows)
    out = b"ARGB"
    for channel in (3, 0, 1, 2):
        plane, at, loose = pixels[channel::4], 0, b""
        while at < len(plane):
            run = 1
            while run < 130 and plane[at : at + 1] == plane[at + run : at + run + 1]:
                run += 1
            if run < 3:
                loose += plane[at : at + 1]
                at += 1
            if loose and (run >= 3 or len(loose) == 128 or at == len(plane)):
                out += bytes([len(loose) - 1]) + loose
                loose = b""
            if run >= 3:
                out += bytes([run + 125]) + plane[at : at + 1]
                at += run
    return out


def icns(images, pngs):
    parts = [(b"ic04", argb(images[16])), (b"ic05", argb(images[32]))]
    # 16@2x, 32@2x, 128, 128@2x, 256, 256@2x, 512
    slots = (("ic11", 32), ("ic12", 64), ("ic07", 128), ("ic13", 256))
    slots += (("ic08", 256), ("ic14", 512), ("ic09", 512))
    parts += [(tag.encode(), pngs[n]) for tag, n in slots]
    body = b"".join(tag + struct.pack(">I", len(data) + 8) + data for tag, data in parts)
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def main():
    chrome = next((c for c in (*sys.argv[1:2], *CHROMES) if shutil.which(c)), None)
    if not chrome:
        sys.exit("no Chrome found; give the path to one")
    windows = {n: png(rows) for n, rows in rasterise(chrome, "windows", WINDOWS).items()}
    (OUT / "glimt-256.png").write_bytes(windows[256])
    (OUT / "glimt.ico").write_bytes(ico(sorted(windows.items())))
    images = rasterise(chrome, "macos", MACOS)
    (OUT / "glimt.icns").write_bytes(icns(images, {n: png(rows) for n, rows in images.items()}))


if __name__ == "__main__":
    main()
