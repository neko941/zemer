C and Python interface
----------------------

``zemer-ffi`` builds a shared library with a small C interface to the filters,
resampler, loudness meter, WAVE and MIDI code, for programs that are not
written in Rust:

.. code-block:: console

   cargo build --release -p zemer-ffi

The library is ``target/release/zemer_ffi.dll`` on Windows and
``target/release/libzemer_ffi.so`` on Linux. ``crates/ffi/include/zemer.h``
describes the functions. Audio crosses the interface as 64-bit floats, one
channel after the other. Functions return 0 or an error code, and
``zemer_last_error`` gives the reason. A panic inside Zemer becomes an error and
never crosses into the caller.

``crates/ffi/python/zemer_ffi.py`` is one file that calls the library from
Python. It needs numpy and nothing else:

.. code-block:: python

   import zemer_ffi

   z = zemer_ffi.Zemer("target/release")
   x, rate = z.read_wav("input.wav")              # (channels, frames)
   x = z.sosfilt(z.butter(2, 80, "hp", fs=rate), x)
   x = z.resample(x, 48000, rate)
   print(z.loudness(x, 48000), "LUFS", z.true_peak(x), "dBTP")
   z.write_wav("output.wav", x, 48000, "PCM_24")

The filter functions keep the names and argument order of ``scipy.signal``. The
interface version is checked when the library is loaded, so an old library
gives a clear error. The library is built from source; there is no package on
PyPI.
