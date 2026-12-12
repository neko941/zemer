//! Clean-room Opus packet framing and decoder for Ogg Opus.
//!
//! [`OpusDecoder`] reads Ogg Opus files (RFC 7845) and decodes SILK, hybrid
//! and CELT packets (RFC 6716, with the RFC 8251 corrections) for every
//! channel mapping. CELT is written from the RFC text. SILK and the frame
//! layer that joins it to CELT are translated from the reference decoder that
//! RFC 6716 publishes as part of the specification (BSD license, see LICENSES/NOTICE).
//! No other implementation's code is copied, linked, or vendored.

#[allow(dead_code)]
mod celt;
#[cfg(test)]
mod celt_fixture_test;
mod decoder;
#[allow(dead_code)]
mod ec;
mod ogg;
mod packet;
mod silk;
mod stream;

pub use decoder::{MAX_PACKET_SAMPLES, OpusDecoder, OpusMultistreamDecoder, OpusPacketDecoder};
pub use ogg::{OpusHead, OpusHeadError, OpusTags, OpusTagsError};
pub use packet::{Bandwidth, Mode, OpusPacket, PacketError, Toc, parse_multistream_packet};
pub use stream::{OpusAudioPacket, OpusStreamReader};
