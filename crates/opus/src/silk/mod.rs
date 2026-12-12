//! SILK decoder (RFC 6716, section 4.2), used by SILK-only and hybrid Opus
//! packets. The fixed-point arithmetic follows the RFC's normative
//! reference decoder bit for bit, with the corrections from RFC 8251.
// Translated from the RFC 6716 reference decoder (Copyright (c) 2006-2012
// IETF Trust and Skype Limited, BSD license); see LICENSES/NOTICE.

// The filters index several buffers at offsets of one loop counter, as in
// the reference code they mirror.
#![allow(clippy::needless_range_loop, clippy::explicit_counter_loop)]

mod channel;
mod fixed;
mod lpc;
mod resampler;
mod tables;

use std::cmp::Ordering;

use crate::ec::EcDecoder;
pub(crate) use channel::LostFlag;
use channel::{ChannelDecoder, CondCoding, TYPE_NO_VOICE_ACTIVITY};
use fixed::{rshift_round, sat16, smlabb, smlawb, smulbb, smulwb};
use tables::{
    STEREO_ONLY_CODE_MID_I_CDF, STEREO_PRED_JOINT_I_CDF, STEREO_PRED_QUANT_Q13, UNIFORM3_I_CDF,
    UNIFORM5_I_CDF,
};

/// Largest internal SILK frame: 20 ms at 16 kHz.
const MAX_INTERNAL_FRAME: usize = 320;
const STEREO_INTERP_LEN_MS: usize = 8;

/// Error from a SILK frame whose parameters the bitstream cannot carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SilkError;

#[derive(Clone, Default)]
struct StereoState {
    pred_prev_q13: [i32; 2],
    s_mid: [i16; 2],
    s_side: [i16; 2],
}

/// Parameters for one call to [`SilkDecoder::decode`] (`silk_DecControlStruct`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SilkControl {
    pub(crate) channels_api: usize,
    pub(crate) channels_internal: usize,
    pub(crate) api_sample_rate: i32,
    pub(crate) internal_sample_rate: i32,
    pub(crate) payload_size_ms: usize,
}

/// Multi-channel SILK decoder (`silk_decoder`).
#[derive(Clone)]
pub(crate) struct SilkDecoder {
    channels: [ChannelDecoder; 2],
    stereo: StereoState,
    channels_api: usize,
    channels_internal: usize,
    prev_decode_only_middle: bool,
}

impl SilkDecoder {
    pub(crate) fn new() -> Self {
        Self {
            channels: [ChannelDecoder::new(), ChannelDecoder::new()],
            stereo: StereoState::default(),
            channels_api: 0,
            channels_internal: 0,
            prev_decode_only_middle: false,
        }
    }

    /// `silk_InitDecoder`, including the stereo state reset that RFC 8251
    /// section 3 adds.
    pub(crate) fn reset(&mut self) {
        let api = self.channels_api;
        let internal = self.channels_internal;
        *self = Self::new();
        self.channels_api = api;
        self.channels_internal = internal;
    }

    /// `silk_Decode`: decodes one SILK frame (10 or 20 ms) into `out`, which
    /// is interleaved when `ctrl.channels_api` is 2. Returns the number of
    /// samples per channel written at `ctrl.api_sample_rate`.
    pub(crate) fn decode(
        &mut self,
        dec: &mut EcDecoder<'_>,
        ctrl: &SilkControl,
        lost: LostFlag,
        new_packet: bool,
        out: &mut [i16],
    ) -> Result<usize, SilkError> {
        let internal = ctrl.channels_internal;
        if new_packet {
            for ch in &mut self.channels[..internal] {
                ch.n_frames_decoded = 0;
            }
        }
        if internal > self.channels_internal {
            self.channels[1] = ChannelDecoder::new();
        }
        let stereo_to_mono = internal == 1
            && self.channels_internal == 2
            && ctrl.internal_sample_rate == 1000 * self.channels[0].fs_khz;

        if self.channels[0].n_frames_decoded == 0 {
            let (frames, nb_subfr) = match ctrl.payload_size_ms {
                0 | 10 => (1, 2),
                20 => (1, 4),
                40 => (2, 4),
                60 => (3, 4),
                _ => return Err(SilkError),
            };
            let fs_khz = (ctrl.internal_sample_rate >> 10) + 1;
            if !matches!(fs_khz, 8 | 12 | 16) {
                return Err(SilkError);
            }
            for ch in &mut self.channels[..internal] {
                ch.n_frames_per_packet = frames;
                ch.nb_subfr = nb_subfr;
                ch.set_fs(fs_khz, ctrl.api_sample_rate);
            }
        }
        if ctrl.channels_api == 2
            && internal == 2
            && (self.channels_api == 1 || self.channels_internal == 1)
        {
            self.stereo.pred_prev_q13 = [0; 2];
            self.stereo.s_side = [0; 2];
            self.channels[1].resampler = self.channels[0].resampler.clone();
        }
        self.channels_api = ctrl.channels_api;
        self.channels_internal = internal;

        let mut ms_pred_q13 = [0_i32; 2];
        let mut decode_only_middle = false;
        if lost != LostFlag::Lost && self.channels[0].n_frames_decoded == 0 {
            for ch in &mut self.channels[..internal] {
                for i in 0..ch.n_frames_per_packet {
                    ch.vad_flags[i] = dec.bit_logp(1);
                }
                ch.lbrr_flag = dec.bit_logp(1);
            }
            for ch in &mut self.channels[..internal] {
                ch.lbrr_flags = [false; 3];
                if ch.lbrr_flag {
                    if ch.n_frames_per_packet == 1 {
                        ch.lbrr_flags[0] = true;
                    } else {
                        let table: &[u8] = if ch.n_frames_per_packet == 2 {
                            &tables::LBRR_FLAGS_2_I_CDF
                        } else {
                            &tables::LBRR_FLAGS_3_I_CDF
                        };
                        let symbol = dec.icdf(table, 8) + 1;
                        for i in 0..ch.n_frames_per_packet {
                            ch.lbrr_flags[i] = (symbol >> i) & 1 != 0;
                        }
                    }
                }
            }
            if lost == LostFlag::Normal {
                // Skip the low-bitrate redundancy that precedes the regular frames.
                let mut pulses = [0_i32; MAX_INTERNAL_FRAME + 16];
                for i in 0..self.channels[0].n_frames_per_packet {
                    for n in 0..internal {
                        if !self.channels[n].lbrr_flags[i] {
                            continue;
                        }
                        if internal == 2 && n == 0 {
                            ms_pred_q13 = stereo_decode_pred(dec);
                            if !self.channels[1].lbrr_flags[i] {
                                decode_only_middle = stereo_decode_mid_only(dec);
                            }
                        }
                        let ch = &mut self.channels[n];
                        let cond = if i > 0 && ch.lbrr_flags[i - 1] {
                            CondCoding::Conditionally
                        } else {
                            CondCoding::Independently
                        };
                        ch.decode_indices(dec, i, true, cond);
                        let (signal_type, quant_offset) = ch.signal_and_offset();
                        channel::decode_pulses(
                            dec,
                            &mut pulses,
                            signal_type,
                            quant_offset,
                            ch.frame_length,
                        );
                    }
                }
            }
        }

        if internal == 2 {
            let frame = self.channels[0].n_frames_decoded;
            if lost == LostFlag::Normal
                || (lost == LostFlag::Lbrr && self.channels[0].lbrr_flags[frame])
            {
                ms_pred_q13 = stereo_decode_pred(dec);
                let side_coded = if lost == LostFlag::Normal {
                    self.channels[1].vad_flags[frame]
                } else {
                    self.channels[1].lbrr_flags[frame]
                };
                decode_only_middle = if side_coded {
                    false
                } else {
                    stereo_decode_mid_only(dec)
                };
            } else {
                ms_pred_q13 = self.stereo.pred_prev_q13;
            }
        }

        if internal == 2 && !decode_only_middle && self.prev_decode_only_middle {
            let side = &mut self.channels[1];
            side.out_buf.fill(0);
            side.slpc_q14_buf.fill(0);
            side.lag_prev = 100;
            side.last_gain_index = 10;
            side.prev_signal_type = TYPE_NO_VOICE_ACTIVITY;
            side.first_frame_after_reset = true;
        }

        let has_side = if lost == LostFlag::Normal {
            !decode_only_middle
        } else {
            !self.prev_decode_only_middle
                || (internal == 2
                    && lost == LostFlag::Lbrr
                    && self.channels[1].lbrr_flags[self.channels[1].n_frames_decoded])
        };

        let mut tmp = [[0_i16; MAX_INTERNAL_FRAME + 2]; 2];
        let mut n_out_dec = 0;
        for n in 0..internal {
            if n == 0 || has_side {
                let frame_index = self.channels[0].n_frames_decoded as isize - n as isize;
                let cond = if frame_index <= 0 {
                    CondCoding::Independently
                } else if lost == LostFlag::Lbrr {
                    if self.channels[n].lbrr_flags[frame_index as usize - 1] {
                        CondCoding::Conditionally
                    } else {
                        CondCoding::Independently
                    }
                } else if n > 0 && self.prev_decode_only_middle {
                    CondCoding::IndependentlyNoLtpScaling
                } else {
                    CondCoding::Conditionally
                };
                n_out_dec = self.channels[n].decode_frame(dec, &mut tmp[n][2..], lost, cond);
            } else {
                tmp[n][2..2 + n_out_dec].fill(0);
            }
            self.channels[n].n_frames_decoded += 1;
        }

        let fs_khz = self.channels[0].fs_khz;
        if ctrl.channels_api == 2 && internal == 2 {
            let (mid, side) = tmp.split_at_mut(1);
            stereo_ms_to_lr(
                &mut self.stereo,
                &mut mid[0],
                &mut side[0],
                ms_pred_q13,
                fs_khz as usize,
                n_out_dec,
            );
        } else {
            tmp[0][..2].copy_from_slice(&self.stereo.s_mid);
            self.stereo
                .s_mid
                .copy_from_slice(&tmp[0][n_out_dec..n_out_dec + 2]);
        }

        let n_out = n_out_dec * ctrl.api_sample_rate as usize / (fs_khz as usize * 1000);
        let mut resampled = [0_i16; 960];
        let api = ctrl.channels_api;
        for n in 0..api.min(internal) {
            self.channels[n]
                .resampler
                .process(&mut resampled[..n_out], &tmp[n][1..1 + n_out_dec]);
            for i in 0..n_out {
                out[n + api * i] = resampled[i];
            }
        }
        if api == 2 && internal == 1 {
            if stereo_to_mono {
                self.channels[1]
                    .resampler
                    .process(&mut resampled[..n_out], &tmp[0][1..1 + n_out_dec]);
                for i in 0..n_out {
                    out[1 + 2 * i] = resampled[i];
                }
            } else {
                for i in 0..n_out {
                    out[1 + 2 * i] = out[2 * i];
                }
            }
        }

        if lost == LostFlag::Lost {
            for ch in &mut self.channels[..self.channels_internal] {
                ch.last_gain_index = 10;
            }
        } else {
            self.prev_decode_only_middle = decode_only_middle;
        }
        Ok(n_out)
    }
}

/// `silk_stereo_decode_pred`.
fn stereo_decode_pred(dec: &mut EcDecoder<'_>) -> [i32; 2] {
    // SILK_FIX_CONST(0.5 / STEREO_QUANT_SUB_STEPS, 16)
    const HALF_STEP_Q16: i32 = 6554;
    let joint = dec.icdf(&STEREO_PRED_JOINT_I_CDF, 8);
    let mut ix = [[0_usize; 3]; 2];
    ix[0][2] = joint / 5;
    ix[1][2] = joint - 5 * ix[0][2];
    for row in &mut ix {
        row[0] = dec.icdf(&UNIFORM3_I_CDF, 8);
        row[1] = dec.icdf(&UNIFORM5_I_CDF, 8);
    }
    let mut pred = [0_i32; 2];
    for (p, row) in pred.iter_mut().zip(&mut ix) {
        row[0] += 3 * row[2];
        let low = i32::from(STEREO_PRED_QUANT_Q13[row[0]]);
        let step = smulwb(
            i32::from(STEREO_PRED_QUANT_Q13[row[0] + 1]) - low,
            HALF_STEP_Q16,
        );
        *p = smlabb(low, step, 2 * row[1] as i32 + 1);
    }
    pred[0] -= pred[1];
    pred
}

/// `silk_stereo_decode_mid_only`.
fn stereo_decode_mid_only(dec: &mut EcDecoder<'_>) -> bool {
    dec.icdf(&STEREO_ONLY_CODE_MID_I_CDF, 8) != 0
}

/// `silk_stereo_MS_to_LR`. Both buffers hold two samples of history
/// followed by `len` new samples.
fn stereo_ms_to_lr(
    state: &mut StereoState,
    x1: &mut [i16],
    x2: &mut [i16],
    pred_q13: [i32; 2],
    fs_khz: usize,
    len: usize,
) {
    x1[..2].copy_from_slice(&state.s_mid);
    x2[..2].copy_from_slice(&state.s_side);
    state.s_mid.copy_from_slice(&x1[len..len + 2]);
    state.s_side.copy_from_slice(&x2[len..len + 2]);

    let interp = STEREO_INTERP_LEN_MS * fs_khz;
    let mut pred0 = state.pred_prev_q13[0];
    let mut pred1 = state.pred_prev_q13[1];
    let denom_q16 = (1 << 16) / interp as i32;
    let delta0 = rshift_round(smulbb(pred_q13[0] - pred0, denom_q16), 16);
    let delta1 = rshift_round(smulbb(pred_q13[1] - pred1, denom_q16), 16);
    for n in 0..len {
        match n.cmp(&interp) {
            Ordering::Less => {
                pred0 += delta0;
                pred1 += delta1;
            }
            Ordering::Equal => {
                pred0 = pred_q13[0];
                pred1 = pred_q13[1];
            }
            Ordering::Greater => {}
        }
        let mid = i32::from(x1[n]) + i32::from(x1[n + 2]) + (i32::from(x1[n + 1]) << 1);
        let mut sum = mid << 9;
        sum = smlawb(i32::from(x2[n + 1]) << 8, sum, pred0);
        sum = smlawb(sum, i32::from(x1[n + 1]) << 11, pred1);
        x2[n + 1] = sat16(rshift_round(sum, 8)) as i16;
    }
    state.pred_prev_q13 = pred_q13;
    for n in 0..len {
        let a = i32::from(x1[n + 1]);
        let b = i32::from(x2[n + 1]);
        x1[n + 1] = sat16(a + b) as i16;
        x2[n + 1] = sat16(a - b) as i16;
    }
}
