# Zemer

<p align="center">
  <a href="#supported-platforms"><img alt="Windows" src="https://img.shields.io/badge/Windows-supported-blue.svg" /></a>
  <a href="#supported-platforms"><img alt="Linux" src="https://img.shields.io/badge/Linux-supported-blue.svg" /></a>
  <a href="#command-line-tool"><img alt="Agent-friendly CLI" src="https://img.shields.io/badge/CLI-agent--friendly-blueviolet.svg" /></a>
  <a href="https://github.com/neko941/zemer/tags"><img alt="Version" src="https://img.shields.io/github/v/tag/neko941/zemer?sort=semver&amp;label=version" /></a>
</p>

Zemer is a Rust toolkit for reading, writing, inspecting and converting music
files, with a command-line tool for scripts and agents. It runs on Windows and
Linux.

- **Modular.** Shared audio types live apart from the format crates, so an
  application depends only on the formats it needs.
- **Streaming.** Decoders and encoders work in bounded blocks, so large files
  never have to fit in memory.
- **Careful with your files.** Metadata edits keep the encoded audio untouched,
  conversions never overwrite an existing file, and archive and disc
  extraction rejects unsafe paths.
- **Pure Rust, mostly clean-room.** There are no C libraries or system codecs
  underneath. Most formats are written from published specifications and
  checked with original tests and independent decoders. Proprietary binaries
  are not used as sources, and GPL code is not copied or linked. A few parts
  are ported from other open-source code; [Where the code comes
  from](#where-the-code-comes-from) lists them.
- **Headless.** Zemer has no playback, audio device or GUI code. The library
  works on files and streams, and the CLI reads and writes files.

## Supported formats

| Format | Read | Write | Status |
|---|:---:|:---:|---|
| WAVE and RF64: PCM, float, G.711, IMA and Microsoft ADPCM | ✓ | ✓ | Supported |
| AIFF | ✓ | ✓ | Supported |
| AIFF-C: PCM, float, G.711, IMA4, DWVW, G.726 | ✓ | ✓ | Partial |
| Sun/NeXT AU: PCM, float, G.711, G.721, G.723 | ✓ | ✓ | Partial |
| Core Audio Format (CAF): PCM, float, G.711, IMA4 | ✓ | ✓ | Partial |
| FLAC, native and in Ogg | ✓ | ✓ | Supported |
| Ogg Vorbis | ✓ | ✓ | Experimental |
| Ogg Opus: SILK, hybrid and CELT | ✓ | | Supported |
| MP3: MPEG-1, 2 and 2.5, layers 1 to 3 | ✓ | | Supported |
| AAC-LC, HE-AAC and HE-AAC v2, in ADTS and MP4/M4A, up to 7.1 | ✓ | | Supported |
| WavPack: PCM, float, hybrid, DSD | ✓ | ✓ | Supported |
| DSF | ✓ | ✓ | Supported |
| DSDIFF, raw and DST-compressed | ✓ | ✓ | Partial |
| Headerless raw PCM | ✓ | ✓ | Supported |
| CUE sheets | ✓ | ✓ | Supported |
| BIN/CUE disc images | ✓ | ✓ | Supported |
| ISO 9660 images, with Joliet | ✓ | ✓ | Supported |
| ZIP archives, stored and deflated, with ZIP64 | ✓ | ✓ | Supported |
| Standard MIDI Files, formats 0 to 2 | ✓ | ✓ | Supported |

Partial means the listed profiles work and some others of the format do not.
The [format support page](docs/formats.rst) in the docs gives the details for
every format: profiles, metadata, how each one was checked, and what is not
offered yet.

## Command-line tool

Install the `zemer` command from the `main` branch (Rust 1.85 or later):

```sh
cargo install --git https://github.com/neko941/zemer.git --branch main --locked zemer
```

Inspect a file, as text or as JSON:

```sh
zemer inspect song.flac
zemer inspect --json song.m4a
```

Convert between formats. The source sample rate and channel layout are kept
unless you ask for resampling:

```sh
zemer convert --format pcm_i16 song.m4a song.wav
zemer convert --format flac --output-sample-rate 48000 input.wav output.flac
zemer convert --format vorbis --bitrate 192 input.wav output.ogg
zemer convert --format dsdiff_dst input.dsf output.dff
```

Measure loudness and true peak (ITU-R BS.1770), filter audio, and inspect MIDI
files:

```sh
zemer loudness song.flac
zemer filter --high-pass 80 input.wav output.wav
zemer inspect song.mid
```

Edit tags without touching the encoded audio:

```sh
zemer metadata edit --set "TITLE=New title" --remove COMMENT input.flac updated.flac
```

Work with cue sheets, disc images and archives:

```sh
zemer cue split album.cue album-tracks
zemer bincue extract game.cue game-tracks
zemer iso create --volume-id "My Album" album.iso album-folder
zemer zip extract collection.zip collection
```

With `--json`, reports go to stdout and errors go to stderr as a JSON object
with a non-zero exit status, so any agent or script that runs shell commands
can use the tool. The [command-line guide](docs/cli.rst) lists every command,
output format and option.

## Library

Each format is its own crate. Zemer is not on crates.io yet, so depend on the
crates you need from Git:

```toml
[dependencies]
zemer-core = { git = "https://github.com/neko941/zemer" }
wav = { package = "zemer-wav", git = "https://github.com/neko941/zemer" }
```

Decoders implement `AudioDecoder` from `zemer-core` and return interleaved PCM
blocks:

```rust,no_run
use std::fs::File;
use zemer_core::AudioDecoder;
use wav::WavDecoder;

let mut decoder = WavDecoder::new(File::open("input.wav")?)?;
while let Some(block) = decoder.read_frames(4096)? {
    // Pass each PCM block to a DSP step or an encoder.
    println!("{} frames", block.frames());
}
# Ok::<(), zemer_core::AudioError>(())
```

Python and C programs can call the filters, resampler, loudness meter, WAVE and
MIDI code through [`crates/ffi`](crates/ffi/); see the
[C and Python page](docs/python.rst).

### Workspace crates

Apart from the `zemer` command-line tool, each package name is `zemer-`
followed by the crate name shown, such as `zemer-wav`; use that name in
`Cargo.toml`.

| Crate | Import as | Purpose |
|---|---|---|
| [`core`](crates/core/) | `zemer_core` | Decoder and encoder traits, audio specs, errors, MDCT transforms |
| [`pcm`](crates/pcm/) | `zemer_pcm` | PCM sample formats, buffers and conversion |
| [`dsd`](crates/dsd/) | `zemer_dsd` | Native DSD buffers and stream specification |
| [`metadata`](crates/metadata/) | `zemer_metadata` | Format-independent tags and embedded pictures |
| [`resample`](crates/resample/) | `zemer_resample` | Streaming windowed-sinc sample-rate conversion, with a sharper setting |
| [`filter`](crates/filter/) | `filter` | Butterworth filters, zero-phase filtering and FFT convolution |
| [`loudness`](crates/loudness/) | `loudness` | Loudness and true peak after ITU-R BS.1770 |
| [`midi`](crates/midi/) | `midi` | Standard MIDI Files and tempo maps |
| [`ffi`](crates/ffi/) | | Shared library with a C interface, and its Python file |
| [`wav`](crates/wav/) | `wav` | RIFF/WAVE and RF64 |
| [`aiff`](crates/aiff/) | `aiff` | AIFF and AIFF-C |
| [`au`](crates/au/) | `au` | Sun/NeXT AU |
| [`caf`](crates/caf/) | `caf` | Core Audio Format |
| [`raw-pcm`](crates/raw-pcm/) | `raw_pcm` | Headerless PCM |
| [`flac`](crates/flac/) | `flac` | Native FLAC and Ogg-FLAC |
| [`ogg`](crates/ogg/) | `ogg` | Ogg page and packet reader and writer |
| [`vorbis`](crates/vorbis/) | `vorbis` | Ogg Vorbis |
| [`opus`](crates/opus/) | `opus` | Ogg Opus |
| [`mp3`](crates/mp3/) | `mp3` | MPEG audio layers 1 to 3 (MPL-2.0) |
| [`aac`](crates/aac/) | `aac` | AAC-LC, HE-AAC and HE-AAC v2 in ADTS and MP4 (MPL-2.0) |
| [`sbr`](crates/sbr/) | `sbr` | Spectral band replication and parametric stereo for HE-AAC (MIT) |
| [`mp4`](crates/mp4/) | `mp4` | MP4 and M4A container reader |
| [`symphonia-core`](crates/symphonia-core/) | `symphonia_core` | Bit readers, codebooks and IMDCT shared by MP3 and AAC (MPL-2.0) |
| [`wavpack`](crates/wavpack/) | `wavpack` | WavPack PCM, float, hybrid and DSD |
| [`dsf`](crates/dsf/) | `dsf` | DSF |
| [`dsdiff`](crates/dsdiff/) | `dsdiff` | DSDIFF |
| [`dst`](crates/dst/) | `dst` | DST decoder and encoder for DSDIFF |
| [`g711`](crates/g711/) | `g711` | G.711 A-law and μ-law |
| [`g726`](crates/g726/) | `g726` | G.726 ADPCM, also used for G.721 and G.723 |
| [`ima-adpcm`](crates/ima-adpcm/) | `ima_adpcm` | IMA ADPCM and Apple IMA4 |
| [`ms-adpcm`](crates/ms-adpcm/) | `zemer_ms_adpcm` | Microsoft ADPCM |
| [`dwvw`](crates/dwvw/) | `dwvw` | DWVW |
| [`id3`](crates/id3/) | `id3` | ID3v2 text and pictures |
| [`cue`](crates/cue/) | `cue` | CUE sheets, including BIN/CUE layouts |
| [`iso9660`](crates/iso9660/) | `iso9660` | ISO 9660 and Joliet images |
| [`zip`](crates/zip/) | `zip` | ZIP archives |
| [`zemer`](crates/zemer/) | | The `zemer` command-line tool |

Integration tests and their fixtures live in [`tests/`](tests/); unit tests
stay with their crate.

## Documentation

The user guide in [`docs/`](docs/) is built with Sphinx and configured for Read
the Docs (`.readthedocs.yaml`). It has a page for each format, the command-line
reference and the library API.

## Supported platforms

Windows and Linux are supported, and CI tests both. The minimum supported Rust
version is 1.85.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs these checks on Linux and Windows with the latest stable Rust, and on
Linux with Rust 1.85. It also compares filters, loudness, resampling, WAVE and
MIDI with the Python libraries people use for them
(`python tests/scripts/compare_python.py`). See [CONTRIBUTING.md](CONTRIBUTING.md) for the
clean-room rules and what a new format needs.

## Where the code comes from

Most of Zemer is original code written from public specifications. These parts
are ported from other projects and keep their original licences:

| Part | Source | Licence |
|---|---|---|
| `crates/mp3`, `crates/aac` (AAC-LC) and `crates/symphonia-core` | [Symphonia](https://github.com/pdeljanov/Symphonia) 0.5.5 | MPL-2.0 |
| `crates/sbr` (HE-AAC SBR and parametric stereo) | [aac-decoder](https://crates.io/crates/aac-decoder) 0.0.3 | MIT |
| The Opus SILK decoder in `crates/opus` | Reference code published with RFC 6716 | BSD |

The MPL applies file by file, so the rest of Zemer keeps its licence, but
anyone distributing a build that includes the MPL crates must make the source
of those files available.

## License

Zemer is licensed under either the [MIT license](LICENSES/MIT.txt) or the
[Apache License 2.0](LICENSES/Apache-2.0.txt), at your option, apart from the
ported parts listed above. Every licence text is in [`LICENSES/`](LICENSES/):
[`MPL-2.0.txt`](LICENSES/MPL-2.0.txt) for the Symphonia ports,
[`MIT-aac-decoder.txt`](LICENSES/MIT-aac-decoder.txt) for `crates/sbr`, and
[`NOTICE`](LICENSES/NOTICE) for the attributions and the RFC 6716 BSD notice.
