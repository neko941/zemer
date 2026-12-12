// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Written for Zemer. Covered by the MPL-2.0 together with the decoder it
// drives. It joins the AAC-LC core ported from Symphonia to the SBR and PS
// tools of the MIT-licensed `zemer-sbr` crate, and puts the channels in
// WAVE order.

use std::io;

use symphonia_core::audio::{AudioBuffer, Signal};
use symphonia_core::errors::Error as SymphoniaError;
use zemer_core::{AudioError, AudioSpec, PcmBuffer, SampleFormat, Samples};

use crate::aac::{self, ElementKind, PsSignal, SbrSignal};

/// Samples per channel of an AAC-LC frame.
pub(crate) const CORE_FRAME: usize = 1024;

/// The full scale of the core's samples that the SBR tool works at: SBR
/// envelopes are coded as absolute energies of 16-bit audio.
const FULL_SCALE: f64 = 32_768.0;

/// The highest output rate of SBR (ISO/IEC 14496-3, Table 1.11): above it,
/// the downsampled SBR tool is used.
const MAX_SBR_RATE: u32 = 96_000;

pub(crate) fn map_error(error: SymphoniaError) -> AudioError {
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

/// The channel count of an MPEG-4 `channelConfiguration` from 1 to 7.
pub(crate) fn configuration_channels(configuration: u8) -> Option<u16> {
    match configuration {
        1..=6 => Some(u16::from(configuration)),
        7 => Some(8),
        _ => None,
    }
}

/// How the core's channels, in the order of their elements, map to the
/// output: the WAVE speaker mask and, for each output channel in WAVE
/// order, the core channel it takes.
fn layout(channels: usize) -> Option<(u32, &'static [usize])> {
    // Channel configurations of ISO/IEC 14496-3, Table 1.19, with surround
    // channels taken as side channels, as ffmpeg does.
    Some(match channels {
        // C
        1 => (0x4, &[0]),
        // L R
        2 => (0x3, &[0, 1]),
        // C, L R → FL FR FC
        3 => (0x7, &[1, 2, 0]),
        // C, L R, Cs → FL FR FC BC
        4 => (0x107, &[1, 2, 0, 3]),
        // C, L R, Ls Rs → FL FR FC SL SR
        5 => (0x607, &[1, 2, 0, 3, 4]),
        // C, L R, Ls Rs, LFE → FL FR FC LFE SL SR
        6 => (0x60F, &[1, 2, 0, 5, 3, 4]),
        // C, Lc Rc, L R, Ls Rs, LFE → FL FR FC LFE FLC FRC SL SR
        8 => (0x6CF, &[3, 4, 0, 7, 1, 2, 5, 6]),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sbr {
    /// No SBR: the core's output is the output.
    Off,
    /// The configuration does not say; the first decoded frame decides.
    Implicit,
    /// SBR doubles the core's rate, unless it is downsampled.
    On { downsampled: bool },
}

/// Decoder for raw AAC frames (`raw_data_block()`s), as carried by MP4 and
/// other containers, producing interleaved Float32 in WAVE channel order.
///
/// It decodes AAC-LC with one to eight channels (channel configurations 1
/// to 7), with spectral band replication (HE-AAC) and parametric stereo
/// (HE-AAC v2).
///
/// Where the configuration does not signal SBR, as with ADTS and with many
/// MP4 files, the first decoded frame decides whether the stream carries it,
/// and so the output's rate and channel count. [`spec`](Self::spec) is final
/// once a frame has decoded.
pub struct AacFrameDecoder {
    core: aac::AacDecoder,
    core_rate: u32,
    core_channels: usize,
    sbr: Sbr,
    ps: PsSignal,
    /// The SBR tool of each audio channel element, by its place in the block.
    elements: Vec<Option<sbr::Element>>,
    spec: AudioSpec,
    planes: Vec<Vec<f64>>,
}

impl AacFrameDecoder {
    /// Creates a decoder from an MPEG-4 AudioSpecificConfig (for example the
    /// payload of an MP4 `esds` decoder-specific descriptor).
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Self, AudioError> {
        let core = aac::AacDecoder::from_audio_specific_config(config).map_err(map_error)?;
        Self::with_core(core)
    }

    /// Creates an AAC-LC decoder for the given sample rate and channel count,
    /// whose frames may carry SBR and PS data.
    pub fn new_lc(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
        let core =
            aac::AacDecoder::new_lc(sample_rate, usize::from(channels)).map_err(map_error)?;
        Self::with_core(core)
    }

    fn with_core(core: aac::AacDecoder) -> Result<Self, AudioError> {
        let core_rate = core.sample_rate();
        let core_channels = core.channels();
        if layout(core_channels).is_none() {
            return Err(AudioError::Unsupported(
                "AAC channel configuration is not supported",
            ));
        }
        let sbr = match core.sbr_signal() {
            SbrSignal::Unsignalled => Sbr::Implicit,
            SbrSignal::Absent => Sbr::Off,
            // An extension rate equal to the core's is that of the
            // downsampled SBR tool (ISO/IEC 14496-3, Table 1.11, note a).
            SbrSignal::Present { sample_rate } => Sbr::On {
                downsampled: sample_rate == core_rate,
            },
        };
        let mut decoder = Self {
            core,
            core_rate,
            core_channels,
            sbr,
            ps: PsSignal::Unsignalled,
            elements: Vec::new(),
            spec: AudioSpec::new(core_rate, 1, SampleFormat::Float32)?,
            planes: Vec::new(),
        };
        decoder.ps = decoder.core.ps_signal();
        decoder.spec = decoder.output_spec()?;
        Ok(decoder)
    }

    /// Whether the output is the parametric stereo of a mono stream with SBR,
    /// or its mono signal in two channels where the stream carries no PS data
    /// (ISO/IEC 14496-3, 1.6.6.3).
    fn parametric(&self) -> bool {
        matches!(self.sbr, Sbr::On { .. }) && self.ps != PsSignal::Absent && self.core_channels == 1
    }

    fn output_rate(&self) -> u32 {
        match self.sbr {
            Sbr::On { downsampled: false } => 2 * self.core_rate,
            _ => self.core_rate,
        }
    }

    fn output_spec(&self) -> Result<AudioSpec, AudioError> {
        let (channels, mask) = if self.parametric() {
            (2, 0x3)
        } else {
            let (mask, order) = layout(self.core_channels).expect("checked on creation");
            (order.len(), mask)
        };
        Ok(AudioSpec::new_with_speaker_mask(
            self.output_rate(),
            channels as u16,
            SampleFormat::Float32,
            Some(mask),
        )?)
    }

    /// The output's format. Where the configuration does not signal SBR, it
    /// is final only once a frame has decoded.
    pub fn spec(&self) -> AudioSpec {
        self.spec
    }

    /// The sample rate of the AAC-LC core, half the output's with SBR.
    pub fn core_sample_rate(&self) -> u32 {
        self.core_rate
    }

    /// Whether the output is decoded with SBR (HE-AAC). Where the
    /// configuration does not signal SBR, this is known once a frame has
    /// decoded.
    pub fn sbr(&self) -> bool {
        matches!(self.sbr, Sbr::On { .. })
    }

    /// Whether the output is the parametric stereo of a mono core (HE-AAC v2).
    pub fn parametric_stereo(&self) -> bool {
        self.parametric()
    }

    /// Output sample frames produced by each decoded access unit.
    pub fn frames_per_packet(&self) -> usize {
        match self.sbr {
            Sbr::On { downsampled: false } => 2 * CORE_FRAME,
            _ => CORE_FRAME,
        }
    }

    /// Decodes one raw frame into interleaved sample frames: 1024 of them, or
    /// 2048 with SBR.
    pub fn decode(&mut self, frame: &[u8]) -> Result<PcmBuffer, AudioError> {
        let mut samples = Vec::new();
        self.decode_into(frame, &mut samples)?;
        Ok(PcmBuffer::new(self.spec, Samples::F32(samples))?)
    }

    /// Decodes one raw frame and appends its interleaved samples to `out`.
    pub(crate) fn decode_into(
        &mut self,
        frame: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<(), AudioError> {
        self.core.decode(frame).map_err(map_error)?;
        if self.sbr == Sbr::Implicit {
            // "Check for the presence of SBR data in the bitstream payload
            // prior to decoding" (ISO/IEC 14496-3, 1.6.5.3), once, by the
            // first frame. Above a core of 48 kHz the downsampled SBR tool
            // keeps the output within 96 kHz.
            self.sbr = if self.core.block().sbr.is_empty() {
                Sbr::Off
            } else {
                Sbr::On {
                    downsampled: 2 * self.core_rate > MAX_SBR_RATE,
                }
            };
            self.spec = self.output_spec()?;
        }
        match self.sbr {
            Sbr::On { downsampled } => {
                let mut planes = std::mem::take(&mut self.planes);
                let result = self.decode_sbr(frame, downsampled, &mut planes);
                if result.is_ok() {
                    self.interleave_planes(&planes, out);
                }
                self.planes = planes;
                result
            }
            _ => {
                interleave_core(self.core.decode_output(), self.core_channels, out);
                Ok(())
            }
        }
    }

    /// Runs the SBR tool of each element over the core's output, into
    /// `planes`, one per output channel in the order of the core's channels.
    fn decode_sbr(
        &mut self,
        frame: &[u8],
        downsampled: bool,
        planes: &mut Vec<Vec<f64>>,
    ) -> Result<(), AudioError> {
        let parametric = self.parametric();
        let channels = if parametric { 2 } else { self.core_channels };
        let len = self.frames_per_packet();
        planes.resize_with(channels, Vec::new);
        for plane in planes.iter_mut() {
            plane.clear();
            plane.resize(len, 0.0);
        }
        let block = self.core.block().clone();
        let buffer = self.core.decode_output();
        if self.elements.len() < block.elements.len() {
            self.elements.resize_with(block.elements.len(), || None);
        }
        let mut input = [[0.0f64; CORE_FRAME]; 2];
        for (i, element) in block.elements.iter().enumerate() {
            let c = element.channel;
            let (payload, count) = match element.kind {
                ElementKind::Single if parametric => (sbr_payload(&block, i, frame), 2),
                ElementKind::Single => (sbr_payload(&block, i, frame), 1),
                ElementKind::Pair => (sbr_payload(&block, i, frame), 2),
                // An LFE channel is only delayed and resampled to the output
                // rate, through the QMF banks of SBR without SBR data
                // (ISO/IEC 14496-3, 4.5.2.8.2.2).
                ElementKind::Lfe => (None, 1),
            };
            let inputs = if parametric { 1 } else { count };
            if c + inputs > self.core_channels || c + count > channels {
                return Err(AudioError::InvalidData(
                    "AAC block has more channels than its configuration",
                ));
            }
            for (k, plane) in input.iter_mut().take(inputs).enumerate() {
                for (x, &sample) in plane.iter_mut().zip(buffer.chan(c + k)) {
                    *x = f64::from(sample) * FULL_SCALE;
                }
            }
            let slot = &mut self.elements[i];
            let tool = match slot {
                Some(tool) if tool.channels() == count => tool,
                _ if parametric => {
                    slot.insert(sbr::Element::parametric(self.core_rate, downsampled))
                }
                _ => slot.insert(sbr::Element::new(count, self.core_rate, downsampled)),
            };
            let inputs: Vec<&[f64]> = input[..inputs].iter().map(|p| &p[..]).collect();
            let mut outputs: Vec<&mut [f64]> = planes[c..c + count]
                .iter_mut()
                .map(Vec::as_mut_slice)
                .collect();
            tool.decode(payload, &inputs, &mut outputs)
                .map_err(|_| AudioError::InvalidData("AAC SBR data could not be decoded"))?;
        }
        Ok(())
    }

    fn interleave_planes(&self, planes: &[Vec<f64>], out: &mut Vec<f32>) {
        let order: &[usize] = if self.parametric() {
            &[0, 1]
        } else {
            layout(self.core_channels).expect("checked on creation").1
        };
        let frames = planes.first().map_or(0, Vec::len);
        out.reserve(frames * order.len());
        for frame in 0..frames {
            for &channel in order {
                out.push((planes[channel][frame] / FULL_SCALE) as f32);
            }
        }
    }

    /// Clears the overlap state, as after a seek.
    pub fn reset(&mut self) {
        self.core.reset();
        self.elements.clear();
    }
}

/// The SBR payload of `block` for its element `i`: that of the first fill
/// element after it (ISO/IEC 14496-3, 4.5.2.8.2.2).
fn sbr_payload<'a>(block: &aac::BlockInfo, i: usize, frame: &'a [u8]) -> Option<sbr::Payload<'a>> {
    let payload = block.sbr.iter().find(|payload| payload.after == i + 1)?;
    Some(sbr::Payload {
        data: frame,
        bits: (payload.bits.start, payload.bits.end),
        crc: payload.crc,
    })
}

/// Interleaves the core's planar output in WAVE channel order.
fn interleave_core(buffer: &AudioBuffer<f32>, channels: usize, out: &mut Vec<f32>) {
    let (_, order) = layout(channels).expect("checked on creation");
    let frames = buffer.frames();
    let start = out.len();
    out.resize(start + frames * channels, 0.0);
    for (slot, &channel) in order.iter().enumerate() {
        for (index, sample) in buffer.chan(channel).iter().enumerate() {
            out[start + index * channels + slot] = *sample;
        }
    }
}
