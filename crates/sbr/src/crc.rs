// Copyright (c) 2026 StayBlue
// SPDX-License-Identifier: MIT
// Modified for Zemer: taken from aac-decoder 0.0.3, keeping only the CRC-10.

//! The CRC-10 of `bs_sbr_crc_bits` (ISO/IEC 14496-3, 4.5.2.8.1).

/// `G10(x) = x^10 + x^9 + x^5 + x^4 + x + 1`, without the x^10 term.
const GENERATOR_10: u16 = 0b10_0011_0011;

/// The CRC-10 of `bs_sbr_crc_bits` over `bits`, from a register of zero
/// (ISO/IEC 14496-3, 4.5.2.8.1), its bits clocked as those of the CRC-16.
pub fn crc10(bits: impl IntoIterator<Item = bool>) -> u16 {
    let mut register = 0u16;
    for bit in bits {
        let feedback = u16::from(bit) ^ (register >> 9);
        register = (register << 1) & 0x3FF;
        if feedback == 1 {
            register ^= GENERATOR_10;
        }
    }
    register
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc10_divides_by_its_generator() {
        // The register after a message followed by its CRC is zero, and
        // the CRC of the generator's own bits, x^10 included, is zero.
        let message = [true, false, true, true, false, false, true];
        let crc = crc10(message);
        let check = (0..10).rev().map(|i| (crc >> i) & 1 == 1);
        assert_eq!(crc10(message.into_iter().chain(check)), 0);
        let generator = (0..11)
            .rev()
            .map(|i| (((1 << 10) | GENERATOR_10) >> i) & 1 == 1);
        assert_eq!(crc10(generator), 0);
        assert_eq!(crc10([true]), GENERATOR_10);
    }
}
