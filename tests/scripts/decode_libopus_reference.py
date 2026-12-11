"""Test oracle: decodes an Ogg Opus file with the system libopus multistream
decoder and writes the playable output as float32 little-endian.

The output follows RFC 7845: pre-skip removed, the final page's granule
position trims the end, and the header's output gain is applied. Mapping
family 1 output is reordered from Vorbis order to WAVE order, matching
zemer's decoder. Optional third argument: a file to receive one line per
packet with the decoder's final range (single-stream files only).

Usage: decode_libopus_reference.py input.opus output.f32 [ranges.txt]
"""
import ctypes, struct, sys

def ogg_packets(data):
    """Yields (packet, granule of the page if the packet ends it, eos)."""
    pos, pending = 0, b""
    while pos < len(data):
        assert data[pos:pos + 4] == b"OggS"
        flags = data[pos + 5]
        granule = struct.unpack("<q", data[pos + 6:pos + 14])[0]
        nseg = data[pos + 26]
        segs = data[pos + 27:pos + 27 + nseg]
        body = pos + 27 + nseg
        ends = [i for i, s in enumerate(segs) if s < 255]
        for i, s in enumerate(segs):
            pending += data[body:body + s]
            body += s
            if s < 255:
                last = i == ends[-1]
                yield pending, granule if last else None, bool(flags & 4) and last
                pending = b""
        pos = body

WAVE_ORDER = {3: [0, 2, 1], 5: [0, 2, 1, 3, 4], 6: [0, 2, 1, 5, 3, 4],
              7: [0, 2, 1, 6, 5, 3, 4], 8: [0, 2, 1, 7, 5, 6, 3, 4]}

lib = ctypes.CDLL("libopus.so.0")
lib.opus_multistream_decoder_create.restype = ctypes.c_void_p
lib.opus_multistream_decoder_create.argtypes = [
    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    ctypes.c_char_p, ctypes.POINTER(ctypes.c_int)]
lib.opus_multistream_decode_float.argtypes = [
    ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int,
    ctypes.POINTER(ctypes.c_float), ctypes.c_int, ctypes.c_int]
lib.opus_multistream_decoder_ctl.argtypes = [
    ctypes.c_void_p, ctypes.c_int, ctypes.POINTER(ctypes.c_uint32)]

data = open(sys.argv[1], "rb").read()
packets = list(ogg_packets(data))
head = packets[0][0]
channels = head[9]
pre_skip = struct.unpack("<H", head[10:12])[0]
gain = 10 ** (struct.unpack("<h", head[16:18])[0] / (20 * 256))
family = head[18]
if family == 0:
    streams, coupled, mapping = 1, int(channels == 2), bytes(range(channels))
else:
    streams, coupled, mapping = head[19], head[20], head[21:21 + channels]
err = ctypes.c_int()
dec = lib.opus_multistream_decoder_create(
    48000, channels, streams, coupled, mapping, ctypes.byref(err))
assert err.value == 0
buf = (ctypes.c_float * (5760 * channels))()
pcm, ranges = [], []
decoded, offset, end = 0, None, None
for packet, granule, eos in packets[2:]:
    n = lib.opus_multistream_decode_float(dec, packet, len(packet), buf, 5760, 0)
    assert n > 0
    rng = ctypes.c_uint32()
    lib.opus_multistream_decoder_ctl(dec, 4031, ctypes.byref(rng))
    ranges.append(rng.value)
    pcm.extend(buf[:n * channels])
    decoded += n
    if granule is not None and granule >= 0:
        if offset is None:
            offset = granule - decoded if granule >= decoded or not eos else 0
        if eos:
            end = granule - offset
frames = len(pcm) // channels
stop = min(frames, end if end is not None else frames)
order = WAVE_ORDER.get(channels) if family == 1 else None
out = []
for i in range(pre_skip, stop):
    frame = pcm[i * channels:(i + 1) * channels]
    if order:
        frame = [frame[j] for j in order]
    out.extend(v * gain for v in frame)
open(sys.argv[2], "wb").write(struct.pack("<%df" % len(out), *out))
if len(sys.argv) > 3:
    with open(sys.argv[3], "w") as f:
        f.writelines("%d\n" % r for r in ranges)
