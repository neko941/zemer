//! DEFLATE encoding (RFC 1951): LZ77 with hash chains, then for each block
//! the smallest of a stored, fixed-Huffman or dynamic-Huffman encoding.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{self, Write};

use crate::inflate::{distance_symbols, length_symbols};

const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const MAX_CHAIN: usize = 128;
const BLOCK_TOKENS: usize = 32 * 1024;
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

#[derive(Clone, Copy)]
enum Token {
    Literal(u8),
    Match { length: u16, distance: u16 },
}

struct BitWriter<W> {
    inner: W,
    bits: u64,
    count: u32,
    buffer: Vec<u8>,
}

impl<W: Write> BitWriter<W> {
    fn put(&mut self, value: u32, n: u32) {
        self.bits |= u64::from(value) << self.count;
        self.count += n;
        while self.count >= 8 {
            self.buffer.push(self.bits as u8);
            self.bits >>= 8;
            self.count -= 8;
        }
    }

    fn align(&mut self) {
        if self.count > 0 {
            self.put(0, 8 - self.count);
        }
    }

    fn drain(&mut self) -> io::Result<()> {
        if self.buffer.len() >= 16 * 1024 {
            self.inner.write_all(&self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        self.align();
        self.inner.write_all(&self.buffer)?;
        self.buffer.clear();
        Ok(())
    }
}

/// Streaming DEFLATE compressor. Call [`Deflater::finish`] to write the
/// final block and recover the inner writer.
pub struct Deflater<W: Write> {
    out: BitWriter<W>,
    data: Vec<u8>,
    pos: usize,
    block_start: usize,
    head: Vec<i32>,
    prev: Vec<i32>,
    tokens: Vec<Token>,
    lengths: [(u16, u8); 29],
    distances: [(u16, u8); 30],
}

impl<W: Write> Deflater<W> {
    pub fn new(inner: W) -> Self {
        Self {
            out: BitWriter {
                inner,
                bits: 0,
                count: 0,
                buffer: Vec::new(),
            },
            data: Vec::new(),
            pos: 0,
            block_start: 0,
            head: vec![-1; 1 << HASH_BITS],
            prev: vec![-1; WINDOW],
            tokens: Vec::new(),
            lengths: length_symbols(),
            distances: distance_symbols(),
        }
    }

    fn hash(&self, index: usize) -> usize {
        let bytes = &self.data[index..index + 3];
        ((usize::from(bytes[0]) << 10) ^ (usize::from(bytes[1]) << 5) ^ usize::from(bytes[2]))
            & ((1 << HASH_BITS) - 1)
    }

    fn insert(&mut self, index: usize) {
        if index + MIN_MATCH > self.data.len() {
            return;
        }
        let hash = self.hash(index);
        self.prev[index % WINDOW] = self.head[hash];
        self.head[hash] = index as i32;
    }

    fn longest_match(&self, index: usize) -> (usize, usize) {
        let available = (self.data.len() - index).min(MAX_MATCH);
        if available < MIN_MATCH {
            return (0, 0);
        }
        let mut best = (0, 0);
        let mut candidate = self.head[self.hash(index)];
        let mut chain = 0;
        while candidate >= 0 && chain < MAX_CHAIN {
            let start = candidate as usize;
            if start >= index || index - start > WINDOW {
                break;
            }
            let length = self.data[start..start + available]
                .iter()
                .zip(&self.data[index..index + available])
                .take_while(|(a, b)| a == b)
                .count();
            if length > best.0 {
                best = (length, index - start);
                if length == available {
                    break;
                }
            }
            let next = self.prev[start % WINDOW];
            if next >= candidate {
                break;
            }
            candidate = next;
            chain += 1;
        }
        if best.0 >= MIN_MATCH { best } else { (0, 0) }
    }

    fn process(&mut self, lookahead: usize) -> io::Result<()> {
        while self.data.len() - self.pos > lookahead {
            let (length, distance) = self.longest_match(self.pos);
            if length >= MIN_MATCH {
                self.tokens.push(Token::Match {
                    length: length as u16,
                    distance: distance as u16,
                });
                for index in self.pos..self.pos + length {
                    self.insert(index);
                }
                self.pos += length;
            } else {
                self.tokens.push(Token::Literal(self.data[self.pos]));
                self.insert(self.pos);
                self.pos += 1;
            }
            if self.tokens.len() >= BLOCK_TOKENS {
                self.flush_block(false)?;
            }
        }
        Ok(())
    }

    /// Drops data older than one window once a block has been written,
    /// then rebuilds the hash chains for the bytes that remain.
    fn slide(&mut self) {
        if self.pos < 3 * WINDOW {
            return;
        }
        let shift = self.pos - WINDOW;
        debug_assert!(self.block_start >= shift);
        self.data.drain(..shift);
        self.pos -= shift;
        self.block_start -= shift;
        self.head.fill(-1);
        self.prev.fill(-1);
        for index in 0..self.pos {
            self.insert(index);
        }
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.process(0)?;
        self.flush_block(true)?;
        self.out.finish()?;
        Ok(self.out.inner)
    }

    fn flush_block(&mut self, last: bool) -> io::Result<()> {
        let raw_len = self.pos - self.block_start;
        let mut lit_freq = [0_u32; 286];
        let mut dist_freq = [0_u32; 30];
        for token in &self.tokens {
            match *token {
                Token::Literal(byte) => lit_freq[usize::from(byte)] += 1,
                Token::Match { length, distance } => {
                    lit_freq[257 + self.length_code(length).0] += 1;
                    dist_freq[self.distance_code(distance).0] += 1;
                }
            }
        }
        lit_freq[256] += 1;

        let lit_lengths = huffman_lengths(&lit_freq, 15);
        let dist_lengths = huffman_lengths(&dist_freq, 15);
        let hlit = (257..=286)
            .rev()
            .find(|&n| lit_lengths[n - 1] != 0)
            .unwrap_or(257);
        let hdist = (1..=30)
            .rev()
            .find(|&n| dist_lengths[n - 1] != 0)
            .unwrap_or(1);
        let mut all = lit_lengths[..hlit].to_vec();
        all.extend_from_slice(&dist_lengths[..hdist]);
        let rle = run_length_encode(&all);
        let mut cl_freq = [0_u32; 19];
        for &(symbol, _) in &rle {
            cl_freq[usize::from(symbol)] += 1;
        }
        let cl_lengths = huffman_lengths(&cl_freq, 7);
        let hclen = (4..=19)
            .rev()
            .find(|&n| cl_lengths[CODE_LENGTH_ORDER[n - 1]] != 0)
            .unwrap_or(4);

        let fixed_lit = fixed_literal_lengths();
        let fixed_dist = [5_u8; 30];
        let dynamic_header = 14
            + 3 * hclen as u64
            + rle
                .iter()
                .map(|&(symbol, _)| {
                    u64::from(cl_lengths[usize::from(symbol)])
                        + match symbol {
                            16 => 2,
                            17 => 3,
                            18 => 7,
                            _ => 0,
                        }
                })
                .sum::<u64>();
        let dynamic = dynamic_header + self.body_bits(&lit_lengths, &dist_lengths);
        let fixed = self.body_bits(&fixed_lit, &fixed_dist);
        let stored = (raw_len as u64 + 5 * (raw_len / 65_535 + 1) as u64) * 8 + 8;

        if stored <= dynamic && stored <= fixed {
            self.write_stored(last);
        } else if fixed <= dynamic {
            self.out.put(u32::from(last), 1);
            self.out.put(1, 2);
            self.write_body(&fixed_lit, &fixed_dist);
        } else {
            self.out.put(u32::from(last), 1);
            self.out.put(2, 2);
            self.out.put((hlit - 257) as u32, 5);
            self.out.put((hdist - 1) as u32, 5);
            self.out.put((hclen - 4) as u32, 4);
            for &index in &CODE_LENGTH_ORDER[..hclen] {
                self.out.put(u32::from(cl_lengths[index]), 3);
            }
            let cl_codes = canonical_codes(&cl_lengths);
            for &(symbol, extra) in &rle {
                let symbol = usize::from(symbol);
                self.out
                    .put(cl_codes[symbol], u32::from(cl_lengths[symbol]));
                match symbol {
                    16 => self.out.put(u32::from(extra), 2),
                    17 => self.out.put(u32::from(extra), 3),
                    18 => self.out.put(u32::from(extra), 7),
                    _ => {}
                }
            }
            self.write_body(&lit_lengths, &dist_lengths);
        }
        self.tokens.clear();
        self.block_start = self.pos;
        self.out.drain()?;
        self.slide();
        Ok(())
    }

    fn length_code(&self, length: u16) -> (usize, u16) {
        let code = self
            .lengths
            .iter()
            .rposition(|&(base, _)| base <= length)
            .expect("length is at least 3");
        (code, length - self.lengths[code].0)
    }

    fn distance_code(&self, distance: u16) -> (usize, u16) {
        let code = self
            .distances
            .iter()
            .rposition(|&(base, _)| base <= distance)
            .expect("distance is at least 1");
        (code, distance - self.distances[code].0)
    }

    fn body_bits(&self, lit: &[u8], dist: &[u8]) -> u64 {
        let mut bits = u64::from(lit[256]);
        for token in &self.tokens {
            bits += match *token {
                Token::Literal(byte) => u64::from(lit[usize::from(byte)]),
                Token::Match { length, distance } => {
                    let (lcode, _) = self.length_code(length);
                    let (dcode, _) = self.distance_code(distance);
                    u64::from(lit[257 + lcode])
                        + u64::from(self.lengths[lcode].1)
                        + u64::from(dist[dcode])
                        + u64::from(self.distances[dcode].1)
                }
            };
        }
        bits + 3
    }

    fn write_body(&mut self, lit: &[u8], dist: &[u8]) {
        let lit_codes = canonical_codes(lit);
        let dist_codes = canonical_codes(dist);
        for index in 0..self.tokens.len() {
            match self.tokens[index] {
                Token::Literal(byte) => {
                    let symbol = usize::from(byte);
                    self.out.put(lit_codes[symbol], u32::from(lit[symbol]));
                }
                Token::Match { length, distance } => {
                    let (lcode, lextra) = self.length_code(length);
                    let symbol = 257 + lcode;
                    self.out.put(lit_codes[symbol], u32::from(lit[symbol]));
                    self.out
                        .put(u32::from(lextra), u32::from(self.lengths[lcode].1));
                    let (dcode, dextra) = self.distance_code(distance);
                    self.out.put(dist_codes[dcode], u32::from(dist[dcode]));
                    self.out
                        .put(u32::from(dextra), u32::from(self.distances[dcode].1));
                }
            }
        }
        self.out.put(lit_codes[256], u32::from(lit[256]));
    }

    fn write_stored(&mut self, last: bool) {
        let block = self.block_start..self.pos;
        let mut chunks = self.data[block].chunks(65_535).peekable();
        if chunks.peek().is_none() {
            self.out.put(u32::from(last), 1);
            self.out.put(0, 2);
            self.out.align();
            self.out.put(0, 16);
            self.out.put(0xFFFF, 16);
            return;
        }
        while let Some(chunk) = chunks.next() {
            let final_chunk = last && chunks.peek().is_none();
            self.out.put(u32::from(final_chunk), 1);
            self.out.put(0, 2);
            self.out.align();
            let len = chunk.len() as u32;
            self.out.put(len, 16);
            self.out.put(!len & 0xFFFF, 16);
            self.out.buffer.extend_from_slice(chunk);
        }
    }
}

impl<W: Write> Write for Deflater<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for chunk in buf.chunks(64 * 1024) {
            self.data.extend_from_slice(chunk);
            self.process(MAX_MATCH)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fixed_literal_lengths() -> [u8; 288] {
    let mut lengths = [0_u8; 288];
    lengths[..144].fill(8);
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    lengths[280..].fill(8);
    lengths
}

/// Huffman code lengths for `freq`, no longer than `limit`. At least two
/// symbols get a code so that every tree is complete.
fn huffman_lengths(freq: &[u32], limit: u8) -> Vec<u8> {
    let mut freq = freq.to_vec();
    let used = freq.iter().filter(|&&f| f > 0).count();
    if used < 2 {
        for slot in freq.iter_mut().take(2) {
            if *slot == 0 {
                *slot = 1;
            }
        }
        if freq.iter().filter(|&&f| f > 0).count() < 2 {
            freq[1] = 1;
        }
    }
    loop {
        let lengths = unlimited_lengths(&freq);
        if lengths.iter().all(|&length| length <= limit) {
            return lengths;
        }
        for value in &mut freq {
            if *value > 0 {
                *value = (*value).div_ceil(2);
            }
        }
    }
}

fn unlimited_lengths(freq: &[u32]) -> Vec<u8> {
    let mut parent = vec![usize::MAX; freq.len()];
    let mut heap = BinaryHeap::new();
    for (symbol, &f) in freq.iter().enumerate() {
        if f > 0 {
            heap.push(Reverse((u64::from(f), symbol)));
        }
    }
    while heap.len() > 1 {
        let Reverse((fa, a)) = heap.pop().expect("two nodes");
        let Reverse((fb, b)) = heap.pop().expect("two nodes");
        let node = parent.len();
        parent.push(usize::MAX);
        parent[a] = node;
        parent[b] = node;
        heap.push(Reverse((fa + fb, node)));
    }
    let mut lengths = vec![0_u8; freq.len()];
    for symbol in 0..freq.len() {
        if freq[symbol] == 0 {
            continue;
        }
        let mut depth = 0_u32;
        let mut node = symbol;
        while parent[node] != usize::MAX {
            node = parent[node];
            depth += 1;
        }
        lengths[symbol] = depth.min(255) as u8;
    }
    lengths
}

/// Canonical codes, bit-reversed for least-significant-bit-first output.
fn canonical_codes(lengths: &[u8]) -> Vec<u32> {
    let mut counts = [0_u32; 16];
    for &length in lengths {
        counts[usize::from(length)] += 1;
    }
    counts[0] = 0;
    let mut next = [0_u32; 16];
    let mut code = 0;
    for bits in 1..16 {
        code = (code + counts[bits - 1]) << 1;
        next[bits] = code;
    }
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return 0;
            }
            let code = next[usize::from(length)];
            next[usize::from(length)] += 1;
            code.reverse_bits() >> (32 - u32::from(length))
        })
        .collect()
}

/// Encodes code lengths with symbols 16 (repeat previous 3–6 times), 17
/// (3–10 zeros) and 18 (11–138 zeros). Returns (symbol, extra bits value).
fn run_length_encode(lengths: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lengths.len() {
        let value = lengths[index];
        let run = lengths[index..].iter().take_while(|&&v| v == value).count();
        if value == 0 && run >= 3 {
            let mut left = run;
            while left >= 11 {
                let n = left.min(138);
                out.push((18, (n - 11) as u8));
                left -= n;
            }
            if left >= 3 {
                out.push((17, (left - 3) as u8));
                left = 0;
            }
            out.extend(std::iter::repeat_n((0, 0), left));
        } else if value != 0 && run >= 4 {
            out.push((value, 0));
            let mut left = run - 1;
            while left >= 3 {
                let n = left.min(6);
                out.push((16, (n - 3) as u8));
                left -= n;
            }
            out.extend(std::iter::repeat_n((value, 0), left));
        } else {
            out.extend(std::iter::repeat_n((value, 0), run));
        }
        index += run;
    }
    out
}

/// Compresses a buffer in one call.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut deflater = Deflater::new(Vec::new());
    deflater.write_all(data).expect("writing to a Vec");
    deflater.finish().expect("writing to a Vec")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inflate::inflate;

    fn round_trip(data: &[u8]) -> usize {
        let compressed = deflate(data);
        let mut out = Vec::new();
        inflate(&compressed[..], &mut out, u64::MAX).unwrap();
        assert_eq!(out, data);
        compressed.len()
    }

    #[test]
    fn round_trips_assorted_inputs() {
        round_trip(b"");
        round_trip(b"a");
        round_trip(b"abcabcabcabcabcabcabc");
        let text: Vec<u8> = (0..200_000_u32)
            .map(|i| b"the quick brown fox jumps over the lazy dog "[(i % 44) as usize])
            .collect();
        assert!(round_trip(&text) < text.len() / 50);
        let mut state = 0x1234_5678_u32;
        let noise: Vec<u8> = (0..150_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        assert!(round_trip(&noise) <= noise.len() + noise.len() / 1000 + 16);
        let mut mixed = noise[..40_000].to_vec();
        mixed.extend_from_slice(&text[..90_000]);
        mixed.extend_from_slice(&noise[..40_000]);
        round_trip(&mixed);
    }

    #[test]
    fn streaming_writes_match_one_shot() {
        let data: Vec<u8> = (0..300_000_u32).map(|i| ((i / 7) % 251) as u8).collect();
        let mut deflater = Deflater::new(Vec::new());
        for chunk in data.chunks(1_009) {
            deflater.write_all(chunk).unwrap();
        }
        let compressed = deflater.finish().unwrap();
        let mut out = Vec::new();
        inflate(&compressed[..], &mut out, u64::MAX).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn run_length_encoding_expands_back() {
        let lengths = [
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 5, 5, 5, 5, 5, 5, 5, 3, 0, 0,
        ];
        let mut expanded = Vec::new();
        for (symbol, extra) in run_length_encode(&lengths) {
            match symbol {
                16 => {
                    let last = *expanded.last().unwrap();
                    expanded.extend(std::iter::repeat_n(last, 3 + usize::from(extra)));
                }
                17 => expanded.extend(std::iter::repeat_n(0, 3 + usize::from(extra))),
                18 => expanded.extend(std::iter::repeat_n(0, 11 + usize::from(extra))),
                value => expanded.push(value),
            }
        }
        assert_eq!(expanded, lengths);
    }
}
