Format support
==============

This page lists, format by format, what Zemer reads and writes, how each
implementation was checked, and what is not offered yet. The
format pages linked from the :doc:`index` cover each format in more depth.

Status terms:

- **Supported:** implemented, documented and checked against independent
  files or decoders.
- **Partial:** the listed profiles work; other profiles of the format do not.
- **Experimental:** works and is tested, but not yet checked widely enough to
  rely on.

RIFF/WAVE PCM 8/16/24/32-bit
--------------------------------

**Status:** Supported

Read and write; decodes ordered ``data`` and ``LIST/wavl`` ``data``/``slnt`` segments. All 23 registered RIFF INFO text fields, BWF ``bext``, cue-point ``"cue "``, and sampler-loop ``smpl`` metadata read/write; ID3v2 text and APIC/PIC pictures use the ``"id3 "``/``"ID3 "`` compatibility chunks (writer emits lowercase ``"id3 "``). ID3-in-WAVE is an ecosystem convention, not a formal artwork field. ``rewrite_metadata_with_bext`` updates or adds ``bext`` while preserving audio and other chunks. Typed chunks are bounded to 16 MiB each. INFO honors common ``CSET`` code pages (default 1004); new INFO output declares UTF-8, and metadata edits preserve the declared code page. Unchanged INFO values stay byte-exact during edits. Extensible PCM accepts 1..=container valid bits, preserves container-width sample values and optional channel masks.

RIFF/WAVE IEEE float 32/64-bit
----------------------------------

**Status:** Supported

Read and write; non-PCM output includes ``"fmt "`` extension and ``fact`` sample count. All 23 registered RIFF INFO fields, ``"cue "``, and ``smpl`` metadata read/write. WAVE_FORMAT_EXTENSIBLE float and optional channel masks are preserved.

RIFF/WAVE G.711 A-law and μ-law
-----------------------------------

**Status:** Supported

Read and write; non-PCM output includes ``"fmt "`` extension and ``fact`` sample count. All 23 registered RIFF INFO fields, ``"cue "``, and ``smpl`` metadata read/write. Decodes to signed 16-bit PCM; writing requires explicit G.711 selection.

RIFF/WAVE IMA ADPCM
-----------------------

**Status:** Supported

4-bit decoding and encoding for 1–8 channels in bounded WAVE blocks; multichannel output uses WAVE_FORMAT_EXTENSIBLE and the compressed-block sample-count field. Validates block geometry and ``fact`` sample count. Independent three-channel encode/decode vectors are sample-exact. CLI output uses ``--format wav_ima_adpcm``; decoded samples are signed 16-bit PCM.

RIFF/WAVE Microsoft ADPCM
-----------------------------

**Status:** Supported

Mono and stereo 4-bit decoding with bounded format-defined coefficient tables and encoding with Microsoft’s standard seven; validates block geometry and trims padding with ``fact``. FFmpeg 7.0.2 confirms sample-exact mono/stereo interoperability in both directions. CLI output uses ``--format wav_ms_adpcm``.

RF64/WAVE
-------------

**Status:** Supported

Read and write; all 23 registered RIFF INFO fields, ``"cue "``, and ``smpl`` metadata read/write. Supports 64-bit file and data sizes; cue fields retain their format-defined 32-bit offsets. Select explicitly for output.

Sun/NeXT AU
---------------

**Status:** Partial

Streams signed PCM 8/16/24/32-bit, IEEE float32/64, G.711 A-law/μ-law, and mono 8 kHz G.721 and G.723 3-bit/5-bit ADPCM. AU headers and linear PCM are big-endian; G.721 starts in the low nibble. Sun's original G.72x decoder confirms low-bit-first G.723 codewords. On 4,096 codewords per rate, Zemer matches an isolated ITU-T G.191 reconstructed-signal reference after applying the Annex A limiter at both G.723 rates; FFmpeg and libsndfile use differing PCM output behavior on these vectors. Reads and writes bounded raw annotations, maps valid UTF-8 to COMMENT, and rewrites metadata without decoding audio. Eight McGill PCM/float/G.711 profiles match FFmpeg sample-for-sample; the malformed McGill offset and size samples are rejected. G.723 requires complete eight-sample groups. See the roadmap for remaining AU compatibility work.

Core Audio Format (CAF)
---------------------------

**Status:** Partial

Reads/writes CAF v1 signed PCM 16/24/32-bit and IEEE float32/64 in either byte order, packed/unpacked 24-bit PCM, G.711 A/μ-law, Apple IMA4, UTF-8 ``info`` tags, and bitmap channel layouts. Metadata edits preserve encoded audio packets. An FFmpeg 8.1-generated big-endian PCM vector is checked sample-for-sample. Requires integral sample rates representable by shared ``AudioSpec``; multichannel files need a supported channel bitmap. AAC, ALAC, MACE, and custom channel-description layouts remain unsupported.

AIFF
--------

**Status:** Supported

Reads and writes classic AIFF integer PCM from 1–32 valid bits. Decoding honors ``SSND.offset`` and accepts nonzero block-alignment sizes. Native text and typed ``COMT``, ``MARK``, and ``INST`` chunks are available; the profile passes McGill/AFsp and generated FFmpeg interoperability tests at 1–8 channels.

AIFF-C / AIFC
-----------------

**Status:** Partial

Reads and writes big-endian PCM (``NONE``/``twos``), little-endian PCM (``sowt``), IEEE float, G.711, Apple IMA4, DWVW (2–32 bits, 1–8 channels), and 8 kHz G.726 (16/24/32/40 kbit/s). IMA4 mono/stereo and generated 16-bit ``sowt`` output match FFmpeg sample-for-sample; 8/16/24/32-bit ``sowt`` byte layouts and round trips are tested. The DWVW writer round trips all depths across 1–8 channels; a published 12-bit minimum-delta vector decodes through mono and stereo AIFC containers. Metadata-only rewrites preserve unknown chunks and encoded audio bytes. Supports typed ``COMT``/``MARK``/``INST``, opaque ``SAXL``/``AESD``, native text, and the non-standard ID3 compatibility chunk with APIC/PIC picture metadata. SAXL payloads are retained but not used to seek. G.722/G.728/GSM remain behind IPR review; ACE/MACE lack complete clean-room algorithms and independent vectors. Broader corpus work and independent full-container stereo DWVW interoperability remain open.

CUE sheets for WAVE/AUDIO tracks
------------------------------------

**Status:** Supported

Read and write; track title and performer fields. Split referenced WAV audio into track WAVs and create CUE sheets for WAV tracks.

BIN/CUE disc images
-----------------------

**Status:** Supported

Inspect track layout (BINARY/MOTOROLA files; AUDIO, CDG, MODE1 and MODE2 tracks), extract audio tracks to 44.1 kHz 16-bit stereo WAVs, data tracks to raw ``.bin`` and MODE1 user data to ``.iso``, with a CUE sheet for the outputs. Create images from 44.1 kHz 16-bit stereo WAVs and 2048-byte-sector ISO files. Extracted MODE1 user data matches the source ISO byte for byte; images are not checked against another burning or ripping tool, and created images carry no EDC/ECC or data-to-audio pregap.

ISO 9660 images
-------------------

**Status:** Supported

Inspect and stream-extract single-volume images with primary or Joliet names. Safe extraction rejects traversal, unsafe names, and case-colliding paths. Create images from a directory with Level 1 primary names and a Joliet tree (multi-extent files above 4 GiB); libblkid recognizes the volume label and Joliet extension of created images. This does not read SACD DSD ISO structures.

ZIP archives
----------------

**Status:** Supported

List, test (CRC-32 and sizes), safely extract, and create archives with stored or deflated entries, including ZIP64 sizes and offsets. Extraction rejects traversal, unsafe names, and case-colliding paths. Encrypted entries, other compression methods, and split archives are reported as unsupported.

Native FLAC
---------------

**Status:** Supported

Streaming integer PCM encode (8/16/24/32-bit, verbatim or fixed-predictor Rice-coded frames) and decode with frame CRC and STREAMINFO MD5 verification; sample seeking for seekable readers (SEEKTABLE accelerated, forward-scan fallback); Vorbis comment rewrite with raw metadata blocks preserved; PICTURE blocks read/write through shared ``Metadata``, plus CUESHEET, SEEKTABLE, and APPLICATION parsing. CLI inspection, conversion to WAVE/FLAC, and comment editing are available.

Ogg-FLAC
------------

**Status:** Supported

Streaming decode and encode through the reusable ``zemer-ogg`` page/packet reader/writer; reads the current mapping and the tested pre-1.1.1 legacy packet layout. Validates terminal granules including valid nonzero initial offsets, trims final-frame samples, and decodes chained links even when their audio specifications differ; ``spec()`` and each PCM block report the active link's specification. Seekable readers can seek by restarting and decoding forward. PICTURE metadata round-trips through shared ``Metadata``; comment editing normalizes legacy mappings and preserves FLAC audio packets. CLI inspection/conversion handles chains with one common audio specification; metadata editing updates the first link.

Ogg Vorbis (.ogg/.oga)
--------------------------

**Status:** Experimental

Clean-room Float32 decode, chained streams, comment rewriting, and linear sample-frame seeking for seekable inputs. Vorbis ``METADATA_BLOCK_PICTURE`` comments map to shared embedded-picture metadata and are written by the encoder and metadata rewriter. CLI inspection/conversion and text metadata edits are available. Decoder fixtures cover Xiph/libVorbis and two independent Rust encoders, including six-channel input, plus full-length CC0, CC BY 4.0, and public-domain recordings and a public-domain percussion transient checked sample-by-sample against independent PCM oracles; encoding remains experimental pending perceptual listening and wider conformance.

MPEG audio (.mp3, .mp2, .mp1)
---------------------------------

**Status:** Supported (decode)

Decodes MPEG-1, MPEG-2 and MPEG-2.5 layers 1, 2 and 3 to Float32 in mono or stereo. Reads leading ID3v2 tags (text and pictures through ``zemer-id3``), Xing/Info, LAME and VBRI headers, and trims the LAME encoder delay and padding for gapless output. Damaged frames are replaced by silence of the same length and counted. Five FFmpeg-encoded fixtures (libmp3lame, libshine and FFmpeg's ``mp2`` encoder) match FFmpeg 6.1's own decode within 1e-5 (1e-4 for layer 2), with identical lengths. **Not clean-room:** ported from Symphonia 0.5.5 under the MPL-2.0 (see :doc:`mp3-aac`). Seeking, ID3v1 and APE tags at the end of the file, free-format bit rates, streams whose sample rate or channel count changes, and encoding are not offered.

AAC (.aac, .m4a, .mp4)
--------------------------

**Status:** Supported (decode)

Decodes AAC-LC, HE-AAC (SBR) and HE-AAC v2 (SBR with parametric stereo) to Float32, from mono to 7.1 (channel configurations 1–7), in ADTS streams (MPEG-2 or MPEG-4 headers, with or without CRC, leading ID3v2 tags) and in MP4/M4A files. HE-AAC is detected from explicit, backward-compatible or implicit signalling, and output runs at the SBR rate. Channels are returned in WAVE order with a speaker mask. MP4 files are trimmed with their ``elst`` edit list or iTunes ``iTunSMPB`` gapless data; ADTS has no gapless information, so the encoder's priming samples are output, as FFmpeg does. ``AacFrameDecoder`` decodes raw frames from an MPEG-4 AudioSpecificConfig for other containers. FFmpeg-encoded and FDK-encoded fixtures match FFmpeg 6.1's decode (LC 123–134 dB SNR, 5.1 above 110 dB, HE-AAC above 90 dB, HE-AAC v2 above 45 dB on the short fixture and 100 dB on longer files). **Not clean-room:** the AAC-LC core is ported from Symphonia 0.5.5 under the MPL-2.0; SBR and parametric stereo come from the MIT-licensed aac-decoder 0.0.3 (see :doc:`mp3-aac`). Not offered: Main/SSR/LTP and other object types, 960-sample frames, coupling channels, program config element layouts, ADTS frames with several raw blocks, CRC checking, seeking and encoding.

MP4 / M4A container
-----------------------

**Status:** Supported (read, AAC)

Reads ISO base media files (``ftyp``/``moov``, progressive or fragmented ``moof``), lists tracks, and streams the samples of the first AAC audio track with its ``esds`` AudioSpecificConfig, edit list and iTunes gapless data. Other codecs inside MP4 (ALAC, Opus, video) are not decoded, and MP4 writing is not offered.

Ogg Opus (.opus)
--------------------

**Status:** Supported (library)

Decodes SILK, hybrid and CELT packets (RFC 6716 with the RFC 8251 corrections) to 48 kHz Float32 for mono, stereo and multichannel mappings, with pre-skip, output gain and granule trimming (RFC 7845). All 12 official RFC 8251 test vectors pass the RFC's ``opus_compare`` check for both mono and stereo output at 48 kHz, and every packet's final range matches. CELT is written from the RFC text; SILK is translated from the RFC's reference decoder (BSD, see NOTICE). Output at 8–24 kHz, in-band FEC and encoding are not offered.

WavPack
-----------

**Status:** Supported

Streaming decode covers lossless PCM, IEEE float32, hybrid ``.wvc`` restoration, and native DSD profiles. Lossless integer PCM encoding supports 1–32 channels at 8/16/24/32 bits; float32 is bit-exact but stored uncompressed in WVX; raw native DSD encoding supports 1–32 channels. Integer PCM hybrid encoding writes standard-bitrate ``.wv``+``.wvc`` pairs; APEv2 text and JPEG/PNG/GIF/BMP/WebP/TIFF front/back cover art are supported by the library. CLI inspect, conversion, and text metadata editing are supported, and metadata edits preserve embedded cover art. The official suite decoded 35 supported files (including 2 DSD and 16 correction-paired files), skipped 9 legacy files, and rejected all 4 malformed files.

Headerless raw PCM
----------------------

**Status:** Supported

Caller supplies sample format, sample rate, and channel count. Streams U8, signed 16/24/32-bit PCM, and IEEE float32/64 in explicit byte order. CLI inspect/conversion uses ``--input-format``, ``--sample-rate``, ``--channels``, and ``--format raw_*``; partial final sample frames are rejected.

DSF
-------

**Status:** Supported

Reads and writes Sony DSF 1.01 raw DSD in both one-bit and eight-bit storage order for mono through 5.1 at 2.8224/5.6448 MHz; reads common uncompressed ID3v2.2/v2.3/v2.4 text and APIC/PIC pictures and writes ID3v2.4 UTF-8 text and pictures. DSF-to-DSF conversion preserves complete bounded ID3 tags; DSF↔WavPack native DSD CLI conversion preserves shared text and pictures. Metadata edits retain pictures and opaque frames and copy encoded audio unchanged. ID3v2.2's reserved compression flag means the tag is ignored as a whole, per that version's specification.

DSDIFF / DFF
----------------

**Status:** Partial

Reads raw DSD across the full 1–65,535-channel DSDIFF ``CHNL`` field range and compressed DST (up to 64 channels at DSD64/128/256), validates optional frame CRCs, and writes raw DSD or compressed DST using a clean-room first-order predictor with valid mode-0 bypass fallback. Supports title, artist, general and typed comments, channel IDs, typed DIIN/MARK records, and audio/unknown-chunk-preserving metadata edits. All three complete 300-frame ``DST_02_02`` vectors pass bit-exactly; the first 10 frames of every available ISO vector also pass. Independent marker/DST interoperability coverage and patent/legal clearance remain open.

Standard MIDI Files (.mid)
--------------------------

**Status:** Supported

Reads and writes formats 0, 1 and 2 with ticks per quarter note or SMPTE time division. Channel messages, meta events and system exclusive data are kept, including meta events the library does not interpret. ``zemer inspect`` reports playing time, tempo, time signature and tracks. The events of 44 real and synthetic files match mido, and files written by both are the same byte for byte. MIDI holds notes and not sound, so it cannot be converted to audio. See :doc:`midi`.

Loudness and filters
--------------------

**Status:** Supported

Integrated, momentary and short-term loudness and four-times oversampled true peak after ITU-R BS.1770 for any audio input; Butterworth filters of order 1 to 24, zero-phase filtering and FFT convolution. The gated cases of EBU Tech 3341 pass, and results are compared with SciPy and pyloudnorm in CI on Linux and Windows. See :doc:`loudness`.

WAVE details
------------

The WAV reader concatenates top-level ``data`` and ``LIST/wavl`` audio segments in file order, including RF64 ``ds64`` size-table entries. ``slnt`` holds the preceding interleaved sample frame; initial silence uses neutral PCM/G.711 codes. IMA and Microsoft ADPCM decoding requires a ``fact`` sample count and trims final-block padding; their byte-rate fields are advisory while block geometry is validated. Microsoft ADPCM coefficient tables are bounded to 256 entries; the encoder emits the standard seven coefficients. The reader caps retained audio segments at one million and supported INFO metadata at 16 MiB total, 65,536 values, and 1 MiB per value. Typed ``bext``, ``cue``, and ``smpl`` chunks are bounded to 16 MiB each. The writer emits a conventional contiguous ``data`` chunk. Other compressed codecs inside WAV are not implemented. The writer defaults to classic RIFF/WAVE, using WAVE_FORMAT_EXTENSIBLE when a channel mask is provided and for multichannel IMA ADPCM; select ``WavContainer::Rf64`` or CLI ``--container rf64`` for 64-bit sizes. Cue-point fields remain 32-bit as specified, including in RF64 files. Classic RIFF reports an explicit error before exceeding its 4 GiB size limit.

Conversion details
------------------

Conversion preserves supported RIFF INFO tags. It refuses to overwrite an existing output file and rounds integer quantization to the nearest sample. Explicit sample-rate conversion uses a streaming 32-tap windowed-sinc low-pass filter and is limited to rate ratios up to 64:1; ``--resample-filter sharp`` selects a longer Kaiser-windowed filter instead. The Float64 intermediate is converted to the selected output format, and integer conversion errors rather than clipping samples outside ``[-1, 1]``. Float input converted to native FLAC, Ogg-FLAC, or AIFF becomes 24-bit integer PCM; AIFC can retain IEEE float. No dither is applied.

Known gaps and open work
------------------------

Formats and features that are not offered yet. Each format section above
also lists its own limits.

Codecs and containers
~~~~~~~~~~~~~~~~~~~~~

-  **WAVE:** other compressed codecs inside WAVE; wider source corpora and
   independent multichannel IMA ADPCM interoperability checks.
-  **AIFF-C:** SAXL data is kept but not used for seeking. G.722, G.728 and GSM
   wait on a patent and licence review; ACE and MACE need complete public
   algorithm descriptions and independent test vectors.
-  **AU:** G.722 (encoding 24) waits on the same review; other legacy encodings
   are not offered.
-  **CAF:** AAC, ALAC, MACE, user-defined codecs, fractional sample rates and
   custom per-channel layouts; external Apple and FFmpeg corpus checks.
-  **Ogg Vorbis:** perceptual evaluation and wider conformance before it moves
   from Experimental to Supported.
-  **Opus:** output at 8 to 24 kHz, in-band FEC and lost-packet recovery
   (untested), and encoding.
-  **MP3:** seeking, ID3v1 and APE tags at the end of the file, free-format bit
   rates, streams whose sample rate or channel count changes, and encoding.
-  **AAC:** Main, SSR and LTP profiles and other object types, 960-sample
   frames, coupling channel elements, program config element layouts, ADTS
   frames with several raw blocks, CRC checking, seeking and encoding.
-  **MP4:** codecs other than AAC (ALAC, Opus) and writing.
-  **MIDI:** playing notes as sound, converting between file formats 0, 1 and 2,
   RIFF-wrapped files (``.rmi``) and MIDI 2.0 clip files.
-  **DSDIFF:** more DST conformance vectors (the ISO archive lacks the three
   ``DST_05`` vectors).

Library and CLI
~~~~~~~~~~~~~~~

-  Channel mixing and dithering as explicit options; audio is never changed
   implicitly.
-  Seeking and duration estimates for every format that allows them.
-  Loudness normalization in ``convert``, loudness range (EBU Tech 3342), and
   filter types other than Butterworth in the CLI.
-  A Python package on PyPI; today the shared library is built from source.
-  Reports of clipping, quantization, dropped metadata and lossy steps.
-  Batch processing and progress reporting in the CLI.
-  Parser fuzzing and benchmarks for streaming and conversion.

Discs and archives
~~~~~~~~~~~~~~~~~~

-  **CUE:** track types and disc layouts beyond the WAVE/AUDIO workflows.
-  **BIN/CUE:** EDC/ECC generation, a data-to-audio pregap when creating
   images, MODE2 user-data extraction, CD-TEXT, and checks against other tools.
-  **ISO 9660:** Rock Ridge, UDF, El Torito boot records and multi-volume
   images.
-  **ZIP:** encrypted entries, other compression methods and split archives.

On hold
~~~~~~~

These start only when the condition in each line is met:

-  **DTS Coherent Acoustics:** a patent and licence review, and rights-cleared
   test vectors.
-  **WMA and other legacy formats:** a review of which variants can be written
   clean-room and licensed.
-  **SACD DSD ISO images:** a lawful, public sector and TOC specification and
   authorized test images. Protected content stays out of scope.
-  **NRG (Nero) images:** reliable public format details and rights-cleared
   test images; the layout is otherwise undocumented.
