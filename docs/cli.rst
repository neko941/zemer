Command-line use
================

Zemer includes an optional ``zemer`` executable. The format crates remain
usable independently and do not depend on the CLI.

Install the CLI from the public GitHub repository with Cargo (Rust must be
installed):

.. code-block:: console

   cargo install --git https://github.com/neko941/zemer.git --branch main --locked zemer

This installs ``zemer`` in Cargo's binary directory, usually ``~/.cargo/bin``.
Alternatively, run it from a source checkout with ``cargo run -p zemer --``.

Inspect a WAVE, AIFF/AIFC, AU, CAF, native FLAC, Ogg-FLAC, Ogg Vorbis, Ogg Opus,
MP3, AAC (ADTS or MP4/M4A), DSF, DSDIFF, WavPack, or explicitly described raw
PCM file:

.. code-block:: console

   cargo run -p zemer -- inspect input.wav
   cargo run -p zemer -- inspect input.aiff
   cargo run -p zemer -- inspect input.aifc
   cargo run -p zemer -- inspect input.au
   cargo run -p zemer -- inspect input.caf
   cargo run -p zemer -- inspect input.flac
   cargo run -p zemer -- inspect input.wv
   cargo run -p zemer -- inspect input.dsf
   cargo run -p zemer -- inspect input.dff
   cargo run -p zemer -- inspect input.opus
   cargo run -p zemer -- inspect input.m4a
   cargo run -p zemer -- inspect --input-format raw_s16le --sample-rate 44100 --channels 2 input.raw

For scripts and agents, request JSON:

.. code-block:: console

   cargo run -p zemer -- inspect --json input.wav
   cargo run -p zemer -- inspect --json input.aiff
   cargo run -p zemer -- inspect --json input.au
   cargo run -p zemer -- inspect --json input.caf
   cargo run -p zemer -- inspect --json input.flac
   cargo run -p zemer -- inspect --json input.wv
   cargo run -p zemer -- inspect --json input.dsf
   cargo run -p zemer -- inspect --json input.dff
   cargo run -p zemer -- inspect --json input.mp3
   cargo run -p zemer -- inspect --json input.aac
   cargo run -p zemer -- inspect --json input.m4a

The JSON report contains the detected format, a WAVE container (``riff`` or
``rf64``) or ``null`` for FLAC, sample rate, channel count, optional speaker
mask, decoded sample format, frame count, exact duration as a
frame-count/sample-rate fraction, and supported metadata. It streams audio in
bounded blocks to validate and count frames. ``speaker_mask`` is a numeric WAVE
mask or JSON ``null`` when no speaker mask was supplied.
For native DSD, JSON reports bit rate, octet-frame count, exact samples per
channel, duration as a sample-count/bit-rate fraction, and supported metadata.
Inspection streams the entire file to validate and count audio.

Convert any input that ``inspect`` reads to a supported target format. MP3,
AAC, Opus and Vorbis are decoded to Float32 first:

.. code-block:: console

   cargo run -p zemer -- convert --format pcm_i16 input.wav output.wav
   cargo run -p zemer -- convert --format pcm_i16 --output-sample-rate 48000 input.wav output-48k.wav
   cargo run -p zemer -- convert --format aiff input.wav output.aiff
   cargo run -p zemer -- convert --format aiff --valid-bits 12 input.wav output.aiff
   cargo run -p zemer -- convert --format aifc --valid-bits 12 input.wav output.aifc
   cargo run -p zemer -- convert --format aifc input.wav output.aifc
   cargo run -p zemer -- convert --format au input.wav output.au
   cargo run -p zemer -- convert --format au_mulaw input.wav output-mulaw.au
   cargo run -p zemer -- convert --format caf input.wav output.caf
   cargo run -p zemer -- convert --format caf_ima4 input.wav output-ima4.caf
   cargo run -p zemer -- convert --format aifc_alaw input.wav output-alaw.aifc
   cargo run -p zemer -- convert --format aifc_mulaw input.wav output-mulaw.aifc
   cargo run -p zemer -- convert --format aifc_ima4 input.wav output-ima4.aifc
   cargo run -p zemer -- convert --format aifc_g726 --bitrate 40 input-8khz.wav output-g726.aifc
   cargo run -p zemer -- convert --format aifc_dwvw input.wav output-dwvw.aifc
   cargo run -p zemer -- convert --format aifc_dwvw --valid-bits 12 input.wav output-dwvw12.aifc
   cargo run -p zemer -- convert --format pcm_i16 input.flac output.wav
   cargo run -p zemer -- convert --format pcm_i16 input.wv output.wav
   cargo run -p zemer -- convert --format flac input.m4a output.flac
   cargo run -p zemer -- convert --format wavpack input.wav output.wv
   cargo run -p zemer -- convert --format wavpack --input-format raw_s16le --sample-rate 44100 --channels 2 input.raw output.wv
   cargo run -p zemer -- convert --format raw_s24be input.wav output.raw
   cargo run -p zemer -- convert --format wavpack --bitrate 128 input.wav output.wv
   cargo run -p zemer -- convert --format vorbis --bitrate 128 input.wav output.oga
   cargo run -p zemer -- convert --format flac input.wav output.flac
   cargo run -p zemer -- convert --format ogg_flac input.wav output.oga
   cargo run -p zemer -- convert --format pcm_i16 --container rf64 input.wav large-output.wav
   cargo run -p zemer -- convert --format dsf input.wv output.dsf
   cargo run -p zemer -- convert --format dsdiff input.dsf output.dff
   cargo run -p zemer -- convert --format dsdiff_dst input.dsf output.dst.dff
   cargo run -p zemer -- convert --format wavpack input.dsf output.wv

WAVE output defaults to classic RIFF; choose RF64 explicitly when needed.
``--valid-bits`` is available only for AIFF/AIFC integer PCM output. Its value
must fit the selected PCM container (1–8 for 8-bit, 9–16 for 16-bit, 17–24
for 24-bit, or 25–32 for 32-bit); unused low bits are cleared. It is not valid
for AIFC float output or other formats. AIFC DWVW accepts 2–32 valid bits within
the selected PCM container.
``--bitrate`` is in kbit/s and accepts 24 through 9600 for Vorbis and
WavPack, or 16, 24, 32, or 40 for AIFC G.726. G.726 requires 8 kHz input and
encodes signed 16-bit PCM. With WavPack it writes a hybrid ``.wv`` file and a companion
``.wvc`` correction file. With Vorbis it selects the experimental per-packet
target-rate mode; sparse content can use fewer bits, and file headers raise
the average bitrate of short files. The effective minimum is profile-dependent:
Vorbis rejects targets that cannot fit the selected sample rate and channel
count's mandatory packet overhead. Its allocator optimizes unweighted spectral
squared error and is not perceptually tuned. JSON reports the WavPack correction
path when one is created.
WAVE output carries ``TITLE``, ``ARTIST``, ``ALBUM``, ``DATE``, ``GENRE``, and
``COMMENT`` tags; other source comments have no WAVE INFO mapping and are
omitted.

Raw PCM has no header. When reading it, provide ``--input-format``
(``raw_u8``, ``raw_s16le/be``, ``raw_s24le/be``, ``raw_s32le/be``,
``raw_f32le/be``, or ``raw_f64le/be``), ``--sample-rate``, and ``--channels``
together. Raw output uses the selected ``raw_*`` target format and preserves
the input rate and channel count. A partial final sample frame is rejected.
See :doc:`raw-pcm` for the complete format list.

The same command can explicitly select G.711 output in WAVE, AIFF-C, or AU:

.. code-block:: console

   cargo run -p zemer -- convert --format g711_alaw input.wav output-alaw.wav
   cargo run -p zemer -- convert --format g711_mulaw input.wav output-mulaw.wav
   cargo run -p zemer -- convert --format aifc_alaw input.wav output-alaw.aifc
   cargo run -p zemer -- convert --format aifc_mulaw input.wav output-mulaw.aifc
   cargo run -p zemer -- convert --format au_alaw input.wav output-alaw.au
   cargo run -p zemer -- convert --format au_mulaw input.wav output-mulaw.au

   cargo run -p zemer -- convert --format aifc_ima4 input.wav output-ima4.aifc
   cargo run -p zemer -- convert --format aifc_g726 --bitrate 40 input-8khz.wav output-g726.aifc

AU G.721 output is available for mono 8 kHz signed 16-bit input:

.. code-block:: console

   cargo run -p zemer -- convert --format au_g721 voice.wav voice-g721.au

The output file must not already exist. Conversion keeps the input sample rate
and channel count by default and carries text tags supported by both formats.
Use ``--output-sample-rate <Hz>`` to opt into streaming windowed-sinc
resampling; channel count and speaker mask remain unchanged. Resampling accepts
rate ratios up to 64:1. It does not remix channels.
Integer conversion rounds to the nearest sample without dithering. Float to
integer conversion fails for non-finite values or samples outside ``[-1, 1]``.
``--resample-filter sharp`` selects a longer filter that keeps more of the top
octave; ``smooth`` is the default.
Float input converted to native FLAC, Ogg-FLAC, or AIFF uses 24-bit integer
PCM; choose AIFC to preserve IEEE float samples.
G.711 output accepts the same explicit format choices and converts to 16-bit
PCM before companding. Its JSON report includes ``output_encoding``. With
``--json``, failures are JSON objects on stderr with a stable ``kind`` field
and the process exits with status 2.

Native DSD conversion copies packed one-bit octets directly between DSF,
DSDIFF, and native DSD WavPack streams; it does not decode through PCM.
Conversion preserves the DSD rate, channel IDs, supported text metadata, and
exact DSF sample count. DSDIFF stores complete octets and cannot represent a
partial final octet. ``--format dsdiff`` writes raw DSDIFF; ``--format
dsdiff_dst`` writes compressed DST frames when the first-order predictor
reduces the frame and uses the specified mode-0 bypass otherwise. The CLI
does not convert between DSD and PCM.

Loudness, filters and MIDI
--------------------------

.. code-block:: console

   zemer loudness --json input.wav
   zemer filter --high-pass 80 --order 4 --json input.wav output.wav
   zemer inspect --json song.mid

``loudness`` reports integrated, highest momentary and highest short-term
loudness in LUFS and the true peak in dBTP, with ``null`` in JSON for silence.
``filter`` takes one of ``--low-pass <Hz>``, ``--high-pass <Hz>`` and
``--band-pass <low Hz> <high Hz>`` with an optional ``--order`` (2 unless given)
and writes a new 32-bit float WAVE file. See :doc:`loudness` and :doc:`midi`.

Metadata editing
----------------

Update RIFF INFO tags and BWF ``bext`` fields in WAVE, NAME/AUTH/(c)/ANNO and ID3 text in AIFF/AIFC, AU
COMMENT annotations, DSF ID3 text frames, DSDIFF title/artist/general comments,
Vorbis comments in native
FLAC or Ogg-FLAC, or APEv2 text items in WavPack while preserving tags that are
not named. DSF edits retain artwork and opaque ID3 frames and copy the DSD
payload unchanged. DSDIFF edits copy audio, markers, typed comments, and
unchanged or unknown chunks byte-for-byte. Repeated ``--set`` options
for one key replace its existing
values with the provided repeated values. ``--remove`` removes all values for a
key. The output file must not already exist. Metadata edits do not decode or
re-encode audio; Ogg-FLAC packets are repaginated while their encoded packet
bytes stay identical. AIFF/AIFC metadata edits retain unknown chunks, while
audio conversion writes a new container and omits source-only unknown chunks.

.. code-block:: console

   zemer metadata edit --set "TITLE=New title" --set "ARTIST=Artist" --remove COMMENT input.flac updated.flac --json
   zemer metadata edit --set "TITLE=New title" input.wav updated.wav --json
   zemer metadata edit --bext-description "Final mix" --bext-originator "Studio" --bext-time-reference 12345 input.wav updated.wav --json
   zemer metadata edit --set "TITLE=New title" input.aiff updated.aiff --json
   zemer metadata edit --set "COMMENT=New note" input.au updated.au --json
   zemer metadata edit --set "TITLE=New title" input.caf updated.caf --json
   zemer metadata edit --set "TITLE=New title" input.dsf updated.dsf --json
   zemer metadata edit --set "TITLE=New title" input.dff updated.dff --json
   zemer metadata edit --set "TITLE=New title" input.wv updated.wv --json
   zemer metadata edit --set "TITLE=New title" input.oga updated.oga --json

AU maps only COMMENT into its annotation. If the comment stays unchanged, the
original annotation bytes are retained. CAF edits preserve encoded audio packets and metadata chunks other than the replaced ``info`` chunk. FLAC keys may use printable ASCII other than ``=``; WAVE supports TITLE,
ARTIST, ALBUM, DATE, GENRE, and COMMENT through RIFF INFO. WAVE BWF fields can
be set with ``--bext-description`` (256 ASCII bytes), ``--bext-originator`` and
``--bext-originator-reference`` (32 bytes each), ``--bext-origination-date``
(10 bytes), ``--bext-origination-time`` (8 bytes), ``--bext-time-reference``
(unsigned 64-bit sample count), ``--bext-version`` (unsigned 16-bit value),
``--bext-coding-history`` (ASCII), ``--bext-umid-hex`` (128 hex digits), and
``--bext-reserved-hex`` (380 hex digits). Unspecified fields are preserved;
if the input has no ``bext`` chunk, one is added.
AIFF/AIFC native
chunks support ASCII TITLE, ARTIST, and COMMENT, while the non-standard ID3
chunk supports common UTF-8 ID3 text and APIC/PIC picture mapping. DSF writes ID3v2.4 UTF-8 text and APIC pictures; text edits preserve existing pictures and opaque frames. DSDIFF title, artist, and
comment text is printable ASCII. WAVE edits preserve unrecognized
chunks and INFO subchunks. WavPack edits retain binary, external, and reserved
APEv2 items and any trailing ID3v1 bytes. If editing fails, the partial output
file created by the command is removed.

CUE/WAV workflows
-----------------

Split a CUE sheet that references WAVE files into numbered WAV tracks. The
destination directory must not already exist; the command also writes a CUE
sheet for the generated tracks, preserving track titles, performers, and
indexes.

.. code-block:: console

   zemer cue split --json album.cue album-tracks

Create a CUE sheet for one or more WAV tracks. File paths are stored relative
to the output CUE file, and the output file must not already exist.

.. code-block:: console

   zemer cue create --json album.cue track-01.wav track-02.wav

This workflow currently accepts UTF-8 or Shift-JIS CUE text, WAVE file entries,
and AUDIO tracks. Track boundaries must map exactly to sample frames; the
command errors rather than rounding timestamps. It reads and writes audio
through Zemer's WAVE crate.

ISO 9660 images
---------------

Inspect an image and list its files, or extract them into a new directory:

.. code-block:: console

   zemer iso inspect --json album.iso
   zemer iso extract album.iso extracted-album
   zemer iso create --volume-id "My Album" album.iso album-folder

The reader uses 2048-byte logical blocks and selects a Joliet supplementary
volume when present, otherwise the primary volume. It supports one volume and
does not handle interleaved filesystems. Extraction rejects unsafe or
case-colliding paths and requires the destination directory not to exist.
This is generic ISO 9660 filesystem support; SACD DSD ISO parsing is separate.
``create`` builds an image from a directory with a Joliet tree unless
``--no-joliet`` is given; see :doc:`iso9660`.

BIN/CUE images
--------------

.. code-block:: console

   zemer bincue inspect --json game.cue
   zemer bincue extract game.cue game-tracks
   zemer bincue create disc.cue data.iso "01 - Song.wav"

``extract`` writes WAVE files for audio tracks, raw ``.bin`` files for data
tracks, and ``.iso`` files for MODE1 user data into a new directory. See
:doc:`cue` for the accepted inputs.

ZIP archives
------------

.. code-block:: console

   zemer zip list --json collection.zip
   zemer zip test collection.zip
   zemer zip extract collection.zip collection
   zemer zip create collection.zip album-folder notes.txt

See :doc:`zip` for the supported methods and extraction safeguards.
