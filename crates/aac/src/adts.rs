// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Written for Zemer, replacing Symphonia's ADTS format reader. Covered by the
// MPL-2.0 together with the decoder it drives.

use std::io::{self, Read};

use zemer_core::{AudioDecoder, AudioError, AudioSpec, Metadata, PcmBuffer, Samples};

use crate::common::AAC_SAMPLE_RATES;
use crate::frame::{configuration_channels, AacFrameDecoder};

const READ_CHUNK: usize = 64 * 1024;
const MAX_READ_FRAMES: usize = 1 << 16;
/// How far into the stream the first frame may start, after any ID3v2 tags.
const MAX_LEADING_JUNK: u64 = 4 * 1024 * 1024;
/// ID3v2 tags larger than this are skipped rather than parsed.
const MAX_ID3_TAG: usize = 16 * 1024 * 1024;
const ADTS_HEADER_LEN: usize = 7;

/// What the first ADTS header says about the stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdtsStreamInfo {
    /// 2 for MPEG-2 AAC, 4 for MPEG-4 AAC.
    pub mpeg_version: u8,
    /// Audio object type of the core: 2 is AAC-LC, also for HE-AAC.
    pub object_type: u8,
    /// The core's sample rate and channel count, half the output's rate with
    /// SBR and one channel fewer with parametric stereo.
    pub sample_rate: u32,
    pub channels: u16,
    /// Whether the frames carry a CRC. The CRC is skipped, not checked.
    pub has_crc: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AdtsHeader {
    mpeg2: bool,
    protection_absent: bool,
    profile: u8,
    sample_rate_index: u8,
    channel_config: u8,
    frame_len: usize,
    raw_blocks: u8,
}

impl AdtsHeader {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < ADTS_HEADER_LEN || bytes[0] != 0xff || bytes[1] & 0xf6 != 0xf0 {
            return None;
        }
        let sample_rate_index = (bytes[2] >> 2) & 0x0f;
        if usize::from(sample_rate_index) >= 13 {
            return None;
        }
        let header = Self {
            mpeg2: bytes[1] & 0x08 != 0,
            protection_absent: bytes[1] & 0x01 != 0,
            profile: bytes[2] >> 6,
            sample_rate_index,
            channel_config: ((bytes[2] & 0x01) << 2) | (bytes[3] >> 6),
            frame_len: (usize::from(bytes[3] & 0x03) << 11)
                | (usize::from(bytes[4]) << 3)
                | usize::from(bytes[5] >> 5),
            raw_blocks: (bytes[6] & 0x03) + 1,
        };
        if header.frame_len < header.header_len() {
            return None;
        }
        Some(header)
    }

    fn header_len(&self) -> usize {
        if self.protection_absent {
            ADTS_HEADER_LEN
        } else {
            ADTS_HEADER_LEN + 2
        }
    }

    fn sample_rate(&self) -> u32 {
        AAC_SAMPLE_RATES[usize::from(self.sample_rate_index)]
    }

    /// Whether `other` can belong to the same stream.
    fn is_similar(&self, other: &Self) -> bool {
        self.mpeg2 == other.mpeg2
            && self.profile == other.profile
            && self.sample_rate_index == other.sample_rate_index
            && self.channel_config == other.channel_config
    }
}

/// Streaming ADTS (`.aac`) reader and AAC decoder producing interleaved Float32.
///
/// ADTS signals the AAC-LC core; whether the stream carries SBR (HE-AAC) and
/// PS (HE-AAC v2) data is found in its first frame, which `new` decodes.
///
/// ADTS carries no gapless information, so the encoder's priming samples are
/// part of the output, as with other decoders.
pub struct AacDecoder<R> {
    input: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    consumed: u64,
    first: AdtsHeader,
    inner: AacFrameDecoder,
    spec: AudioSpec,
    metadata: Metadata,
    info: AdtsStreamInfo,
    ready: Vec<f32>,
    ready_pos: usize,
    finished: bool,
    concealed_frames: u64,
}

impl<R: Read> AacDecoder<R> {
    /// Reads any leading ID3v2 tags, finds the first ADTS frame and decodes
    /// it.
    pub fn new(input: R) -> Result<Self, AudioError> {
        let mut reader = Reader {
            input,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            consumed: 0,
        };
        let metadata = reader.read_id3v2_tags()?;
        let first = reader.find_first_header()?;
        if first.profile != 1 {
            return Err(AudioError::Unsupported(
                "only the AAC Low Complexity profile is supported",
            ));
        }
        if first.channel_config == 0 {
            return Err(AudioError::Unsupported(
                "ADTS streams with an in-band channel configuration are not supported",
            ));
        }
        let channels = configuration_channels(first.channel_config).ok_or(
            AudioError::Unsupported("AAC channel configuration is not supported"),
        )?;
        let inner = AacFrameDecoder::new_lc(first.sample_rate(), channels)?;
        let spec = inner.spec();
        let info = AdtsStreamInfo {
            mpeg_version: if first.mpeg2 { 2 } else { 4 },
            object_type: first.profile + 1,
            sample_rate: first.sample_rate(),
            channels,
            has_crc: !first.protection_absent,
        };
        let Reader {
            input,
            buf,
            pos,
            eof,
            consumed,
        } = reader;
        Self {
            input,
            buf,
            pos,
            eof,
            consumed,
            first,
            inner,
            spec,
            metadata,
            info,
            ready: Vec::new(),
            ready_pos: 0,
            finished: false,
            concealed_frames: 0,
        }
        .primed()
    }

    /// Decodes the first frame, which decides whether the stream carries SBR
    /// data and so the output's format.
    fn primed(mut self) -> Result<Self, AudioError> {
        if !self.decode_next_frame()? {
            self.finished = true;
        }
        self.spec = self.inner.spec();
        Ok(self)
    }

    /// Whether the stream is decoded with spectral band replication (HE-AAC).
    pub fn sbr(&self) -> bool {
        self.inner.sbr()
    }

    /// Whether the output is the parametric stereo of a mono core
    /// (HE-AAC v2).
    pub fn parametric_stereo(&self) -> bool {
        self.inner.parametric_stereo()
    }

    /// Stream parameters read from the first frame header.
    pub fn info(&self) -> &AdtsStreamInfo {
        &self.info
    }

    /// Frames that failed to decode and were replaced by silence.
    pub fn concealed_frames(&self) -> u64 {
        self.concealed_frames
    }

    fn reader(&mut self) -> ReaderRef<'_, R> {
        ReaderRef {
            input: &mut self.input,
            buf: &mut self.buf,
            pos: &mut self.pos,
            eof: &mut self.eof,
            consumed: &mut self.consumed,
        }
    }

    fn decode_next_frame(&mut self) -> Result<bool, AudioError> {
        let first = self.first;
        let mut reader = self.reader();
        let (header, frame) = loop {
            let Some(header) = reader.sync(Some(&first))? else {
                return Ok(false);
            };
            if !reader.fill(header.frame_len)? {
                // A truncated final frame is dropped.
                return Ok(false);
            }
            let frame = reader.peek(header.frame_len).to_vec();
            reader.advance(header.frame_len);
            break (header, frame);
        };
        let channels = usize::from(self.inner.spec().channels());
        let frames = self.inner.frames_per_packet();
        let blocks = usize::from(header.raw_blocks);
        if blocks != 1 {
            // Several raw blocks in one frame cannot be split without their
            // position table; keep the timing with silence.
            self.concealed_frames += blocks as u64;
            let start = self.ready.len();
            self.ready.resize(start + blocks * frames * channels, 0.0);
            return Ok(true);
        }
        let start = self.ready.len();
        match self
            .inner
            .decode_into(&frame[header.header_len()..], &mut self.ready)
        {
            Ok(()) => {}
            Err(AudioError::Io(error)) => return Err(AudioError::Io(error)),
            Err(_) => {
                // Replace a frame that cannot be decoded with silence so the
                // following frames keep their timing.
                self.concealed_frames += 1;
                let channels = usize::from(self.inner.spec().channels());
                let frames = self.inner.frames_per_packet();
                self.ready.truncate(start);
                self.ready.resize(start + frames * channels, 0.0);
            }
        }
        Ok(true)
    }
}

impl<R: Read> AudioDecoder for AacDecoder<R> {
    fn spec(&self) -> AudioSpec {
        self.spec
    }

    fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    fn read_frames(&mut self, max_frames: usize) -> Result<Option<PcmBuffer>, AudioError> {
        if max_frames == 0 {
            return Err(AudioError::InvalidData(
                "max_frames must be greater than zero",
            ));
        }
        let channels = usize::from(self.spec.channels());
        let wanted = max_frames.min(MAX_READ_FRAMES) * channels;
        while self.ready.len() - self.ready_pos < wanted && !self.finished {
            if self.ready_pos > 0 {
                self.ready.drain(..self.ready_pos);
                self.ready_pos = 0;
            }
            if !self.decode_next_frame()? {
                self.finished = true;
            }
        }
        let count = (self.ready.len() - self.ready_pos).min(wanted);
        if count == 0 {
            return Ok(None);
        }
        let samples = self.ready[self.ready_pos..self.ready_pos + count].to_vec();
        self.ready_pos += count;
        PcmBuffer::new(self.spec, Samples::F32(samples))
            .map(Some)
            .map_err(|_| AudioError::InvalidData("AAC decoder produced a partial PCM frame"))
    }
}

/// Byte buffering shared by the constructor and the decoder.
struct Reader<R> {
    input: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    consumed: u64,
}

struct ReaderRef<'a, R> {
    input: &'a mut R,
    buf: &'a mut Vec<u8>,
    pos: &'a mut usize,
    eof: &'a mut bool,
    consumed: &'a mut u64,
}

impl<R: Read> Reader<R> {
    fn as_ref(&mut self) -> ReaderRef<'_, R> {
        ReaderRef {
            input: &mut self.input,
            buf: &mut self.buf,
            pos: &mut self.pos,
            eof: &mut self.eof,
            consumed: &mut self.consumed,
        }
    }

    fn read_id3v2_tags(&mut self) -> Result<Metadata, AudioError> {
        let mut metadata = Metadata::default();
        let mut reader = self.as_ref();
        while reader.fill(10)? && reader.peek(3) == b"ID3" {
            let head = reader.peek(10);
            if head[6..10].iter().any(|byte| byte & 0x80 != 0) {
                break;
            }
            let body = head[6..10]
                .iter()
                .fold(0usize, |size, &byte| (size << 7) | usize::from(byte));
            let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
            let total = 10 + body + footer;
            if total <= MAX_ID3_TAG {
                if !reader.fill(total)? {
                    return Err(AudioError::InvalidData(
                        "ID3v2 tag runs past the end of the file",
                    ));
                }
                // A damaged tag should not stop the audio from decoding.
                if let Ok(tag) = id3::parse_id3_tag(reader.peek(total)) {
                    if metadata.iter().next().is_none() && metadata.pictures().is_empty() {
                        metadata = tag;
                    }
                }
                reader.advance(total);
            } else {
                let mut left = total;
                while left > 0 {
                    if !reader.fill(1)? {
                        return Err(AudioError::InvalidData(
                            "ID3v2 tag runs past the end of the file",
                        ));
                    }
                    let step = left.min(reader.available());
                    reader.advance(step);
                    left -= step;
                }
            }
        }
        Ok(metadata)
    }

    /// Finds the first header that is followed by a similar one (or by the
    /// end of the input), without consuming it.
    fn find_first_header(&mut self) -> Result<AdtsHeader, AudioError> {
        let start = self.consumed;
        let mut reader = self.as_ref();
        loop {
            if *reader.consumed - start > MAX_LEADING_JUNK {
                return Err(AudioError::InvalidFormat("no ADTS frame found"));
            }
            let Some(header) = reader.sync(None)? else {
                return Err(AudioError::InvalidFormat("no ADTS frame found"));
            };
            let next = header.frame_len + ADTS_HEADER_LEN;
            if reader.fill(next)? {
                if let Some(following) = AdtsHeader::parse(&reader.peek(next)[header.frame_len..]) {
                    if header.is_similar(&following) {
                        return Ok(header);
                    }
                }
            } else if reader.available() >= header.frame_len {
                // The only frame, or the last one, in the input.
                return Ok(header);
            }
            reader.advance(1);
        }
    }
}

impl<R: Read> ReaderRef<'_, R> {
    fn available(&self) -> usize {
        self.buf.len() - *self.pos
    }

    fn peek(&self, n: usize) -> &[u8] {
        &self.buf[*self.pos..*self.pos + n]
    }

    /// Makes at least `n` unread bytes available unless the input ends.
    fn fill(&mut self, n: usize) -> Result<bool, AudioError> {
        while self.available() < n && !*self.eof {
            if *self.pos > READ_CHUNK {
                self.buf.drain(..*self.pos);
                *self.pos = 0;
            }
            let start = self.buf.len();
            self.buf.resize(start + READ_CHUNK, 0);
            let read = loop {
                match self.input.read(&mut self.buf[start..]) {
                    Ok(read) => break read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        self.buf.truncate(start);
                        return Err(error.into());
                    }
                }
            };
            self.buf.truncate(start + read);
            if read == 0 {
                *self.eof = true;
            }
        }
        Ok(self.available() >= n)
    }

    fn advance(&mut self, n: usize) {
        *self.pos += n;
        *self.consumed += n as u64;
    }

    /// Finds the next ADTS header; with `reference`, only one similar to it.
    fn sync(&mut self, reference: Option<&AdtsHeader>) -> Result<Option<AdtsHeader>, AudioError> {
        loop {
            if !self.fill(ADTS_HEADER_LEN)? {
                return Ok(None);
            }
            if let Some(header) = AdtsHeader::parse(self.peek(ADTS_HEADER_LEN)) {
                if reference.is_none_or(|reference| reference.is_similar(&header)) {
                    return Ok(Some(header));
                }
            }
            self.advance(1);
        }
    }
}
