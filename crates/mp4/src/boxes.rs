//! Box headers and a bounded big-endian cursor over box payloads.

use std::io::{self, Read, Seek, SeekFrom};

use zemer_core::AudioError;

/// A box header read from the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FileBox {
    pub kind: [u8; 4],
    /// Offset of the first byte of the header.
    pub start: u64,
    /// Offset of the first payload byte.
    pub body: u64,
    /// Offset just past the box, or `None` when it runs to the end of the file.
    pub end: Option<u64>,
}

/// Reads the header of the box at the current position, or `None` at the end
/// of the input.
pub(crate) fn read_file_box<R: Read + Seek>(input: &mut R) -> Result<Option<FileBox>, AudioError> {
    let start = input.stream_position()?;
    let mut head = [0_u8; 8];
    let mut filled = 0;
    while filled < head.len() {
        match input.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    if filled == 0 {
        return Ok(None);
    }
    if filled < head.len() {
        // Trailing bytes too short to be a box are ignored, as by other readers.
        return Ok(None);
    }
    let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let kind = [head[4], head[5], head[6], head[7]];
    let (body, end) = match size32 {
        0 => (start + 8, None),
        1 => {
            let mut large = [0_u8; 8];
            input
                .read_exact(&mut large)
                .map_err(|_| AudioError::InvalidData("MP4 box header is truncated"))?;
            let size = u64::from_be_bytes(large);
            if size < 16 {
                return Err(AudioError::InvalidData(
                    "MP4 box is smaller than its header",
                ));
            }
            (
                start + 16,
                Some(
                    start
                        .checked_add(size)
                        .ok_or(AudioError::InvalidData("MP4 box size overflows"))?,
                ),
            )
        }
        size if size < 8 => {
            return Err(AudioError::InvalidData(
                "MP4 box is smaller than its header",
            ));
        }
        size => (start + 8, Some(start + u64::from(size))),
    };
    Ok(Some(FileBox {
        kind,
        start,
        body,
        end,
    }))
}

/// Moves to the end of `file_box`. Returns `false` when it ran to the end of
/// the input.
pub(crate) fn skip_file_box<R: Seek>(input: &mut R, file_box: &FileBox) -> io::Result<bool> {
    match file_box.end {
        Some(end) => {
            input.seek(SeekFrom::Start(end))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// A big-endian cursor over an in-memory payload. Reads past the end fail.
#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

const TRUNCATED: AudioError = AudioError::InvalidData("MP4 box payload is truncated");

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], AudioError> {
        if self.remaining() < n {
            return Err(TRUNCATED);
        }
        let bytes = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(bytes)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let bytes = &self.data[self.pos..];
        self.pos = self.data.len();
        bytes
    }

    pub fn skip(&mut self, n: usize) -> Result<(), AudioError> {
        self.bytes(n).map(|_| ())
    }

    pub fn u8(&mut self) -> Result<u8, AudioError> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, AudioError> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, AudioError> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, AudioError> {
        let b = self.bytes(8)?;
        Ok(u64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub fn fourcc(&mut self) -> Result<[u8; 4], AudioError> {
        let b = self.bytes(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }

    /// Reads a full-box version and flags.
    pub fn version_flags(&mut self) -> Result<(u8, u32), AudioError> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00ff_ffff))
    }
}

/// Iterates over the child boxes of an in-memory payload.
pub(crate) struct Children<'a> {
    cursor: Cursor<'a>,
}

impl<'a> Children<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            cursor: Cursor::new(data),
        }
    }
}

impl<'a> Iterator for Children<'a> {
    type Item = Result<([u8; 4], &'a [u8]), AudioError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor.remaining() < 8 {
            return None;
        }
        Some(self.next_box())
    }
}

impl<'a> Children<'a> {
    fn next_box(&mut self) -> Result<([u8; 4], &'a [u8]), AudioError> {
        let size32 = self.cursor.u32()?;
        let kind = self.cursor.fourcc()?;
        let body_len = match size32 {
            0 => self.cursor.remaining(),
            1 => {
                let size = self.cursor.u64()?;
                usize::try_from(size)
                    .ok()
                    .and_then(|size| size.checked_sub(16))
                    .ok_or(AudioError::InvalidData("MP4 box size is invalid"))?
            }
            size if size < 8 => {
                return Err(AudioError::InvalidData(
                    "MP4 box is smaller than its header",
                ));
            }
            size => size as usize - 8,
        };
        let body = self.cursor.bytes(body_len)?;
        Ok((kind, body))
    }
}

/// Finds the first child box of `kind`.
pub(crate) fn find<'a>(data: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, AudioError> {
    for child in Children::new(data) {
        let (found, body) = child?;
        if &found == kind {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

/// Follows a path of nested box types from `data`.
pub(crate) fn find_path<'a>(
    data: &'a [u8],
    path: &[&[u8; 4]],
) -> Result<Option<&'a [u8]>, AudioError> {
    let mut current = data;
    for kind in path {
        match find(current, kind)? {
            Some(body) => current = body,
            None => return Ok(None),
        }
    }
    Ok(Some(current))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_reads_sizes_and_large_sizes() {
        let mut data = Vec::new();
        data.extend_from_slice(&12_u32.to_be_bytes());
        data.extend_from_slice(b"abcd");
        data.extend_from_slice(&[1, 2, 3, 4]);
        data.extend_from_slice(&1_u32.to_be_bytes());
        data.extend_from_slice(b"wxyz");
        data.extend_from_slice(&18_u64.to_be_bytes());
        data.extend_from_slice(&[9, 9]);
        let boxes: Vec<_> = Children::new(&data).collect::<Result<_, _>>().unwrap();
        assert_eq!(
            boxes,
            vec![(*b"abcd", &[1, 2, 3, 4][..]), (*b"wxyz", &[9, 9][..])]
        );
    }

    #[test]
    fn children_rejects_a_box_past_the_end() {
        let mut data = Vec::new();
        data.extend_from_slice(&40_u32.to_be_bytes());
        data.extend_from_slice(b"abcd");
        assert!(Children::new(&data).next().unwrap().is_err());
    }
}
