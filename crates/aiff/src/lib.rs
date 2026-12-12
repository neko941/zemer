//! AIFF and AIFF-C (AIFC) reading, writing and metadata editing.
//!
//! [`AiffDecoder`] streams AIFF integer PCM and AIFC big- and little-endian
//! (`sowt`) PCM, IEEE float, G.711, Apple IMA4, DWVW and G.726 audio.
//! [`AiffEncoder`] writes the same profiles, chosen with [`AiffKind`].
//! Text chunks, typed comments, markers and instrument data are exposed, and
//! [`rewrite_metadata`] edits them without touching the sound data.

mod audio_recording;
mod comment;
mod decode;
mod dwvw_spool;
mod encode;
mod ima4;
mod instrument;
mod marker;
mod rewrite;
mod saxel;

pub use audio_recording::AiffAudioRecording;
pub use comment::AiffComment;
pub use decode::AiffDecoder;
pub use encode::{AiffEncoder, AiffKind};
pub use g726::G726Rate;
pub use instrument::{AiffInstrument, AiffLoop, AiffLoopMode};
pub use marker::AiffMarker;
pub use rewrite::rewrite_metadata;
pub use saxel::AiffSaxel;
