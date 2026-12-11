"""Test oracle: decodes an Ogg Opus file with the system libopus and prints
each packet's final range, for comparison with zemer's decoder."""
import ctypes, struct, sys

def ogg_packets(data):
    pos, pending = 0, b""
    while pos < len(data):
        assert data[pos:pos+4] == b"OggS"
        nseg = data[pos+26]
        segs = data[pos+27:pos+27+nseg]
        body = pos + 27 + nseg
        for s in segs:
            pending += data[body:body+s]
            body += s
            if s < 255:
                yield pending
                pending = b""
        pos = body

lib = ctypes.CDLL("libopus.so.0")
lib.opus_decoder_create.restype = ctypes.c_void_p
lib.opus_decoder_create.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
lib.opus_decode_float.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int, ctypes.POINTER(ctypes.c_float), ctypes.c_int, ctypes.c_int]
lib.opus_decoder_ctl.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.POINTER(ctypes.c_uint32)]
data = open(sys.argv[1], "rb").read()
packets = list(ogg_packets(data))
channels = packets[0][9]
pre_skip = struct.unpack('<H', packets[0][10:12])[0]
err = ctypes.c_int()
dec = lib.opus_decoder_create(48000, channels, ctypes.byref(err))
buf = (ctypes.c_float * (5760 * channels))()
out = open(sys.argv[2], "wb") if len(sys.argv) > 2 else None
for i, p in enumerate(packets[2:]):
    n = lib.opus_decode_float(dec, p, len(p), buf, 5760, 0)
    rng = ctypes.c_uint32()
    lib.opus_decoder_ctl(dec, 4031, ctypes.byref(rng))
    print(i, rng.value)
    if out:
        raw = bytes(memoryview(buf).cast("B")[: n * channels * 4])
        drop = min(pre_skip, n)
        pre_skip -= drop
        out.write(raw[drop * channels * 4:])
