# Zemer roadmap

Zemer aims to be a modular, clean-room Rust toolkit for music audio, metadata,
conversion, and optical-disc workflows on Windows and Linux. This document
describes intended capabilities, not release dates or current support.
[FORMATS.md](FORMATS.md) is authoritative for what works today.

Implementations will use published specifications and original test vectors.
We will not copy proprietary or GPL implementation code. The MP3 and AAC
decoders are a deliberate exception: they are ported from Symphonia under the
MPL-2.0 because the full ISO texts and tables were not available, and they stay
in their own MPL-2.0 crates. HE-AAC's SBR and parametric stereo tools come from
the MIT-licensed aac-decoder crate and stay in `crates/sbr` (see NOTICE). Every format is
supported only after its readers or writers, documented limits, and meaningful
tests land. Extensions are hints: the container and audio codec must be
identified from file contents.

## What the library is intended to do

- **Inspect:** identify containers and codecs, report audio properties, tracks,
  duration, metadata, and known limitations without decoding an entire file.
- **Decode and encode:** stream supported audio formats into and out of shared
  sample types, with explicit format and quality choices.
- **Convert:** move between supported formats; make resampling, channel mixing,
  dithering, and lossy encoding explicit options rather than hidden behavior.
- **Edit metadata:** read, add, change, and remove supported tags while
  preserving unknown fields or clearly reporting when a rewrite cannot retain
  them.
- **Work with collections and discs:** safely list, test, create, and extract
  ZIP archives; read and write cue sheets; inspect, create, and extract supported
  ISO and BIN/CUE images.
- **Automate:** provide a small optional CLI with stable JSON output, useful
  errors, batch processing, progress reporting, and overwrite safeguards.

## 1. WAV foundation — in progress

- Complete robust RIFF/WAVE reading and writing for PCM 8/16/24/32-bit, IEEE
  float 32/64-bit, and G.711 A-law/μ-law.
- Preserve optional WAVE extensible channel masks without inventing a speaker
  layout; add stronger channel-layout types only when multiple formats need
  them.
- [x] Read and write RF64 with 64-bit RIFF/data sizes and `ds64` table handling
  for oversized chunks.
- [x] Decode ordered top-level `data` and `LIST/wavl` `data`/`slnt` segments
  in RIFF and RF64, including held-sample silence and bounded streaming reads.
- Expand metadata beyond RIFF INFO where specifications and tests justify it,
  including broadcast, cue, sampler, and embedded metadata chunks.
- [x] Read and write the fixed BWF `bext` fields and coding history, preserving
  opaque versioned bytes and enforcing a 16 MiB chunk bound.
- [x] Replace or add a typed BWF `bext` chunk during metadata rewriting while
  preserving audio, INFO tags, unknown chunks, and RIFF/RF64 size fields.
- [x] Read and write typed `cue ` cue-point and `smpl` sample-loop chunks,
  preserving defined fields and bounded sampler-specific data.
- Improve malformed-file, boundary-size, unusual-header, and G.711 vector
  regression coverage.

## 2. Shared audio, conversion, and metadata

- Keep streaming decoder and encoder APIs independent of format-specific crates.
- [x] Extract the format-independent tag collection into the standalone
  ``zemer-metadata`` crate; ``zemer-core`` re-exports it for convenience.
- Establish common metadata fields and map them to each format's native tags;
  retain format-specific fields when they do not fit the shared model.
- Support metadata inspection and editing, including artwork and chapters when
  a format supports them.
- [x] Add explicit streaming sample-rate conversion. The format-independent
  ``zemer-resample`` crate uses a windowed-sinc low-pass filter, preserves
  channels and speaker masks, and rejects ratios above 64:1; the CLI exposes
  ``--output-sample-rate``. Sample rate remains unchanged unless requested.
- Add explicit channel mixing and dithering options. Preserve channel layout
  by default; never transform audio implicitly.
- Provide seeking, duration estimation, format capability reporting, and clear
  distinctions between lossless and lossy conversions where the format allows.
- For WavPack hybrid files, report whether output is lossy or losslessly
  corrected; never silently omit or mislabel the optional `.wvc` correction
  file.
- Preserve source precision where possible and report clipping, quantization,
  unsupported metadata, and lossy steps to callers and CLI users.

## 3. Audio containers and codecs

Each container and codec will be independently usable. A container can hold
different codecs, so support for an extension does not automatically imply
support for every file with that extension.

| Format | Intended read/decode work | Intended write/encode work | Priority |
|---|---|---|---|
| RIFF/WAVE and RF64 | Inspect, stream PCM/float/G.711, 1–8-channel IMA ADPCM, and mono/stereo Microsoft ADPCM; read metadata | Write PCM/float/G.711, 1–8-channel IMA ADPCM, and mono/stereo Microsoft ADPCM with non-PCM `fmt ` extensions and `fact` counts; multichannel IMA uses WAVE_FORMAT_EXTENSIBLE; edit RIFF INFO while preserving audio, unknown chunks, and RF64 sizes | Microsoft ADPCM decodes bounded format-defined coefficient tables and encodes with the standard seven; broader source corpus and independent multichannel IMA interoperability coverage remain |
| FLAC | Native FLAC streaming decode with frame CRC, STREAMINFO MD5 verification, and sample seeking for seekable readers; Ogg-FLAC current and tested pre-1.1.1 legacy mapping decode, page CRC, terminal-granule verification, final-frame trimming, and chained links with per-link audio specifications; seekable Ogg-FLAC restart-and-scan sample seeking; Vorbis comments, raw metadata-block preservation, and typed PICTURE/CUESHEET/SEEKTABLE/APPLICATION reads | Native and Ogg-FLAC integer PCM 8/16/24/32-bit encoding; native verbatim/fixed-predictor Rice frames; metadata rewrite and CLI native/Ogg-FLAC output/tag edits | Broader independent Ogg-FLAC source corpus remains open |
| AIFF | Classic AIFF integer PCM at 1–32 valid bits with SSND offsets and block-alignment sizes; native text and typed `COMT`/`MARK`/`INST` metadata read/write | Integer PCM writer; FFmpeg encoder interoperability at 1–8 channels | Supported profile; McGill/AFsp corpus and generated cross-decoder coverage pass |
| AIFF-C / AIFC | Big-endian (`NONE`/`twos`) and little-endian (`sowt`) PCM, float, G.711, Apple IMA4, DWVW 2–32 bits, and G.726 decode at 16/24/32/40 kbit/s when explicit or found in `stocG726`; typed `SAXL` opaque payloads, metadata, `AESD`, ID3 compatibility | Integer PCM including `sowt`, float/G.711/IMA4/DWVW/G.726; typed metadata output; CLI `aifc_sowt`, `aifc_dwvw`, and `aifc_g726 --bitrate 16|24|32|40` | Partial: SAXL payloads are retained but not used for codec seeking; G.722/G.728/GSM await IPR review; ACE/MACE need complete clean-room algorithm references and independent vectors. Stereo DWVW full-container interoperability and broader corpus work remain open |
| AU / `.au` | Implemented profile: signed PCM 8/16/24/32-bit, IEEE float32/64, G.711 A-law/μ-law, and mono 8 kHz G.721/G.723 3-bit/5-bit ADPCM; bounded raw annotation with UTF-8 COMMENT mapping and audio-preserving metadata rewrite; CLI inspect, conversion, and COMMENT editing. Eight McGill PCM/float/G.711 profiles match FFmpeg sample-for-sample; two malformed McGill files are rejected | Same supported encodings; explicit `au_alaw`, `au_mulaw`, `au_g721`, `au_g723_3`, and `au_g723_5` output | AU code 24 G.722 remains gated pending IPR review. Other legacy fixed-point, emphasis/compressed, fragmented, and DSP/Music Kit codes need a defined decoding profile and appropriate vectors before implementation. The McGill AU sample index has no code-25/26 G.723 samples, so native corpus coverage remains open. Sun confirms low-bit-first G.723 packing; Zemer matches an isolated ITU-T G.191 reconstructed-signal reference with Annex A limiting on 4,096 codewords at each rate. FFmpeg/libsndfile PCM differs on those vectors |
| CAF (`.caf`) | CAF v1 signed PCM16/24/32 and float32/64 in both byte orders (packed/unpacked 24-bit), G.711 A/μ-law, Apple IMA4, `info` metadata, supported bitmap channel layouts, and audio-preserving metadata edits | Same tested profile; CLI `caf`, `caf_alaw`, `caf_mulaw`, and `caf_ima4` | Partial: AAC, ALAC, MACE, user-defined codecs, fractional sample rates, and custom per-channel layouts are unsupported; test external Apple/FFmpeg corpus interoperability before widening status |
| Headerless raw PCM | [x] Stream unsigned 8-bit, signed 16/24/32-bit, and float32/64 with explicit endianness; caller supplies sample rate and channel count | [x] Stream raw output through the shared PCM interfaces and CLI | Implemented in `zemer-raw-pcm`; rejects partial final frames |
| WavPack (`.wv`) | Supported for decoding and writing: streaming decode covers lossless PCM, IEEE float32, hybrid `.wvc` restoration, and native DSD modes; lossless integer PCM encoding supports 1–32 channels at 8/16/24/32 bits; hybrid integer PCM encoding writes standard-bitrate `.wv`+`.wvc` pairs; float32 preserves exact bits through uncompressed WVX; raw native DSD encoding supports 1–32 channels; custom rates and APEv2 text editing preserve non-text items | Official suite: 35 supported files decoded, 9 legacy files skipped, and 4 malformed files rejected; DSD has no hybrid `.wvc` mode | Clean-room specification path confirmed; implementation uses Rust `std` and Zemer crates only |
| MP3, AAC | MP3: MPEG-1/2/2.5 layers 1–3 decode with ID3v2, Xing/Info/LAME/VBRI and gapless trimming. AAC: AAC-LC, HE-AAC and HE-AAC v2 decode from mono to 7.1, from ADTS and from MP4/M4A files with edit-list and iTunes gapless trimming, plus raw frames from an AudioSpecificConfig. Both are in the CLI. Still open: seeking, ID3v1/APE tags at the end of MP3 files, free-format MP3, AAC Main/SSR/LTP and other object types, 960-sample frames, coupling channels and program-config-element layouts, MP4 writing | Encode with explicit profile/quality options (not started) | MP3 and the AAC-LC core are ported from Symphonia 0.5.5 under the MPL-2.0, and SBR/PS from the MIT-licensed aac-decoder 0.0.3, not clean-room; the crates keep their file headers and NOTICE records the attribution. Matches FFmpeg 6.1 on the fixtures in `tests/fixtures/mp3` and `tests/fixtures/aac`. |
| DTS Coherent Acoustics (`.dts`) | Inspect and decode DTS core; evaluate DTS-HD and embedded/container streams separately | Evaluate clean-room encoding scope and licensing before promising a writer | Core decoding is technically specified, but implementation is gated on IPR/legal review and rights-cleared independent test vectors. ETSI's Annex H test-vector table covers DTS-HD CMAF profiles, not core PCM conformance vectors. |
| Ogg with Vorbis / Opus | Vorbis has clean-room Float32 decode, chained links, terminal-granule checks, comment rewriting, and CLI inspect. Eight reference-encoder profiles cover 1–8 channels at 8–96 kHz; all match libsndfile PCM oracles over 12,347–30,017 frames. The separate Opus decoder (`zemer-opus`) decodes SILK, hybrid and CELT packets to 48 kHz Float32 for every channel mapping, with RFC 7845 pre-skip, output gain and granule trimming; all 12 RFC 8251 test vectors pass the RFC's `opus_compare` check for mono and stereo output, and every packet's final range matches the encoder's. Still open for Opus: output at 8–24 kHz, in-band FEC (LBRR) recovery for lost packets, packet-loss conformance tests, and encoding | Vorbis has experimental fixed-precision and target-bitrate Float32 encoders, plus CLI conversion/comment edits; both encoders model an adaptive 31-point Floor 1 spectral envelope. Standard WAVE masks map to Vorbis channel order. FFmpeg independently decodes synthetic target-rate streams for every channel count from 1–8 and stereo at 192 kHz; ffprobe confirms the declared durations. A 30-second public-domain music excerpt now has near-rate-matched libvorbis comparisons: Zemer measured RMS errors 0.00872/0.00289/0.00149 at 65.8/130.0/194.2 kbit/s versus 0.01950/0.00595/0.00331 for libvorbis at 62.5/125.9/191.3 kbit/s. A 148.2-second worldwide public-domain ambient recording encoded by Xiph libVorbis I 20070622 matches a full FFmpeg-derived 16-bit FLAC oracle; public-domain 3.174-second libVorbis percussion and full 176.587-second CC0 Für Elise recordings add transient and older-version coverage. A 148.2-second public-domain ambient recording also has rate-matched full-stream comparisons at 64/128/192 kbit/s; Zemer measured lower per-channel RMS sample error than FFmpeg 8.1/libvorbis at all three rates. Listening tests and perceptual evaluation remain open; short streams also exceed the nominal average rate because setup headers are large. Keep both codecs separate while sharing `zemer-ogg`; advertise Vorbis only after broader conformance |
| WMA and other legacy formats | Evaluate supported variants and dependencies | Encode only where clean-room scope and licensing permit | Evaluate separately |
| DSF (`.dsf`) | DSF 1.01 raw one-bit/eight-bit DSD decode and encode for mono through 5.1 at 2.8224/5.6448 MHz; reads common ID3v2.2/v2.3/v2.4 text and pictures and writes common ID3v2.4 text and pictures | CLI inspection, same-format copy with complete bounded ID3 retention, metadata edits that preserve opaque frames, and DSF↔native DSD WavPack transcoding without PCM; shared text and pictures survive DSF↔WavPack conversion | Supported for the implemented DSF 1.01 profile; ID3v2.2 compressed tags are ignored as specified. DSDIFF cannot represent pictures and drops them during cross-format conversion. |
| DSDIFF (`.dff`) | Read raw DSD across the full 1–65,535-channel `CHNL` range and compressed DST (up to 64 channels at DSD64/128/256) with optional frame CRC validation, title/artist, general and typed `COMT` comments, channel IDs, and typed markers | Write raw DSD or compressed DST with a clean-room first-order predictor and valid mode-0 bypass fallback; same-format metadata edits preserve audio, typed metadata, and unchanged/unknown chunks | Partial: all three full 300-frame `DST_02_02` vectors and the first 10 frames of every available ISO vector pass bit-exactly; the ISO archive omits `DST_05` vectors. Independent marker/DST interoperability coverage and patent/legal clearance remain open. |
| SACD DSD ISO | Evaluate TOC/area inspection and extraction of readable DSD tracks from user-supplied images | Image creation only if specification-based workflows and tests are practical | Deferred: no authorized normative Scarlet Book layout or test-image rights are established. Public Sony/Philips material is architectural, while SACD also uses content protection. Revisit only with a lawful sector/TOC specification and readable, authorized test images; no DRM circumvention. DST is a separate codec. |

Read and write are separate capabilities: a format may be readable before an
encoder is ready. Formats that depend on restricted, undocumented, or
platform-specific implementations may remain unsupported.

## 4. DSD and optical-disc audio

- DSF 1.01 raw one-bit/eight-bit DSD read/write for the implemented mono-to-5.1
  profile, common ID3 text mapping, audio-preserving metadata edits, and
  DSF/native DSD WavPack CLI transcoding are implemented.
  DSDIFF/DFF reads raw and compressed DST DSD and writes raw or compressed DST
  with mode-0 fallback; comments, markers, and audio-preserving metadata edits
  are supported. All available ISO vector prefixes pass at DSD64/128/256, and
  the three complete 300-frame `DST_02_02` sequences match their raw references.
  ID3v2.2
  compression is intentionally ignored because that tag version defines no
  compression scheme. DSF↔WavPack native DSD conversion preserves shared text
  and pictures; DSDIFF has no mapped picture field and drops artwork.
- Inspect SACD/DSD ISO navigation, stereo and multichannel areas, track
  boundaries, timing, and metadata only after normative documentation and
  fixture rights are established. The public Philips/Sony overview does not
  define the binary TOC/sector layout, and the Library of Congress notes that
  Scarlet Book access and implementation guidance are unclear. Any future
  extraction must stream readable, unencrypted content and reject protected or
  undocumented paths; see `docs-internal/REFERENCES.md`.
- Expand DST conformance coverage when additional lawfully distributable
  reference vectors become available; the three `DST_05` archive vectors are
  currently missing.
- Preserve track, index, timing, and channel information when exporting tracks
  or creating cue sheets.
- Keep PCM conversion from DSD explicit, since it is a signal-processing step
  with configurable filtering and rate choices.
- Leave encrypted, protected, or undocumented content out of scope unless a
  lawful, specification-based path is available.

## 5. CUE/BIN, ISO, and ZIP workflows

These are related tools, not interchangeable audio formats:

- **ZIP:** listing, CRC testing, safe extraction, and creation of stored and
  deflated archives with ZIP64 are implemented in `zemer-zip` and the CLI.
  Encrypted entries, other compression methods, and split archives remain
  unsupported.
- **CUE:** parse, validate, edit, and write track/index layouts and referenced
  file paths; report missing files and invalid offsets. The current WAVE/AUDIO
  split and create workflows are listed in FORMATS.md; other
  track types and disc-image layouts remain planned.
- **BIN/CUE:** inspection, extraction (audio to WAV, data to raw BIN, MODE1
  user data to ISO) and creation from WAV and ISO tracks are implemented. Still
  planned: EDC/ECC generation, a data-to-audio pregap on creation, MODE2 user
  data extraction, CD-TEXT, and interoperability checks with external tools.
- **ISO:** generic ISO 9660 inspection and safe extraction now support
  single-volume primary/Joliet images with non-interleaved files. Image
  creation from a directory (Level 1 primary names plus Joliet) is implemented.
  Rock Ridge, UDF, El Torito boot records, multi-volume images, and other
  filesystem extensions remain planned; SACD DSD ISO is separate and deferred pending public specifications
  and fixture rights.
- **NRG (Nero image):** evaluate image inspection, audio/mixed-mode track
  extraction, and conversion to supported layouts. Nero describes NRG as its
  proprietary image format for uses that include audio CDs and mixed-mode
  discs ([Nero manual](https://www.nero.com/eng/downloads/test-files/test-pdf.pdf));
  libcdio states its layout is undocumented and its interpretation inferred
  ([format documentation](https://libcdio.github.io/libcdio.html)). Do not
  implement from inferred third-party code; start only if reliable public
  format details and independently generated, rights-cleared test images are
  available. Treat image creation as a later, separately validated capability.
- **Useful combined workflows:** extract a ZIP that contains audio or disc
  files; package a completed CUE/BIN or ISO set into ZIP; create an ISO from an
  extracted directory; generate a CUE sheet alongside authored BIN track data;
  extract supported tracks from an image and convert them to supported audio
  formats.

A ZIP is a file archive, an ISO is a disc image, and CUE describes track layout.
There is no general byte-for-byte “ZIP to ISO/CUE” conversion. Zemer will offer
the valid steps between them (extract, inspect, arrange files or tracks, then
create the requested output) and will reject workflows that would silently
discard layout or audio information.

## 6. CLI, reliability, and platform support

- Keep the CLI optional and scriptable. Provide stable JSON for inspection,
  conversion, metadata, archive, and disc operations as those features land.
- Support batch workflows, useful progress for long operations, actionable
  errors, explicit overwrite behavior, and safe handling of partial outputs.
- Maintain Windows and Linux builds and tests. Review each dependency's license
  and build requirements before adding it.
- Add format conformance tests, original fixtures, parser fuzzing, and
  benchmarks for streaming and conversion paths as the implementation grows.
- Keep public documentation and the support matrix aligned with actual
  behavior; planned formats must never appear as supported prematurely.

## Current status

See [FORMATS.md](FORMATS.md) for implemented
formats and exact read/write support. WAVE/RF64, native FLAC, chained
Ogg-FLAC, DSF 1.01 raw one-bit and eight-bit DSD decoding/encoding for the declared profile,
DSF/native DSD WavPack CLI inspection and transcoding, DSDIFF audio-preserving
metadata edits, WAVE-backed CUE
splitting, CUE creation, BIN/CUE inspection, extraction and creation, ISO 9660
inspection, extraction and creation, ZIP archives, Ogg Opus decoding, MP3
decoding, AAC-LC/HE-AAC/HE-AAC v2 decoding from ADTS and MP4/M4A, and
common DSF ID3v2.3/v2.4 text-tag reads/writes are implemented. DSF↔WavPack artwork transfer is covered by CLI regression tests;
MP3/AAC seeking and the other gaps in their row, remaining codec profiles, and the disc-image gaps listed in
section 5 remain planned until code and tests land.
