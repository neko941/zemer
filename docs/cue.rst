CUE sheets
==========

The ``cue`` crate implements its WAVE/AUDIO CUE parser, model, and writer in
Rust separately from the WAV crate. It does not use an external CUE parser.
The optional CLI connects WAVE audio to CUE track boundaries:

.. code-block:: console

   zemer cue split album.cue album-tracks
   zemer cue create album.cue track-01.wav track-02.wav

``split`` reads CUE-referenced WAVE files and writes one numbered WAVE file per
audio track, plus a CUE sheet for those outputs. It copies decoded sample
values at the original sample format and rate. Existing destination directories
and files are preserved; the command requires a new destination directory.
Output filenames sanitize unsafe characters and truncate long titles to 200
UTF-8 bytes. The complete title remains in the generated CUE sheet and in the
WAVE INFO metadata when it fits the WAVE metadata size limit.

``create`` accepts one or more WAVE tracks and writes a CUE file whose file
references are relative to the CUE file. Track titles and performers are read
from RIFF INFO tags when present; otherwise the file name supplies the title.
The output CUE file must not already exist.

The ``split`` and ``create`` workflow accepts UTF-8 or Shift-JIS text,
``FILE ... WAVE``, and ``TRACK ... AUDIO`` entries. CUE positions use 75 frames per second. A position
must land exactly on a PCM sample frame; Zemer reports an error instead of
rounding. This workflow does not decode non-WAV files or non-audio disc tracks;
BIN/CUE images are handled by the commands below. CUE inputs are limited to 16 MiB; the CLI enforces this
limit before reading the complete sheet. Use ``CUEFile::to_cue_string()`` to
serialize a model with validation for line breaks, timestamp ranges, and track
references.

BIN/CUE disc images
-------------------

``DiscSheet`` reads CUE sheets for disc images: ``BINARY``, ``MOTOROLA``,
``WAVE``, ``AIFF`` and ``MP3`` file types and ``AUDIO``, ``CDG``,
``MODE1/2048``, ``MODE1/2352``, ``MODE2/2048``, ``MODE2/2324``,
``MODE2/2336`` and ``MODE2/2352`` tracks. ``layout`` maps each track to a byte
range of its file using that track's sector size.

.. code-block:: console

   zemer bincue inspect [--json] image.cue
   zemer bincue extract [--json] image.cue new-output-directory
   zemer bincue create [--json] output.cue track.wav-or-track.iso...

``extract`` writes each audio track as a 44.1 kHz 16-bit stereo WAVE file
(byte-swapping ``MOTOROLA`` files), each data track as a raw ``.bin`` file,
and the 2048-byte user data of ``MODE1/2352`` and ``MODE1/2048`` tracks as an
``.iso`` file, plus a CUE sheet that keeps flags, ISRC codes, gaps and
indexes. ``create`` writes one ``.bin`` per input: WAVE inputs must be 44.1 kHz
16-bit stereo and are padded to whole 2352-byte sectors; ISO inputs must be a
multiple of 2048 bytes and become ``MODE1/2048`` tracks. Created images carry
no EDC/ECC and no pregap between data and audio tracks.
