// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Written for Zemer, replacing Symphonia's ADTS format reader. Covered by the
// MPL-2.0 together with the decoder it drives.

use std::io::{self, Read};

use symphonia_core::audio::{AudioBuffer, Signal};
use symphonia_core::errors::Error as SymphoniaError;
use zemer_core::{AudioDecoder, AudioError, AudioSpec, Metadata, PcmBuffer, SampleFormat, Samples};

use crate::aac;
use crate::common::AAC_SAMPLE_RATES;

const READ_CHUNK: usize = 64 * 1024;
const MAX_READ_FRAMES: usize = 1 << 16;
const SAMPLES_PER_FRAME: usize = 1024;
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
    /// Audio object type: 2 is AAC-LC.
    pub object_type: u8,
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

fn map_error(error: SymphoniaError) -> AudioError {
    match error {
        SymphoniaError::Unsupported(message) => AudioError::Unsupported(message),
        SymphoniaError::DecodeError(message) => AudioError::InvalidData(message),
        SymphoniaError::IoError(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            AudioError::InvalidData("AAC frame ends early")
        }
        SymphoniaError::IoError(error) => AudioError::Io(error),
        _ => AudioError::InvalidData("AAC frame could not be decoded"),
    }
}

fn interleave(buffer: &AudioBuffer<f32>, channels: usize, out: &mut Vec<f32>) {
    let frames = buffer.frames();
    let start = out.len();
    out.resize(start + frames * channels, 0.0);
    for channel in 0..channels {
        for (index, sample) in buffer.chan(channel).iter().enumerate() {
            out[start + index * channels + channel] = *sample;
        }
    }
}

fn output_spec(sample_rate: u32, channels: usize) -> Result<AudioSpec, AudioError> {
    // Front centre for mono, front left and right for stereo, as in WAVE.
    Ok(AudioSpec::new_with_speaker_mask(
        sample_rate,
        channels as u16,
        SampleFormat::Float32,
        Some(if channels == 1 { 0x4 } else { 0x3 }),
    )?)
}

/// Decoder for raw AAC-LC frames, as carried by MP4 and other containers.
pub struct AacFrameDecoder {
    inner: aac::AacDecoder,
    spec: AudioSpec,
}

impl AacFrameDecoder {
    /// Creates a decoder from an MPEG-4 AudioSpecificConfig (for example the
    /// payload of an MP4 `esds` decoder-specific descriptor).
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Self, AudioError> {
        let inner = aac::AacDecoder::from_audio_specific_config(config).map_err(map_error)?;
        let spec = output_spec(inner.sample_rate(), inner.channels())?;
        Ok(Self { inner, spec })
    }

    /// Creates an AAC-LC decoder for the given sample rate and channel count.
    pub fn new_lc(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
        let inner =
            aac::AacDecoder::new_lc(sample_rate, usize::from(channels)).map_err(map_error)?;
        let spec = output_spec(inner.sample_rate(), inner.channels())?;
        Ok(Self { inner, spec })
    }

    pub fn spec(&self) -> AudioSpec {
        self.spec
    }

    /// Output sample frames produced by each decoded access unit.
    pub fn frames_per_packet(&self) -> usize {
        SAMPLES_PER_FRAME
    }

    /// Decodes one raw frame into 1024 interleaved sample frames.
    pub fn decode(&mut self, frame: &[u8]) -> Result<PcmBuffer, AudioError> {
        let channels = usize::from(self.spec.channels());
        let buffer = self.inner.decode(frame).map_err(map_error)?;
        let mut samples = Vec::with_capacity(SAMPLES_PER_FRAME * channels);
        interleave(buffer, channels, &mut samples);
        Ok(PcmBuffer::new(self.spec, Samples::F32(samples))?)
    }

    /// Clears the overlap state, as after a seek.
    pub fn reset(&mut self) {
        self.inner.reset();
    }
}

/// Streaming ADTS (`.aac`) reader and AAC-LC decoder producing interleaved Float32.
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
    inner: aac::AacDecoder,
    spec: AudioSpec,
    metadata: Metadata,
    info: AdtsStreamInfo,
    ready: Vec<f32>,
    ready_pos: usize,
    finished: bool,
    concealed_frames: u64,
}

impl<R: Read> AacDecoder<R> {
    /// Reads any leading ID3v2 tags and finds the first ADTS frame.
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
        if first.channel_config > 2 {
            return Err(AudioError::Unsupported(
                "only mono and stereo AAC streams are supported",
            ));
        }
        let channels = usize::from(first.channel_config);
        let inner = aac::AacDecoder::new_lc(first.sample_rate(), channels).map_err(map_error)?;
        let spec = output_spec(first.sample_rate(), channels)?;
        let info = AdtsStreamInfo {
            mpeg_version: if first.mpeg2 { 2 } else { 4 },
            object_type: first.profile + 1,
            sample_rate: first.sample_rate(),
            channels: channels as u16,
            has_crc: !first.protection_absent,
        };
        let Reader {
            input,
            buf,
            pos,
            eof,
            consumed,
        } = reader;
        Ok(Self {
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
        })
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
        let channels = usize::from(self.spec.channels());
        let blocks = usize::from(header.raw_blocks);
        if blocks != 1 {
            // Several raw blocks in one frame cannot be split without their
            // position table; keep the timing with silence.
            self.concealed_frames += blocks as u64;
            let start = self.ready.len();
            self.ready
                .resize(start + blocks * SAMPLES_PER_FRAME * channels, 0.0);
            return Ok(true);
        }
        match self.inner.decode(&frame[header.header_len()..]) {
            Ok(buffer) => interleave(buffer, channels, &mut self.ready),
            Err(SymphoniaError::IoError(error)) if error.kind() != io::ErrorKind::UnexpectedEof => {
                return Err(error.into());
            }
            Err(_) => {
                // Replace a frame that cannot be decoded with silence so the
                // following frames keep their timing.
                self.concealed_frames += 1;
                let start = self.ready.len();
                self.ready.resize(start + SAMPLES_PER_FRAME * channels, 0.0);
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
