//! Audio track reader for ISO base media files (MP4, M4A, M4B, 3GP) for Zemer.
//!
//! [`Mp4Reader`] parses the movie header (`moov`), including fragmented files
//! (`moof`), into a table of audio samples, and reads each sample's bytes on
//! request. It does not decode audio: a codec crate turns the samples of an
//! [`AudioTrack`] into PCM. iTunes-style `ilst` tags and cover art become
//! [`Metadata`], and the edit list or the `iTunSMPB` tag gives the encoder
//! delay and padding to trim for gapless playback.
//!
//! Written from ISO/IEC 14496-12 (ISO base media file format) and
//! ISO/IEC 14496-14 (MP4 file format) as described by their public
//! summaries; no other implementation's code was used.

#![forbid(unsafe_code)]

mod boxes;
mod meta;
mod reader;

pub use reader::{AudioCodec, AudioTrack, Gapless, Mp4Reader, Sample};
pub use zemer_core::Metadata;

/// Whether `head`, the first bytes of a file, look like an ISO base media file.
///
/// Recognises a leading `ftyp` box, and files that start with a `moov`,
/// `free`, `skip`, `wide` or `mdat` box as written by some older tools.
pub fn sniff(head: &[u8]) -> bool {
    if head.len() < 8 {
        return false;
    }
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let kind = &head[4..8];
    if kind == b"ftyp" {
        return size >= 8;
    }
    matches!(kind, b"moov" | b"free" | b"skip" | b"wide" | b"mdat") && (size == 1 || size >= 8)
}
