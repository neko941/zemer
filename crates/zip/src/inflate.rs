//! DEFLATE decoding (RFC 1951) from a byte stream to a writer.

use std::io::{self, Read, Write};

use crate::ZipError;

const WINDOW: usize = 32 * 1024;
const MAX_BITS: usize = 15;

/// Order in which code length code lengths are sent (RFC 1951, 3.2.7).
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Base length and extra bits for length symbols 257..=285.
pub(crate) fn length_symbols() -> [(u16, u8); 29] {
    let mut table = [(0_u16, 0_u8); 29];
    let mut base = 3_u16;
    for (index, entry) in table.iter_mut().enumerate().take(28) {
        let code = 257 + index;
        let extra = if code < 265 {
            0
        } else {
            ((code - 261) / 4) as u8
        };
        *entry = (base, extra);
        base += 1 << extra;
    }
    table[28] = (258, 0);
    table
}

/// Base distance and extra bits for distance symbols 0..=29.
pub(crate) fn distance_symbols() -> [(u16, u8); 30] {
    let mut table = [(0_u16, 0_u8); 30];
    let mut base = 1_u32;
    for (code, entry) in table.iter_mut().enumerate() {
        let extra = if code < 4 { 0 } else { ((code - 2) / 2) as u8 };
        *entry = (base as u16, extra);
        base += 1 << extra;
    }
    table
}

struct BitReader<R> {
    input: R,
    bits: u64,
    count: u32,
    buffer: [u8; 4096],
    start: usize,
    end: usize,
    eof: bool,
}

impl<R: Read> BitReader<R> {
    fn new(input: R) -> Self {
        Self {
            input,
            bits: 0,
            count: 0,
            buffer: [0; 4096],
            start: 0,
            end: 0,
            eof: false,
        }
    }

    fn refill(&mut self) -> io::Result<()> {
        while self.count <= 56 {
            if self.start == self.end {
                if self.eof {
                    return Ok(());
                }
                let read = loop {
                    match self.input.read(&mut self.buffer) {
                        Ok(read) => break read,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => return Err(error),
                    }
                };
                if read == 0 {
                    self.eof = true;
                    return Ok(());
                }
                self.start = 0;
                self.end = read;
            }
            self.bits |= u64::from(self.buffer[self.start]) << self.count;
            self.start += 1;
            self.count += 8;
        }
        Ok(())
    }

    fn peek(&mut self, n: u32) -> Result<u32, ZipError> {
        if self.count < n {
            self.refill()?;
        }
        Ok((self.bits & ((1_u64 << n) - 1)) as u32)
    }

    fn consume(&mut self, n: u32) -> Result<(), ZipError> {
        if self.count < n {
            return Err(ZipError::Invalid("compressed data ends early"));
        }
        self.bits >>= n;
        self.count -= n;
        Ok(())
    }

    fn bits(&mut self, n: u32) -> Result<u32, ZipError> {
        if n == 0 {
            return Ok(0);
        }
        let value = self.peek(n)?;
        self.consume(n)?;
        Ok(value)
    }

    fn align_to_byte(&mut self) {
        let drop = self.count % 8;
        self.bits >>= drop;
        self.count -= drop;
    }
}

/// Canonical Huffman decoding table indexed by the next `max_len` bits.
struct Huffman {
    /// (symbol, length); length zero marks an unused code.
    table: Vec<(u16, u8)>,
    max_len: u32,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, ZipError> {
        let mut counts = [0_u16; MAX_BITS + 1];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        let mut left = 1_i32;
        for &count in &counts[1..] {
            left = left * 2 - i32::from(count);
            if left < 0 {
                return Err(ZipError::Invalid("over-subscribed Huffman code"));
            }
        }
        let max_len = (1..=MAX_BITS)
            .rev()
            .find(|&len| counts[len] != 0)
            .unwrap_or(1) as u32;
        let mut next = [0_u32; MAX_BITS + 2];
        let mut code = 0_u32;
        for len in 1..=MAX_BITS {
            code = (code + u32::from(counts[len - 1])) << 1;
            next[len] = code;
        }
        let mut table = vec![(0_u16, 0_u8); 1 << max_len];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length == 0 {
                continue;
            }
            let len = u32::from(length);
            let code = next[usize::from(length)];
            next[usize::from(length)] += 1;
            let reversed = code.reverse_bits() >> (32 - len);
            let mut index = reversed as usize;
            while index < table.len() {
                table[index] = (symbol as u16, length);
                index += 1 << len;
            }
        }
        Ok(Self { table, max_len })
    }

    fn decode<R: Read>(&self, reader: &mut BitReader<R>) -> Result<u16, ZipError> {
        let bits = reader.peek(self.max_len)?;
        let (symbol, length) = self.table[bits as usize];
        if length == 0 {
            return Err(ZipError::Invalid("invalid Huffman code"));
        }
        reader.consume(u32::from(length))?;
        Ok(symbol)
    }
}

struct Output<'a, W> {
    output: &'a mut W,
    window: Vec<u8>,
    flushed: usize,
    total: u64,
    limit: u64,
}

impl<W: Write> Output<'_, W> {
    fn push(&mut self, byte: u8) -> Result<(), ZipError> {
        self.total += 1;
        if self.total > self.limit {
            return Err(ZipError::Invalid(
                "decompressed data is longer than declared",
            ));
        }
        self.window.push(byte);
        if self.window.len() >= 2 * WINDOW {
            self.flush()?;
            self.window.drain(..WINDOW);
            self.flushed = self.window.len();
        }
        Ok(())
    }

    fn copy(&mut self, distance: usize, length: usize) -> Result<(), ZipError> {
        if distance > self.window.len() {
            return Err(ZipError::Invalid("distance reaches before the output"));
        }
        for _ in 0..length {
            let byte = self.window[self.window.len() - distance];
            self.push(byte)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ZipError> {
        self.output.write_all(&self.window[self.flushed..])?;
        self.flushed = self.window.len();
        Ok(())
    }
}

/// Decodes a raw DEFLATE stream, writing at most `limit` bytes. Returns the
/// number of bytes written.
pub fn inflate<R: Read, W: Write>(input: R, output: &mut W, limit: u64) -> Result<u64, ZipError> {
    let mut reader = BitReader::new(input);
    let mut out = Output {
        output,
        window: Vec::with_capacity(2 * WINDOW),
        flushed: 0,
        total: 0,
        limit,
    };
    let lengths = length_symbols();
    let distances = distance_symbols();
    let mut fixed: Option<(Huffman, Huffman)> = None;
    loop {
        let last = reader.bits(1)? == 1;
        match reader.bits(2)? {
            0 => {
                reader.align_to_byte();
                let len = reader.bits(16)?;
                let nlen = reader.bits(16)?;
                if len != !nlen & 0xFFFF {
                    return Err(ZipError::Invalid("stored block length check failed"));
                }
                for _ in 0..len {
                    let byte = reader.bits(8)? as u8;
                    out.push(byte)?;
                }
            }
            kind @ (1 | 2) => {
                let dynamic;
                let (literal, distance) = if kind == 1 {
                    if fixed.is_none() {
                        let mut lit = [0_u8; 288];
                        lit[..144].fill(8);
                        lit[144..256].fill(9);
                        lit[256..280].fill(7);
                        lit[280..].fill(8);
                        fixed = Some((Huffman::new(&lit)?, Huffman::new(&[5; 30])?));
                    }
                    let tables = fixed.as_ref().expect("fixed tables");
                    (&tables.0, &tables.1)
                } else {
                    dynamic = read_dynamic_tables(&mut reader)?;
                    (&dynamic.0, &dynamic.1)
                };
                loop {
                    let symbol = literal.decode(&mut reader)?;
                    match symbol {
                        0..=255 => out.push(symbol as u8)?,
                        256 => break,
                        257..=285 => {
                            let (base, extra) = lengths[usize::from(symbol - 257)];
                            let length =
                                usize::from(base) + reader.bits(u32::from(extra))? as usize;
                            let code = distance.decode(&mut reader)?;
                            let Some(&(base, extra)) = distances.get(usize::from(code)) else {
                                return Err(ZipError::Invalid("invalid distance symbol"));
                            };
                            let dist = usize::from(base) + reader.bits(u32::from(extra))? as usize;
                            out.copy(dist, length)?;
                        }
                        _ => return Err(ZipError::Invalid("invalid length symbol")),
                    }
                }
            }
            _ => return Err(ZipError::Invalid("reserved DEFLATE block type")),
        }
        if last {
            break;
        }
    }
    out.flush()?;
    Ok(out.total)
}

fn read_dynamic_tables<R: Read>(reader: &mut BitReader<R>) -> Result<(Huffman, Huffman), ZipError> {
    let hlit = reader.bits(5)? as usize + 257;
    let hdist = reader.bits(5)? as usize + 1;
    let hclen = reader.bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(ZipError::Invalid("too many DEFLATE code lengths"));
    }
    let mut code_lengths = [0_u8; 19];
    for &index in &CODE_LENGTH_ORDER[..hclen] {
        code_lengths[index] = reader.bits(3)? as u8;
    }
    let code_length_code = Huffman::new(&code_lengths)?;
    let mut lengths = vec![0_u8; hlit + hdist];
    let mut index = 0;
    while index < lengths.len() {
        let symbol = code_length_code.decode(reader)?;
        let (value, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                if index == 0 {
                    return Err(ZipError::Invalid("repeat with no previous length"));
                }
                (lengths[index - 1], 3 + reader.bits(2)? as usize)
            }
            17 => (0, 3 + reader.bits(3)? as usize),
            18 => (0, 11 + reader.bits(7)? as usize),
            _ => return Err(ZipError::Invalid("invalid code length symbol")),
        };
        if index + repeat > lengths.len() {
            return Err(ZipError::Invalid("code lengths overrun the table"));
        }
        lengths[index..index + repeat].fill(value);
        index += repeat;
    }
    if lengths[256] == 0 {
        return Err(ZipError::Invalid("missing end-of-block code"));
    }
    Ok((
        Huffman::new(&lengths[..hlit])?,
        Huffman::new(&lengths[hlit..])?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inflate_vec(data: &[u8]) -> Result<Vec<u8>, ZipError> {
        let mut out = Vec::new();
        inflate(data, &mut out, u64::MAX)?;
        Ok(out)
    }

    #[test]
    fn symbol_tables_end_where_rfc_1951_says() {
        let lengths = length_symbols();
        assert_eq!(lengths[0], (3, 0));
        assert_eq!(lengths[8], (11, 1));
        assert_eq!(lengths[27], (227, 5));
        assert_eq!(lengths[28], (258, 0));
        let distances = distance_symbols();
        assert_eq!(distances[4], (5, 1));
        assert_eq!(distances[29], (24_577, 13));
    }

    #[test]
    fn stored_block() {
        let data = [0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c'];
        assert_eq!(inflate_vec(&data).unwrap(), b"abc");
    }

    #[test]
    fn fixed_block_with_overlapping_copy() {
        // Hand-assembled: literal 'a', then length 5 at distance 1, then end.
        // Fixed codes: 'a' = 0x61 + 0x30 = 0b10010001 (8 bits); length 5 is
        // symbol 259 = 0b0000011 (7 bits); distance 1 is 0b00000 (5 bits);
        // end of block is 0b0000000 (7 bits).
        let mut bits: Vec<u8> = vec![1, 1, 0];
        let push_msb = |bits: &mut Vec<u8>, value: u32, len: u32| {
            for shift in (0..len).rev() {
                bits.push(((value >> shift) & 1) as u8);
            }
        };
        push_msb(&mut bits, 0b1001_0001, 8);
        push_msb(&mut bits, 0b000_0011, 7);
        push_msb(&mut bits, 0, 5);
        push_msb(&mut bits, 0, 7);
        let mut bytes = vec![0_u8; bits.len().div_ceil(8)];
        for (index, bit) in bits.iter().enumerate() {
            bytes[index / 8] |= bit << (index % 8);
        }
        assert_eq!(inflate_vec(&bytes).unwrap(), b"aaaaaa");
    }

    #[test]
    fn rejects_truncated_and_oversized_output() {
        assert!(inflate_vec(&[0x01, 0x03, 0x00, 0xFC, 0xFF, b'a']).is_err());
        let mut out = Vec::new();
        let data = [0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c'];
        assert!(inflate(&data[..], &mut out, 2).is_err());
    }
}
