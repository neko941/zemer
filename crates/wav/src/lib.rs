//! RIFF/WAVE and RF64 reading, writing and metadata editing.
//!
//! [`WavDecoder`] streams PCM, IEEE float, G.711, IMA ADPCM and Microsoft
//! ADPCM, including `LIST/wavl` segments. [`WavWriter`] writes classic RIFF or
//! RF64 ([`WavContainer`]). RIFF INFO, Broadcast Wave `bext`, `cue ` and `smpl`
//! chunks are read and written, and [`rewrite_metadata`] edits tags while
//! keeping the audio.

mod bext;
mod cset;
mod cue;
mod decode;
mod encode;
mod ima_adpcm;
mod info;
mod rewrite;
mod sampler;
mod tags;

pub use bext::BextChunk;
pub use cue::{WavCueChunk, WavCuePoint};
pub use decode::WavDecoder;
pub use encode::{G711Encoding, WavContainer, WavWriter, write_wav, write_wav_with_metadata};
/// Reports whether a metadata key can be stored in a standard WAVE INFO list.
pub use info::supports_info_metadata_key;
pub use rewrite::{rewrite_metadata, rewrite_metadata_with_bext};
pub use sampler::{WavSampleLoop, WavSamplerChunk};
