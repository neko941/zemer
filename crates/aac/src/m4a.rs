// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Written for Zemer. Covered by the MPL-2.0 together with the decoder it drives.

use std::io::{Read, Seek};

use mp4::{AudioCodec, AudioTrack, Gapless, Mp4Reader};
use zemer_core::{AudioDecoder, AudioError, AudioSpec, Metadata, PcmBuffer, Samples};

use crate::adts::AacFrameDecoder;

const MAX_READ_FRAMES: usize = 1 << 16;

/// What an MP4 AAC track says about its stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mp4AacInfo {
    /// The track's ID from `tkhd`.
    pub track_id: u32,
    /// The sample-entry rate and channel count, as stored in the file.
    pub stored_sample_rate: u32,
    pub stored_channels: u16,
    /// The AudioSpecificConfig of the track.
    pub decoder_config: Vec<u8>,
    /// Number of AAC access units in the track.
    pub access_units: usize,
    /// Encoder delay and valid length applied to the output, if known.
    pub gapless: Option<Gapless>,
    /// Whether the samples came from movie fragments.
    pub fragmented: bool,
}

/// Decoder for the first AAC track of an MP4 or M4A file, producing
/// interleaved Float32 with the encoder delay and padding removed when the
/// file records them.
pub struct Mp4AacDecoder<R> {
    reader: Mp4Reader<R>,
    track: usize,
    next_sample: usize,
    sample_count: usize,
    frame_decoder: AacFrameDecoder,
    spec: AudioSpec,
    info: Mp4AacInfo,
    packet: Vec<u8>,
    ready: Vec<f32>,
    ready_pos: usize,
    /// Output frames still to drop from the start.
    skip: u64,
    /// Output frames still to produce, when the length is known.
    remaining: Option<u64>,
    concealed_frames: u64,
}

impl<R: Read + Seek> Mp4AacDecoder<R> {
    /// Opens the file and prepares to decode its first AAC track.
    pub fn new(input: R) -> Result<Self, AudioError> {
        let reader = Mp4Reader::new(input)?;
        let (track, found) = reader
            .tracks()
            .iter()
            .enumerate()
            .find(|(_, track)| matches!(track.codec, AudioCodec::Aac { .. }))
            .ok_or_else(|| unsupported_codec(&reader.tracks()[0]))?;
        let AudioCodec::Aac { decoder_config, .. } = &found.codec else {
            unreachable!("the track was chosen for its AAC codec");
        };
        let frame_decoder = if decoder_config.len() >= 2 {
            AacFrameDecoder::from_audio_specific_config(decoder_config)?
        } else {
            AacFrameDecoder::new_lc(found.sample_rate, found.channels)?
        };
        let spec = frame_decoder.spec();
        let gapless = found.gapless(spec.sample_rate());
        let info = Mp4AacInfo {
            track_id: found.id,
            stored_sample_rate: found.sample_rate,
            stored_channels: found.channels,
            decoder_config: decoder_config.clone(),
            access_units: found.samples().len(),
            gapless,
            fragmented: reader.is_fragmented(),
        };
        let sample_count = found.samples().len();
        Ok(Self {
            reader,
            track,
            next_sample: 0,
            sample_count,
            frame_decoder,
            spec,
            info,
            packet: Vec::new(),
            ready: Vec::new(),
            ready_pos: 0,
            skip: gapless.map_or(0, |gapless| gapless.priming),
            remaining: gapless.and_then(|gapless| gapless.length),
            concealed_frames: 0,
        })
    }

    pub fn info(&self) -> &Mp4AacInfo {
        &self.info
    }

    /// The major brand of the file, such as `M4A `.
    pub fn major_brand(&self) -> Option<[u8; 4]> {
        self.reader.major_brand()
    }

    /// Access units that failed to decode and were replaced by silence.
    pub fn concealed_frames(&self) -> u64 {
        self.concealed_frames
    }

    /// Output frames after gapless trimming, when the file records them.
    pub fn total_frames(&self) -> Option<u64> {
        self.info.gapless.and_then(|gapless| gapless.length)
    }

    fn decode_next(&mut self) -> Result<bool, AudioError> {
        if self.next_sample >= self.sample_count || self.remaining == Some(0) {
            return Ok(false);
        }
        self.reader
            .read_sample(self.track, self.next_sample, &mut self.packet)?;
        self.next_sample += 1;
        let channels = usize::from(self.spec.channels());
        let frames = match self.frame_decoder.decode(&self.packet) {
            Ok(block) => {
                let Samples::F32(samples) = block.samples() else {
                    unreachable!("the AAC decoder produces Float32");
                };
                self.ready.extend_from_slice(samples);
                block.frames()
            }
            Err(AudioError::Io(error)) => return Err(AudioError::Io(error)),
            Err(_) => {
                self.concealed_frames += 1;
                let frames = self.frame_decoder.frames_per_packet();
                self.ready.resize(self.ready.len() + frames * channels, 0.0);
                frames
            }
        };
        self.trim(frames, channels);
        Ok(true)
    }

    /// Applies the priming and length limits to the frames just appended.
    fn trim(&mut self, frames: usize, channels: usize) {
        let start = self.ready.len() - frames * channels;
        let drop = self.skip.min(frames as u64) as usize;
        if drop > 0 {
            self.ready.drain(start..start + drop * channels);
            self.skip -= drop as u64;
        }
        if let Some(remaining) = self.remaining.as_mut() {
            let kept = frames - drop;
            let keep = (*remaining).min(kept as u64) as usize;
            self.ready.truncate(start + keep * channels);
            *remaining -= keep as u64;
        }
    }
}

fn unsupported_codec(track: &AudioTrack) -> AudioError {
    match track.codec {
        AudioCodec::Alac(_) => AudioError::Unsupported("MP4 track is Apple Lossless (ALAC)"),
        AudioCodec::MpegAudio => AudioError::Unsupported("MP4 track is MPEG audio (MP3)"),
        AudioCodec::Flac => AudioError::Unsupported("MP4 track is FLAC"),
        AudioCodec::Opus => AudioError::Unsupported("MP4 track is Opus"),
        AudioCodec::Ac3 => AudioError::Unsupported("MP4 track is AC-3"),
        AudioCodec::Eac3 => AudioError::Unsupported("MP4 track is E-AC-3"),
        _ => AudioError::Unsupported("MP4 audio track codec is not supported"),
    }
}

impl<R: Read + Seek> AudioDecoder for Mp4AacDecoder<R> {
    fn spec(&self) -> AudioSpec {
        self.spec
    }

    fn metadata(&self) -> &Metadata {
        self.reader.metadata()
    }

    fn read_frames(&mut self, max_frames: usize) -> Result<Option<PcmBuffer>, AudioError> {
        if max_frames == 0 {
            return Err(AudioError::InvalidData(
                "max_frames must be greater than zero",
            ));
        }
        let channels = usize::from(self.spec.channels());
        let wanted = max_frames.min(MAX_READ_FRAMES) * channels;
        while self.ready.len() - self.ready_pos < wanted {
            if self.ready_pos > 0 {
                self.ready.drain(..self.ready_pos);
                self.ready_pos = 0;
            }
            if !self.decode_next()? {
                break;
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
