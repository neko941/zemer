Design
======

Zemer separates format-independent audio data from format-specific parsers and
writers:

* ``zemer-pcm`` defines sample formats, audio specifications, PCM buffers, and
  sample-format conversion.
* ``zemer-resample`` provides streaming windowed-sinc sample-rate conversion
  over shared PCM blocks without depending on a file format.
* ``zemer-filter`` designs and runs filters on plain ``f64`` samples and depends
  on nothing. ``zemer-loudness`` builds on it and on ``zemer-resample`` to
  measure loudness and true peak.
* ``zemer-midi`` reads and writes MIDI files. They hold events and not audio, so
  it does not use the decoder traits.
* ``zemer-ffi`` is a thin C interface over the crates above and ``wav``, with a
  Python file that calls it. It holds all the ``unsafe`` code of the workspace.
* ``zemer-metadata`` defines format-independent tags and embedded-picture
  values shared by format crates.
* ``zemer-id3`` shares bounded ID3v2 text/picture parsing and rewriting between
  DSF and AIFF/AIFC containers.
* ``zemer-core`` defines streaming decoder/encoder traits, provides shared
  forward/inverse MDCT transforms, and re-exports the metadata and PCM types.
* ``g711`` contains format-independent A-law/μ-law sample conversion reused by
  WAVE, AIFF-C, AU and CAF.
* ``ogg`` validates Ogg page framing/CRC and exposes bounded packets; codec
  mapping rules remain in their own crates.
* ``wav`` implements RIFF/WAVE and ``aiff`` implements AIFF/AIFC on top of
  those shared interfaces.
* ``caf`` implements the CAF v1 container and reuses the shared G.711 and
  IMA4 packet codecs.
* ``dsf`` and ``dsdiff`` implement separate raw DSD container layouts on top
  of the shared packed-octet DSD interface.
* ``dst`` is the reusable compressed DSD frame codec used by ``dsdiff``; it
  does not depend on the DSDIFF container.
* ``flac`` decodes native FLAC frames and uses ``ogg`` for the Ogg-FLAC
  mapping, producing the same shared PCM and metadata types.
* ``cue`` parses and writes CUE sheet models without depending on a codec or
  audio container implementation.
* ``iso9660`` inspects generic ISO 9660 filesystems and streams file contents;
  it does not parse SACD DSD images.
* ``vorbis`` and ``opus`` decode their codecs from Ogg through ``ogg``.
* ``mp4`` reads the ISO base media container (MP4, M4A) and hands audio
  samples to a codec crate. ``aac`` decodes AAC from ADTS or from ``mp4``, and
  uses ``sbr`` for HE-AAC's spectral band replication and parametric stereo.
  ``mp3`` and ``aac`` share bit readers and transforms in ``symphonia-core``.

Format crates and codecs should remain independent when multiple containers
can carry the same audio encoding. For example, PCM can be used by WAV, AIFF,
and AU, while CUE describes track locations and metadata without decoding audio.

Sample-format conversion, resampling, channel mixing, and lossy encoding are
separate operations. Whole-file conversion composes a source decoder, shared
PCM blocks, and a target encoder. The current ``transcode`` helper copies
blocks only when input and output sample specifications match; resampling is
an explicit ``zemer-resample`` stage and channel mixing remains unimplemented.

Each format crate parses metadata from its own container and maps it to the
shared ``Metadata`` type. Format-specific structures such as FLAC STREAMINFO
remain in their format crate.
