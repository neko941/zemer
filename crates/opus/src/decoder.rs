//! Opus packet decoding (RFC 6716, section 4) and Ogg Opus file decoding
//! (RFC 7845).

use std::collections::VecDeque;
use std::io::Read;

use ogg::PAGE_FLAG_EOS;
use zemer_core::{AudioDecoder, AudioError, AudioSpec, Metadata, PcmBuffer, SampleFormat, Samples};

use crate::celt::CeltDecoder;
use crate::ec::EcDecoder;
use crate::packet::{Bandwidth, Mode, OpusPacket, parse_multistream_packet};
use crate::silk::{LostFlag, SilkControl, SilkDecoder};
use crate::{OpusHead, OpusStreamReader};

/// Largest packet duration Opus allows, in 48 kHz samples per channel.
pub const MAX_PACKET_SAMPLES: usize = 5_760;
const MAX_READ_FRAMES: usize = 8_192;

fn packet_error(_: crate::PacketError) -> AudioError {
    AudioError::InvalidData("malformed Opus packet")
}

/// Frame sizes in 48 kHz samples: 20, 10, 5 and 2.5 ms.
const F20: usize = 960;
const F10: usize = 480;
const F5: usize = 240;
const F2_5: usize = 120;

/// Decodes the packets of one Opus elementary stream to 48 kHz float PCM.
#[derive(Clone)]
pub struct OpusPacketDecoder {
    channels: usize,
    celt: CeltDecoder,
    silk: SilkDecoder,
    silk_control: SilkControl,
    /// Parameters of the packet being decoded (`st->mode` and friends).
    mode: Mode,
    bandwidth: Bandwidth,
    frame_size: usize,
    stream_channels: usize,
    prev_mode: Option<Mode>,
    prev_redundancy: bool,
    final_range: u32,
}

impl OpusPacketDecoder {
    /// Creates a decoder producing `channels` (1 or 2) interleaved channels.
    pub fn new(channels: usize) -> Result<Self, AudioError> {
        if !(1..=2).contains(&channels) {
            return Err(AudioError::InvalidData(
                "an Opus stream decodes to one or two channels",
            ));
        }
        Ok(Self {
            channels,
            celt: CeltDecoder::new(channels),
            silk: SilkDecoder::new(),
            silk_control: SilkControl {
                channels_api: channels,
                channels_internal: channels,
                api_sample_rate: 48_000,
                internal_sample_rate: 16_000,
                payload_size_ms: 20,
            },
            mode: Mode::Celt,
            bandwidth: Bandwidth::Full,
            frame_size: F2_5,
            stream_channels: channels,
            prev_mode: None,
            prev_redundancy: false,
            final_range: 0,
        })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Resets all inter-frame state, as after a seek.
    pub fn reset(&mut self) {
        if let Ok(fresh) = Self::new(self.channels) {
            *self = fresh;
        }
    }

    /// Range coder state after the last decoded frame, as compared by the
    /// RFC 6716 conformance tests.
    pub fn final_range(&self) -> u32 {
        self.final_range
    }

    /// Decodes one packet and appends its interleaved samples to `out`.
    /// Returns the number of samples per channel produced.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<usize, AudioError> {
        let parsed = OpusPacket::parse(packet).map_err(packet_error)?;
        self.decode_parsed(&parsed, out)
    }

    pub(crate) fn decode_parsed(
        &mut self,
        packet: &OpusPacket<'_>,
        out: &mut Vec<f32>,
    ) -> Result<usize, AudioError> {
        let toc = packet.toc();
        self.mode = toc.mode();
        self.bandwidth = toc.bandwidth();
        self.frame_size = usize::from(toc.frame_samples_48k);
        self.stream_channels = if toc.stereo { 2 } else { 1 };
        let frame_size = self.frame_size;
        let start = out.len();
        let total = packet.frames().len() * frame_size * self.channels;
        out.try_reserve(total)
            .map_err(|_| AudioError::InvalidData("Opus PCM allocation failed"))?;
        out.resize(start + total, 0.0);
        for (index, frame) in packet.frames().iter().enumerate() {
            let offset = start + index * frame_size * self.channels;
            let target = &mut out[offset..offset + frame_size * self.channels];
            if let Err(error) = self.decode_frame(Some(frame), frame_size, target) {
                out.truncate(start);
                return Err(error);
            }
        }
        Ok(packet.frames().len() * frame_size)
    }

    /// Produces `samples` per channel of concealment for a lost packet.
    pub fn decode_lost(&mut self, samples: usize, out: &mut Vec<f32>) {
        let mut remaining = samples;
        while remaining > 0 {
            let size = [960, 480, 240, 120]
                .into_iter()
                .find(|&size| size <= remaining)
                .unwrap_or(120);
            let start = out.len();
            out.resize(start + size * self.channels, 0.0);
            let produced = self
                .decode_frame(None, size, &mut out[start..])
                .unwrap_or(size)
                .clamp(1, size);
            out.truncate(start + produced * self.channels);
            remaining = remaining.saturating_sub(produced);
        }
        self.final_range = 0;
    }

    fn end_band(&self) -> usize {
        match self.bandwidth {
            Bandwidth::Narrow => 13,
            Bandwidth::Medium | Bandwidth::Wide => 17,
            Bandwidth::Superwide => 19,
            Bandwidth::Full => 21,
        }
    }

    /// Decodes one Opus frame, or conceals one when `data` is missing or
    /// shorter than two bytes (`opus_decode_frame` in RFC 6716). Returns the
    /// samples per channel written to `pcm`. Translated from the RFC 6716
    /// reference decoder (BSD license); see LICENSES/NOTICE.
    fn decode_frame(
        &mut self,
        data: Option<&[u8]>,
        mut frame_size: usize,
        pcm: &mut [f32],
    ) -> Result<usize, AudioError> {
        let ch = self.channels;
        let data = data.filter(|data| data.len() > 1);
        if data.is_none() {
            frame_size = frame_size.min(self.frame_size);
        }
        let (audiosize, mode) = match (data, self.prev_mode) {
            (Some(_), _) => (self.frame_size, self.mode),
            (None, Some(prev)) => (frame_size, prev),
            (None, None) => {
                pcm[..frame_size * ch].fill(0.0);
                return Ok(frame_size);
            }
        };
        if data.is_none() && frame_size > F20 && mode != Mode::Silk {
            let mut done = 0;
            while done < frame_size {
                let size = F20.min(frame_size - done);
                self.decode_frame(None, size, &mut pcm[done * ch..])?;
                done += size;
            }
            return Ok(frame_size);
        }

        let mut pcm_transition = [0.0_f32; F5 * 2];
        let mut transition = false;
        if data.is_some() {
            if let Some(prev) = self.prev_mode {
                let to_celt = mode == Mode::Celt && prev != Mode::Celt && !self.prev_redundancy;
                let from_celt = mode != Mode::Celt && prev == Mode::Celt;
                if to_celt || from_celt {
                    transition = true;
                    if mode == Mode::Celt {
                        self.decode_frame(None, F5.min(audiosize), &mut pcm_transition)?;
                    }
                }
            }
        }
        if audiosize > frame_size {
            return Err(AudioError::InvalidData("Opus frame larger than its packet"));
        }
        frame_size = audiosize;

        let bytes = data.unwrap_or(&[]);
        let mut dec = EcDecoder::new(bytes);
        let mut pcm_silk = vec![0_i16; F10.max(frame_size) * ch];
        if mode != Mode::Celt {
            if self.prev_mode == Some(Mode::Celt) {
                self.silk.reset();
            }
            self.silk_control.payload_size_ms = (audiosize / 48).max(10);
            if data.is_some() {
                self.silk_control.channels_internal = self.stream_channels;
                self.silk_control.internal_sample_rate = match (mode, self.bandwidth) {
                    (Mode::Silk, Bandwidth::Narrow) => 8_000,
                    (Mode::Silk, Bandwidth::Medium) => 12_000,
                    _ => 16_000,
                };
            }
            let lost = if data.is_some() {
                LostFlag::Normal
            } else {
                LostFlag::Lost
            };
            let mut decoded = 0;
            while decoded < frame_size {
                let first = decoded == 0;
                let target = &mut pcm_silk[decoded * ch..];
                match self
                    .silk
                    .decode(&mut dec, &self.silk_control, lost, first, target)
                {
                    Ok(n) if n > 0 => decoded += n,
                    _ if lost == LostFlag::Lost => {
                        target.fill(0);
                        break;
                    }
                    _ => return Err(AudioError::InvalidData("invalid SILK frame in Opus packet")),
                }
            }
        }

        let mut len = bytes.len() as i64;
        let mut redundancy = false;
        let mut celt_to_silk = false;
        let mut redundancy_bytes = 0_i64;
        let hybrid = mode == Mode::Hybrid;
        if mode != Mode::Celt
            && data.is_some()
            && i64::from(dec.tell()) + 17 + 20 * i64::from(hybrid) <= 8 * len
        {
            redundancy = if hybrid { dec.bit_logp(12) } else { true };
            if redundancy {
                celt_to_silk = dec.bit_logp(1);
                redundancy_bytes = if hybrid {
                    i64::from(dec.uint(256)) + 2
                } else {
                    len - ((i64::from(dec.tell()) + 7) >> 3)
                };
                len -= redundancy_bytes;
                if len * 8 < i64::from(dec.tell()) {
                    len = 0;
                    redundancy_bytes = 0;
                    redundancy = false;
                }
                dec.shrink_storage(redundancy_bytes as usize);
            }
        }
        let start_band = if mode != Mode::Celt { 17 } else { 0 };
        let end_band = self.end_band();
        self.celt.set_end_band(end_band);
        let stream_channels = self.stream_channels;
        if redundancy {
            transition = false;
        }
        if transition && mode != Mode::Celt {
            self.decode_frame(None, F5.min(audiosize), &mut pcm_transition)?;
        }

        let len = len as usize;
        let redundant = if redundancy {
            &bytes[len..len + redundancy_bytes as usize]
        } else {
            &[][..]
        };
        let mut redundant_audio = [0.0_f32; F5 * 2];
        let mut redundant_rng = 0;
        if redundancy && celt_to_silk {
            self.celt.set_start_band(0);
            let mut rdec = EcDecoder::new(redundant);
            self.celt.decode(
                &mut rdec,
                redundant.len(),
                F5,
                stream_channels,
                &mut redundant_audio[..F5 * ch],
            );
            redundant_rng = self.celt.final_range();
        }
        self.celt.set_start_band(start_band);
        if mode != Mode::Silk {
            let celt_frame_size = F20.min(frame_size);
            if self.prev_mode.is_some_and(|prev| prev != mode) && !self.prev_redundancy {
                self.celt.reset();
            }
            self.celt.decode(
                &mut dec,
                len,
                celt_frame_size,
                stream_channels,
                &mut pcm[..celt_frame_size * ch],
            );
        } else {
            pcm[..frame_size * ch].fill(0.0);
            if self.prev_mode == Some(Mode::Hybrid)
                && !(redundancy && celt_to_silk && self.prev_redundancy)
            {
                self.celt.set_start_band(0);
                let silence = [0xFF_u8, 0xFF];
                let mut sdec = EcDecoder::new(&silence);
                self.celt
                    .decode(&mut sdec, 2, F2_5, stream_channels, &mut pcm[..F2_5 * ch]);
            }
        }
        if mode != Mode::Celt {
            for (out, &silk) in pcm[..frame_size * ch].iter_mut().zip(&pcm_silk) {
                *out += f32::from(silk) * (1.0 / 32_768.0);
            }
        }

        if redundancy && !celt_to_silk {
            self.celt.reset();
            self.celt.set_start_band(0);
            let mut rdec = EcDecoder::new(redundant);
            self.celt.decode(
                &mut rdec,
                redundant.len(),
                F5,
                stream_channels,
                &mut redundant_audio[..F5 * ch],
            );
            redundant_rng = self.celt.final_range();
            let tail = (frame_size - F2_5) * ch;
            let faded = smooth_fade(
                &pcm[tail..tail + F2_5 * ch],
                &redundant_audio[F2_5 * ch..F5 * ch],
                ch,
            );
            pcm[tail..tail + F2_5 * ch].copy_from_slice(&faded[..F2_5 * ch]);
        }
        if redundancy && celt_to_silk {
            pcm[..F2_5 * ch].copy_from_slice(&redundant_audio[..F2_5 * ch]);
            let faded = smooth_fade(
                &redundant_audio[F2_5 * ch..F5 * ch],
                &pcm[F2_5 * ch..F5 * ch],
                ch,
            );
            pcm[F2_5 * ch..F5 * ch].copy_from_slice(&faded[..F2_5 * ch]);
        }
        if transition {
            if audiosize >= F5 {
                pcm[..F2_5 * ch].copy_from_slice(&pcm_transition[..F2_5 * ch]);
                let faded = smooth_fade(
                    &pcm_transition[F2_5 * ch..F5 * ch],
                    &pcm[F2_5 * ch..F5 * ch],
                    ch,
                );
                pcm[F2_5 * ch..F5 * ch].copy_from_slice(&faded[..F2_5 * ch]);
            } else {
                let faded = smooth_fade(&pcm_transition[..F2_5 * ch], &pcm[..F2_5 * ch], ch);
                pcm[..F2_5 * ch].copy_from_slice(&faded[..F2_5 * ch]);
            }
        }

        self.final_range = if len <= 1 {
            0
        } else {
            dec.rng() ^ redundant_rng
        };
        self.prev_mode = Some(mode);
        self.prev_redundancy = redundancy && !celt_to_silk;
        Ok(audiosize)
    }
}

/// Crossfades from `in1` to `in2` over 2.5 ms with the squared CELT window.
fn smooth_fade(in1: &[f32], in2: &[f32], channels: usize) -> [f32; F2_5 * 2] {
    let window = crate::celt::window();
    let mut out = [0.0_f32; F2_5 * 2];
    for (i, &win) in window.iter().enumerate().take(F2_5) {
        let w = win * win;
        for c in 0..channels {
            let k = i * channels + c;
            out[k] = w * in2[k] + (1.0 - w) * in1[k];
        }
    }
    out
}

/// Decodes multistream Opus packets (RFC 7845, section 5.1.1) to output
/// channels in channel-mapping order.
#[derive(Clone)]
pub struct OpusMultistreamDecoder {
    streams: Vec<OpusPacketDecoder>,
    coupled: usize,
    mapping: Vec<u8>,
}

impl OpusMultistreamDecoder {
    pub fn new(stream_count: u8, coupled_count: u8, mapping: &[u8]) -> Result<Self, AudioError> {
        let streams = usize::from(stream_count);
        let coupled = usize::from(coupled_count);
        if streams == 0 || coupled > streams || mapping.is_empty() {
            return Err(AudioError::InvalidData("invalid Opus channel mapping"));
        }
        let decoded_channels = streams + coupled;
        if mapping
            .iter()
            .any(|&index| index != 255 && usize::from(index) >= decoded_channels)
        {
            return Err(AudioError::InvalidData(
                "Opus channel mapping names a missing stream",
            ));
        }
        let streams = (0..streams)
            .map(|index| OpusPacketDecoder::new(if index < coupled { 2 } else { 1 }))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            streams,
            coupled,
            mapping: mapping.to_vec(),
        })
    }

    /// Builds the decoder an `OpusHead` describes.
    pub fn from_head(head: &OpusHead) -> Result<Self, AudioError> {
        if head.mapping_family == 0 {
            let channels = head.channels;
            if !(1..=2).contains(&channels) {
                return Err(AudioError::InvalidFormat(
                    "Opus mapping family 0 carries one or two channels",
                ));
            }
            let coupled = u8::from(channels == 2);
            let mapping: Vec<u8> = (0..channels).collect();
            return Self::new(1, coupled, &mapping);
        }
        Self::new(head.stream_count, head.coupled_count, &head.channel_mapping)
    }

    pub fn channels(&self) -> usize {
        self.mapping.len()
    }

    pub fn reset(&mut self) {
        for stream in &mut self.streams {
            stream.reset();
        }
    }

    /// Decodes one multistream packet and appends interleaved output.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<usize, AudioError> {
        let count = u8::try_from(self.streams.len())
            .map_err(|_| AudioError::InvalidData("too many Opus streams"))?;
        let packets = parse_multistream_packet(packet, count).map_err(packet_error)?;
        let mut decoded = Vec::with_capacity(self.streams.len());
        let mut samples = None;
        for (stream, packet) in self.streams.iter_mut().zip(&packets) {
            let mut pcm = Vec::new();
            let n = stream.decode_parsed(packet, &mut pcm)?;
            if samples.is_some_and(|previous| previous != n) {
                return Err(AudioError::InvalidData("Opus stream durations differ"));
            }
            samples = Some(n);
            decoded.push(pcm);
        }
        let samples = samples.unwrap_or(0);
        self.interleave(&decoded, samples, out)?;
        Ok(samples)
    }

    /// Conceals a lost packet of `samples` per channel.
    pub fn decode_lost(&mut self, samples: usize, out: &mut Vec<f32>) -> Result<(), AudioError> {
        let mut decoded = Vec::with_capacity(self.streams.len());
        for stream in &mut self.streams {
            let mut pcm = Vec::new();
            stream.decode_lost(samples, &mut pcm);
            decoded.push(pcm);
        }
        self.interleave(&decoded, samples, out)
    }

    fn interleave(
        &self,
        decoded: &[Vec<f32>],
        samples: usize,
        out: &mut Vec<f32>,
    ) -> Result<(), AudioError> {
        let channels = self.mapping.len();
        let start = out.len();
        out.try_reserve(samples * channels)
            .map_err(|_| AudioError::InvalidData("Opus PCM allocation failed"))?;
        out.resize(start + samples * channels, 0.0);
        for (channel, &index) in self.mapping.iter().enumerate() {
            if index == 255 {
                continue;
            }
            let index = usize::from(index);
            let (stream, sub, width) = if index < 2 * self.coupled {
                (index / 2, index % 2, 2)
            } else {
                (index - self.coupled, 0, 1)
            };
            let source = &decoded[stream];
            for i in 0..samples {
                out[start + i * channels + channel] = source[i * width + sub];
            }
        }
        Ok(())
    }
}

/// Vorbis channel order to WAVE order and speaker mask (RFC 7845, 5.1.1.2).
fn family1_layout(channels: usize) -> Option<(&'static [usize], u32)> {
    Some(match channels {
        1 => (&[0], 0x4),
        2 => (&[0, 1], 0x3),
        3 => (&[0, 2, 1], 0x7),
        4 => (&[0, 1, 2, 3], 0x33),
        5 => (&[0, 2, 1, 3, 4], 0x37),
        6 => (&[0, 2, 1, 5, 3, 4], 0x3F),
        7 => (&[0, 2, 1, 6, 5, 3, 4], 0x70F),
        8 => (&[0, 2, 1, 7, 5, 6, 3, 4], 0x63F),
        _ => return None,
    })
}

/// Streaming Ogg Opus decoder that returns interleaved float32 PCM at 48 kHz.
///
/// Pre-skip, output gain and end trimming follow RFC 7845. Mapping family 1
/// output is reordered to WAVE channel order and carries a speaker mask.
pub struct OpusDecoder<R> {
    stream: OpusStreamReader<R>,
    decoder: OpusMultistreamDecoder,
    spec: AudioSpec,
    metadata: Metadata,
    order: Option<&'static [usize]>,
    gain: f32,
    pre_skip: u64,
    /// Decoded samples per channel so far, including pre-skip.
    decoded: u64,
    /// Decoded sample index of the first sample held in `scratch`.
    page_first: u64,
    /// Granule position of decoded sample zero, once known.
    granule_offset: Option<u64>,
    /// Decoded sample index at which output stops.
    end: Option<u64>,
    ready: VecDeque<f32>,
    scratch: Vec<f32>,
    finished: bool,
}

impl<R: Read> OpusDecoder<R> {
    pub fn new(reader: R) -> Result<Self, AudioError> {
        let stream = OpusStreamReader::new(reader)?;
        let head = stream.head().clone();
        let decoder = OpusMultistreamDecoder::from_head(&head)?;
        let channels = usize::from(head.channels);
        let (order, mask) = match head.mapping_family {
            1 => family1_layout(channels)
                .map_or((None, None), |(order, mask)| (Some(order), Some(mask))),
            _ => (None, None),
        };
        let spec = AudioSpec::new_with_speaker_mask(
            48_000,
            u16::from(head.channels),
            SampleFormat::Float32,
            mask,
        )
        .map_err(|_| AudioError::InvalidFormat("invalid Opus channel count"))?;
        let mut metadata = Metadata::default();
        for comment in stream.tags().comments() {
            if let Some((key, value)) = comment.split_once('=') {
                if !key.eq_ignore_ascii_case("R128_TRACK_GAIN")
                    && !key.eq_ignore_ascii_case("R128_ALBUM_GAIN")
                {
                    metadata.insert(key, value.to_owned());
                }
            }
        }
        let gain = 10_f32.powf(f32::from(head.output_gain_q8) / (20.0 * 256.0));
        Ok(Self {
            stream,
            decoder,
            spec,
            metadata,
            order,
            gain,
            pre_skip: u64::from(head.pre_skip),
            decoded: 0,
            page_first: 0,
            granule_offset: None,
            end: None,
            ready: VecDeque::new(),
            scratch: Vec::new(),
            finished: false,
        })
    }

    pub fn head(&self) -> &OpusHead {
        self.stream.head()
    }

    fn decode_next_packet(&mut self) -> Result<(), AudioError> {
        let Some(audio) = self.stream.next_audio_packet()? else {
            self.finished = true;
            return self.flush_page();
        };
        let samples = self
            .decoder
            .decode(&audio.packet.bytes, &mut self.scratch)? as u64;
        self.decoded += samples;
        let eos = audio.packet.page_flags & PAGE_FLAG_EOS != 0;
        if !audio.owns_granule || audio.packet.page_granule_position == u64::MAX {
            return Ok(());
        }
        let granule = audio.packet.page_granule_position;
        if self.granule_offset.is_none() {
            if granule >= self.decoded {
                self.granule_offset = Some(granule - self.decoded);
            } else if eos {
                // A stream ending on its first audio page may trim samples.
                self.granule_offset = Some(0);
            } else {
                return Err(AudioError::InvalidData(
                    "Ogg Opus granule position precedes the decoded audio",
                ));
            }
        }
        if eos {
            let offset = self.granule_offset.unwrap_or(0);
            self.end = Some(granule.saturating_sub(offset));
            self.finished = true;
        }
        self.flush_page()
    }

    /// Moves the decoded samples of the current page to the ready queue,
    /// dropping pre-skip and anything past the end-trimmed length. Samples
    /// wait for the page's granule position because end trimming may cut
    /// into any packet of the final page.
    fn flush_page(&mut self) -> Result<(), AudioError> {
        let channels = self.decoder.channels();
        let first = self.page_first;
        let keep_from = self.pre_skip.max(first);
        let keep_to = self.end.unwrap_or(u64::MAX).min(self.decoded);
        if keep_from < keep_to {
            let from = (keep_from - first) as usize;
            let to = (keep_to - first) as usize;
            self.ready
                .try_reserve((to - from) * channels)
                .map_err(|_| AudioError::InvalidData("Opus PCM allocation failed"))?;
            for frame in self.scratch[from * channels..to * channels].chunks_exact(channels) {
                match self.order {
                    Some(order) => self
                        .ready
                        .extend(order.iter().map(|&index| frame[index] * self.gain)),
                    None => self
                        .ready
                        .extend(frame.iter().map(|value| value * self.gain)),
                }
            }
        }
        self.scratch.clear();
        self.page_first = self.decoded;
        Ok(())
    }
}

impl<R: Read> AudioDecoder for OpusDecoder<R> {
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
        let target = max_frames.min(MAX_READ_FRAMES) * channels;
        while self.ready.len() < target && !self.finished {
            self.decode_next_packet()?;
        }
        if self.ready.is_empty() {
            return Ok(None);
        }
        let count = self.ready.len().min(target);
        let samples: Vec<f32> = self.ready.drain(..count).collect();
        PcmBuffer::new(self.spec, Samples::F32(samples))
            .map(Some)
            .map_err(|_| AudioError::InvalidData("Opus decoder produced a partial PCM frame"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multistream_mapping_routes_coupled_and_mono_streams() {
        let decoder = OpusMultistreamDecoder::new(2, 1, &[0, 2, 1, 255]).unwrap();
        let decoded = vec![vec![1.0, 2.0, 1.5, 2.5], vec![3.0, 3.5]];
        let mut out = Vec::new();
        decoder.interleave(&decoded, 2, &mut out).unwrap();
        assert_eq!(out, vec![1.0, 3.0, 2.0, 0.0, 1.5, 3.5, 2.5, 0.0]);
    }

    #[test]
    fn multistream_rejects_mappings_to_missing_streams() {
        assert!(OpusMultistreamDecoder::new(1, 0, &[1]).is_err());
        assert!(OpusMultistreamDecoder::new(1, 2, &[0]).is_err());
    }

    #[test]
    fn family1_layouts_are_permutations() {
        for channels in 1..=8 {
            let (order, mask) = family1_layout(channels).unwrap();
            let mut sorted = order.to_vec();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..channels).collect::<Vec<_>>());
            assert_eq!(mask.count_ones() as usize, channels);
        }
    }
}
