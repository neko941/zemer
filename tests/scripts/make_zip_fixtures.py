"""Writes the ZIP fixtures under tests/fixtures/zip with Python's zipfile
module. Contents are generated here; nothing third-party is included.

Usage: python3 -I make_zip_fixtures.py <output-dir>
"""
import io, os, sys, zipfile

out = sys.argv[1]
fixed = (2001, 2, 3, 4, 5, 6)

def info(name, compress=zipfile.ZIP_STORED):
    entry = zipfile.ZipInfo(name, fixed)
    entry.compress_type = compress
    entry.external_attr = 0o644 << 16
    return entry

text = b"".join(b"line %05d: the quick brown fox jumps over the lazy dog\n" % i for i in range(4000))
state, noise = 12345, bytearray()
for _ in range(70000):
    state = (state * 1103515245 + 12345) & 0x7FFFFFFF
    noise.append(state >> 16 & 0xFF)

with zipfile.ZipFile(os.path.join(out, "python-mixed.zip"), "w") as z:
    z.comment = b"zemer fixture"
    z.writestr(info("docs/"), b"")
    z.writestr(info("docs/stored.txt"), b"stored contents\n")
    z.writestr(info("docs/text.txt", zipfile.ZIP_DEFLATED), text, compresslevel=9)
    z.writestr(info("noise.bin", zipfile.ZIP_DEFLATED), bytes(noise), compresslevel=1)
    z.writestr(info("empty.txt", zipfile.ZIP_DEFLATED), b"")
    z.writestr(info("música/ñandú.txt", zipfile.ZIP_DEFLATED), "ñ".encode() * 100)

with zipfile.ZipFile(os.path.join(out, "python-zip64-extra.zip"), "w") as z:
    with z.open(info("big-header.txt", zipfile.ZIP_DEFLATED), "w", force_zip64=True) as f:
        f.write(text[:5000])

with zipfile.ZipFile(os.path.join(out, "python-unsafe-names.zip"), "w") as z:
    for name in ["ok.txt", "../escape.txt"]:
        z.writestr(info(name), b"x")

with zipfile.ZipFile(os.path.join(out, "python-case-collision.zip"), "w") as z:
    for name in ["Readme.txt", "README.TXT"]:
        z.writestr(info(name), b"x")

with zipfile.ZipFile(os.path.join(out, "python-bad-crc.zip"), "w") as z:
    z.writestr(info("data.txt"), b"hello zip")
data = bytearray(open(os.path.join(out, "python-bad-crc.zip"), "rb").read())
at = data.index(b"hello zip")
data[at] ^= 1
open(os.path.join(out, "python-bad-crc.zip"), "wb").write(data)
