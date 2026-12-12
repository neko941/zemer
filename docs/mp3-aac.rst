MP3 and AAC
===========

The ``zemer-mp3`` and ``zemer-aac`` crates (Rust crates ``mp3`` and ``aac``)
decode MPEG audio and AAC to interleaved Float32. Unlike the rest of Zemer,
they are not clean-room code:

* The MP3 decoder and the AAC-LC core are ported from
  `Symphonia <https://github.com/pdeljanov/Symphonia>`_ 0.5.5 and licensed under
  the Mozilla Public License 2.0, together with the ``zemer-symphonia-core``
  crate they share. Each ported file keeps its MPL-2.0 header. Anyone
  distributing a build that includes them must make the source of those files
  available.
* Spectral band replication and parametric stereo, the tools that make HE-AAC
  and HE-AAC v2, are in the ``zemer-sbr`` crate. They come from the
  MIT-licensed `aac-decoder <https://crates.io/crates/aac-decoder>`_ 0.0.3 and
  stay under the MIT license.

The repository's ``LICENSES/NOTICE`` file records the attribution for both.

MPEG audio
----------

``Mp3Decoder`` reads an elementary MPEG audio stream: MPEG-1, MPEG-2 and
MPEG-2.5, layers 1, 2 and 3, mono or stereo.

* Leading ID3v2 tags are read through ``zemer-id3``; the first tag's text and
  pictures become the decoder's metadata.
* A Xing, Info or VBRI frame is not output. A LAME tag's encoder delay and
  padding are trimmed, so gapless files decode to their original length.
  ``Mp3Decoder::info`` reports the version, layer, bit rate, frame count,
  delay, padding and encoder string.
* The first frame must be followed by a similar frame, so stray sync bytes in
  leading data are skipped (up to 4 MiB). A truncated last frame is dropped.
* A frame that cannot be decoded is replaced by silence of the same length and
  counted by ``concealed_frames``.

Not offered yet: seeking, ID3v1 and APE tags at the end of the file,
free-format bit rates, streams whose sample rate or channel count changes, and
encoding.

AAC
---

The AAC decoders handle three object types:

* AAC Low Complexity (AAC-LC).
* HE-AAC: AAC-LC with spectral band replication (SBR), which doubles the
  output sample rate. When doubling would exceed 96 kHz, SBR runs in
  downsampled mode and the rate stays the same.
* HE-AAC v2: HE-AAC with parametric stereo, which turns a mono core into
  stereo output.

HE-AAC is found from an explicit object type in the AudioSpecificConfig
(hierarchical signalling), from the backward-compatible extension after it,
or, when neither is present, from SBR data in the first frame (implicit
signalling). The reported sample rate is always the output rate.

Channel configurations 1 to 7 are decoded, from mono to 7.1. Channels are
returned in WAVE order with the matching speaker mask: front left, front
right, front centre, LFE, then the remaining pairs.

``AacDecoder`` reads an ADTS stream (``.aac``) with MPEG-2 or MPEG-4 headers,
with or without CRC, and optional leading ID3v2 tags. ADTS carries no gapless
information, so the encoder's priming samples (usually 1,024 at the core
rate) are part of the output, as with FFmpeg.

``Mp4AacDecoder`` reads the first AAC track of an MP4 or M4A file through the
``zemer-mp4`` crate, including fragmented files. Its edit list, or the iTunes
``iTunSMPB`` comment, removes the priming and padding samples, so gapless files
decode to their original length.

``AacFrameDecoder`` decodes raw AAC frames from an MPEG-4 AudioSpecificConfig,
for callers that read another container themselves. ``sbr()`` and
``parametric_stereo()`` on each decoder report what the stream uses.

A frame that cannot be decoded is replaced by silence of the same length and
counted by ``concealed_frames``.

Not offered yet: the Main, SSR and LTP profiles and other object types,
960-sample frames, coupling channel elements, channel layouts given by a
program config element, ADTS frames holding several raw blocks, CRC checking,
seeking and encoding.

Command line
------------

``zemer inspect`` and ``zemer convert`` recognise MPEG audio and ADTS by the
first frame header after any ID3v2 tags, or, when the file does not start with
a frame, by the ``.mp3``, ``.mp2``, ``.mp1``, ``.mpga``, ``.aac`` and ``.adts``
extensions. MP4 and M4A files are recognised by their leading box, normally
``ftyp``.

Reports name the format ``mp3``, or for AAC one of ``aac``, ``he-aac`` and
``he-aac-v2`` for ADTS and ``mp4-aac``, ``mp4-he-aac`` and ``mp4-he-aac-v2``
for MP4. The speaker mask follows the channel layout.

.. code-block:: console

   zemer inspect --json song.mp3
   zemer convert --format flac song.aac song.flac
   zemer convert --format pcm_i16 song.m4a song.wav

Testing
-------

``tests/mp3_interop.rs``, ``tests/aac_interop.rs``, ``tests/aac_mp4.rs`` and
``tests/aac_he.rs`` compare the decoders with FFmpeg 6.1's own decode. The
fixtures were made with libmp3lame, libshine, FFmpeg's ``mp2`` and native
``aac`` encoders, and the Fraunhofer FDK AAC encoder for the HE-AAC, HE-AAC v2
and 5.1 files. They and their provenance are described in
``tests/fixtures/README.md``.
