"""Compare Zemer's audio functions with the Python libraries they stand in for, on Windows, Linux or macOS.

    python tests/scripts/compare_python.py

Needs Python 3.12 or newer and Rust, and nothing installed beforehand: the script makes its own Python environment
in target/compare-python with the exact versions below, builds zemer-ffi in release mode, and prints one line for
each function with the largest difference found, the difference allowed and both speeds. The last line is
"RESULT: PASS" and the exit status 0 when every function is within its limit.

    --midi FOLDER   also compare every .mid file in a folder
    --json FILE     write the numbers to a file as well
"""
import argparse
import importlib.metadata
import importlib.util
import io
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
import venv
from pathlib import Path

PACKAGES = ['numpy==2.5.5', 'scipy==1.18.1', 'soundfile==0.13.1', 'pyloudnorm==0.2.0', 'mido==1.3.3']
ROOT = Path(__file__).resolve().parents[2]
SR = 48000
SECONDS = 60


def prepare():
    """Run this file again inside its own environment."""
    if sys.version_info < (3, 12):
        raise SystemExit(f'Python 3.12 or newer is needed, and this is {platform.python_version()}')
    home = ROOT / 'target' / 'compare-python'
    python = home / ('Scripts/python.exe' if os.name == 'nt' else 'bin/python')
    if not python.exists():
        print(f'Making a Python environment in {home}', flush=True)
        venv.create(home, with_pip=True)
    subprocess.run([python, '-m', 'pip', 'install', '--quiet', '--disable-pip-version-check', *PACKAGES], check=True)
    print('Building zemer-ffi', flush=True)
    subprocess.run(['cargo', 'build', '--release', '--locked', '-p', 'zemer-ffi'], cwd=ROOT, check=True)
    # Absolute paths keep their meaning whatever folder this was started from.
    return subprocess.run([python, Path(__file__).resolve(), '--ready', *sys.argv[1:]]).returncode


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('--midi', type=Path)
    ap.add_argument('--json', type=Path)
    ap.add_argument('--ready', action='store_true', help=argparse.SUPPRESS)
    a = ap.parse_args()
    if not a.ready:
        return prepare()
    return compare(a)


def compare(a):
    import mido
    import numpy as np
    import pyloudnorm
    import scipy
    import soundfile
    from scipy import signal

    spec = importlib.util.spec_from_file_location('zemer_ffi', ROOT / 'crates' / 'ffi' / 'python' / 'zemer_ffi.py')
    zemer_ffi = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(zemer_ffi)
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target'))
    z = zemer_ffi.Zemer(target / 'release')

    rng = np.random.default_rng(941)
    rows = []

    def timed(f):
        """Result and best time of three runs."""
        best = float('inf')
        for _ in range(3):
            start = time.perf_counter()
            value = f()
            best = min(best, time.perf_counter() - start)
        return value, best

    def row(name, original, cases, limit, unit, speed):
        """cases: pairs of (original result, Zemer result); speed: the pair of functions to time."""
        worst = 0.0
        for want, got in cases:
            want, got = np.asarray(want), np.asarray(got)
            if want.shape != got.shape:
                worst = float('inf')
            elif want.size:
                same = want == got                      # also true for equal infinities
                with np.errstate(invalid='ignore'):
                    gap = np.where(same, 0.0, np.abs(want - got))
                worst = max(worst, float(np.nan_to_num(gap, nan=np.inf).max()))
        (_, slow), (_, fast) = timed(speed[0]), timed(speed[1])
        rows.append(dict(function=name, original=original, difference=worst, allowed=limit, unit=unit,
                         original_ms=slow * 1000, zemer_ms=fast * 1000, passed=worst <= limit))

    x = 0.15 * rng.standard_normal((2, SECONDS * SR))
    x[0] += 0.3 * np.sin(2 * np.pi * 220 * np.arange(x.shape[1]) / SR)
    click = np.zeros((2, 5000))
    click[:, 0] = 1.0
    signals = [x[:, :SR], click, np.zeros((2, 500)), x[:, :40], np.full((1, 400), 0.7)]

    # ---- filters
    bands = [('lp', 300), ('lp', 9000), ('hp', 40), ('hp', 3000), ('bp', (350, 1400)), ('bp', (1000, 12000))]
    designs = [(o, k, f, r) for o in (1, 2, 3, 4) for k, f in bands for r in (44100, 48000)]
    theirs = [signal.butter(o, f, k, fs=r, output='sos') for o, k, f, r in designs]
    ours = [z.butter(o, f, k, fs=r) for o, k, f, r in designs]
    grid = np.geomspace(20, 20000, 500)
    gain = lambda sos: signal.sosfreqz(sos, grid, fs=SR)[1]
    row('butter', 'scipy', [(gain(p), gain(q)) for p, q in zip(theirs, ours)], 1e-9, 'gain',
        (lambda: [signal.butter(o, f, k, fs=r, output='sos') for o, k, f, r in designs],
         lambda: [z.butter(o, f, k, fs=r) for o, k, f, r in designs]))
    row('sosfreqz', 'scipy', [(gain(s), z.sosfreqz(s, grid, SR)) for s in theirs], 1e-9, 'gain',
        (lambda: [gain(s) for s in theirs], lambda: [z.sosfreqz(s, grid, SR) for s in theirs]))
    pole = np.array([[1.0, 0, 0, 1, -np.exp(-1 / 400), 0]])
    row('lfilter (one pole)', 'scipy',
        [(signal.lfilter([1.0], [1.0, pole[0, 4]], s, axis=1), z.sosfilt(pole, s)) for s in signals], 1e-10, 'sample',
        (lambda: signal.lfilter([1.0], [1.0, pole[0, 4]], x, axis=1), lambda: z.sosfilt(pole, x)))
    row('sosfilt', 'scipy', [(signal.sosfilt(f, s, axis=1), z.sosfilt(f, s)) for f in theirs for s in signals],
        1e-10, 'sample', (lambda: signal.sosfilt(theirs[-1], x, axis=1), lambda: z.sosfilt(theirs[-1], x)))
    row('sosfiltfilt', 'scipy', [(signal.sosfiltfilt(f, s, axis=1), z.sosfiltfilt(f, s)) for f in theirs for s in signals],
        1e-9, 'sample', (lambda: signal.sosfiltfilt(theirs[-1], x, axis=1), lambda: z.sosfiltfilt(theirs[-1], x)))
    room = rng.standard_normal(int(2.6 * SR)) * np.exp(-6.9 * np.arange(int(2.6 * SR)) / (2.2 * SR))
    shapes = [(x[0, :n], room[:m]) for n in (1, 100, 5000, 100000) for m in (1, 33, 4096, len(room))]
    row('fftconvolve', 'scipy', [(signal.fftconvolve(p, h), z.convolve(p, h)) for p, h in shapes]
        + [(signal.fftconvolve(x[0], room)[:x.shape[1]], z.convolve(x[0], room, x.shape[1]))], 1e-9, 'sample',
        (lambda: signal.fftconvolve(x[0], room)[:x.shape[1]], lambda: z.convolve(x[0], room, x.shape[1])))

    # ---- resampling
    ratios = [(48000, 44100), (32000, 48000), (4, 1), (1, 6), (48000, 22050), (7, 5)]
    row('resample_poly', 'scipy',
        [(signal.resample_poly(s, u, d, axis=1), z.resample(s, u, d)) for u, d in ratios for s in signals], 1e-9, 'sample',
        (lambda: signal.resample_poly(x, 160, 147, axis=1), lambda: z.resample(x, 160, 147)))

    # ---- loudness: programmes with pauses, so that both gates work
    def programme(rate, channels, seconds):
        n = int(rate * seconds)
        level = 10 ** (np.repeat(rng.uniform(-75, -5, int(seconds) + 1), rate)[:n] / 20)
        return level * rng.standard_normal((channels, n)) * 0.3
    pieces = [(r, programme(r, c, s)) for r in (44100, 48000, 96000) for c, s in ((1, 5), (2, 12), (2, 0.4))]
    exact = lambda s, r: pyloudnorm.Meter(r, filter_class='DeMan').integrated_loudness(s.T)
    compared = lambda f, rates: [(f(s, r), z.loudness(s, r)) for r, s in pieces if r in rates]
    speed = (lambda: exact(x, SR), lambda: z.loudness(x, SR))
    row('loudness at 48 kHz', 'pyloudnorm DeMan', compared(exact, [48000]), 1e-6, 'LU', speed)
    # BS.1770 gives its filter for 48 kHz only. At other rates this pyloudnorm filter lets the level drift by up to
    # 0.03 dB, while Zemer keeps the 48 kHz response.
    row('loudness, other rates', 'pyloudnorm DeMan', compared(exact, [44100, 96000]), 0.05, 'LU', speed)
    # pyloudnorm's default filter is a rounded one that reads about 0.04 LU lower than the standard.
    default = lambda s, r: pyloudnorm.Meter(r).integrated_loudness(s.T)
    row('loudness', 'pyloudnorm default', compared(default, [44100, 48000, 96000]), 0.1, 'LU',
        (lambda: default(x, SR), lambda: z.loudness(x, SR)))
    peak = lambda s: 20 * np.log10(np.max(np.abs(signal.resample_poly(s, 4, 1, axis=1))))
    row('true peak', 'scipy', [(peak(s), z.true_peak(s)) for s in signals if s.any()], 1e-9, 'dB',
        (lambda: peak(x), lambda: z.true_peak(x)))

    # ---- files. The names have an accent and a space, as people's files do.
    with tempfile.TemporaryDirectory() as folder:
        theirs_wav, ours_wav = Path(folder) / 'thé original.wav', Path(folder) / 'thé zemer.wav'
        y = np.clip(x, -1, 1)
        cases = []
        for subtype in ('PCM_16', 'PCM_24', 'FLOAT', 'DOUBLE'):
            soundfile.write(theirs_wav, y[:, :SR].T, SR, subtype=subtype)
            cases.append((soundfile.read(theirs_wav, always_2d=True)[0].T, z.read_wav(theirs_wav)[0]))
        soundfile.write(theirs_wav, y.T, SR, subtype='PCM_24')
        row('read WAV', 'soundfile', cases, 0.0, 'sample',
            (lambda: soundfile.read(theirs_wav, always_2d=True)[0].T, lambda: z.read_wav(theirs_wav)[0]))
        z.write_wav(ours_wav, y, SR)
        steps = lambda f: soundfile.read(f, always_2d=True)[0].T * 2 ** 23
        # soundfile rounds down and Zemer to the nearest step, so they may be one step of 24 bits apart.
        row('write 24-bit WAV', 'soundfile', [(steps(theirs_wav), steps(ours_wav))], 1.0, '24-bit step',
            (lambda: soundfile.write(theirs_wav, y.T, SR, subtype='PCM_24'), lambda: z.write_wav(ours_wav, y, SR)))

    # ---- MIDI
    def mido_events(data):
        file = mido.MidiFile(file=io.BytesIO(data))
        return file, [[(m.time, m.bin() if not m.is_meta else bytes(m.bytes())) for m in t] for t in file.tracks]

    def zemer_events(data):
        """Zemer's events, each put back into the bytes mido gives for it."""
        def message(status, data):
            if status != 0xff:
                return bytes([status]) + data
            n = len(data) - 1                           # mido writes the length in one byte, or two from 128
            size = bytes([n]) if n < 128 else bytes([n >> 7 | 128, n & 127])
            return bytes([status, data[0]]) + size + data[1:]
        return [[(d, message(s, v)) for d, s, v in t] for t in z.midi_decode(data)[2]]

    def random_file():
        file = mido.MidiFile(type=1, ticks_per_beat=int(rng.integers(24, 960)))
        for i in range(int(rng.integers(1, 5))):
            track = mido.MidiTrack()
            file.tracks.append(track)
            track.append(mido.MetaMessage('track_name', name='tr\xe4ck ' * int(rng.integers(0, 40)), time=0))
            for _ in range(400):
                t, c, p, v = (int(rng.integers(0, n)) for n in (400, 3, 128, 128))
                track.append([
                    lambda: mido.Message('note_on', channel=c, note=p, velocity=v, time=t),
                    lambda: mido.Message('note_off', channel=c, note=p, velocity=v, time=t),
                    lambda: mido.Message('control_change', channel=c, control=p, value=v, time=t),
                    lambda: mido.Message('program_change', channel=c, program=p, time=t),
                    lambda: mido.Message('pitchwheel', channel=c, pitch=p * 128 + v - 8192, time=t * 50),
                    lambda: mido.Message('aftertouch', channel=c, value=v, time=t),
                    lambda: mido.Message('polytouch', channel=c, note=p, value=v, time=t),
                    lambda: mido.Message('sysex', data=[p, v], time=t),
                    lambda: mido.MetaMessage('set_tempo', tempo=(p + 1) * 9000, time=t),
                    lambda: mido.MetaMessage('time_signature', numerator=c + 2, denominator=8, time=t),
                    lambda: mido.MetaMessage('marker', text='m' * v, time=t),
                ][int(rng.integers(0, 11))]())
        out = io.BytesIO()
        file.save(file=out)
        return out.getvalue()

    files = [random_file() for _ in range(20)]
    if a.midi:
        found = sorted(p for p in a.midi.rglob('*') if p.suffix.lower() in ('.mid', '.midi'))
        print(f'{len(found)} MIDI files in {a.midi}')
        files += [p.read_bytes() for p in found]
    wrong_events = wrong_bytes = 0
    for data in files:
        file, want = mido_events(data)
        wrong_events += want != zemer_events(data)
        again = io.BytesIO()
        file.save(file=again)
        wrong_bytes += again.getvalue() != z.midi_encode(*z.midi_decode(data))
    row(f'read MIDI ({len(files)} files)', 'mido', [(0, wrong_events)], 0, 'files that differ',
        (lambda: [mido.MidiFile(file=io.BytesIO(d)) for d in files], lambda: [z.midi_decode(d) for d in files]))
    loaded = [(mido.MidiFile(file=io.BytesIO(d)), z.midi_decode(d)) for d in files]
    row(f'write MIDI ({len(files)} files)', 'mido', [(0, wrong_bytes)], 0, 'files that differ',
        (lambda: [f.save(file=io.BytesIO()) for f, _ in loaded], lambda: [z.midi_encode(*e) for _, e in loaded]))

    # ---- report
    system = f'{platform.system()} {platform.release()} {platform.machine()}, Python {platform.python_version()}'
    versions = f'numpy {np.__version__}, scipy {scipy.__version__}, soundfile {soundfile.__version__}, ' \
               f'pyloudnorm {importlib.metadata.version("pyloudnorm")}, mido {importlib.metadata.version("mido")}'
    print(f'\n{system}\n{versions}\nSpeeds are the best of three runs, for {SECONDS} s of stereo audio where audio is used.\n')
    print(f'{"function":22} {"compared with":19} {"difference":>10} {"allowed":>8}  {"unit":18} {"original":>10} {"zemer":>10}')
    for r in rows:
        print(f'{r["function"]:22} {r["original"]:19} {r["difference"]:10.2g} {r["allowed"]:8.2g}  {r["unit"]:18} '
              f'{r["original_ms"]:7.1f} ms {r["zemer_ms"]:7.1f} ms  {"pass" if r["passed"] else "FAIL"}')
    passed = all(r['passed'] for r in rows)
    print(f'\nRESULT: {"PASS" if passed else "FAIL"}')
    if a.json:
        a.json.write_text(json.dumps(dict(system=system, versions=versions, passed=passed, rows=rows), indent=1))
    return 0 if passed else 1


if __name__ == '__main__':
    sys.exit(main())
