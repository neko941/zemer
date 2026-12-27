"""Zemer's shared library for Python: filters, loudness, resampling, WAVE and MIDI files on numpy arrays.

    cargo build --release -p zemer-ffi
    z = zemer_ffi.Zemer('target/release')      # the folder, or the library file itself
    y = z.sosfilt(z.butter(2, 300, 'lp', fs=48000), x)

Audio has the shape (channels, frames) or (frames,). The names and arguments of the filter functions follow
scipy.signal, for the parts Zemer has. Needs numpy and nothing else. Calls let other Python threads run.
"""
import ctypes as C
import os
import struct
import sys
from pathlib import Path

import numpy as np

ABI = 1
LIBRARY = {'win32': 'zemer_ffi.dll', 'darwin': 'libzemer_ffi.dylib'}.get(sys.platform, 'libzemer_ffi.so')

_f64 = C.POINTER(C.c_double)
_KIND = {'lp': 0, 'lowpass': 0, 'hp': 1, 'highpass': 1, 'bp': 2, 'bandpass': 2}
_BITS = {'PCM_16': 16, 'PCM_24': 24, 'PCM_32': 32, 'FLOAT': -32, 'DOUBLE': -64}


class ZemerError(ValueError):
    pass


class _Audio(C.Structure):
    _fields_ = [('samples', _f64), ('channels', C.c_size_t), ('frames', C.c_size_t), ('sample_rate', C.c_uint32)]


class _Bytes(C.Structure):
    _fields_ = [('data', C.POINTER(C.c_uint8)), ('length', C.c_size_t)]


_n, _u, _d = C.c_size_t, C.c_uint32, C.c_double
_SIGNATURES = {
    'butterworth': [_u, _n, _d, _d, _d, _f64, _n, C.POINTER(_n)],
    'filter': [_f64, _n, _n, _f64, _n],
    'filter_zero_phase': [_f64, _n, _n, _f64, _n],
    'frequency_response': [_f64, _n, _f64, _n, _d, _f64],
    'convolve': [_f64, _n, _f64, _n, _f64, _n],
    'resample': [_f64, _n, _u, _u, _f64, _n],
    'loudness': [_f64, _n, _n, _u, _f64],
    'true_peak': [_f64, _n, _n, _f64],
    'read_wav': [C.c_char_p, C.POINTER(_Audio)],
    'write_wav': [C.c_char_p, _f64, _n, _n, _u, C.c_int32],
    'midi_decode': [C.c_char_p, _n, C.POINTER(_Bytes)],
    'midi_encode': [C.c_char_p, _n, C.POINTER(_Bytes)],
}


def _planar(x, copy=False):
    """C-ordered float64 of shape (channels, frames); the bool says whether x was one channel."""
    x = np.array(x, np.float64, order='C') if copy else np.ascontiguousarray(x, np.float64)
    if x.ndim not in (1, 2):
        raise ZemerError('audio needs the shape (channels, frames) or (frames,)')
    return (x[None], True) if x.ndim == 1 else (x, False)


def _p(x):
    return x.ctypes.data_as(_f64)


class Zemer:
    def __init__(self, path):
        path = Path(path)
        path = (path / LIBRARY if path.is_dir() else path).resolve()
        self._lib = C.CDLL(str(path))
        self._lib.zemer_abi_version.restype = C.c_uint32
        found = self._lib.zemer_abi_version()
        if found != ABI:
            raise ZemerError(f'{path} has interface version {found}, and this file needs {ABI}; build it again')
        self._lib.zemer_last_error.restype = C.c_char_p
        self._lib.zemer_free_audio.argtypes, self._lib.zemer_free_audio.restype = [C.POINTER(_Audio)], None
        self._lib.zemer_free_bytes.argtypes, self._lib.zemer_free_bytes.restype = [C.POINTER(_Bytes)], None
        for name, arguments in _SIGNATURES.items():
            f = getattr(self._lib, 'zemer_' + name)
            f.argtypes, f.restype = arguments, C.c_int32

    def _call(self, name, *arguments):
        if getattr(self._lib, 'zemer_' + name)(*arguments) != 0:
            raise ZemerError(self._lib.zemer_last_error().decode('utf-8', 'replace'))

    # -------------------------------------------------------------- filters

    def butter(self, order, frequency, kind='lp', fs=2.0):
        """Butterworth filter as second-order sections; frequency is (low, high) for a band-pass."""
        low, high = frequency if _KIND[kind] == 2 else (frequency, 0.0)
        sos, count = np.zeros((max(int(order), 1), 6)), C.c_size_t()
        self._call('butterworth', _KIND[kind], order, low, high, fs, _p(sos), len(sos), C.byref(count))
        return sos[:count.value].copy()

    def _filter(self, name, sos, x):
        sos = np.ascontiguousarray(sos, np.float64).reshape(-1, 6)
        y, single = _planar(x, copy=True)
        self._call(name, _p(y), *y.shape, _p(sos), len(sos))
        return y[0] if single else y

    def sosfilt(self, sos, x):
        return self._filter('filter', sos, x)

    def sosfiltfilt(self, sos, x):
        return self._filter('filter_zero_phase', sos, x)

    def sosfreqz(self, sos, frequencies, fs):
        """Complex gain at each frequency in Hz."""
        sos = np.ascontiguousarray(sos, np.float64).reshape(-1, 6)
        f = np.ascontiguousarray(frequencies, np.float64).ravel()
        out = np.zeros((len(f), 2))
        self._call('frequency_response', _p(sos), len(sos), _p(f), len(f), fs, _p(out))
        return out[:, 0] + 1j * out[:, 1]

    def convolve(self, x, h, length=None):
        """The first `length` samples of x * h, both one channel; all of them without a length."""
        x, h = (np.ascontiguousarray(v, np.float64).ravel() for v in (x, h))
        out = np.zeros(max(0, len(x) + len(h) - 1) if length is None else length)
        self._call('convolve', _p(x), len(x), _p(h), len(h), _p(out), len(out))
        return out

    def resample(self, x, up, down):
        """Every channel at up / down times its rate; up and down may be the new and the old rate."""
        x, single = _planar(x)
        if up <= 0 or down <= 0:
            raise ZemerError('sample rates must be greater than zero')
        out = np.zeros((len(x), -(-x.shape[1] * up // down)))
        for a, b in zip(x, out):
            self._call('resample', _p(a), len(a), up, down, _p(b), len(b))
        return out[0] if single else out

    # -------------------------------------------------------------- loudness

    def loudness(self, x, sr):
        """Integrated loudness in LUFS (ITU-R BS.1770)."""
        x, _ = _planar(x)
        out = C.c_double()
        self._call('loudness', _p(x), *x.shape, sr, C.byref(out))
        return out.value

    def true_peak(self, x):
        """Highest true peak in dBTP."""
        x, _ = _planar(x)
        out = C.c_double()
        self._call('true_peak', _p(x), *x.shape, C.byref(out))
        return out.value

    # -------------------------------------------------------------- files

    def read_wav(self, path):
        """(audio of shape (channels, frames), sample rate) of a WAVE file."""
        audio = _Audio()
        self._call('read_wav', os.fsdecode(path).encode('utf-8'), C.byref(audio))
        try:
            shape = (audio.channels, audio.frames)
            x = np.ctypeslib.as_array(audio.samples, shape).copy() if audio.frames else np.zeros(shape)
        finally:
            self._lib.zemer_free_audio(C.byref(audio))
        return x, audio.sample_rate

    def write_wav(self, path, x, sr, subtype='PCM_24'):
        """Write or replace a WAVE file. Integer files take samples from -1 to 1 only."""
        x, _ = _planar(x)
        self._call('write_wav', os.fsdecode(path).encode('utf-8'), _p(x), *x.shape, sr, _BITS[subtype])

    def _bytes(self, name, data):
        out = _Bytes()
        self._call(name, data, len(data), C.byref(out))
        try:
            return C.string_at(out.data, out.length)
        finally:
            self._lib.zemer_free_bytes(C.byref(out))

    def midi_decode(self, data):
        """(format, division, tracks) of a MIDI file's bytes. A track is a list of (delta ticks, status, data);
        the data of a meta event (status 0xff) starts with its type."""
        flat = self._bytes('midi_decode', data)
        form, division, count = struct.unpack_from('<HHI', flat)
        tracks, at = [[] for _ in range(count)], 8
        while at < len(flat):
            track, delta, status, length = struct.unpack_from('<IIBI', flat, at)
            at += 13
            tracks[track].append((delta, status, flat[at:at + length]))
            at += length
        return form, division, tracks

    def midi_encode(self, form, division, tracks):
        """The bytes of a MIDI file, from the values midi_decode() gives."""
        parts = [struct.pack('<HHI', form, division, len(tracks))]
        for track, events in enumerate(tracks):
            for delta, status, data in events:
                parts += [struct.pack('<IIBI', track, delta, status, len(data)), data]
        return self._bytes('midi_encode', b''.join(parts))
