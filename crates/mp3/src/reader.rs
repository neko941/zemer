// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: the Xing/Info, LAME and VBRI tag parsing and the frame
// synchronisation rules come from Symphonia's MPEG audio demuxer. The
// streaming reader around them, ID3v2 handling, error concealment and the
// `AudioDecoder` implementation are written for Zemer.

use std::io::{self, Read};

use symphonia_core::audio::Signal;
use symphonia_core::errors::Error as SymphoniaError;
use zemer_core::{AudioDecoder, AudioError, AudioSpec, Metadata, PcmBuffer, SampleFormat, Samples};

use crate::common::{FrameHeader, MpegLayer, MpegVersion};
use crate::decoder::FrameDecoder;
use crate::header::{self, MPEG_HEADER_LEN};

const READ_CHUNK: usize = 64 * 1024;
const MAX_READ_FRAMES: usize = 1 << 16;
/// How far into the stream the first frame may start, after any ID3v2 tags.
const MAX_LEADING_JUNK: u64 = 4 * 1024 * 1024;
/// ID3v2 tags larger than this are skipped rather than parsed.
const MAX_ID3_TAG: usize = 16 * 1024 * 1024;

/// What the first frames of an MPEG audio stream say about it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mp3StreamInfo {
    /// MPEG version: `"1"`, `"2"` or `"2.5"`.
    pub version: &'static str,
    /// MPEG audio layer: 1, 2 or 3.
    pub layer: u8,
    pub sample_rate: u32,
    pub channels: u16,
    /// Bit rate of the first frame (the Xing or Info frame when present), in bits per second.
    pub bitrate: u32,
    /// Frame count from a Xing, Info or VBRI tag.
    pub frame_count: Option<u64>,
    /// Decoded sample frames per channel after gapless trimming, when known.
    pub total_frames: Option<u64>,
    /// Samples trimmed from the start, from a LAME tag (decoder delay included).
    pub encoder_delay: u32,
    /// Samples trimmed from the end, from a LAME tag.
    pub encoder_padding: u32,
    /// Encoder string from a LAME tag, such as `LAME3.100`.
    pub encoder: Option<String>,
    /// Whether a Xing or Info tag was found.
    pub has_xing_tag: bool,
}

/// Streaming MPEG-1/2/2.5 layer 1, 2 and 3 decoder producing interleaved Float32.
pub struct Mp3Decoder<R> {
    input: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    consumed: u64,
    first: FrameHeader,
    pending: Option<Vec<u8>>,
    frames: FrameDecoder,
    spec: AudioSpec,
    metadata: Metadata,
    info: Mp3StreamInfo,
    ready: Vec<f32>,
    ready_pos: usize,
    skip: u64,
    remaining: Option<u64>,
    finished: bool,
    concealed_frames: u64,
}

impl<R: Read> Mp3Decoder<R> {
    /// Reads any leading ID3v2 tags and the first frame.
    pub fn new(input: R) -> Result<Self, AudioError> {
        let mut decoder = Self {
            input,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            consumed: 0,
            first: placeholder_header(),
            pending: None,
            frames: FrameDecoder::new(),
            spec: AudioSpec::new(44_100, 2, SampleFormat::Float32)?,
            metadata: Metadata::default(),
            info: Mp3StreamInfo {
                version: "1",
                layer: 3,
                sample_rate: 0,
                channels: 0,
                bitrate: 0,
                frame_count: None,
                total_frames: None,
                encoder_delay: 0,
                encoder_padding: 0,
                encoder: None,
                has_xing_tag: false,
            },
            ready: Vec::new(),
            ready_pos: 0,
            skip: 0,
            remaining: None,
            finished: false,
            concealed_frames: 0,
        };
        decoder.read_id3v2_tags()?;
        decoder.read_first_frame()?;
        Ok(decoder)
    }

    /// Stream parameters read from the first frames.
    pub fn info(&self) -> &Mp3StreamInfo {
        &self.info
    }

    /// Frames that failed to decode and were replaced by silence.
    pub fn concealed_frames(&self) -> u64 {
        self.concealed_frames
    }

    fn available(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Makes at least `n` unread bytes available unless the input ends.
    fn fill(&mut self, n: usize) -> Result<bool, AudioError> {
        while self.available() < n && !self.eof {
            if self.pos > READ_CHUNK {
                self.buf.drain(..self.pos);
                self.pos = 0;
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
                self.eof = true;
            }
        }
        Ok(self.available() >= n)
    }

    fn advance(&mut self, n: usize) {
        self.pos += n;
        self.consumed += n as u64;
    }

    fn read_id3v2_tags(&mut self) -> Result<(), AudioError> {
        while self.fill(10)? && &self.buf[self.pos..self.pos + 3] == b"ID3" {
            let head = &self.buf[self.pos..self.pos + 10];
            if head[6..10].iter().any(|byte| byte & 0x80 != 0) {
                break;
            }
            let body = head[6..10]
                .iter()
                .fold(0usize, |size, &byte| (size << 7) | usize::from(byte));
            let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
            let total = 10 + body + footer;
            if total <= MAX_ID3_TAG {
                if !self.fill(total)? {
                    return Err(AudioError::InvalidData(
                        "ID3v2 tag runs past the end of the file",
                    ));
                }
                // A damaged tag should not stop the audio from decoding.
                if let Ok(metadata) = id3::parse_id3_tag(&self.buf[self.pos..self.pos + total]) {
                    if self.metadata.iter().next().is_none() && self.metadata.pictures().is_empty()
                    {
                        self.metadata = metadata;
                    }
                }
                self.advance(total);
            } else {
                let mut left = total;
                while left > 0 {
                    if !self.fill(1)? {
                        return Err(AudioError::InvalidData(
                            "ID3v2 tag runs past the end of the file",
                        ));
                    }
                    let step = left.min(self.available());
                    self.advance(step);
                    left -= step;
                }
            }
        }
        Ok(())
    }

    /// Finds the next frame header; with `reference`, only one similar to it.
    fn sync(
        &mut self,
        reference: Option<&FrameHeader>,
    ) -> Result<Option<(FrameHeader, u32)>, AudioError> {
        loop {
            if !self.fill(MPEG_HEADER_LEN)? {
                return Ok(None);
            }
            let bytes = &self.buf[self.pos..self.pos + MPEG_HEADER_LEN];
            let word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            if header::is_frame_header_word_synced(word) && header::check_header(word) {
                if let Ok(header) = header::parse_frame_header(word) {
                    if reference.is_none_or(|reference| is_similar(reference, &header)) {
                        return Ok(Some((header, word)));
                    }
                }
            }
            self.advance(1);
        }
    }

    /// Reads the frame at the current position, or `None` if the input ends first.
    fn take_frame(&mut self, header: &FrameHeader) -> Result<Option<Vec<u8>>, AudioError> {
        let len = MPEG_HEADER_LEN + header.frame_size;
        if !self.fill(len)? {
            return Ok(None);
        }
        let frame = self.buf[self.pos..self.pos + len].to_vec();
        self.advance(len);
        Ok(Some(frame))
    }

    fn read_first_frame(&mut self) -> Result<(), AudioError> {
        let start = self.consumed;
        let (header, frame) = loop {
            if self.consumed - start > MAX_LEADING_JUNK {
                return Err(AudioError::InvalidFormat("no MPEG audio frame found"));
            }
            let Some((header, _)) = self.sync(None)? else {
                return Err(AudioError::InvalidFormat("no MPEG audio frame found"));
            };
            let len = MPEG_HEADER_LEN + header.frame_size;
            // Like Symphonia, accept the first frame only when the next one
            // follows it directly, unless the file ends there.
            if self.fill(len + MPEG_HEADER_LEN)? {
                let next = &self.buf[self.pos + len..self.pos + len + MPEG_HEADER_LEN];
                let word = u32::from_be_bytes([next[0], next[1], next[2], next[3]]);
                let similar = header::is_frame_header_word_synced(word)
                    && header::parse_frame_header(word)
                        .is_ok_and(|next| is_similar(&header, &next));
                if !similar {
                    self.advance(1);
                    continue;
                }
            } else if self.available() < len {
                self.advance(1);
                continue;
            }
            let frame = self
                .take_frame(&header)?
                .expect("frame bytes were buffered");
            break (header, frame);
        };

        let channels = header.n_channels() as u16;
        self.spec = AudioSpec::new_with_speaker_mask(
            header.sample_rate,
            channels,
            SampleFormat::Float32,
            // Front centre for mono, front left and right for stereo, as in WAVE.
            Some(if channels == 1 { 0x4 } else { 0x3 }),
        )?;
        self.info.version = match header.version {
            MpegVersion::Mpeg1 => "1",
            MpegVersion::Mpeg2 => "2",
            MpegVersion::Mpeg2p5 => "2.5",
        };
        self.info.layer = match header.layer {
            MpegLayer::Layer1 => 1,
            MpegLayer::Layer2 => 2,
            MpegLayer::Layer3 => 3,
        };
        self.info.sample_rate = header.sample_rate;
        self.info.channels = channels;
        self.info.bitrate = header.bitrate;

        if let Some(tag) = try_read_info_tag(&frame, &header) {
            self.info.has_xing_tag = true;
            let (delay, padding) = match &tag.lame {
                Some(lame) => (lame.enc_delay, lame.enc_padding),
                None => (0, 0),
            };
            if let Some(lame) = tag.lame {
                self.info.encoder = Some(lame.encoder.trim_end_matches(['\0', ' ']).to_owned());
            }
            self.info.encoder_delay = delay;
            self.info.encoder_padding = padding;
            self.skip = u64::from(delay);
            if let Some(count) = tag.num_frames {
                self.info.frame_count = Some(u64::from(count));
                let total = u64::from(count) * header.duration();
                let total = total.saturating_sub(u64::from(delay) + u64::from(padding));
                self.info.total_frames = Some(total);
                self.remaining = Some(total);
            }
        } else if let Some(tag) = try_read_vbri_tag(&frame, &header) {
            self.info.frame_count = Some(u64::from(tag.num_mpeg_frames));
            self.info.total_frames = Some(u64::from(tag.num_mpeg_frames) * header.duration());
        } else {
            self.pending = Some(frame);
        }
        self.first = header;
        Ok(())
    }

    /// Decodes the next frame into `ready`; returns false at the end of the stream.
    fn decode_next_frame(&mut self) -> Result<bool, AudioError> {
        let frame = match self.pending.take() {
            Some(frame) => frame,
            None => loop {
                let first = copy_header(&self.first);
                let Some((header, _)) = self.sync(Some(&first))? else {
                    return Ok(false);
                };
                let Some(frame) = self.take_frame(&header)? else {
                    // A truncated final frame is dropped.
                    return Ok(false);
                };
                // A Xing or VBRI tag after the start of the stream is not audio.
                if is_maybe_info_tag(&frame, &header)
                    && try_read_info_tag(&frame, &header).is_some()
                {
                    continue;
                }
                if is_maybe_vbri_tag(&frame, &header)
                    && try_read_vbri_tag(&frame, &header).is_some()
                {
                    continue;
                }
                break frame;
            },
        };
        let channels = usize::from(self.spec.channels());
        let start = self.ready.len();
        match self.frames.decode(&frame) {
            Ok(buffer) => {
                let frames = buffer.frames();
                self.ready.resize(start + frames * channels, 0.0);
                for channel in 0..channels {
                    let plane = buffer.chan(channel);
                    for (index, sample) in plane.iter().enumerate() {
                        self.ready[start + index * channels + channel] = *sample;
                    }
                }
            }
            Err(SymphoniaError::IoError(error)) if error.kind() != io::ErrorKind::UnexpectedEof => {
                return Err(error.into());
            }
            Err(_) => {
                // Replace a frame that cannot be decoded with silence so the
                // following frames keep their timing.
                let header = header::parse_frame_header(u32::from_be_bytes([
                    frame[0], frame[1], frame[2], frame[3],
                ]))
                .map_err(|_| AudioError::InvalidData("MPEG audio frame header changed"))?;
                self.concealed_frames += 1;
                self.ready
                    .resize(start + header.duration() as usize * channels, 0.0);
            }
        }
        Ok(true)
    }
}

impl<R: Read> AudioDecoder for Mp3Decoder<R> {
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
        let mut wanted = max_frames.min(MAX_READ_FRAMES) as u64;
        if let Some(remaining) = self.remaining {
            wanted = wanted.min(remaining);
        }
        if wanted == 0 {
            return Ok(None);
        }
        let wanted = wanted as usize * channels;
        loop {
            // Drop encoder delay as it arrives.
            let ready = self.ready.len() - self.ready_pos;
            if self.skip > 0 && ready > 0 {
                let drop = (self.skip as usize * channels).min(ready);
                self.ready_pos += drop;
                self.skip -= (drop / channels) as u64;
                continue;
            }
            if ready >= wanted || self.finished {
                break;
            }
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
        if let Some(remaining) = &mut self.remaining {
            *remaining -= (count / channels) as u64;
        }
        PcmBuffer::new(self.spec, Samples::F32(samples))
            .map(Some)
            .map_err(|_| AudioError::InvalidData("MPEG audio decoder produced a partial PCM frame"))
    }
}

fn is_similar(reference: &FrameHeader, header: &FrameHeader) -> bool {
    reference.version == header.version
        && reference.layer == header.layer
        && reference.sample_rate == header.sample_rate
        && reference.n_channels() == header.n_channels()
}

fn copy_header(header: &FrameHeader) -> FrameHeader {
    FrameHeader {
        version: header.version,
        layer: header.layer,
        bitrate: header.bitrate,
        sample_rate: header.sample_rate,
        sample_rate_idx: header.sample_rate_idx,
        channel_mode: header.channel_mode,
        emphasis: header.emphasis,
        is_copyrighted: header.is_copyrighted,
        is_original: header.is_original,
        has_padding: header.has_padding,
        has_crc: header.has_crc,
        frame_size: header.frame_size,
    }
}

fn placeholder_header() -> FrameHeader {
    header::parse_frame_header(0xfffb_9000).expect("MPEG-1 layer 3 128 kbit/s 44.1 kHz header")
}

const XING_TAG_ID: [u8; 4] = *b"Xing";
const INFO_TAG_ID: [u8; 4] = *b"Info";

/// The LAME tag is an extension to the Xing/Info tag.
struct LameTag {
    encoder: String,
    enc_delay: u32,
    enc_padding: u32,
}

/// The Xing/Info tag of a MP3 file.
struct XingInfoTag {
    num_frames: Option<u32>,
    lame: Option<LameTag>,
}

/// Bounds-checked big-endian reads from a byte slice.
struct Bytes<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Bytes<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let bytes = self.buf.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(bytes)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn be_u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    fn be_u24(&mut self) -> Option<u32> {
        let b = self.take(3)?;
        Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }

    fn be_u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }
}

/// CRC-16 with polynomial 0x8005, reflected, initial value 0 (as LAME uses).
fn crc16_ansi(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// Try to read a Xing/Info tag from the provided MPEG frame.
fn try_read_info_tag(buf: &[u8], header: &FrameHeader) -> Option<XingInfoTag> {
    if !is_maybe_info_tag(buf, header) {
        return None;
    }

    // The position of the Xing/Info tag relative to the end of the header is
    // equal to the side information length for the frame.
    let offset = header.side_info_len() + MPEG_HEADER_LEN;
    let mut reader = Bytes { buf, pos: offset };

    let id = reader.take(4)?;
    if id != XING_TAG_ID && id != INFO_TAG_ID {
        return None;
    }

    // Flags indicate what information is provided in this Xing/Info tag.
    let flags = reader.be_u32()?;
    let num_frames = if flags & 0x1 != 0 {
        Some(reader.be_u32()?)
    } else {
        None
    };
    if flags & 0x2 != 0 {
        reader.be_u32()?;
    }
    if flags & 0x4 != 0 {
        reader.take(100)?;
    }
    if flags & 0x8 != 0 {
        reader.be_u32()?;
    }

    /// The full LAME extension size.
    const LAME_EXT_LEN: usize = 36;
    /// The minimal LAME extension size up to the encoder delay and padding fields.
    const MIN_LAME_EXT_LEN: usize = 24;

    let lame = if reader.remaining() >= MIN_LAME_EXT_LEN {
        let encoder: [u8; 9] = reader.take(9)?.try_into().ok()?;
        // Revision, lowpass, replay gain peak, radio and audiophile gain,
        // encoding flags and ABR rate.
        reader.take(1 + 1 + 4 + 2 + 2 + 1 + 1)?;
        let (enc_delay, enc_padding) = {
            let trim = reader.be_u24()?;
            if encoder[..4] == *b"LAME" || encoder[..4] == *b"Lavf" || encoder[..4] == *b"Lavc" {
                let delay = 528 + 1 + (trim >> 12);
                let padding = trim & ((1 << 12) - 1);
                (delay, padding.saturating_sub(528 + 1))
            } else {
                (0, 0)
            }
        };

        // The tag CRC. LAME always includes it regardless of the protection
        // bit, but other encoders may only do so if the protection bit is set.
        let crc_ok = if reader.remaining() >= LAME_EXT_LEN - MIN_LAME_EXT_LEN {
            // Misc flags, MP3 gain, preset and surround info, music length and
            // music CRC.
            reader.take(1 + 1 + 2 + 4 + 2)?;
            if header.has_crc || encoder[..4] == *b"LAME" {
                let crc_pos = reader.pos;
                let crc = reader.be_u16()?;
                crc == crc16_ansi(&buf[..crc_pos])
            } else {
                true
            }
        } else {
            true
        };

        crc_ok.then(|| LameTag {
            encoder: String::from_utf8_lossy(&encoder).into(),
            enc_delay,
            enc_padding,
        })
    } else {
        None
    };

    Some(XingInfoTag { num_frames, lame })
}

/// Perform a fast check to see if the frame contains a Xing/Info tag.
fn is_maybe_info_tag(buf: &[u8], header: &FrameHeader) -> bool {
    const MIN_XING_TAG_LEN: usize = 8;

    if header.layer != MpegLayer::Layer3 {
        return false;
    }
    let offset = header.side_info_len() + MPEG_HEADER_LEN;
    if buf.len() < offset + MIN_XING_TAG_LEN {
        return false;
    }
    let id = &buf[offset..offset + 4];
    if id != XING_TAG_ID && id != INFO_TAG_ID {
        return false;
    }
    // The side information should be zeroed.
    !buf[MPEG_HEADER_LEN..offset].iter().any(|&b| b != 0)
}

const VBRI_TAG_ID: [u8; 4] = *b"VBRI";

/// The contents of a VBRI tag.
struct VbriTag {
    num_mpeg_frames: u32,
}

/// Try to read a VBRI tag from the provided MPEG frame.
fn try_read_vbri_tag(buf: &[u8], header: &FrameHeader) -> Option<VbriTag> {
    if !is_maybe_vbri_tag(buf, header) {
        return None;
    }
    // The VBRI tag is always 32 bytes after the header.
    let mut reader = Bytes {
        buf,
        pos: MPEG_HEADER_LEN + 32,
    };
    if reader.take(4)? != VBRI_TAG_ID {
        return None;
    }
    // The version is always 1.
    if reader.be_u16()? != 1 {
        return None;
    }
    // Delay and quality.
    reader.take(4)?;
    let _num_bytes = reader.be_u32()?;
    let num_mpeg_frames = reader.be_u32()?;
    let _ = reader.u8();
    Some(VbriTag { num_mpeg_frames })
}

/// Perform a fast check to see if the frame contains a VBRI tag.
fn is_maybe_vbri_tag(buf: &[u8], header: &FrameHeader) -> bool {
    const MIN_VBRI_TAG_LEN: usize = 26;
    const VBRI_TAG_OFFSET: usize = 36;

    if header.layer != MpegLayer::Layer3 {
        return false;
    }
    if buf.len() < VBRI_TAG_OFFSET + MIN_VBRI_TAG_LEN {
        return false;
    }
    if buf[VBRI_TAG_OFFSET..VBRI_TAG_OFFSET + 4] != VBRI_TAG_ID {
        return false;
    }
    // The bytes preceding the VBRI tag (mostly the side information) should be all 0.
    !buf[MPEG_HEADER_LEN..VBRI_TAG_OFFSET]
        .iter()
        .any(|&b| b != 0)
}
