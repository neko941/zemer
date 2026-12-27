# Contributing to Zemer

Thank you for helping. This page explains the rules every change follows and
what a new format needs before it is called supported.

## Clean-room rules

- Write formats from published specifications, papers and your own tests.
- Do not use proprietary application binaries as implementation sources, and do
  not copy or link GPL or LGPL code.
- Independent decoders such as FFmpeg, libsndfile or libFLAC may be used as
  test oracles: compare output, never copy code.
- Code taken from a permissively licensed project needs an explicit decision.
  It stays in its own crate under its own licence, keeps its file headers, and
  gets an entry in [`LICENSES/NOTICE`](LICENSES/NOTICE), with its licence
  text in [`LICENSES/`](LICENSES/). Today that covers Symphonia (MPL-2.0) in
  `crates/symphonia-core`, `crates/mp3` and `crates/aac`, aac-decoder (MIT) in
  `crates/sbr`, and the RFC 6716 reference code (BSD) in the Opus SILK decoder.
  New code in an MPL-2.0 crate is MPL-2.0 too, and code must not move from those
  crates into others.

## Where code goes

- Each container or codec lives in its own crate under `crates/` and depends on
  `zemer-core`.
- Decoder and encoder traits belong in `zemer-core`, sample types and
  sample-format conversion in `zemer-pcm`, sample-rate conversion in
  `zemer-resample`, filters in `zemer-filter`, loudness in `zemer-loudness`, and
  the shared tag model in `zemer-metadata`.
- `unsafe` code is allowed only in `crates/ffi`, the C interface. A change to one
  of its functions needs a new `ABI_VERSION`, and the same change in
  `include/zemer.h` and `python/zemer_ffi.py`.
- Format parsing and the mapping of its tags to shared metadata stay in the
  format crate.
- The `zemer` CLI only wires crates together. Its code is under
  `crates/zemer/src/cli/`, split into conversion, metadata editing and
  reporting.

## What a format needs

A format moves from planned to supported only when all of these land:

1. Readers or writers that stream in bounded blocks and reject malformed input
   with an error, never a panic.
2. Tests: unit tests in the crate, and integration tests in `tests/` that
   compare against an independent decoder or published test vectors.
3. Fixtures in `tests/fixtures/` with their source, licence and SHA-256 listed
   in [`tests/fixtures/README.md`](tests/fixtures/README.md). Large or
   non-redistributable corpora stay outside the repository and are used by
   tests marked `#[ignore]`.
4. Documentation: a section in [`docs/formats.rst`](docs/formats.rst), with
   its gaps added to that page's "Known gaps and open work" list, a row in the
   summary table in [`README.md`](README.md), and a page in [`docs/`](docs/).

The README and `docs/formats.rst` list only what is implemented and tested,
together with its known limits. Planned and missing work goes in the "Known gaps and
open work" section of `docs/formats.rst`.

## Dependencies

Before adding a dependency, record its licence and any platform or build
requirements, and keep the Linux and Windows CI jobs in step.

## Checks

Run these before you push. CI runs the same commands on Linux and Windows with
the latest stable Rust, and on Linux with the minimum supported Rust (1.85):

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

After a change to filters, resampling, loudness, WAVE, MIDI or the C interface,
also run the comparison with the Python libraries (Python 3.12 or later). It
prints a table and ends with `RESULT: PASS`:

```sh
python tests/scripts/compare_python.py
```

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/),
for example `feat(flac): seek with SEEKTABLE` or `fix(wav): reject short fact chunks`.
