Zemer
=====

Zemer is a Rust toolkit for reading, writing, inspecting and converting music
files on Windows and Linux. Shared audio types live apart from the
format-specific crates, so applications depend only on the formats they need,
and every decoder and encoder streams audio in bounded blocks.

Zemer covers:

* **Uncompressed and simple codecs:** RIFF/WAVE and RF64 (PCM, float, G.711,
  IMA and Microsoft ADPCM), AIFF and AIFF-C (PCM, float, G.711, IMA4, DWVW,
  G.726), Sun/NeXT AU (PCM, float, G.711, G.721, G.723), Core Audio Format and
  headerless raw PCM.
* **Lossless codecs:** native FLAC and Ogg-FLAC, and WavPack with hybrid
  correction files and native DSD.
* **Lossy codecs:** Ogg Vorbis (experimental encoder), Ogg Opus, MP3, and AAC-LC,
  HE-AAC and HE-AAC v2 in ADTS and MP4/M4A files.
* **DSD:** DSF and DSDIFF, including DST compression.
* **Metadata:** RIFF INFO and Broadcast Wave, AIFF text chunks, ID3v2, Vorbis
  comments, APEv2 and CAF ``info`` tags, edited without touching the encoded
  audio.
* **Collections and discs:** CUE sheets, BIN/CUE and ISO 9660 images, and ZIP
  archives, with safe extraction.
* **Measuring and shaping:** loudness and true peak after ITU-R BS.1770,
  Butterworth filters and FFT convolution.
* **MIDI:** reading and writing Standard MIDI Files.
* **Conversion:** streaming sample-rate conversion in ``zemer-resample`` and a
  ``zemer`` command-line tool with JSON output.
* **Other languages:** a C interface and a Python file in ``zemer-ffi``.

Zemer is pure Rust and mostly clean-room: most formats are written from
published specifications and original tests. A few parts are ported: the MP3
and AAC-LC decoders from Symphonia under the MPL-2.0, the HE-AAC tools from the
MIT-licensed aac-decoder crate (see :doc:`mp3-aac`), and the Opus SILK decoder
from the BSD-licensed reference code in RFC 6716. Zemer has no playback, audio
device or GUI code, so it runs without a display or sound card.

.. toctree::
   :maxdepth: 2
   :caption: User guide

   getting-started
   formats
   wav
   aiff
   au
   caf
   raw-pcm
   flac
   wavpack
   dsf
   dsdiff
   ogg
   mp3-aac
   cue
   iso9660
   zip
   midi
   loudness
   cli
   python
   architecture
   api

:doc:`formats` lists what each format supports, how it was checked and what is
not offered yet. The repository's ``CONTRIBUTING.md`` explains how to add a
format.
