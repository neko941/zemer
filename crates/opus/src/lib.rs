//! Clean-room Opus packet framing and decoder for Ogg Opus.
//!
//! The decoder is under development. No reference implementation code is
//! copied, translated, linked, or vendored.

#[allow(dead_code)]
mod celt;
#[cfg(test)]
mod celt_fixture_test;
#[allow(dead_code)]
mod ec;
mod ogg;
mod packet;
mod stream;

pub use ogg::{OpusHead, OpusHeadError, OpusTags, OpusTagsError};
pub use packet::{Bandwidth, Mode, OpusPacket, PacketError, Toc, parse_multistream_packet};
pub use stream::{OpusAudioPacket, OpusStreamReader};
