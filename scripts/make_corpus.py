#!/usr/bin/env python3
"""Generate the synthetic PDF corpus in bench/corpus/ (gitignored).

    scripts/make_corpus.py             everything
    scripts/make_corpus.py --fixtures  only the small files committed for
                                       `cargo test`

Stdlib only and deterministic.
"""

import hashlib
import math
import random
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "bench/corpus"
FIXTURES = ROOT / "crates/glimt-core/tests/data"
A4 = (595, 842)

WORDS = (
    "avloppsvatten ledning brunn pumpstation flöde kapacitet dimensionering "
    "lutning betong material mätning område åtgärd översyn ändamål rapport "
    "underlag beräkning resultat tabell figur avsnitt enligt gällande krav för "
    "och med utan samt den det som vid till från på av är har ska kan inte"
).split()


def rc4(key, data):
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) & 255
        s[i], s[j] = s[j], s[i]
    out, i, j = bytearray(), 0, 0
    for b in data:
        i = (i + 1) & 255
        j = (j + s[i]) & 255
        s[i], s[j] = s[j], s[i]
        out.append(b ^ s[(s[i] + s[j]) & 255])
    return bytes(out)


class Encryption:
    """Standard security handler, revision 3 (128-bit RC4)."""

    PAD = bytes.fromhex(
        "28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a"
    )
    PERMISSIONS = -4

    def __init__(self, password):
        padded = (password + self.PAD)[:32]
        self.id = hashlib.md5(b"glimt corpus").digest()

        key = hashlib.md5(padded).digest()
        for _ in range(50):
            key = hashlib.md5(key).digest()
        self.o = self._rounds(key, padded)

        seed = padded + self.o + (self.PERMISSIONS & 0xFFFFFFFF).to_bytes(4, "little")
        key = hashlib.md5(seed + self.id).digest()
        for _ in range(50):
            key = hashlib.md5(key).digest()
        self.key = key
        self.u = self._rounds(key, hashlib.md5(self.PAD + self.id).digest()) + bytes(16)

    @staticmethod
    def _rounds(key, data):
        for i in range(20):
            data = rc4(bytes(b ^ i for b in key), data)
        return data

    def stream(self, number, data):
        salt = number.to_bytes(3, "little") + b"\0\0"
        return rc4(hashlib.md5(self.key + salt).digest(), data)

    def dictionary(self):
        return b"<< /Filter /Standard /V 2 /R 3 /Length 128 /P %d /O <%s> /U <%s> >>" % (
            self.PERMISSIONS,
            self.o.hex().encode(),
            self.u.hex().encode(),
        )


class Pdf:
    """Streams a classic-xref PDF to disk."""

    def __init__(self, path, encryption=None):
        path.parent.mkdir(parents=True, exist_ok=True)
        self.path, self.encryption = path, encryption
        self.file = path.open("wb")
        self.offsets, self.pages = {}, []
        self.next = 4  # 1 catalog, 2 page tree, 3 font
        self.file.write(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n")
        self.object(
            3,
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica "
            b"/Encoding /WinAnsiEncoding >>",
        )

    def allocate(self):
        self.next += 1
        return self.next - 1

    def object(self, number, body):
        self.offsets[number] = self.file.tell()
        self.file.write(b"%d 0 obj\n%s\nendobj\n" % (number, body))

    def stream(self, data, extra=b""):
        number = self.allocate()
        if self.encryption:
            data = self.encryption.stream(number, data)
        head = b"<< /Length %d %s>>\nstream\n" % (len(data), extra)
        self.object(number, head + data + b"\nendstream")
        return number

    def page(self, content, image=None, size=A4, extra=b""):
        self.page_with(self.stream(content), image, size, extra)

    def page_with(self, contents, image=None, size=A4, extra=b""):
        xobject = b"/XObject << /Im %d 0 R >> " % image if image else b""
        number = self.allocate()
        self.object(
            number,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %d %d] /Resources "
            b"<< /Font << /F 3 0 R >> %s>> /Contents %d 0 R %s>>"
            % (*size, xobject, contents, extra),
        )
        self.pages.append(number)

    def close(self):
        trailer = b"/Root 1 0 R"
        if self.encryption:
            number = self.allocate()
            self.object(number, self.encryption.dictionary())
            file_id = self.encryption.id.hex().encode()
            trailer += b" /Encrypt %d 0 R /ID [<%s> <%s>]" % (number, file_id, file_id)
        kids = b" ".join(b"%d 0 R" % n for n in self.pages)
        self.object(1, b"<< /Type /Catalog /Pages 2 0 R >>")
        self.object(
            2, b"<< /Type /Pages /Kids [%s] /Count %d >>" % (kids, len(self.pages))
        )
        xref = self.file.tell()
        self.file.write(b"xref\n0 %d\n0000000000 65535 f \n" % self.next)
        for n in range(1, self.next):
            self.file.write(b"%010d 00000 n \n" % self.offsets[n])
        self.file.write(
            b"trailer\n<< /Size %d %s >>\nstartxref\n%d\n%%%%EOF\n"
            % (self.next, trailer, xref)
        )
        self.file.close()
        size = self.path.stat().st_size
        print(f"{self.path.relative_to(ROOT)}: {len(self.pages)} pages, {size} bytes")


def text_page(rng, number, lines=50):
    out = [b"BT /F 10 Tf 13 TL 60 780 Td"]
    for i in range(lines):
        line = f"Sida {number}" if i == 0 else " ".join(rng.choices(WORDS, k=11))
        out.append(b"(%s) Tj T*" % line.encode("cp1252"))
    out.append(b"ET\n")
    return b"\n".join(out)


def text_document(path, pages, encryption=None):
    rng = random.Random(1)
    pdf = Pdf(path, encryption)
    for n in range(1, pages + 1):
        pdf.page(text_page(rng, n))
    pdf.close()


def search_document(path):
    """Ligatures, letters in two parts, line-end hyphens, å/ä/ö, rotation."""
    pdf = Pdf(path)
    to_unicode = pdf.stream(
        b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n"
        b"/CMapName /Glimt def /CMapType 2 def\n"
        b"1 begincodespacerange <00> <ff> endcodespacerange\n"
        b"2 beginbfchar <01> <fb01> <02> <0061030a> endbfchar\n"
        b"endcmap end end"
    )
    special = pdf.allocate()
    pdf.object(
        special,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding "
        b"<< /Type /Encoding /Differences [1 /fi /aring] >> /ToUnicode %d 0 R >>"
        % to_unicode,
    )
    lines = (
        "Avloppsvatten leds till pumpstationen.",
        "Åtgärder för översyn av avlopps-",
        "vatten skickas med e-",
        "post till får och far.",
    )
    content = b"BT /F 12 Tf 16 TL 60 700 Td\n" + b"".join(
        b"(%s) Tj T*\n" % line.encode("cp1252") for line in lines
    )
    # "finansiering" with a ligature, "vår" with a separate ring.
    content += b"(En ) Tj /S 12 Tf (\\001) Tj /F 12 Tf (nansiering f\xf6r v) Tj "
    content += b"/S 12 Tf (\\002) Tj /F 12 Tf (r del.) Tj ET\n"
    contents = pdf.stream(content)
    for extra in (b"", b"/Rotate 90 ", b"/CropBox [40 600 400 760] "):
        number = pdf.allocate()
        pdf.object(
            number,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources "
            b"<< /Font << /F 3 0 R /S %d 0 R >> >> /Contents %d 0 R %s>>"
            % (special, contents, extra),
        )
        pdf.pages.append(number)
    pdf.close()


def large_document(path, pages=200, side=418):
    """About 100 MB: text plus one uncompressed image per page."""
    rng = random.Random(2)
    pdf = Pdf(path)
    for n in range(1, pages + 1):
        image = pdf.stream(
            rng.randbytes(side * side * 3),
            b"/Type /XObject /Subtype /Image /Width %d /Height %d "
            b"/ColorSpace /DeviceRGB /BitsPerComponent 8 " % (side, side),
        )
        content = text_page(rng, n, lines=30) + b"q 250 0 0 250 60 90 cm /Im Do Q\n"
        pdf.page(content, image)
    pdf.close()


def vector_document(path, pages=20, curves=40_000):
    """Drawing-like pages: tens of thousands of separately stroked curves."""
    rng = random.Random(4)
    pdf = Pdf(path)
    for n in range(1, pages + 1):
        out = [b"0.3 w"]
        for i in range(curves):
            x, y = rng.uniform(30, 560), rng.uniform(30, 800)
            a, r = rng.uniform(0, math.tau), rng.uniform(3, 40)
            dx, dy = r * math.cos(a), r * math.sin(a)
            if i % 50 == 0:
                out.append(b"%.2f %.2f %.2f RG" % (rng.random(), rng.random(), rng.random()))
            out.append(
                b"%.1f %.1f m %.1f %.1f %.1f %.1f %.1f %.1f c S"
                % (x, y, x + dx, y, x, y + dy, x + dx, y + dy)
            )
        out.append(b"BT /F 14 Tf 60 815 Td (Sida %d) Tj ET" % n)
        data = zlib.compress(b"\n".join(out), 6)
        contents = pdf.stream(data, b"/Filter /FlateDecode ")
        pdf.page_with(contents)
    pdf.close()


def scan_document(path, pages=40, width=2480, height=3508):
    """Scan-like pages: one 300 dpi RGB image each, 26 MB when decoded."""
    rng = random.Random(5)
    pdf = Pdf(path)
    blank = b"\xfa\xf8\xf2" * width
    for n in range(1, pages + 1):
        rows, row = [], None
        for y in range(height):
            if y % 60 < 28 and 200 < y < height - 200:
                if row is None or y % 4 == 0:
                    ink = b"".join(
                        rng.choice((b"\x20\x20\x28", b"\xfa\xf8\xf2")) * 8
                        for _ in range((width - 400) // 8)
                    )
                    row = blank[:600] + ink + blank[:600]
                rows.append(row)
            else:
                rows.append(blank)
        image = pdf.stream(
            zlib.compress(b"".join(rows), 3),
            b"/Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace "
            b"/DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode " % (width, height),
        )
        pdf.page(b"q 595 0 0 842 0 0 cm /Im Do Q\n", image)
    pdf.close()


def mixed_document(path, pages=300):
    """Page sizes and rotations that differ, for layout and scrolling."""
    rng = random.Random(6)
    sizes = (A4, A4, A4, (842, 595), (1191, 842), (420, 595), (2384, 1684))
    pdf = Pdf(path)
    for n in range(1, pages + 1):
        size = A4 if n == 1 else rng.choice(sizes)
        rotate = b"/Rotate 90 " if n > 1 and rng.random() < 0.1 else b""
        pdf.page(text_page(rng, n, lines=25), size=size, extra=rotate)
    pdf.close()


def without_xref(source, dest):
    """Drop the xref table, so the reader must scan the file to repair it."""
    data = source.read_bytes()
    dest.write_bytes(data[: data.rindex(b"xref\n0 ")])
    print(f"{dest.relative_to(ROOT)}: {source.name} without xref table")


def without_page_tree(source, dest):
    """Cut off inside the page tree: not repairable, must give an error."""
    data = source.read_bytes()
    dest.write_bytes(data[: data.rindex(b"xref\n0 ") - 40])
    print(f"{dest.relative_to(ROOT)}: {source.name} cut off in the page tree")


def damaged_objects(source, dest):
    """Overwrite random stretches of pages and contents, but not the catalog
    and page tree at the end."""
    rng = random.Random(3)
    data = bytearray(source.read_bytes())
    end = data.rindex(b"\n1 0 obj\n") - 64
    for _ in range(400):
        at = rng.randrange(1024, end)
        data[at : at + 32] = rng.randbytes(32)
    dest.write_bytes(data)
    print(f"{dest.relative_to(ROOT)}: {source.name} with damaged objects")


def main():
    # Password: glimt
    text_document(FIXTURES / "encrypted.pdf", 1, Encryption(b"glimt"))
    search_document(FIXTURES / "search.pdf")
    if "--fixtures" in sys.argv[1:]:
        return
    text_document(CORPUS / "text-1000.pdf", 1000)
    text_document(CORPUS / "encrypted.pdf", 20, Encryption(b"glimt"))
    large_document(CORPUS / "large-100mb.pdf")
    vector_document(CORPUS / "vector.pdf")
    scan_document(CORPUS / "scan.pdf")
    mixed_document(CORPUS / "mixed.pdf")
    without_xref(CORPUS / "large-100mb.pdf", CORPUS / "large-100mb-no-xref.pdf")
    without_page_tree(CORPUS / "text-1000.pdf", CORPUS / "text-1000-no-tree.pdf")
    damaged_objects(CORPUS / "text-1000.pdf", CORPUS / "text-1000-damaged.pdf")


if __name__ == "__main__":
    main()
