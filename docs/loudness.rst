Loudness, true peak and filters
-------------------------------

Loudness
~~~~~~~~

``zemer-loudness`` measures programme loudness after ITU-R BS.1770: K-weighting,
400 ms blocks with 75% overlap, and the absolute gate at -70 LUFS and relative
gate at -10 LU. It also gives the highest momentary (400 ms) and short-term
(3 s) loudness and the true peak with four-times oversampling.

.. code-block:: console

   zemer loudness song.flac
   zemer loudness --json song.flac

Any audio that ``zemer inspect`` reads can be measured, in bounded blocks. The
gated cases of EBU Tech 3341 pass within its limit of 0.1 LU. BS.1770 gives its
filter for 48 kHz only; at other rates Zemer uses the same analog filter, and
the reference tone of the standard reads within 0.005 LU of its value from
44.1 to 192 kHz.

Programs that take their filter from other formulas read slightly differently.
pyloudnorm with its default filter reads about 0.04 LU lower than BS.1770, and
its ``DeMan`` filter agrees with Zemer at 48 kHz to within rounding error.

Filters
~~~~~~~

``zemer-filter`` designs Butterworth low-pass, high-pass and band-pass filters
as second-order sections, runs them over a stream or, without phase shift,
over a complete signal, and applies long impulse responses by FFT.

.. code-block:: console

   zemer filter --low-pass 8000 input.wav output.wav
   zemer filter --high-pass 80 --order 4 input.flac output.wav
   zemer filter --band-pass 300 3400 input.wav output.wav

The command writes 32-bit float WAVE, so a filter that raises a peak above full
scale does not clip it.

How it is checked
~~~~~~~~~~~~~~~~~

``tests/scripts/compare_python.py`` runs the filters, resampler, loudness meter,
WAVE and MIDI code next to SciPy, pyloudnorm, soundfile and mido on the same
input and fails if a difference is above its limit. CI runs it on Linux and
Windows. The code itself is written from the standards and textbook formulas,
not taken from those libraries.

.. code-block:: console

   python tests/scripts/compare_python.py

It needs Python 3.12 or later and Rust, builds what it needs, and installs the
Python libraries in an environment of its own under ``target/``.
