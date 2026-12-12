MP3 and AAC
===========

The ``zemer-mp3`` and ``zemer-aac`` crates (Rust crates ``mp3`` and ``aac``)
decode MPEG audio and AAC-LC to interleaved Float32. Unlike the rest of Zemer,
they are not clean-room code: they are ported from
`Symphonia <https://github.com/pdeljanov/Symphonia>`_ 0.5.5 and licensed under
the Mozilla Public License 2.0, together with the ``zemer-symphonia-core``
crate they share. Each ported file keeps its MPL-2.0 header. Anyone
distributing a build that includes them must make the source of those files
available. The repository's ``NOTICE`` file records the attribution.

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

``AacDecoder`` reads an ADTS stream (``.aac``) with MPEG-2 or MPEG-4 headers,
with or without CRC, and optional leading ID3v2 tags. It decodes the AAC Low
Complexity profile in mono or stereo. ADTS carries no gapless information, so
the encoder's priming samples (usually 1,024) are part of the output, as with
FFmpeg. ``AacFrameDecoder`` decodes raw AAC-LC frames from an MPEG-4
AudioSpecificConfig, for callers that read another container themselves.

Not offered yet: HE-AAC (SBR and parametric stereo; only the AAC-LC core of
such streams is decoded), the Main, SSR and LTP profiles, more than two
channels, in-band channel configurations, ADTS frames holding several raw
blocks, MP4/M4A files, CRC checking, seeking and encoding.

Command line
------------

``zemer inspect`` and ``zemer convert`` recognise MPEG audio and ADTS by the
first frame header after any ID3v2 tags, or, when the file does not start with
a frame, by the ``.mp3``, ``.mp2``, ``.mp1``, ``.mpga``, ``.aac`` and ``.adts``
extensions. Reports name the formats ``mp3`` and ``aac``. Mono streams report
the front-centre speaker mask and stereo streams front left and right.

.. code-block:: console

   zemer inspect --json song.mp3
   zemer convert --format flac song.aac song.flac

Testing
-------

``tests/mp3_interop.rs`` and ``tests/aac_interop.rs`` compare the decoders with
FFmpeg 6.1's own decode of FFmpeg-encoded fixtures (libmp3lame, libshine,
FFmpeg's ``mp2`` and native ``aac`` encoders). The fixtures and their
provenance are described in ``tests/fixtures/README.md``.
