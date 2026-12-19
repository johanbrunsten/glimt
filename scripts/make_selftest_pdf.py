#!/usr/bin/env python3
"""Generate the tiny PDF embedded in `glimt --selftest`.

Writes crates/glimt-core/assets/selftest.pdf. Stdlib only. The output is
committed so builds never need Python; rerun only if the content changes.
"""

from pathlib import Path

# One A6 page: a filled amber square and a line of Helvetica text (base14,
# WinAnsiEncoding, so \305\304\326 renders as ÅÄÖ). Exercises the vector
# rasterizer and the embedded base14 fonts.
content = (
    b"0.96 0.65 0.14 rg 20 300 60 60 re f\n"
    b"BT /F1 18 Tf 0.1 0.1 0.12 rg 20 260 Td (Glimt selftest \\305\\304\\326) Tj ET\n"
)

objects = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 298 420] "
    b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    b"<< /Length %d >>\nstream\n" % len(content) + content + b"endstream",
]

out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
offsets = []
for i, body in enumerate(objects, start=1):
    offsets.append(len(out))
    out += b"%d 0 obj\n" % i + body + b"\nendobj\n"

xref = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
for off in offsets:
    out += b"%010d 00000 n \n" % off
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (
    len(objects) + 1,
    xref,
)

dest = Path(__file__).resolve().parent.parent / "crates/glimt-core/assets/selftest.pdf"
dest.parent.mkdir(parents=True, exist_ok=True)
dest.write_bytes(bytes(out))
print(f"wrote {dest} ({len(out)} bytes)")
