//! Clean-room Opus packet framing and decoder for Ogg Opus.
//!
//! [`OpusDecoder`] reads Ogg Opus files (RFC 7845) and decodes CELT-mode
//! packets (RFC 6716) for every channel mapping. SILK and hybrid packets
//! return [`zemer_core::AudioError::Unsupported`] for now. No reference
//! implementation code is copied, translated, linked, or vendored.

#[allow(dead_code)]
mod celt;
#[cfg(test)]
mod celt_fixture_test;
mod decoder;
#[allow(dead_code)]
mod ec;
mod ogg;
mod packet;
mod stream;

pub use decoder::{MAX_PACKET_SAMPLES, OpusDecoder, OpusMultistreamDecoder, OpusPacketDecoder};
pub use ogg::{OpusHead, OpusHeadError, OpusTags, OpusTagsError};
pub use packet::{Bandwidth, Mode, OpusPacket, PacketError, Toc, parse_multistream_packet};
pub use stream::{OpusAudioPacket, OpusStreamReader};
