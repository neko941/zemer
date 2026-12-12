// Copyright (c) 2026 StayBlue
// SPDX-License-Identifier: MIT
// Taken for Zemer from aac-decoder 0.0.3.

//! The decoding of Huffman codewords (clause 9.3), as the SBR and PS
//! tools use it.

use crate::Error;
use crate::bitstream::BitReader;

/// A Huffman codeword: the low `len` bits of `bits`, sent most significant
/// first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Codeword {
    pub(crate) bits: u32,
    pub(crate) len: u32,
}

/// Builds a codebook from `(index, length, codeword)` rows, which must run
/// over the indexes in order.
pub(crate) const fn codewords<const N: usize>(rows: [(usize, u32, u32); N]) -> [Codeword; N] {
    let mut codewords = [Codeword { bits: 0, len: 0 }; N];
    let mut i = 0;
    while i < N {
        let (index, len, bits) = rows[i];
        assert!(index == i, "row out of order");
        // Table 18 and Table 20 bound codewords at 19 and 16 bits, and the
        // Huffman tables of SBR at 20 (ISO/IEC 14496-3, 4.A.6.1).
        assert!(len >= 1 && len <= 20, "length out of range");
        assert!(bits >> len == 0, "codeword longer than its length");
        codewords[i] = Codeword { bits, len };
        i += 1;
    }
    codewords
}

/// Marks a child of a [`tree`] node that is a leaf, whose low bits are a
/// codeword index, rather than another node.
const LEAF: u16 = 0x8000;

/// The binary tree that decodes `codewords` bit by bit, as its nodes: the
/// root first, each node's children for a 0 and a 1 either another node,
/// by its place, or a [`LEAF`].
///
/// Fails to compile unless the codewords form a complete prefix code, of
/// which no codeword begins another and every string of bits begins one,
/// whose tree has a node fewer than it has codewords.
pub(crate) const fn tree<const C: usize, const N: usize>(
    codewords: &[Codeword; C],
) -> [[u16; 2]; N] {
    assert!(N + 1 == C, "a node fewer than codewords");
    // No child is the root, so a child of 0 is one not yet set.
    let mut nodes = [[0u16; 2]; N];
    let mut used = 1;
    let mut i = 0;
    while i < C {
        let codeword = codewords[i];
        let mut node = 0;
        let mut bit = codeword.len;
        while bit > 1 {
            bit -= 1;
            let branch = ((codeword.bits >> bit) & 1) as usize;
            let child = nodes[node][branch];
            if child == 0 {
                assert!(used < N, "more nodes than a complete prefix code has");
                nodes[node][branch] = used as u16;
                node = used;
                used += 1;
            } else {
                assert!(child & LEAF == 0, "a codeword begins another");
                node = child as usize;
            }
        }
        let branch = (codeword.bits & 1) as usize;
        assert!(nodes[node][branch] == 0, "a codeword begins another");
        nodes[node][branch] = LEAF | i as u16;
        i += 1;
    }
    let mut node = 0;
    while node < N {
        assert!(
            nodes[node][0] != 0 && nodes[node][1] != 0,
            "a string of bits that no codeword begins"
        );
        node += 1;
    }
    nodes
}

/// Reads a codeword of the code whose [`tree`] is `nodes`, and gives its
/// index.
pub(crate) fn decode(r: &mut BitReader<'_>, nodes: &[[u16; 2]]) -> Result<usize, Error> {
    let mut node = 0;
    loop {
        let child = nodes[node][r.read(1)? as usize];
        if child & LEAF != 0 {
            return Ok(usize::from(child & !LEAF));
        }
        node = usize::from(child);
    }
}
