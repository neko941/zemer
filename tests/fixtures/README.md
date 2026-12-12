# Generated audio fixtures

## WAVE Microsoft ADPCM interoperability

`tests/wav_ms_adpcm_interop.rs` generates distinct 44.1-kHz mono and stereo
PCM inputs, encodes each with Zemer and FFmpeg, and compares the decoded PCM
sample-for-sample in both directions. The 1,203-frame inputs exercise partial
final blocks: FFmpeg's raw decoder output can include padded samples beyond the
WAVE `fact` count, so the test compares the declared-length prefix. Zemer trims
to `fact`. No external audio files are bundled. It requires FFmpeg with the
Microsoft ADPCM encoder and decoder; set `ZEMER_FFMPEG` if FFmpeg is not on
`PATH`:

```sh
ZEMER_FFMPEG=ffmpeg cargo test --test wav_ms_adpcm_interop \
  microsoft_adpcm_interoperates_with_ffmpeg_in_mono_and_stereo -- --ignored --exact
```

## AIFF instrument metadata

`crates/aiff/src/instrument.rs` includes the 20-byte `INST` payload shown in
Jacob Vosmaer's description of a Typhoon-generated AIFF. It exercises a real
sampler's full velocity range (`lowVelocity = 0`, `highVelocity = 127`). The
AIFF specification states a nominal low velocity of 1, so Zemer accepts zero
as a compatibility value and preserves it during AIFF/AIFC conversion. The
test uses only the short metadata vector; it does not include the linked audio
sample or implementation source.
Source: <https://blog.jacobvosmaer.nl/0042-akwf-tx16w/>.

`ogg-flac-granule-trim.oga` contains a generated 512-frame, 44.1 kHz, mono
16-bit sine wave. The native FLAC stream was encoded with the host's
`libsndfile` 1.x FLAC encoder, then wrapped according to Xiph's Ogg-FLAC 1.0
mapping; the EOS granule is last-sample index 508 and the Ogg page CRC is
recomputed.

`ogg-flac-granule-oracle.pcm` is the full 512-frame little-endian signed
16-bit PCM output from libsndfile decoding that native FLAC stream. Tests
compare the Ogg-FLAC decoder's 509 output frames with the corresponding oracle
prefix. Both files contain synthetic signal data and are generated for Zemer;
no third-party audio recording or implementation code is included.

Eight additional Ogg-FLAC fixtures were encoded by FFmpeg 8.1 using
`-c:a flac -compression_level 8 -page_duration 50000 -f ogg`. They contain
only deterministic synthetic samples; tests regenerate each source and compare
every decoded value. Profiles include stereo 16-bit at 48 kHz, 5.1 24-bit at
96 kHz, and 7.1 24-bit at 192 kHz, plus 3-, 4-, 5-, and 7-channel 24-bit at
44.1 kHz. The first five interleaved samples are the signed extrema, `-1`, `0`,
and `1`; subsequent values use deterministic integer formulas. The 5.1 and
7.1 fixtures include packets continued across Ogg pages.

| Fixture | Frames | Channels | Depth | Ogg pages | Fixture SHA-256 | PCM SHA-256 |
|---|---:|---:|---:|---:|---|---|
| `ogg-flac-ffmpeg.oga` | 24,000 | 1 | 24-bit | 8 | `f38a9fdfd7e9530112ebc307d464b7437949915982ba03f69525eaec8f08ee57` | `c53c6281ad5e4ca7e641ef8edf94681ebd7aad848db8073eed8adebb9b38c5e4` |
| `ogg-flac-ffmpeg-stereo-s16.oga` | 8,197 | 2 | 16-bit | 4 | `16e4b5b296fd977c1d0aca7445237b0d98027269192430fc05acc95cd9ccb3bb` | `10af31cad03d5da3a25702bca6adb99aa0001b9f585dd8ab8a0a42ba51a0d9a0` |
| `ogg-flac-ffmpeg-5_1-s24.oga` | 8,197 | 6 | 24-bit | 6 | `60a4576ebe3851e2e0cc2dce2941ac54c5b4ec3dbb1608da0da450feca131fc1` | `2a3e9744d61b18e472c24e12360c142718aaea22712dfabfd8ba68cc81413a8b` |
| `ogg-flac-ffmpeg-7_1-s24-192k.oga` | 8,197 | 8 | 24-bit | 5 | `CC8F71A8F8B123BB301659023AE8EB22F140DC246885381421AE5616B4371C12` | `7EB9567A3543F388E1ED119223C36552EAB78C3C6D49F839D70275AC1C787739` |
| `ogg-flac-ffmpeg-3ch-s24.oga` | 8,197 | 3 | 24-bit | 4 | `def18da34cd595d967de373a4ac604682af6d1fd5fec58f387268ac86a065da3` | `223b8a226cc2b3ace800e8c0e245a6bd0c072db26bd455366bee757320a37302` |
| `ogg-flac-ffmpeg-4ch-s24.oga` | 8,197 | 4 | 24-bit | 4 | `da64dfca27698da4ecfea43bf8dc055f2fe90aeb4a3884b976872f929892d464` | `49d8a568db93ab4296c703043c771329f30dddf2f2cc54f2df9f7dc3a0e25b83` |
| `ogg-flac-ffmpeg-5ch-s24.oga` | 8,197 | 5 | 24-bit | 4 | `a5c244cb2267a9b2d7aa481cf32b5eb948034199c7b4e710d60e0575251221eb` | `6c572514e2d663fd28bc64f5eae70c49420b51f456ee8ab97f1570faf380498b` |
| `ogg-flac-ffmpeg-7ch-s24.oga` | 8,197 | 7 | 24-bit | 6 | `152e9bc19e235783c04c9c9ad17de35bbb308236919b5ca44ad66c427cafd947` | `bd6c21521756627cbf7deef1c3b2a97f4cf046887c5eba15a1e58c9dd2f286d7` |

Each PCM SHA-256 is independently reproduced by FFmpeg decoding. FFmpeg is
used only to create the synthetic interoperability fixtures; no FFmpeg code
or runtime dependency is included.

The ignored test `zemer_ogg_flac_encodings_decode_exactly_with_ffmpeg` checks
Zemer-generated Ogg-FLAC at 8-bit mono/8 kHz, 16-bit stereo/48 kHz, 24-bit
5.1/96 kHz, and 32-bit 7.1/192 kHz. Set `ZEMER_FFMPEG` to the FFmpeg binary
and run `cargo test --test ogg_flac_interop
zemer_ogg_flac_encodings_decode_exactly_with_ffmpeg -- --ignored --exact`.
The test compares the decoded PCM bytes with the original encoder input.

## Ogg Vorbis reference profiles

The ``vorbis/`` fixtures were encoded by libvorbisenc through libsndfile 1.2.2
and decoded to Float32 PCM oracles by libsndfile. They contain deterministic
synthetic tones plus seeded low-level noise, with distinct frequencies per
channel. The normal ``tests/vorbis_interop.rs`` suite compares every decoded
sample against the oracle with a maximum absolute error below 0.002; no
external codec library is used by Zemer or required by CI.
The integration suite also flips one bit in each byte of the independent
44.1-kHz stereo setup header and asserts the parser never panics.

| Sample rate | Channels | Frames | Ogg SHA-256 | PCM oracle SHA-256 |
|---:|---:|---:|---|---|
| 8 kHz | 1 | 12,347 | ``e094c14410706bc0215cdfa8cd7cf9c7ca770b765e73b9578fbefb9c8435e340`` | ``5fbdd31396af7852870741752bdf9d1cc56015e3d76a2e520bd002b8be2b28`` |
| 44.1 kHz | 2 | 12,347 | ``facf7e729f6d4cd50ed283ca4a2924d96c5f4f2c2a5e788f6456101d5943a480`` | ``1bcf85bb5ec4582f794ff97299747cc3afaf0a3ce612de49cf7ad6a91bb04d51`` |
| 32 kHz | 3 | 12,347 | ``b5b3b00e88ec1efbc715c97e83b3271400ba38467a5d70862da4a150200fcdab`` | ``d0e725ead42e93057b67d2f5e716c125721e3de972d803af89298cb46800e77b`` |
| 48 kHz | 6 | 12,347 | ``57c4a0002098353644855ffac9b3d17ac9894266200cbb1bdc9419f567496968`` | ``48a4884fcea56f24a2d26dc326e908bdbb9c336cbdd0601375eaa6927b599b90`` |
| 44.1 kHz | 7 | 12,347 | ``e3b064adca1eaf3aabf125d8e7f3e51682605b5ae4b2103139f9a8c91bda6725`` | ``ebfacac60ebae281b99f6f58ca5b2fd868fd21d1663aa6ae17c79365faff6104`` |
| 96 kHz | 8 | 12,347 | ``7d35aa211a4a90db9efb22f006154b84054d16642a9cd45e8acdb8db74616ee9`` | ``a1cf0d54d2d0001813805cf68b593da8a00c04de9503ac9bbddab40a3270bbb7`` |

The seven-channel input was encoded by FFmpeg 8.1 using its libvorbis encoder;
libsndfile 1.2.2 independently decoded the complete stream to its oracle.

`libsndfile-192000-2.ogg` adds 12,347 stereo frames at 192 kHz, written by
libsndfile 1.2.2's Ogg/Vorbis encoder from distinct 18,137-Hz and 67,021-Hz
tones. FFmpeg 4.2.2's native Vorbis decoder produced the paired Float32 oracle;
CI compares every sample within 0.002. The Ogg SHA-256 is
``c578feec7ee2a7dec9c0ddda90b5f62726833d9e096bf31433b7f21e195a6da2`` and the
oracle SHA-256 is ``30716604a95e0eeaf24781ed2d639640723303722c158d52a7668dc7d7bdbee5``.

Two extra reference streams were encoded with `oggenc` from vorbis-tools
1.4.2/libVorbis 1.3.7. They use distinct channel tones, harmonics, and short
transients, covering channel counts missing from the initial libvorbisenc
profiles. `libsndfile` decoded each stream to a Float32 oracle; normal CI
compares every sample within 0.002.

| Sample rate | Channels | Frames | Ogg SHA-256 | PCM oracle SHA-256 |
|---:|---:|---:|---|---|
| 22.05 kHz | 4 | 18,211 | ``fc4597e4840795902122f8bd46332a31d178952671da977f00d4bc4b1f6044a5`` | ``b15f548bcbb580fd51add5b3bf53959662b6ff09e30ac02fce06d117f687a1fa`` |
| 44.1 kHz | 5 | 30,017 | ``47eb2b7e8c5dee630f302a44abb44ce6f8ed79c6644cfdf848d2cca2a36f2c8d`` | ``2db5c50cc1dccf5b921d6dbe672d54bc413681264905f22d7d462a78311f651d`` |

`wikimedia-cc0-example.ogg` adds a real 44.1-kHz stereo recording licensed
under CC0 1.0 by its author on Wikimedia Commons. The file metadata identifies
Xiph libVorbis I 1.3.3 as its encoder. libsndfile 1.2.2 decoded its 163,328
frames to the paired Float32 oracle; CI compares every sample within 0.002.
Source and licensing: <https://commons.wikimedia.org/wiki/File:Example_sound_file_in_Ogg_Vorbis_format.ogg>.

`wikimedia-cc0-432hz.ogg` adds an 8.08-second 432-Hz stereo recording under
CC0 1.0; its metadata records the older Xiph libVorbis I 20020717 encoder.
libsndfile 1.2.2 decoded all 356,352 frames to the paired Float32 oracle, and
CI compares every sample within 0.002. Source and licensing:
<https://commons.wikimedia.org/wiki/File:432.ogg>.

`wikimedia-public-domain-sting.ogg` adds a 3.174-second stereo drum-roll and
cymbal sting by Bart Nagel, released into the public domain on Wikimedia
Commons. Its metadata identifies Xiph libVorbis I 20040629. FFmpeg 8.1 decodes
all 139,990 frames to the paired Float32 oracle; the integration test compares
every sample within 0.002. Source and rights record:
<https://commons.wikimedia.org/wiki/File:Sting.ogg>.

`wikimedia-pd-ambient-promise.ogg` adds Keith Adler's 148.2-second ambient
song, dedicated to the worldwide public domain on Wikimedia Commons. Commons
lists Xiph libVorbis I 20070622 as the encoder. The 2,354,158-byte download
matches Commons SHA-1 `a9017a0eda837a3308c7ae9e573cbd4b55328036`. FFmpeg 8.1
decodes all 6,535,620 frames, attenuates them by 0.5 for headroom, and writes a
signed 16-bit FLAC oracle. The regression scales those samples by 1/16,384 and
compares every interleaved sample within 0.002. Source and oracle SHA-256
hashes are listed below. Source and rights record:
<https://commons.wikimedia.org/wiki/File:Promise.ogg>.

`the-entertainer.ogg` is Kevin MacLeod's 193.384-second, 44.1-kHz stereo
performance of Scott Joplin's *The Entertainer*, licensed CC BY 4.0. The
full-stream regression decodes all 8,528,256 frames to EOF and compares every
sample within 0.002 against an FFmpeg 8.1 decode attenuated by 0.5 for headroom
and re-encoded losslessly as 24-bit FLAC. The test scales the oracle PCM back
by 2^22 to compare in the Float32 decoder's range. The unmodified source is
4,278,460 bytes (SHA-256
`f19ed758e6579a416f42145230a97b1333f49b24684f40936c3d5a9e46e94e69`); its
26,117,778-byte FLAC PCM oracle has SHA-256
`a9188487861f8826493e5236bdaa8e7e631f9502866ca35a240ac272913b851f`.
Attribution: Kevin MacLeod, “The Entertainer” (Scott Joplin composition),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), via
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:The_Entertainer_by_Kevin_MacLeod.ogg);
no changes made.

`fur-elise.ogg` adds a full 44.1-kHz stereo recording of Beethoven's *Für
Elise*, released by its performer Gaodifan under CC0 1.0. Its file metadata
identifies Xiph libVorbis I 1.3.3. The test compares all 7,787,476 frames with
an FFmpeg 8.1 decode attenuated by 0.5 and encoded as 16-bit FLAC; it scales
the oracle back by 16,384 and allows less than 0.002 absolute error per
sample. The unchanged 2,144,088-byte source has SHA-256
`8deefb57df989a2b53a6bdd3e59813b6c34d61dca666caa39e53fa9597b378e3`; the
7,247,316-byte FLAC oracle has SHA-256
`ece0ca5a1ec706be50e3c502431a4dffae42693c65308ca6f7ac956cf3547442`.
Source and license: [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:FurElise.ogg).

`rusty-vorbis-0_1_1-44100-2.ogg` was encoded by the independent Rust
[rusty_vorbis 0.1.1](https://crates.io/crates/rusty_vorbis/0.1.1) encoder
(Apache-2.0) from a 12,347-frame excerpt of the CC0 recording above, then
muxed with Zemer's Ogg writer. libsndfile 1.2.2 produced the paired Float32
oracle; CI compares every sample within 0.002. The external encoder is used
only to create this fixture and is not a Zemer dependency.

`oxideav-vorbis-0_0_12-48000-6.ogg` adds six-channel 48-kHz input from the
same independent MIT-licensed encoder. Its 12,347 synthetic frames use a
distinct tone per channel plus a short transient. libsndfile 1.2.2 produced
the paired Float32 oracle; CI compares all six channels within 0.002. Neither
external encoder is a Zemer dependency.

`oxideav-vorbis-0_0_12-44100-2.ogg` was encoded from the same CC0 PCM excerpt
by the independent Rust [oxideav-vorbis 0.0.12](https://crates.io/crates/oxideav-vorbis/0.0.12)
encoder (MIT). libsndfile 1.2.2 decoded the file to the paired Float32 oracle;
CI compares all 12,347 stereo frames within 0.002. The external crate was used
only to create the fixture and is not a Zemer dependency.

| Fixture | Frames | Channels | Ogg SHA-256 | PCM oracle SHA-256 |
|---|---:|---:|---|---|
| `wikimedia-cc0-example.ogg` | 163,328 | 2 | `c001d8980f0b964000a28a99c5cab3809ef65ecf1ba0ae00bc57cb1fc1440754` | `0c8af967233f45f8c4d0de28103f1a524ebe7c23f28a8bd28ecc9a387fd42d14` |
| `wikimedia-cc0-432hz.ogg` | 356,352 | 2 | `eeace8b2c7564aeeca6ac2cbf2d45ad20896bde8fce934ade2f443f1eb667affd` | `5395e86f89f3f01c725520af9f471715f7638f45e08e24be7e59685cf429c97e` |
| `wikimedia-public-domain-sting.ogg` | 139,990 | 2 | `dcf5e021b3425ebdeac7a5baca216937d50d7afd91ed3d3273f6ec51faf71c38` | `5b8ac56bf3361e13e30f054f7131466bf9927f51d6b70d61f91394a11fe80ebb` |
| `wikimedia-pd-ambient-promise.ogg` | 6,535,620 | 2 | `995c0fdcceae5a9cc81b2abc533f612ca38a6d37e26fd1ac6b2f52db2c372484` | `83644c63e73968a25f0f5eabfd50e2ac731a89b2eb82aff00205ee183b89385` |
| `the-entertainer.ogg` | 8,528,256 | 2 | `f19ed758e6579a416f42145230a97b1333f49b24684f40936c3d5a9e46e94e69` | `a9188487861f8826493e5236bdaa8e7e631f9502866ca35a240ac272913b851f` |
| `fur-elise.ogg` | 7,787,476 | 2 | `8deefb57df989a2b53a6bdd3e59813b6c34d61dca666caa39e53fa9597b378e3` | `ece0ca5a1ec706be50e3c502431a4dffae42693c65308ca6f7ac956cf3547442` |
| `rusty-vorbis-0_1_1-44100-2.ogg` | 12,347 | 2 | `e3c6fb4f2ff40e352d8c1263717a922e51cf665cd0e136e0b2281236d1e37ccd` | `32f9a5d4209f0b0f61c2fbd10bb7af992161fe31c2872ddf84bdba089232a869` |
| `oxideav-vorbis-0_0_12-44100-2.ogg` | 12,347 | 2 | `0ff976d402c8abd8bc3b42f83e008afddb27015f55b35ef6c64dab24bceb0e7d` | `52fedbb8c2cecb0fd1b9cccd5c780096296cec1daeb7fea1fec4eb543216d23e` |
| `oxideav-vorbis-0_0_12-48000-6.ogg` | 12,347 | 6 | `6d65de57e7a89847e5126ed5edb3124b5d75078de75babe9f01123b82a794a40` | `79bc1679226619d83e337d31ba381296a8d1b9d2db7eaf8d6b3974bcd3de59ec` |

Ten optional external [Xiph test vectors](https://people.xiph.org/~xiphmont/test-vectors/vorbis/)
cover Floor 0, older encoder output, and silence. The four `lsp-test*.ogg`
vectors each decoded to 874,606 stereo frames at 44.1 kHz; `rc3-test.ogg` to
934,732 stereo frames; `beta3-test.ogg` to 11,076,156 stereo frames;
`beta4-test.ogg` to 6,952,960 mono frames; `bimS-silence.ogg` to 1,754,165
stereo frames; `rc1-test.ogg` to 6,276,900 stereo frames; and `rc2-test.ogg`
to 7,188,888 stereo frames. All matched separate libsndfile Float32 oracles
within the integration test's 0.002 maximum absolute error on server5. The
vector and oracle files stay outside this repository; run the ignored profile
test with a five-column manifest in `ZEMER_VORBIS_CORPUS`.

Three more Xiph vectors also match full libsndfile PCM oracles: `1.0-test.ogg`
(18,220,356 stereo frames at 44.1 kHz), `1.0.1-test.ogg` (8,199,660 stereo
frames at 44.1 kHz), and `48k-mono.ogg` (515,234 mono frames at 48 kHz).
These vectors and their oracles remain external.

Five additional standalone Xiph vectors match full libsndfile PCM oracles:
`mono.ogg` (13,693,480 mono frames), `sleepzor.ogg` (9,442,944 stereo
frames), `highrate-test.ogg` (12,098,100 stereo frames), `moog.ogg`
(10,546,956 stereo frames), and `rc2-test2.ogg` (7,061,880 stereo frames),
all at 44.1 kHz. `out-of-spec-blocksize.ogg` also matches its complete
libsndfile Float32 oracle at 44.1 kHz, with 9,333,952 stereo frames. The
complete external set now has 19 standalone vectors.
Both official chained vectors also pass independent per-link comparisons:
`chain-test1.ogg` is stereo then mono (2,062,410 and 888,832 frames), while
`chain-test2.ogg` is mono then stereo with the same respective link lengths.
These corpus files and PCM oracles remain external.

On 2026-10-15, all 19 standalone vectors were freshly downloaded and compared
sample-by-sample against newly generated libsndfile 1.2.2 Float32 oracles on
server5. The ignored corpus test passed all 19 full streams at commit
`4925a84`; every sample met the existing 0.002 maximum-error bound. The vector
and oracle files remain outside the repository.

The newer Xiph `combustion.ogg` and `make.ogg` vectors put audio packets on
the page that completes the setup header. The [Vorbis I Ogg mapping](https://xiph.org/vorbis/doc/Vorbis_I_spec.html)
requires the first audio packet to start on a fresh page, so these streams are
excluded from exact PCM-oracle comparisons; independent decoders can trim
different leading samples. `unused-mode-test.ogg` reaches an audio packet
whose mode index is outside the stream's setup modes and is rejected by the
decoder.

Do not use Xiph's `test-short.ogg` as an exact PCM oracle. Its page that
completes the setup header also contains audio packets, although the [Vorbis I
Ogg mapping](https://xiph.org/vorbis/doc/Vorbis_I_spec.html) requires the first
audio packet to start on a fresh page. The full
Zemer decode matches the file's terminal granule, while libsndfile and
libvorbisfile discard different leading portions from this nonconforming
stream. Xiph's `test-short2.ogg` is truncated and correctly fails during page
reading.

Do not use Xiph's `chain-test3.ogg` for an exact PCM comparison. Its first
link completes the setup header and begins audio on the same Ogg page, so
independent decoders discard different leading samples; the later 48-kHz mono
link is byte-identical to the separately tested `48k-mono.ogg`. Xiph's
`one-entry-codebook-test.ogg` ends 1,153 bytes before its final Ogg page is
complete, and `singlemap-test.ogg` has no EOS page. The decoder rejects these
incomplete streams at their malformed tails. `unused-mode-test.ogg` reaches an
audio packet whose mode index is outside the setup modes and is also rejected.
The ignored `rejects_malformed_external_xiph_vectors` test checks all five
through EOF using `ZEMER_VORBIS_ONE_ENTRY_TRUNCATED`,
`ZEMER_VORBIS_SINGLEMAP_MISSING_EOS`, `ZEMER_VORBIS_UNUSED_MODE`,
`ZEMER_VORBIS_COMBUSTION_PAGE_SHARING`, and
`ZEMER_VORBIS_MAKE_PAGE_SHARING`; none are bundled. The last two exercise the
same setup-page/audio-page mapping violation described above.

On 2026-10-15, the ignored test passed on server5 against all five files freshly
downloaded from the [Xiph vector index](https://people.xiph.org/~xiphmont/test-vectors/vorbis/).
SHA-256 checksums pin the tested external inputs:

| Vector | SHA-256 |
|---|---|
| `one-entry-codebook-test.ogg` | `789b5146f2a7c0864a228ee4a870606a32c4169e22097be65129623705c54749` |
| `singlemap-test.ogg` | `50d8077608a4192b8f8505aec0217be8b6c25def4068899afc19c17f30e1d521` |
| `unused-mode-test.ogg` | `e27ae6fc2f7c0037c28328801c46d966abcee3050e3ebd40bf097f7986f50f94` |
| `combustion.ogg` | `5f58888fd5061c1202a4a93ae13a13f73a5c096a62fee17918a87c6627dabfd8` |
| `make.ogg` | `28d14448873bc08aa2d57ead5ef4705ed3f00a730a377e2f637dc85233ec17b7` |

The normal integration suite also flips each individual bit in real libVorbis
setup and comment headers and checks that their parsers never panic. Audio
packet mutations are checked separately across real encoder profiles.

The ignored test `encodes_reference_decoder_channel_profiles` writes the
fixed-profile encoder output for 1–8 channels at 8–96 kHz. The existing
libsndfile checks cover 1, 2, 3, 6, and 8 channels; FFmpeg 4.2.2 independently
decodes the added 4- and 5-channel, 44.1-kHz streams and 7-channel, 48-kHz
stream to exactly 8,193 frames each. To regenerate the files, set
`ZEMER_VORBIS_ENCODED_PROFILE_PREFIX` and run:

```powershell
cargo test -p zemer-tests --test vorbis_interop encodes_reference_decoder_channel_profiles -- --ignored --exact
```

The ignored test `encodes_target_bitrate_profiles_for_external_validation`
writes two-second target-rate streams and their interleaved Float32 inputs for
1–8 channels: mono 32 kHz/32 kbit/s, stereo 44.1 kHz/96 kbit/s, 3-channel
48 kHz/128 kbit/s, 4-channel 48 kHz/192 kbit/s, 5-channel 48 kHz/256 kbit/s,
5.1 48 kHz/256 and 320 kbit/s, 7-channel 48 kHz/384 kbit/s, 7.1 96
kHz/512 kbit/s, and stereo 192 kHz/384 kbit/s. Set
`ZEMER_VORBIS_RATE_PROFILE_PREFIX` to a path prefix and run:

```powershell
cargo test -p zemer-tests --test vorbis_interop encodes_target_bitrate_profiles_for_external_validation -- --ignored --exact
```

FFmpeg independently decodes target-rate output for every channel count from
1 through 8, plus stereo at 192 kHz. FFmpeg 8.1 checks cover the original mono 32 kHz/32 kbit/s,
stereo 44.1 kHz/96 kbit/s, 5.1 48 kHz/256 kbit/s, and 7.1 96 kHz/512 kbit/s
profiles; FFmpeg 4.2.2 checks cover the expanded matrix, including 5.1 at 320
kbit/s. Its `ffprobe` reports exact two-second stream durations; matching
channels by minimum RMS gives a maximum per-channel RMS error below 0.0043
across the first nine profiles. The stereo 192-kHz/384-kbit/s profile is also
decoded with matching channels and exact duration. When exporting
raw PCM with FFmpeg 4.2.2, pass `-t 2`: its raw mono decode otherwise emits
1,536 codec-padding samples past the terminal granule despite reporting a
64,000-frame duration. Its default multichannel PCM output uses WAVE order,
while the encoder input is in Vorbis order; map Vorbis channel indexes to
FFmpeg/WAVE indexes as `[0, 2, 1, 4, 5, 3]` for 5.1 and
`[0, 2, 1, 6, 7, 4, 5, 3]` for 7.1 when comparing samples. On the original
four generated signals, actual two-second file rates were 61.92, 129.39,
300.18, and 550.95 kbit/s; mapped RMS errors were 0.00369, 0.00319, 0.00364,
and 0.00340. Headers account for the elevated average rate on these short
streams; the encoder caps each audio packet using the target rate. These
synthetic results establish decoder interoperability, not perceived audio
quality.

The target-rate encoder now writes a 31-point adaptive Floor 1 spectral
envelope, following the piecewise-linear Floor 1 model in the
[Vorbis I specification](https://www.xiph.org/vorbis/doc/Vorbis_I_spec.html).
A music-source check uses the first 30 seconds of Keith Adler's
[`Promise.ogg` on Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Promise.ogg),
listed there as public domain worldwide. The
source is not bundled; its SHA-1 is
`a9017a0eda837a3308c7ae9e573cbd4b55328036`. Decode the original once to a
Float32 WAV and PCM oracle, encode with Zemer, then decode each output with
FFmpeg 8.1:

```powershell
ffmpeg -i Promise.ogg -t 30 -c:a pcm_f32le Promise-30s.wav
ffmpeg -i Promise.ogg -t 30 -f f32le -acodec pcm_f32le source.f32le
cargo run -p zemer -- convert --format vorbis --bitrate 64 Promise-30s.wav zemer-64.ogg
cargo run -p zemer -- convert --format vorbis --bitrate 128 Promise-30s.wav zemer-128.ogg
cargo run -p zemer -- convert --format vorbis --bitrate 192 Promise-30s.wav zemer-192.ogg
ffmpeg -i zemer-64.ogg -f f32le -acodec pcm_f32le zemer-64.f32le
ffmpeg -i zemer-128.ogg -f f32le -acodec pcm_f32le zemer-128.f32le
ffmpeg -i zemer-192.ogg -f f32le -acodec pcm_f32le zemer-192.f32le
```

For a near-rate-matched libvorbis reference, encode the same Float32 WAV with
FFmpeg requests of 72, 160, and 256 kbit/s, then decode those Ogg files to
interleaved Float32 PCM in the same way:

```powershell
ffmpeg -i Promise-30s.wav -c:a libvorbis -b:a 72k ref-72.ogg
ffmpeg -i Promise-30s.wav -c:a libvorbis -b:a 160k ref-160.ogg
ffmpeg -i Promise-30s.wav -c:a libvorbis -b:a 256k ref-256.ogg
ffmpeg -i ref-72.ogg -f f32le -acodec pcm_f32le ref-72.f32le
ffmpeg -i ref-160.ogg -f f32le -acodec pcm_f32le ref-160.f32le
ffmpeg -i ref-256.ogg -f f32le -acodec pcm_f32le ref-256.f32le
```

Measured rates include Ogg and setup headers; each error is
`sqrt(mean((decoded - source)^2))` across all samples.

| Encoder request | Zemer measured rate / RMS | libvorbis measured rate / RMS |
|---:|---:|---:|
| 64 kbit/s | 65.83 kbit/s / 0.00871945 | 62.50 kbit/s / 0.01949767 (72 kbit/s request) |
| 128 kbit/s | 130.03 kbit/s / 0.00288764 | 125.87 kbit/s / 0.00594757 (160 kbit/s request) |
| 192 kbit/s | 194.22 kbit/s / 0.00149066 | 191.25 kbit/s / 0.00331207 (256 kbit/s request) |

FFmpeg decoded each file to exactly 1,323,000 stereo frames. On this one
ambient track, Zemer had lower sample error at near-matched rates. This is an
objective PCM comparison, not a listening or perceptual-quality test. Zemer's
fixed 12-bit profile measured 1031.59 kbit/s with RMS error 0.00015123 on the
same source, showing the rate profile's quality advantage at a much lower
rate. Two-second synthetic profiles may average above the requested rate
because the setup header is large; the target is a per-audio-packet budget.

The optional ignored test `decodes_external_ogg_flac_against_ffmpeg_pcm_oracle`
checks the unbundled `01_-_dungeon.ogg` sample against signed 16-bit PCM
extracted from `dungeon.wav`. It decoded as 44.1 kHz stereo with 3,730,860
frames and passed on server5 at `ef17955`. The sample's origin and redistribution
rights are undocumented, so the Ogg and WAV files remain external and must not
be bundled. Set `ZEMER_OGG_FLAC_SAMPLE` and `ZEMER_OGG_FLAC_PCM` to local copies
of the Ogg and raw PCM. Source SHA-256:
`be67d426aa7f4f5e44788527a5e1a013fd91a03c57ed1509b384f6eee96cabba`; WAVE SHA-256:
`d63c45932a8021f609b879163d43e6de017ad2ade491ab498c7da4ea5d4527ff`; raw PCM
SHA-256: `1730b770dbde17d07593babbe47b1a8fc0c5d64ac79408495bbdbc62940c3285`.

`ogg-flac-white-noise.oga` is the archived 21 April 2008 revision of [White
noise.ogg on Wikimedia
Commons](https://commons.wikimedia.org/wiki/File:White_noise.ogg). Its file
history describes the revision as a GNU Octave-generated, lossless Ogg-FLAC
encoding; the uploader released the work into the public domain. The [archived
revision](https://upload.wikimedia.org/wikipedia/commons/archive/a/aa/20080421032449%21White_noise.ogg)
is mono, 48 kHz, 16-bit, and 480,000 frames. The test compares every decoded
sample against an FFmpeg 8.1 signed 16-bit little-endian oracle. The Ogg fixture
is 979,572 bytes; the PCM oracle is 960,000 bytes. Source SHA-256:
`265850a669a94f90d60de84dbc1dc9e4afbe6977221b0209f9bc01899dcc7092`; oracle
SHA-256: `ce0460c933fc79c34841a34151209535e71ca0042c505794f52840e44f247e42`.

The optional ignored test `decodes_commons_libflac_1_2_1_dissonance_against_ffmpeg`
checks [Dissonance A220-A440 bandlimited sawtooths](https://commons.wikimedia.org/wiki/File:Dissonance_A220-A440_bandlimited_sawtooths_1.9_MHz_downsampled.oga),
created by Omegatron and licensed CC BY-SA 3.0. The file history identifies
reference libFLAC 1.2.1 as the encoder and says the two-channel signal was
downsampled to 48 kHz. It decodes as 24-bit PCM with 1,440,000 frames. Generate
an s24le oracle with FFmpeg, then set `ZEMER_OGG_FLAC_DISSONANCE_SAMPLE` and
`ZEMER_OGG_FLAC_DISSONANCE_PCM` to the source and oracle paths; neither is
bundled. The audio is unmodified. Source SHA-256:
`80913192f574ffcafbd1e0e380f4b1db7499abe5ec120a4638438dba9e7a309e`; oracle
SHA-256: `a35d1a3b56833384f212f898dffc238874e79a494260d72edac0f9a083eb2512`.

The optional ignored test `decodes_external_commons_ogg_flac_against_libflac_pcm_oracle`
checks the 2011 current-mapping upload of Jono Bacon's `Free Software Song 2`
against PCM decoded by libFLAC 1.4.3. The Commons page records that the Ogg-FLAC
file was made from the artist's FLAC with `flac --ogg -V -8` and is licensed
CC BY-SA 2.0. The test reads the sample and oracle from
`ZEMER_OGG_FLAC_COMMONS_SAMPLE` and `ZEMER_OGG_FLAC_COMMONS_PCM`; neither is
bundled. The source SHA-256 is
`e89f8c5571993a9551c952c19ab22403a709bf89487a2b7421b3d472c8bbc1d8`; the
34,927,200-byte s16le oracle SHA-256 is
`5398cfcb7dc5fc095ae91b8022b7b0c3f6cc863e39e65ee6b4baeba25620ab4c`.

The optional ignored test `decodes_legacy_ogg_flac_against_libflac_pcm_oracle`
checks the historical pre-1.1.1 sample `Yesterday.ogg` against PCM decoded by
libFLAC 1.4; it also checks `When I Grow Up.ogg`, which exercises metadata and
audio packets sharing a page. The files are provided through
`ZEMER_OGG_FLAC_LEGACY_SAMPLE`/`ZEMER_OGG_FLAC_LEGACY_PCM` and
`ZEMER_OGG_FLAC_LEGACY_SECOND_SAMPLE`/`ZEMER_OGG_FLAC_LEGACY_SECOND_PCM`;
neither sample nor oracle is bundled. The test also rewrites both comments,
reads the normalized outputs through EOF, and checks their frame counts;
packet-identity preservation is covered by the crate unit test.

`ogg-flac-4m33s.oga` is the public-domain, computer-generated 4′33″ silence
recording from [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:4m33s.oga).
It is a 48 kHz mono 24-bit Ogg-FLAC stream with exactly 13,104,000 silent
frames. The regression decodes every frame and checks both the zero samples
and exact frame count. The source command recorded on Commons is
`sox -n -c1 4m33s.flac trim 0 273`; FFprobe 8.1 confirms the stream profile.
No decoder implementation code is included. SHA-256:
`DC498062CF0DEB4325AD9DA34BED8F8DEC0A1FF7E7042381969ABB1F21BAC520`.

`ogg-flac-nasa-dust-devil.oga` is NASA's public-domain recording of the
Perseverance rover's SuperCam microphone recording a Martian dust devil
([NASA source and WAV download](https://science.nasa.gov/resource/nasas-perseverance-records-a-martian-dust-devil/),
[Ogg-FLAC on Commons](https://commons.wikimedia.org/wiki/File:NASA%27s_Perseverance_Records_a_Martian_Dust_Devil.oga)).
It is 48 kHz stereo 16-bit with 1,295,695 frames. FFmpeg 8.1 decoding of the
Ogg-FLAC and the NASA WAV produces byte-identical PCM; the test checks the
full-stream FNV-1a 64-bit digest `cb02a2047c6f0a19` before and after Ogg
metadata rewriting. Ogg-FLAC fixture SHA-256:
`F5BB21AD7B1738888C51C8B60ECE9AF8E659322723AD296CA34A48F033E641BB`.

`ogg-flac-gymnopedie.oga` is Teknopazzo's 156-second performance of Erik
Satie's *Gymnopédie No. 3*, dedicated under CC0 1.0 on [Wikimedia
Commons](https://commons.wikimedia.org/wiki/File:Gymnop%C3%A9die_no.3.ogg).
It is 22.05 kHz, stereo, signed 16-bit, and 3,442,678 frames. FFmpeg 8.1
decodes it to a 13,770,712-byte s16le oracle (SHA-256
`78b8b419b99688512c5bdf5b1cce1943e53842d707bd28ebddfd4c12f6c16aaf`); the
test checks its full-stream FNV-1a 64-bit digest `1b9480cf175d6580` before and
after Ogg metadata rewriting. Ogg-FLAC fixture SHA-256:
`20a8311eb71e2675de49fa287ef1c0929962838a6dffd76bbf52851c85d70f5d`.

`ogg-flac-david-allen-voice.oga` is a 12.73-second English voice introduction
by David Allen, recorded and uploaded by 1Veertje, and dedicated under CC0 1.0
on [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:David_Allen_-_voice_-_en.ogg).
It is 44.1 kHz, stereo, signed 16-bit, and 561,254 frames. FFmpeg 8.1 decodes
it to a 2,245,016-byte s16le oracle (SHA-256
`cfedee2e6b9ee5c5b2984f19b23b90d34b4d5f5a6b25cc10fb369fb304d43d80`); the
test checks its full-stream FNV-1a 64-bit digest `66d73cd4a324cdb1` before and
after metadata rewriting. Ogg-FLAC fixture SHA-256:
`8b4c7537960adf92542cf7de846de545911f9e2143b6a51857c03cbf47671513`.

`ogg-flac-eaton-centre.oga` is a 31.229569-second mono recording of Montréal's
Eaton Centre by RandomKatze, dedicated under CC0 1.0 on [Wikimedia
Commons](https://commons.wikimedia.org/wiki/File:Eaton_Centre_at_12_55.oga).
It is 44.1 kHz signed 24-bit PCM. FFmpeg 4.2.2 decodes the FLAC frames to
1,377,280 samples; the Ogg terminal granule specifies 1,377,225 output samples
and trims 55 padded samples from the final frame. The regression checks the
resulting s24le FNV-1a 64-bit digest `7b401cd05a9b74e1` before and after
comment rewriting.
Commons reports 3,103,293 bytes and SHA-1
`fbd7d5f7bd9fda90d8089771923e2e3afba90bb7`. Fixture SHA-256:
`a02c3cff4dbf76d3eb04d856c79ab9bc72fd5b7d5d85de95b2304aadcd43c2a0`.

`ogg-flac-cc0-retro-hit.oga` is Rafael Tavares Juliani's 0.664649-second
retro-game hit sound effect, dedicated under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
on [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Acerto_efeito_sonoro_retr%C3%B4.oga).
The file is stereo, 44.1 kHz, signed 24-bit, and 29,311 frames; Commons lists
FFmpeg Lavc 58.134.100 as the encoder. The unmodified 152,723-byte source
matches Commons SHA-1 `787827efe2adec19c31c15774ca550ab72eb913c` and has SHA-256
`32f6a4c35d55d2c3e301a0ff8988cd6ed48d90d0dfdc2d6c68acb989e5dec9ff`.
FFmpeg 8.1's 175,866-byte s24le PCM oracle has SHA-256
`c63603dd9b56e2cffd1f1f12cf43509a4e14f950fc53a39ce9c5440e361b64ed`.
`decodes_and_rewrites_cc0_retro_hit_ogg_flac_fixture` compares every decoded
sample against this oracle in 257-frame reads, both before and after a comment
rewrite.

`ogg-flac-shami.oga` is the 75.306729-second spoken Wikipedia article about
Shami (Levantine Arabic), published under CC BY-SA 4.0 on [Wikimedia
Commons](https://commons.wikimedia.org/wiki/File:Shami.oga); attribution is to
the authors of the Wikipedia article. The unmodified 5,761,157-byte file matches
Commons SHA-1 `7b82a8cf83c1c2d54804b6a0c628f7ca165ab131`. FFmpeg 8.1 decodes its
48-kHz stereo signed-24 stream to 3,614,723 frames / 21,688,338 bytes (SHA-256
`18d873f3421a98c624ece1b0e6aec39013364c6eced76803c334fa89b65b5409`). The
regression checks the full-stream FNV-1a 64-bit digest
`67f0a56ff1e8f4b7` before and after comment rewriting; rewriting changes only
the comments.

`ogg-flac-toilet-flush.oga` is DrTrumpet's 7.2-second toilet-flush recording,
dedicated under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)
on [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Toilet-flush.ogg).
The Commons metadata identifies reference libFLAC 1.3.0 as the encoder. It is
44.1 kHz stereo signed 16-bit PCM with 317,827 frames. FFmpeg 8.1 decodes it to
a 1,271,308-byte s16le oracle (SHA-256
`2c1c2834a58460e5cbdc4c7d4dd98049abbad1a2b3b78a6e8359ad0075c7abb1`); the
test checks its full-stream FNV-1a 64-bit digest `f534fae5f393257a` before and
after metadata rewriting. Ogg-FLAC fixture SHA-256:
`5887c1f52365f56dc752900c4e7fe5c32132c27ddcfd3783f63354b0ec60f49c`.
The chained-link integration test joins this file to the independent 48 kHz
stereo FFmpeg fixture, rewrites only the first link's title, and verifies both
links' decoded PCM across the 44.1-to-48 kHz transition. It seeks immediately
before and at the link boundary, verifies the active link specifications and
PCM, accepts exact EOF, and rejects seeks beyond EOF.

`ogg-flac-sparse-7_1.oga` is a synthetic 131,072-frame, 48 kHz, 7.1-channel
16-bit stream encoded by FFmpeg 8.1. Exactly one channel carries deterministic
nonzero samples during each 16,384-frame interval while all other channels are
silent. The regression checks all samples against their generating formula,
then seeks immediately before and at each channel transition and near EOF. It
covers the silent-channel run-length seeking case reported in [Xiph FLAC issue
#262](https://github.com/xiph/flac/issues/262). Ogg-FLAC fixture SHA-256:
`a97b48124453436b5a0bce7ee44a20cdcf619b7d5c72089d134c68811143b001`.

Two additional Ogg-FLAC fixtures were encoded by the system libFLAC 1.4.3
reference encoder. Their PCM is deterministic synthetic data, and integration
tests verify every decoded sample against the source formula rather than a
second binary oracle. The fixtures cover unsigned 8-bit mono at 8 kHz and
signed 32-bit 7.1 at 192 kHz; the latter disables the reference encoder's
streamable-subset restriction. No libFLAC code or dependency is included.

| Fixture | Frames | Channels | Depth | Sample rate | SHA-256 |
|---|---:|---:|---:|---:|---|
| `ogg-flac-reference-u8-mono-8k.oga` | 9,001 | 1 | 8-bit | 8 kHz | `8cc2e49de41f118a11c551571617ccb0597e80bf82ebd763734f73e527ca1096` |
| `ogg-flac-reference-i32-7_1-192k.oga` | 5,003 | 8 | 32-bit | 192 kHz | `d1f4963393464cca3cecf26b12adb6c97e5b95d7c13c6c37a1a11b99a7b8bbad` |

Samples use `u8(frame) = (frame * 73 + 19) mod 256` and
`i32(index) = wrapping_i32(index * 1,000,003 + 0x01234567)`, where `index`
is the interleaved sample index. The fixture tests are `decodes_libflac_reference_u8_mono_at_8khz`
and `decodes_libflac_reference_i32_7_1_at_192khz`.

The optional ignored AIFF test `decodes_external_12_bit_aiff_and_aifc_against_pcm_oracles`
compares two McGill/AFsp 12-bit samples with FFmpeg-generated signed 16-bit PCM
oracles. Both formats decode to the same 23,493-frame stereo signal at 8 kHz.
The external files are not bundled.

The ignored `tests/au_interop.rs::decodes_mcgill_au_profiles_against_ffmpeg`
test compares eight McGill AU PCM, float, and G.711 samples with FFmpeg raw PCM
output. The samples are not bundled because the sample page does not state
redistribution terms. Download them and run the independent comparison:

```sh
base=https://www.mmsp.ece.mcgill.ca/Documents/AudioFormats/AU/Samples/AFsp
dir=/tmp/zemer-mcgill-au
mkdir -p "$dir"
for sample in M1F1-Alaw-AFsp.au M1F1-mulaw-AFsp.au M1F1-int8-AFsp.au \
  M1F1-int16-AFsp.au M1F1-int24-AFsp.au M1F1-int32-AFsp.au \
  M1F1-float32-AFsp.au M1F1-float64-AFsp.au; do
  curl -fsSL "$base/$sample" -o "$dir/$sample"
done
ZEMER_MCGILL_AU_CORPUS="$dir" ZEMER_FFMPEG=ffmpeg \
  cargo test -p zemer-tests --test au_interop \
  decodes_mcgill_au_profiles_against_ffmpeg -- --ignored --exact
```

The optional ignored test `tests/au_interop.rs::rejects_mcgill_perverse_au_samples`
checks McGill's malformed `monkey.au` (data offset 24 instead of the minimum
28) and `soundB.au` (declared data length twice the actual size). Neither file
is bundled. Download them and run the rejection check:

```sh
base=https://www.mmsp.ece.mcgill.ca/Documents/AudioFormats/AU/Samples/Perverse
dir=/tmp/zemer-mcgill-au-perverse
mkdir -p "$dir"
for sample in monkey.au soundB.au; do
  curl -fsSL "$base/$sample" -o "$dir/$sample"
done
ZEMER_MCGILL_AU_PERVERSE_CORPUS="$dir" \
  cargo test -p zemer-tests --test au_interop \
  rejects_mcgill_perverse_au_samples -- --ignored --exact
```

The AU crate's `g721_matches_ffmpeg_codewords_and_pcm_reference_across_odd_blocks`
test uses a short generated 8 kHz PCM sequence. Its expected low-nibble-first
G.721 bytes and decoded PCM were independently generated by FFmpeg 7.0.2's
G.726 encoder and decoder; the encoder bytes match exactly and decoded samples
differ by at most eight signed 16-bit counts. Both references are embedded in
the test, so no external program or sample is needed to run it. The existing
`zemer-g726` suite separately checks the codec against official ITU vectors.

The ignored `tests/aiff_interop.rs::decodes_mcgill_afsp_profiles_against_ffmpeg`
test compares 15 McGill AFsp samples sample-for-sample with FFmpeg raw PCM
output. It covers AIFF and AIFC 8/12/16/24/32-bit integer PCM, `sowt`, float32,
float64, and G.711 A-law/μ-law. The samples are not bundled because their
redistribution terms are not stated on the sample page. The 15 profiles and
the separate 12-bit AIFF/AIFC PCM-oracle test were run on server5 on
2026-10-15 and passed. From a POSIX shell,
download them and run the test with FFmpeg:

```sh
base=https://www.mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Samples/AFsp
dir=/tmp/zemer-mcgill-afsp
mkdir -p "$dir"
for sample in M1F1-AlawC-AFsp.aif M1F1-mulawC-AFsp.aif \
  M1F1-int8-AFsp.aif M1F1-int8C-AFsp.aif \
  M1F1-int12-AFsp.aif M1F1-int12C-AFsp.aif \
  M1F1-int16-AFsp.aif M1F1-int16C-AFsp.aif M1F1-int16s-AFsp.aif \
  M1F1-int24-AFsp.aif M1F1-int24C-AFsp.aif \
  M1F1-int32-AFsp.aif M1F1-int32C-AFsp.aif \
  M1F1-float32C-AFsp.aif M1F1-float64C-AFsp.aif; do
  curl -fsSL "$base/$sample" -o "$dir/$sample"
done
ZEMER_MCGILL_AIFF_CORPUS="$dir" ZEMER_FFMPEG=ffmpeg \
  cargo test -p zemer-tests --test aiff_interop \
  decodes_mcgill_afsp_profiles_against_ffmpeg -- --ignored --exact
```

The ignored `tests/aiff_interop.rs::decodes_mcgill_aifc_perverse_files_against_ffmpeg`
test checks the five legitimate McGill AIFC edge cases plus `Fnonull.aif`,
which omits the final odd-chunk fill byte. PCM is compared with FFmpeg through
the frame count declared by each `COMM` chunk; these samples intentionally have
padding or trailing bytes beyond that count. Download and run them with:

```sh
base=https://www.mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Samples/Perverse
dir=/tmp/zemer-mcgill-aiff-perverse
mkdir -p "$dir"
for sample in Pmiscck Pnossnd Poffset Porder Ptjunk Fnonull; do
  curl -fsSL "$base/$sample.aif" -o "$dir/$sample.aif"
done
ZEMER_MCGILL_AIFF_PERVERSE_CORPUS="$dir" ZEMER_FFMPEG=ffmpeg \
  cargo test -p zemer-tests --test aiff_interop \
  decodes_mcgill_aifc_perverse_files_against_ffmpeg -- --ignored --exact
```

The ignored `tests/aiff_interop.rs::decodes_mcgill_ccrma_samples_against_ffmpeg`
test adds seven older CCRMA samples: AIFF 8/16-bit PCM, AIFC G.711, 12/24-bit
AIFF versions of the same recording, and `digit0v0.aiff`, whose AIFC `COMM`
declares only its 18-byte PCM fields while storing `NONE` and its name after
the declared boundary. For the independent FFmpeg oracle only, the test writes
a temporary copy with the `COMM` size corrected to include those fields; Zemer
decodes the unchanged original. Samples are kept external; download and run
them with:

```sh
base=https://www.mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Samples/CCRMA
dir=/tmp/zemer-mcgill-ccrma-aiff
mkdir -p "$dir"
for sample in aiff-16.snd aiff-8.snd alaw.aifc ulaw.aifc \
  digit0v0.aiff wood12.aiff wood24.aiff; do
  curl -fsSL "$base/$sample" -o "$dir/$sample"
done
ZEMER_MCGILL_CCRMA_AIFF_CORPUS="$dir" ZEMER_FFMPEG=ffmpeg \
  cargo test -p zemer-tests --test aiff_interop \
  decodes_mcgill_ccrma_samples_against_ffmpeg -- --ignored --exact
```

The ignored `tests/dst_iso_conformance.rs` tests use official ISO DST bitstreams
and paired raw DSD reference MP4s kept outside the repository. Set
`ZEMER_DST_COMPRESSED_DIR` and `ZEMER_DST_REFERENCE_DIR` to the corresponding
`compressedMp4` and `referencesMp4` directories from the ISO electronic insert.
The default corpus test compares ten frames per vector; a separate ignored test
compares complete sequences.

The ignored `tests/cli.rs::dsdiff_dst_real_audio_matches_ffmpeg_pcm_oracle`
regression downloads no files automatically. It uses the first ten complete
DSD64 stereo frames from Decaud's CC0 Variatio 5 DSF source, converts them
through the CLI to DSDIFF DST and back to DSF, then compares FFmpeg-decoded
Float32 PCM byte-for-byte. This exercises real source tags that the DSDIFF
writer cannot represent while checking that TITLE and ARTIST survive. The
external file is 66,628,959 bytes with SHA-256
`bd3fbb4db97c7f8f7e9f4f780da34421c5ccaaf5a6a49182c62f4371db43234e`;
its CC0 provenance and direct download are documented at
https://www.decaud.io/dsd.html. Set `ZEMER_DSDIFF_CC0_DSF` to the downloaded
file and run `cargo test --test cli dsdiff_dst_real_audio_matches_ffmpeg_pcm_oracle -- --ignored`.
The test needs FFmpeg with DSF demuxing and Float32 output support.

`aifc-ima4-ffmpeg-8_1.aifc` was encoded by FFmpeg 8.1 from a 0.1-second,
8 kHz synthetic mono tone. `aifc-ima4-ffmpeg-stereo-8_1.aifc` was encoded
from two synthetic tones at 8 kHz. The AIFC COMM frame count is 13 packets;
each Apple IMA4 packet expands to 64 sample frames, so FFmpeg emits 832 PCM frames,
including the final packet's padding. The little-endian PCM oracle in
the matching `.pcm` files is the FFmpeg 8.1 decode of each file. Fixture
SHA-256: mono `5dad81b5eeb6ce894a702d37de36eb1a62e67469ee4017f264e5735a8c902c18`,
stereo `96ab8ba47bcfbd33fb29e34b2bc6d0c8b767ac2929e48eabf1df31daf27caa28`;
PCM SHA-256: mono `e5b640b07c28213fd7af23b3c8fce06994ee358d8e3726d32ff80fd7bec320c2`,
stereo `53b982b4f9d52040dffeb3f36b6e8a99fbd8fa47e5ec0a3ec8ee270ec6c958a5`.

The ignored `tests/aiff_interop.rs::encodes_aifc_ima4_compatible_with_ffmpeg`
test feeds streamed mono and stereo PCM through Zemer's IMA4 encoder, decodes
the results independently with FFmpeg, and requires exact agreement between
the two decoders, including the final padded packet. Set `ZEMER_FFMPEG` to the
FFmpeg executable and run:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aifc_ima4_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aiff_pcm_bit_depths_compatible_with_ffmpeg` test performs
the same cross-decoder check for AIFF PCM at every valid depth from 1 through
32 bits, using stereo samples and odd frame counts. Run it with:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aiff_pcm_bit_depths_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aiff_multichannel_pcm_compatible_with_ffmpeg` test checks
generated 24-bit AIFF PCM at each channel count from mono through eight
channels. It compares the exact sample bytes and seven-frame duration from
Zemer and FFmpeg, with Zemer decoding in three-frame blocks. Run it with:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aiff_multichannel_pcm_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aifc_sowt_16_bit_compatible_with_ffmpeg` test compares
generated stereo 16-bit AIFC ``sowt`` output against FFmpeg and Zemer PCM
across uneven streaming reads. FFmpeg 4.2.2 misreports 24-bit ``sowt`` as
16-bit PCM, so the external gate stays at 16 bits; library tests check exact
8/16/24/32-bit byte layouts and round trips. The oracle test needs only FFmpeg:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aifc_sowt_16_bit_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aifc_float_compatible_with_ffmpeg` test checks both AIFC
IEEE float widths (`fl32` and `fl64`). It encodes stereo samples including
signed zero, minimum positive normal, and maximum finite values, then requires
both Zemer and FFmpeg to reproduce the exact little-endian PCM bytes. Run it
with:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aifc_float_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aifc_g711_compatible_with_ffmpeg` test encodes the full
16-bit input-code range with both A-law and μ-law, then compares FFmpeg and
Zemer's decoded PCM. Run it with:

```sh
ZEMER_FFMPEG=ffmpeg cargo test -p zemer-tests --test aiff_interop \
  encodes_aifc_g711_compatible_with_ffmpeg -- --ignored --exact
```

The ignored `encodes_aifc_g726_matches_spandsp_oracles` test checks that the
complete AIFC `SSND` payload matches SpanDSP 0.0.6's independent packed-codeword
oracles at 16, 24, 32, and 40 kbit/s. It streams the same little-endian signed
16-bit mono PCM input in 37-sample blocks. Keep the PCM input and four
`16000.raw`, `24000.raw`, `32000.raw`, and `40000.raw` oracle files outside the
repository; the test uses no SpanDSP code or dependency. Set
`ZEMER_G726_ENCODER_PCM` and `ZEMER_G726_ENCODER_ORACLE_DIR`, then run:

```sh
ZEMER_G726_ENCODER_PCM=/path/to/encoder_input.pcm \
ZEMER_G726_ENCODER_ORACLE_DIR=/path/to/spandsp-encode \
  cargo test -p zemer-tests --test aiff_interop \
  encodes_aifc_g726_matches_spandsp_oracles -- --ignored --exact
```

The ignored `decodes_audacity_24_bit_dwvw_against_libsndfile_oracle` test
checks the mono 44.1-kHz, 24-bit [Audacity DWVW export](https://github.com/audiojs/audio-lena/blob/master/audacity/lena-24-dwvw.aiff)
from `audiojs/audio-lena` against PCM decoded by libsndfile 1.2.2. The upstream
repository lists this file as an Audacity DWVW export but has no visible
license, so do not copy it or its PCM oracle into this repository. Generate a
signed 32-bit little-endian oracle with libsndfile's `sf_readf_int` API, whose
24-bit samples are left-aligned in each 32-bit value. The development oracle
has SHA-256
`8444994ef4d1e010d364d68c099b1cf576ed09b072c06f8be4da5382705d0642`.
The encoded sample's SHA-256 is
`df549324f124f4cee3494aa85cbadf66f70b929412f2169004e6317496dba541`.
Set `ZEMER_AIFC_DWVW_SAMPLE` and `ZEMER_AIFC_DWVW_PCM_ORACLE`, then run:

```sh
cargo test -p zemer-tests --test aiff_interop \
  decodes_audacity_24_bit_dwvw_against_libsndfile_oracle -- --ignored --exact
```

The ignored `encodes_mono_24_bit_aifc_dwvw_compatible_with_libsndfile` test
generates a deterministic mono 24-bit AIFC DWVW stream and compares all samples
against libsndfile 1.2.2's signed 32-bit PCM output. It needs Python 3 and the
libsndfile shared library; set `ZEMER_SNDFILE_PYTHON` if Python is not on PATH
or `ZEMER_SNDFILE_LIBRARY` if ctypes cannot find the library automatically.
Run it with:

```sh
ZEMER_SNDFILE_PYTHON=python3 cargo test -p zemer-tests --test aiff_interop \
  encodes_mono_24_bit_aifc_dwvw_compatible_with_libsndfile -- --ignored --exact
```

The ignored `interoperates_stereo_aifc_dwvw_channels_with_libsndfile` test
checks both directions at 16 and 24 bits. It decodes Zemer's stereo-encoded
channels separately through libsndfile's mono reader, then builds a stereo
fixture from independently libsndfile-encoded mono channels and checks Zemer's
decoder sample-for-sample. This avoids libsndfile's unreliable stereo DWVW
path while checking long channel streams and their 16-bit boundaries. It needs
Python 3 and the libsndfile shared library; set `ZEMER_SNDFILE_PYTHON` if
Python is not on PATH or `ZEMER_SNDFILE_LIBRARY` if ctypes cannot find the
library automatically. Run it with:

```sh
ZEMER_SNDFILE_PYTHON=python3 cargo test -p zemer-tests --test aiff_interop \
  interoperates_stereo_aifc_dwvw_channels_with_libsndfile -- --ignored --exact
```

# CAF reference vectors

`caf/ffmpeg-1.0-s16be.caf` is a 512-frame, 48-kHz stereo signed 16-bit CAF
written by FFmpeg 8.1 from the paired synthetic `caf/oracle.s16le` input. The
input uses the deterministic sample sequence `(((i * 811 + 17) mod 65536) -
32768)` for interleaved sample index `i`; the regression checks that Zemer
decodes every sample exactly. This vector covers the CAF big-endian PCM profile.
Both files are generated test data with no third-party audio content.

| File | SHA-256 |
|---|---|
| `caf/ffmpeg-1.0-s16be.caf` | `cac875ac6419ede2a75b5f7e65100dacb65b7139eaae86a982f88219825d1176` |
| `caf/oracle.s16le` | `e3fdb4f17ac761ce4250a30b31ac6e16931a98803c8ce44a08e26f047d9f806c` |

# Opus reference vectors

The `opus/` files are short synthetic Ogg Opus streams written by FFmpeg 6.1.1
with libopus 1.4 in its low-delay (CELT-only) mode, and the expected output of
the libopus 1.4 decoder for each. They contain generated tones, noise and
clicks, with no third-party audio content.

| Stream | Channels | Packet | Bitrate | Covers |
|---|---|---|---|---|
| `opus-celt-mono-20ms.opus` | 1 | 20 ms | 32 kbit/s | A 0.51 s chirp, so the final page trims a partial packet |
| `opus-celt-stereo-2_5ms.opus` | 2 | 2.5 ms | 96 kbit/s | Clicks and noise, short blocks and stereo coding |
| `opus-celt-5_1-20ms.opus` | 6 | 20 ms | 192 kbit/s | Mapping family 1: four streams, two coupled |

They were made with commands of this form:

```sh
ffmpeg -f lavfi -i "aevalsrc=...:s=48000" -t 0.51 -c:a libopus \
  -application lowdelay -b:a 32k -frame_duration 20 opus-celt-mono-20ms.opus
python3 tests/scripts/decode_libopus_reference.py opus-celt-mono-20ms.opus \
  opus-celt-mono-20ms.f32 opus-celt-mono-20ms.ranges
```

`decode_libopus_reference.py` drives the system libopus through ctypes as a
test oracle only. Each `.f32` file holds the playable float32 little-endian
output: pre-skip removed, the end trimmed to the final granule position, the
header gain applied, and family 1 channels in WAVE order. Each `.ranges` file
lists libopus's final range coder state after every packet; zemer must match
it exactly, which shows that every symbol was decoded the same way.

| File | SHA-256 |
|---|---|
| `opus/opus-celt-mono-20ms.opus` | `37c50af986b57da5053afed17fb1c94ed0267d0316c68489dff7c34398003ba3` |
| `opus/opus-celt-mono-20ms.f32` | `a55dd29cf3f53a40b9080b4d67199ad4d125ed5674a1baae67fef82d45d09d55` |
| `opus/opus-celt-mono-20ms.ranges` | `08c56cabddf0f178960178866ed19aff1b5de3d3f49b1320a22f236aa42ee1c1` |
| `opus/opus-celt-stereo-2_5ms.opus` | `6b81a24a1ed8ddeb7d31a14313449a05eef23e86d1c46fdc9b58599784beac3d` |
| `opus/opus-celt-stereo-2_5ms.f32` | `52cc5a5237c7438ca83afede4409803308311059318757504cb8f1b86b23d088` |
| `opus/opus-celt-stereo-2_5ms.ranges` | `d2a0fd73e5e9f599276decef4ac35feffb9af09d6394000b13be5718f204ba0e` |
| `opus/opus-celt-5_1-20ms.opus` | `3e5d5b0a47ea1b91d4a6efa459df4bc15ce1e6fb5235c5d38cefa5b4543c92e9` |
| `opus/opus-celt-5_1-20ms.f32` | `33f93f51afff76cfafc47e9752b5f89385aed5c903e38ad6073822952e48cf1c` |
| `opus/opus-celt-5_1-20ms.ranges` | `6887dd3a66d95243a7381ad4aac49a782527497c76c4df376878b417680e1a74` |

# ZIP archives

The `zip/` archives hold only generated contents.

- `python-*.zip` are written by Python 3.13's `zipfile` module from
  `tests/scripts/make_zip_fixtures.py` (`python3 -I
  tests/scripts/make_zip_fixtures.py tests/fixtures/zip`). They cover stored
  and deflated entries at two zlib levels, a directory, an empty file, a UTF-8
  name, an archive comment and a ZIP64 extra field. Three are deliberately
  bad: one with a `../` name, one with names that differ only in case, and
  one with a flipped data byte so its CRC-32 fails.
- `infozip-streamed.zip` is Info-ZIP Zip 3.0 compressing standard input to
  a pipe (`zip -q -X - - | cat`), so its entry uses a data descriptor.
- `infozip-fz.zip` is Info-ZIP Zip 3.0 with `-fz`, which forces ZIP64 end
  records. `infozip-fz-prefixed.zip` is the same archive after 280 bytes
  of unrelated data, as a self-extractor stub would add.

| File | SHA-256 |
|---|---|
| `zip/infozip-fz-prefixed.zip` | `b14901d2a5bf3610c87df6f9198dcc5f637975b1e7d586b2a13e0d1fcc2d1ecf` |
| `zip/infozip-fz.zip` | `60d2efd1f7100fedd3682357611b2a2f083e516bf36701c0b8b38e47e22c39fc` |
| `zip/infozip-streamed.zip` | `d9ec6582505bb1cbe28cf31dbf2d65b35d429e843d893e9076111e767a72fd76` |
| `zip/python-bad-crc.zip` | `86883f6ff68a51a6aa8e9fc2efe061d55d83b4f54a695f452fed92318ef54c6b` |
| `zip/python-case-collision.zip` | `9d7efbe019a146cff0000175cdf07bd0f6ac6382144b792c183a6b350df52556` |
| `zip/python-mixed.zip` | `ff12bf43ee7b028fac1e7f72e94332172922c234912b724ec8d120f64b89047a` |
| `zip/python-unsafe-names.zip` | `5b2d0fa10015350f057f93e349586d7008d5fc2d3ec1213cf4f92686d88f9c4e` |
| `zip/python-zip64-extra.zip` | `62f7b9607745415dca15e720a267f01502842ea2372ee38a08845fdd86efc168` |

## MPEG audio (MP3 and MP2)

`tests/fixtures/mp3/` holds five 0.4-second clips of a deterministic synthetic
signal (two tones, a sweep and seeded noise from FFmpeg's `aevalsrc`), encoded
by FFmpeg 6.1.1: libmp3lame at 44.1 kHz stereo 128 kbit/s with an ID3v2.4 title
and artist (MPEG-1 layer 3 with a LAME tag), 22.05 kHz mono 48 kbit/s (MPEG-2),
8 kHz mono 16 kbit/s (MPEG-2.5), libshine at 32 kHz stereo 128 kbit/s without
a Xing tag, and FFmpeg's `mp2` encoder at 48 kHz stereo 192 kbit/s (layer 2).
Each `.f32` file is FFmpeg 6.1.1's own decode of the clip as little-endian
interleaved Float32, used as the reference by `tests/mp3_interop.rs`. FFmpeg
applies the LAME tag's encoder delay and padding, as Zemer does.

## AAC (ADTS)

`tests/fixtures/aac/` holds three 0.4-second clips of a deterministic synthetic
signal (tones and a sweep from FFmpeg's `aevalsrc`), encoded as AAC-LC in ADTS
by FFmpeg 6.1.1's native `aac` encoder: 44.1 kHz stereo 128 kbit/s with an
ID3v2 title and artist (`-write_id3v2 1`), 22.05 kHz mono 48 kbit/s, and
48 kHz stereo 160 kbit/s. Each `.f32` file is FFmpeg 6.1.1's own decode of the
clip as little-endian interleaved Float32, used as the reference by
`tests/aac_interop.rs`. ADTS has no gapless information, so both FFmpeg and
Zemer output the encoder's 1024 priming samples and every whole frame.

## AAC in MP4 (M4A)

`tests/fixtures/aac/lc-44k-stereo.m4a` and `lc-44k-stereo-fragmented.m4a` are
0.4-second clips of a synthetic signal (two tones and a sweep from FFmpeg's
`aevalsrc`), encoded as 44.1 kHz stereo AAC-LC at 128 kbit/s by FFmpeg 6.1.1's
native `aac` encoder. The first is a plain M4A with an edit list, `ilst` tags
(title, artist, album, track 2 of 5, date) and an 8x8 PNG cover; the second
is written with `-movflags +frag_keyframe+empty_moov+default_base_moof
-frag_duration 100000`, so its samples are in movie fragments. Each
`*-m4a.f32` file is FFmpeg 6.1.1's decode of the clip as little-endian
interleaved Float32. FFmpeg drops the 1024 priming frames given by the edit
list but keeps the padding of the final frame, so `tests/aac_mp4.rs` compares
Zemer's trimmed output with the start of the reference. `alac-44k-mono.m4a` is
a 0.1-second Apple Lossless clip from FFmpeg's `alac` encoder, used to check
that a track Zemer cannot decode is reported as unsupported.

| File | SHA-256 |
| --- | --- |
| `aac/lc-44k-stereo.m4a` | `ce4e68008af39532e84580c4ff556a0e10650ddd6e13a621321be6a137bb2605` |
| `aac/lc-44k-stereo-m4a.f32` | `842e59d482eab9c75f14b84d9811034337631f6635c7c2e1929109a525369486` |
| `aac/lc-44k-stereo-fragmented.m4a` | `f48b3d28c11cbb4f428bee2abb6f5c7ef356179ff876b15810787604ce01a455` |
| `aac/lc-44k-stereo-fragmented-m4a.f32` | `b7a70eb62c2ff437e5066dbfc9a1211e9e7bd84d1d8dc343b578904f471e0d1b` |
| `aac/alac-44k-mono.m4a` | `caf85434ee9b200d19cdd4720a78a1bf2f258cc08045d029f2f3a5b6244e264e` |

## HE-AAC and multichannel AAC

These clips come from the Fraunhofer FDK AAC encoder (encoder library 4.0.0, as
bundled by the `fdk-aac-sys` 0.5.0 crate), driven by a small test program
outside this repository. The stereo and mono sources are 0.5-second
synthetic signals from FFmpeg's `aevalsrc` at 44.1 kHz: tones at 440 and
660 Hz, a sweep from 300 Hz, and tones at 3, 9 and 12 kHz, so the SBR band
carries signal. The 5.1 source is 0.3 seconds at 48 kHz with a distinct tone
in each channel (300, 500, 700, 80, 1100 and 1300 Hz in WAVE order), so a
swapped channel shows.

- `aac/he-44k-stereo.aac`: HE-AAC (AOT 5), 48 kbit/s, ADTS. ADTS signals
  the 22.05 kHz AAC-LC core, so SBR is found in the stream (implicit
  signalling).
- `aac/hev2-44k-stereo.aac`: HE-AAC v2 (AOT 29, SBR and parametric stereo),
  32 kbit/s, ADTS, a mono core.
- `aac/he-44k-mono.aac`: HE-AAC mono, 32 kbit/s, ADTS. Nothing signals that
  it carries no PS data, so it decodes to two channels, as with FFmpeg.
- `aac/lc-48k-5.1.aac`: AAC-LC 5.1 (channel configuration 6), 320 kbit/s,
  ADTS.
- `aac/hev2-44k-stereo-explicit.m4a`: the HE-AAC v2 stream as raw access
  units with the encoder's hierarchical AudioSpecificConfig (`eb 8a 08 00`,
  AOT 29), written into a minimal M4A by `tests/scripts/make_m4a.py` with a
  44.1 kHz timescale and no edit list.

Each `.f32` file is FFmpeg 6.1.1's decode of the clip of the same name as
little-endian interleaved Float32, used as the reference by
`tests/aac_he.rs`. FFmpeg decodes the parametric stereo's right channel
slightly differently (below -45 dB), and its noise substitution differs from
Zemer's, so the tests compare signal-to-error ratios.

| File | SHA-256 |
| --- | --- |
| `aac/he-44k-stereo.aac` | `ab3b86ff624023a11796cda45a984fdce7cbb9f2b814d488c7a8e4c194c785b3` |
| `aac/he-44k-stereo.f32` | `061317b179dbbef4330e2d3e665ea6305d3f238b60d9003b54c2278a04ec44e1` |
| `aac/hev2-44k-stereo.aac` | `8d4f70df765dc17d9bb6c679c600366613e419b7d87766a03872ddfb5e58563a` |
| `aac/hev2-44k-stereo.f32` | `511e965a9abc9dc56d7488827f1ba9194632b6e79f5d2b855c023119c1f7836b` |
| `aac/he-44k-mono.aac` | `5833564e540e5f76b0461a3adbd19280253411c7e01b322e7ee7c09f1320d1c7` |
| `aac/he-44k-mono.f32` | `d27e49196f0bb6979f339ebb0e46c722238295f47719ebc01e035b3b571eddc8` |
| `aac/lc-48k-5.1.aac` | `ce3bc374f8a9d8c27171da29c715e29948b100073d6c679fe37d5d026ce0672f` |
| `aac/lc-48k-5.1.f32` | `6694c5ae9aa7831d09524734da4926f6a7e37011b9eaee983f280ce032cf9936` |
| `aac/hev2-44k-stereo-explicit.m4a` | `0ad2c715a6531976c84f93a2a903dc5bdcad54228bf6a67c6e90377876a37663` |
| `aac/hev2-44k-stereo-explicit.f32` | `4fbde812d77e4d4a769497608737cad205e6f270e843084b9459ee1c4e577c08` |
