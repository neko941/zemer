// Copyright (c) 2026 StayBlue
// SPDX-License-Identifier: MIT
// Modified for Zemer: the SBR and PS tools of aac-decoder 0.0.3, with the
// parts they use, as a crate of their own.

//! Spectral band replication (SBR, "HE-AAC") and parametric stereo (PS,
//! "HE-AAC v2") for an AAC core decoder, implemented from ISO/IEC 14496-3.
//!
//! The code comes from the MIT-licensed [aac-decoder] crate (version
//! 0.0.3), whose author implemented it from the standard alone. Zemer's AAC
//! decoder gives each audio channel element's core output to an
//! [`sbr::Element`] together with the element's SBR payload.
//!
//! The data is untrusted: on any input, it returns what it holds or an
//! [`Error`], and never panics.
//!
//! [aac-decoder]: https://crates.io/crates/aac-decoder

mod bitstream;
mod crc;
mod error;
mod huffman;
pub mod ps;
pub mod sbr;

pub use error::{Error, Invalid};
pub use sbr::{CORE_SAMPLES, Element, Payload};

#[cfg(test)]
pub(crate) mod tests {
    /// The bytes of `digits`, binary digits with spaces between fields,
    /// padded with zeros to a whole byte.
    pub fn bytes(digits: &str) -> Vec<u8> {
        let bits: Vec<u8> = (digits.bytes())
            .filter(|&c| c != b' ')
            .map(|c| c - b'0')
            .collect();
        (bits.chunks(8))
            .map(|chunk| {
                (0..8).fold(0, |byte, i| {
                    (byte << 1) | chunk.get(i).copied().unwrap_or(0)
                })
            })
            .collect()
    }
}
