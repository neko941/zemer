"""Writes a minimal MP4 (M4A) file holding raw AAC access units, for the
fixtures under tests/fixtures/aac.

Usage: python3 -I make_m4a.py <in.raw> <asc-hex> <timescale> <out.m4a> [samples-per-unit]

<in.raw> holds the access units, each after its length as a 4-byte
big-endian number. <asc-hex> is the AudioSpecificConfig in hexadecimal.
"""
import struct, sys
src, asc, ts, out = sys.argv[1], bytes.fromhex(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
spu = int(sys.argv[5]) if len(sys.argv) > 5 else 1024
data = open(src, 'rb').read(); aus = []; i = 0
while i + 4 <= len(data):
    n = struct.unpack('>I', data[i:i+4])[0]; aus.append(data[i+4:i+4+n]); i += 4 + n
def box(t, *p): b = b''.join(p); return struct.pack('>I', 8 + len(b)) + t + b
def full(t, v, f, *p): return box(t, struct.pack('>I', (v << 24) | f), *p)
def desc(tag, b):
    n = len(b); return bytes([tag, 0x80 | (n >> 21) & 0x7f, 0x80 | (n >> 14) & 0x7f, 0x80 | (n >> 7) & 0x7f, n & 0x7f]) + b
dur = len(aus) * spu
dsi = desc(5, asc)
dcd = desc(4, bytes([0x40, 0x15]) + b'\0\0\0' + struct.pack('>II', 0, 0) + dsi)
es = desc(3, struct.pack('>HB', 1, 0) + dcd + desc(6, b'\x02'))
esds = full(b'esds', 0, 0, es)
mp4a = box(b'mp4a', b'\0' * 6, struct.pack('>H', 1), b'\0' * 8, struct.pack('>HHHH', 2, 16, 0, 0), struct.pack('>I', (ts if ts < 65536 else 0) << 16), esds)
stsd = full(b'stsd', 0, 0, struct.pack('>I', 1), mp4a)
stts = full(b'stts', 0, 0, struct.pack('>III', 1, len(aus), spu))
stsc = full(b'stsc', 0, 0, struct.pack('>IIII', 1, 1, len(aus), 1))
stsz = full(b'stsz', 0, 0, struct.pack('>II', 0, len(aus)), b''.join(struct.pack('>I', len(a)) for a in aus))
ftyp = box(b'ftyp', b'M4A ', struct.pack('>I', 0), b'M4A isommp42')
def moov(off):
    stco = full(b'stco', 0, 0, struct.pack('>II', 1, off))
    stbl = box(b'stbl', stsd, stts, stsc, stsz, stco)
    dinf = box(b'dinf', full(b'dref', 0, 0, struct.pack('>I', 1), full(b'url ', 0, 1)))
    minf = box(b'minf', full(b'smhd', 0, 0, b'\0' * 4), dinf, stbl)
    hdlr = full(b'hdlr', 0, 0, b'\0' * 4, b'soun', b'\0' * 12, b'SoundHandler\0')
    mdhd = full(b'mdhd', 0, 0, struct.pack('>IIIIHH', 0, 0, ts, dur, 0x55c4, 0))
    mdia = box(b'mdia', mdhd, hdlr, minf)
    m = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000]
    tkhd = full(b'tkhd', 0, 3, struct.pack('>IIIII', 0, 0, 1, 0, dur * 1000 // ts), b'\0' * 8, struct.pack('>HHHH', 0, 0, 0x100, 0), struct.pack('>9I', *m), struct.pack('>II', 0, 0))
    mvhd = full(b'mvhd', 0, 0, struct.pack('>IIII', 0, 0, 1000, dur * 1000 // ts), struct.pack('>IH', 0x10000, 0x100), b'\0' * 10, struct.pack('>9I', *m), b'\0' * 24, struct.pack('>I', 2))
    return box(b'moov', mvhd, box(b'trak', tkhd, mdia))
mdat_off = len(ftyp) + len(moov(0)) + 8
open(out, 'wb').write(ftyp + moov(mdat_off) + box(b'mdat', b''.join(aus)))
