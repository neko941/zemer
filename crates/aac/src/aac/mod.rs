// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// Previous Author: Kostya Shishkov <kostya.shiskov@gmail.com>
//
// This source file includes code originally written for the NihAV
// project. With the author's permission, it has been relicensed for,
// and ported to the Symphonia project.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// Modified for Zemer: ported from symphonia-codec-aac 0.5.5; imports adapted to zemer-symphonia-core, the Symphonia Decoder trait replaced by a crate-internal API and the code reformatted.
// Further modified for Zemer: channel configurations 3 to 7, the SBR and PS
// signalling of the AudioSpecificConfig, and a record of each block's
// elements and SBR payloads for the SBR tool.

use symphonia_core::audio::{AudioBuffer, Signal, SignalSpec};
use symphonia_core::errors::{unsupported_error, Result};
use symphonia_core::io::{BitReaderLtr, FiniteBitStream, ReadBitsLtr};

mod codebooks;
mod common;
mod cpe;
mod dsp;
mod ics;
mod window;

use crate::common::*;
use common::*;

/// What an AudioSpecificConfig says of spectral band replication (SBR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SbrSignal {
    /// It does not say: the stream may carry SBR data (implicit signalling).
    Unsignalled,
    /// The stream carries no SBR data.
    Absent,
    /// The stream carries SBR data, and the output has this sample rate.
    Present { sample_rate: u32 },
}

/// What an AudioSpecificConfig says of parametric stereo (PS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsSignal {
    /// It does not say: a mono stream with SBR may carry PS data.
    Unsignalled,
    /// The stream carries no PS data.
    Absent,
    /// The stream carries PS data.
    Present,
}

/// The kind of an audio channel element of a raw data block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind {
    /// A single channel element.
    Single,
    /// A channel pair element.
    Pair,
    /// A low frequency enhancement channel element.
    Lfe,
}

/// An audio channel element of the last decoded block: its kind and its
/// first channel in the decoder's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockElement {
    pub kind: ElementKind,
    pub channel: usize,
}

/// An SBR `extension_payload()` of the last decoded block: the bits after
/// its `extension_type`, and whether that is `EXT_SBR_DATA_CRC`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SbrPayloadBits {
    /// The number of audio channel elements before its fill element.
    pub after: usize,
    pub bits: std::ops::Range<usize>,
    pub crc: bool,
}

/// The elements and the SBR payloads of the last decoded block.
#[derive(Clone, Debug, Default)]
pub struct BlockInfo {
    pub elements: Vec<BlockElement>,
    pub sbr: Vec<SbrPayloadBits>,
}

/// `EXT_SBR_DATA` and `EXT_SBR_DATA_CRC` (ISO/IEC 14496-3, Table 4.121).
const EXT_SBR_DATA: u32 = 13;
const EXT_SBR_DATA_CRC: u32 = 14;

struct M4AInfo {
    otype: M4AType,
    srate: u32,
    channels: usize,
    samples: usize,
    sbr: SbrSignal,
    ps: PsSignal,
}

impl M4AInfo {
    fn new() -> Self {
        Self {
            otype: M4AType::None,
            srate: 0,
            channels: 0,
            samples: 0,
            sbr: SbrSignal::Unsignalled,
            ps: PsSignal::Unsignalled,
        }
    }

    fn read_object_type<B: ReadBitsLtr>(bs: &mut B) -> Result<M4AType> {
        let otypeidx = match bs.read_bits_leq32(5)? {
            idx if idx < 31 => idx as usize,
            31 => (bs.read_bits_leq32(6)? + 32) as usize,
            _ => unreachable!(),
        };

        if otypeidx >= M4A_TYPES.len() {
            Ok(M4AType::Unknown)
        } else {
            Ok(M4A_TYPES[otypeidx])
        }
    }

    fn read_sampling_frequency<B: ReadBitsLtr>(bs: &mut B) -> Result<u32> {
        match bs.read_bits_leq32(4)? {
            idx if idx < 15 => Ok(AAC_SAMPLE_RATES[idx as usize]),
            _ => Ok(bs.read_bits_leq32(24)?),
        }
    }

    fn read_channel_config<B: ReadBitsLtr>(bs: &mut B) -> Result<usize> {
        let chidx = bs.read_bits_leq32(4)? as usize;
        if chidx < AAC_CHANNELS.len() {
            Ok(AAC_CHANNELS[chidx])
        } else {
            Ok(chidx)
        }
    }

    fn read(&mut self, buf: &[u8]) -> Result<()> {
        let mut bs = BitReaderLtr::new(buf);

        self.otype = Self::read_object_type(&mut bs)?;
        self.srate = Self::read_sampling_frequency(&mut bs)?;

        validate!(self.srate > 0);

        self.channels = Self::read_channel_config(&mut bs)?;

        // Hierarchical signalling of SBR and PS (ISO/IEC 14496-3, 1.6.5.2).
        let hierarchical = (self.otype == M4AType::Sbr) || (self.otype == M4AType::PS);
        if hierarchical {
            if self.otype == M4AType::PS {
                self.ps = PsSignal::Present;
            }
            let ext_srate = Self::read_sampling_frequency(&mut bs)?;
            validate!(ext_srate > 0);
            self.sbr = SbrSignal::Present {
                sample_rate: ext_srate,
            };
            self.otype = Self::read_object_type(&mut bs)?;

            if self.otype == M4AType::ER_BSAC {
                let _ext_chans = Self::read_channel_config(&mut bs)?;
            }
        }

        match self.otype {
            M4AType::Main
            | M4AType::Lc
            | M4AType::Ssr
            | M4AType::Scalable
            | M4AType::TwinVQ
            | M4AType::ER_AAC_LC
            | M4AType::ER_AAC_LTP
            | M4AType::ER_AAC_Scalable
            | M4AType::ER_TwinVQ
            | M4AType::ER_BSAC
            | M4AType::ER_AAC_LD => {
                // GASpecificConfig
                let short_frame = bs.read_bool()?;

                self.samples = if short_frame { 960 } else { 1024 };

                let depends_on_core = bs.read_bool()?;

                if depends_on_core {
                    let _delay = bs.read_bits_leq32(14)?;
                }

                let extension_flag = bs.read_bool()?;

                if self.channels == 0 {
                    return unsupported_error("aac: program config element");
                }

                if (self.otype == M4AType::Scalable) || (self.otype == M4AType::ER_AAC_Scalable) {
                    let _layer = bs.read_bits_leq32(3)?;
                }

                if extension_flag {
                    if self.otype == M4AType::ER_BSAC {
                        let _num_subframes = bs.read_bits_leq32(5)? as usize;
                        let _layer_length = bs.read_bits_leq32(11)?;
                    }

                    if (self.otype == M4AType::ER_AAC_LC)
                        || (self.otype == M4AType::ER_AAC_LTP)
                        || (self.otype == M4AType::ER_AAC_Scalable)
                        || (self.otype == M4AType::ER_AAC_LD)
                    {
                        let _section_data_resilience = bs.read_bool()?;
                        let _scalefactors_resilience = bs.read_bool()?;
                        let _spectral_data_resilience = bs.read_bool()?;
                    }

                    let extension_flag3 = bs.read_bool()?;

                    if extension_flag3 {
                        return unsupported_error("aac: version3 extensions");
                    }
                }
            }
            M4AType::Celp => {
                return unsupported_error("aac: CELP config");
            }
            M4AType::Hvxc => {
                return unsupported_error("aac: HVXC config");
            }
            M4AType::Ttsi => {
                return unsupported_error("aac: TTS config");
            }
            M4AType::MainSynth
            | M4AType::WavetableSynth
            | M4AType::GeneralMIDI
            | M4AType::Algorithmic => {
                return unsupported_error("aac: structured audio config");
            }
            M4AType::ER_CELP => {
                return unsupported_error("aac: ER CELP config");
            }
            M4AType::ER_HVXC => {
                return unsupported_error("aac: ER HVXC config");
            }
            M4AType::ER_HILN | M4AType::ER_Parametric => {
                return unsupported_error("aac: parametric config");
            }
            M4AType::Ssc => {
                return unsupported_error("aac: SSC config");
            }
            M4AType::MPEGSurround => {
                // bs.ignore_bits(1)?; // sacPayloadEmbedding
                return unsupported_error("aac: MPEG Surround config");
            }
            M4AType::Layer1 | M4AType::Layer2 | M4AType::Layer3 => {
                return unsupported_error("aac: MPEG Layer 1/2/3 config");
            }
            M4AType::Dst => {
                return unsupported_error("aac: DST config");
            }
            M4AType::Als => {
                // bs.ignore_bits(5)?; // fillBits
                return unsupported_error("aac: ALS config");
            }
            M4AType::Sls | M4AType::SLSNonCore => {
                return unsupported_error("aac: SLS config");
            }
            M4AType::ER_AAC_ELD => {
                return unsupported_error("aac: ELD config");
            }
            M4AType::SMRSimple | M4AType::SMRMain => {
                return unsupported_error("aac: symbolic music config");
            }
            _ => {}
        };

        match self.otype {
            M4AType::ER_AAC_LC
            | M4AType::ER_AAC_LTP
            | M4AType::ER_AAC_Scalable
            | M4AType::ER_TwinVQ
            | M4AType::ER_BSAC
            | M4AType::ER_AAC_LD
            | M4AType::ER_CELP
            | M4AType::ER_HVXC
            | M4AType::ER_HILN
            | M4AType::ER_Parametric
            | M4AType::ER_AAC_ELD => {
                let ep_config = bs.read_bits_leq32(2)?;

                if (ep_config == 2) || (ep_config == 3) {
                    return unsupported_error("aac: error protection config");
                }
                // if ep_config == 3 {
                //     let direct_mapping = bs.read_bit()?;
                //     validate!(direct_mapping);
                // }
            }
            _ => {}
        };

        // Backward compatible signalling of SBR and PS (ISO/IEC 14496-3,
        // 1.6.5.2 and 1.6.6.2), in what follows the GASpecificConfig.
        if !hierarchical && bs.bits_left() >= 16 && bs.read_bits_leq32(11)? == 0x2B7 {
            if Self::read_object_type(&mut bs)? == M4AType::Sbr {
                self.sbr = if bs.read_bool()? {
                    let ext_srate = Self::read_sampling_frequency(&mut bs)?;
                    validate!(ext_srate > 0);
                    SbrSignal::Present {
                        sample_rate: ext_srate,
                    }
                } else {
                    SbrSignal::Absent
                };
                if bs.bits_left() >= 12 && bs.read_bits_leq32(11)? == 0x548 {
                    self.ps = if bs.read_bool()? {
                        PsSignal::Present
                    } else {
                        PsSignal::Absent
                    };
                }
            }
        }
        // PS data is carried in SBR data, so the two must agree.
        validate!(!(self.ps == PsSignal::Present && self.sbr == SbrSignal::Absent));

        Ok(())
    }
}

impl std::fmt::Display for M4AInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "MPEG 4 Audio {}, {} Hz, {} channels, {} samples per frame",
            self.otype, self.srate, self.channels, self.samples
        )
    }
}

/// Advanced Audio Coding (AAC) decoder.
///
/// Implements a decoder for Advanced Audio Decoding Low-Complexity (AAC-LC) as defined in
/// ISO/IEC 13818-7 and ISO/IEC 14496-3.
pub struct AacDecoder {
    // info: NACodecInfoRef,
    m4ainfo: M4AInfo,
    pairs: Vec<cpe::ChannelPair>,
    dsp: dsp::Dsp,
    sbinfo: GASubbandInfo,
    buf: AudioBuffer<f32>,
    block: BlockInfo,
}

impl AacDecoder {
    fn set_pair(&mut self, pair_no: usize, channel: usize, pair: bool) -> Result<()> {
        if self.pairs.len() <= pair_no {
            self.pairs
                .push(cpe::ChannelPair::new(pair, channel, self.sbinfo));
        } else {
            validate!(self.pairs[pair_no].channel == channel);
            validate!(self.pairs[pair_no].is_pair == pair);
        }
        validate!(if pair { channel + 1 } else { channel } < self.m4ainfo.channels);
        Ok(())
    }

    fn decode_ga<B: ReadBitsLtr + FiniteBitStream>(
        &mut self,
        bs: &mut B,
        total_bits: usize,
    ) -> Result<()> {
        let mut cur_pair = 0;
        let mut cur_ch = 0;
        self.block.elements.clear();
        self.block.sbr.clear();
        while bs.bits_left() > 3 {
            let id = bs.read_bits_leq32(3)?;

            match id {
                0 => {
                    // ID_SCE
                    let _tag = bs.read_bits_leq32(4)?;
                    self.set_pair(cur_pair, cur_ch, false)?;
                    self.pairs[cur_pair].decode_ga_sce(bs, self.m4ainfo.otype)?;
                    self.block.elements.push(BlockElement {
                        kind: ElementKind::Single,
                        channel: cur_ch,
                    });
                    cur_pair += 1;
                    cur_ch += 1;
                }
                1 => {
                    // ID_CPE
                    let _tag = bs.read_bits_leq32(4)?;
                    self.set_pair(cur_pair, cur_ch, true)?;
                    self.pairs[cur_pair].decode_ga_cpe(bs, self.m4ainfo.otype)?;
                    self.block.elements.push(BlockElement {
                        kind: ElementKind::Pair,
                        channel: cur_ch,
                    });
                    cur_pair += 1;
                    cur_ch += 2;
                }
                2 => {
                    // ID_CCE
                    return unsupported_error("aac: coupling channel element");
                }
                3 => {
                    // ID_LFE
                    let _tag = bs.read_bits_leq32(4)?;
                    self.set_pair(cur_pair, cur_ch, false)?;
                    self.pairs[cur_pair].decode_ga_sce(bs, self.m4ainfo.otype)?;
                    self.block.elements.push(BlockElement {
                        kind: ElementKind::Lfe,
                        channel: cur_ch,
                    });
                    cur_pair += 1;
                    cur_ch += 1;
                }
                4 => {
                    // ID_DSE
                    let _id = bs.read_bits_leq32(4)?;
                    let align = bs.read_bool()?;
                    let mut count = bs.read_bits_leq32(8)?;
                    if count == 255 {
                        count += bs.read_bits_leq32(8)?;
                    }
                    if align {
                        bs.realign(); // ????
                    }
                    bs.ignore_bits(count * 8)?; // no SBR payload or such
                }
                5 => {
                    // ID_PCE
                    return unsupported_error("aac: program config");
                }
                6 => {
                    // ID_FIL
                    let mut count = bs.read_bits_leq32(4)? as usize;
                    if count == 15 {
                        count += bs.read_bits_leq32(8)? as usize;
                        count -= 1;
                    }
                    if count > 0 {
                        let start = total_bits - bs.bits_left() as usize;
                        let end = start + 8 * count;
                        let extension_type = bs.read_bits_leq32(4)?;
                        if extension_type == EXT_SBR_DATA || extension_type == EXT_SBR_DATA_CRC {
                            self.block.sbr.push(SbrPayloadBits {
                                after: self.block.elements.len(),
                                bits: start + 4..end,
                                crc: extension_type == EXT_SBR_DATA_CRC,
                            });
                        }
                        // The rest of the extension payload.
                        bs.ignore_bits(8 * count as u32 - 4)?;
                    }
                }
                7 => {
                    // ID_TERM
                    break;
                }
                _ => unreachable!(),
            };
        }
        let rate_idx = GASubbandInfo::find_idx(self.m4ainfo.srate);
        for pair in 0..cur_pair {
            self.pairs[pair].synth_audio(&mut self.dsp, &mut self.buf, rate_idx);
        }
        Ok(())
    }

    // fn flush(&mut self) {
    //     for pair in self.pairs.iter_mut() {
    //         pair.ics[0].delay = [0.0; 1024];
    //         pair.ics[1].delay = [0.0; 1024];
    //     }
    // }

    fn decode_inner(&mut self, packet: &[u8]) -> Result<()> {
        // Clear the audio output buffer.
        self.buf.clear();
        self.buf.render_reserved(None);

        let mut bs = BitReaderLtr::new(packet);

        // Choose decode step based on the object type.
        match self.m4ainfo.otype {
            M4AType::Lc => self.decode_ga(&mut bs, packet.len() * 8)?,
            _ => return unsupported_error("aac: object type"),
        }

        Ok(())
    }
}

impl AacDecoder {
    /// Creates an AAC-LC decoder for raw frames (such as ADTS payloads) with the given
    /// sample rate and channel count, as signalled by the transport.
    pub fn new_lc(sample_rate: u32, channels: usize) -> Result<Self> {
        let mut m4ainfo = M4AInfo::new();
        m4ainfo.otype = M4AType::Lc;
        m4ainfo.samples = 1024;
        m4ainfo.srate = sample_rate;
        m4ainfo.channels = channels;
        Self::with_info(m4ainfo)
    }

    /// Creates a decoder from an MPEG-4 AudioSpecificConfig.
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Self> {
        let mut m4ainfo = M4AInfo::new();
        validate!(config.len() >= 2);
        m4ainfo.read(config)?;
        Self::with_info(m4ainfo)
    }

    fn with_info(m4ainfo: M4AInfo) -> Result<Self> {
        if (m4ainfo.otype != M4AType::Lc) || (m4ainfo.samples != 1024) {
            return unsupported_error("aac: only AAC-LC with 1024-sample frames is supported");
        }
        if m4ainfo.channels == 0 {
            return unsupported_error("aac: program config element");
        }
        if map_channels(m4ainfo.channels as u32).is_none() {
            return unsupported_error("aac: channel configuration");
        }
        validate!(m4ainfo.srate > 0);

        let spec = SignalSpec::new(
            m4ainfo.srate,
            map_channels(m4ainfo.channels as u32).unwrap(),
        );

        let duration = m4ainfo.samples as u64;
        let srate = m4ainfo.srate;

        Ok(AacDecoder {
            m4ainfo,
            pairs: Vec::new(),
            dsp: dsp::Dsp::new(),
            sbinfo: GASubbandInfo::find(srate),
            buf: AudioBuffer::new(duration, spec),
            block: BlockInfo::default(),
        })
    }

    /// Returns the sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.m4ainfo.srate
    }

    /// Returns the number of output channels.
    pub fn channels(&self) -> usize {
        self.m4ainfo.channels
    }

    /// What the configuration says of SBR.
    pub fn sbr_signal(&self) -> SbrSignal {
        self.m4ainfo.sbr
    }

    /// What the configuration says of PS.
    pub fn ps_signal(&self) -> PsSignal {
        self.m4ainfo.ps
    }

    /// The output of the last decoded block.
    pub fn decode_output(&self) -> &AudioBuffer<f32> {
        &self.buf
    }

    /// The elements and SBR payloads of the last decoded block.
    pub fn block(&self) -> &BlockInfo {
        &self.block
    }

    /// Clears the overlap state, as after a seek.
    pub fn reset(&mut self) {
        for pair in self.pairs.iter_mut() {
            pair.reset();
        }
    }

    /// Decodes one raw AAC frame (raw_data_block) into 1024 planar samples per channel.
    pub fn decode(&mut self, packet: &[u8]) -> Result<&AudioBuffer<f32>> {
        if let Err(e) = self.decode_inner(packet) {
            self.buf.clear();
            Err(e)
        } else {
            Ok(&self.buf)
        }
    }
}
