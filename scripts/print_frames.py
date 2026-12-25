#!/usr/bin/env python3
"""Where do pages end up on the paper? (D-040)

print_frames.py make FILE.pdf    a document of three pages with a frame near
                                 the edge and a red square in the upper left
print_frames.py check SHOT.bmp   looks at a screenshot of it when printed: the
                                 first page must be whole and in the middle"""

import struct
import sys

SIZES = [(595, 842), (1191, 842), (300, 200)]


def make(path):
    count = len(SIZES)
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(count))
    objects = ["<< /Type /Catalog /Pages 2 0 R >>", f"<< /Type /Pages /Kids [{kids}] /Count {count} >>"]
    for i, (w, h) in enumerate(SIZES):
        drawn = f"6 w 13 13 {w - 26} {h - 26} re S 1 0 0 rg 10 {h - 50} 40 40 re f"
        page = f"/MediaBox [0 0 {w} {h}] /Contents {4 + 2 * i} 0 R"
        objects.append(f"<< /Type /Page /Parent 2 0 R {page} >>")
        objects.append(f"<< /Length {len(drawn)} >>\nstream\n{drawn}\nendstream")
    body = "".join(f"{n + 1} 0 obj\n{o}\nendobj\n" for n, o in enumerate(objects))
    with open(path, "w", newline="\n") as file:
        file.write(f"%PDF-1.4\n{body}trailer\n<< /Root 1 0 R >>\n")


def check(path):
    data = open(path, "rb").read()
    start, _, width, height = struct.unpack_from("<IIii", data, 10)
    rows = abs(height)

    def pixel(x, y):
        at = start + ((y if height < 0 else rows - 1 - y) * width + x) * 4
        return data[at + 2], data[at + 1], data[at]

    red = [
        (x, y)
        for y in range(rows)
        for x in range(width)
        if (p := pixel(x, y))[0] > 220 and p[1] < 60 and p[2] < 60
    ]
    # Across the middle there is nothing dark but the sides of the frame.
    dark = [x for x in range(width) if max(pixel(x, rows // 2)) < 90]
    if not red or not dark:
        sys.exit(f"::error::{path}: the frame is not there")
    wide = max(x for x, _ in red) - min(x for x, _ in red) + 1
    high = max(y for _, y in red) - min(y for _, y in red) + 1
    left, right = min(dark), width - 1 - max(dark)
    print(f"{path}: red square {wide}x{high}, {left} and {right} beside the frame of {width}")
    if abs(wide - high) > 0.05 * wide:
        sys.exit("::error::the page is cut off at the top or the left")
    # An A4 page on Letter has more white beside it than on A4.
    if abs(left - right) > 0.01 * width or left > 0.15 * width:
        sys.exit("::error::the page is not in the middle of the paper")


if __name__ == "__main__":
    if sys.argv[1] == "make":
        make(sys.argv[2])
    else:
        check(sys.argv[2])
