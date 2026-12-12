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
* **Conversion:** streaming sample-rate conversion in ``zemer-resample`` and a
  ``zemer`` command-line tool with JSON output.

Formats are written from published specifications and original tests. The
MP3 and AAC decoders are the exception: they are ported from Symphonia under
the MPL-2.0, with HE-AAC tools from the MIT-licensed aac-decoder crate (see
:doc:`mp3-aac`).

.. toctree::
   :maxdepth: 2
   :caption: User guide

   getting-started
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
   cli
   architecture
   api

The repository's ``FORMATS.md`` lists what each format supports and how it was
checked, ``ROADMAP.md`` lists planned work, and ``CONTRIBUTING.md`` explains
how to add a format.
