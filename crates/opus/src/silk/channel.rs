//! Per-channel SILK frame decoding (RFC 6716, section 4.2.7): side
//! information, excitation, LTP and LPC synthesis, packet-loss concealment
//! and comfort noise.
// Translated from the RFC 6716 reference decoder (Copyright (c) 2006-2012
// IETF Trust and Skype Limited, BSD license); see LICENSES/NOTICE.

use std::cmp::Ordering;

use super::fixed::*;
use super::lpc::{MAX_LPC_ORDER, NLSF_CB_NB_MB, NLSF_CB_WB, NlsfCodebook, lpc_inverse_pred_gain};
use super::lpc::{nlsf_decode, nlsf_unpack, nlsf2a};
use super::resampler::Resampler;
use super::tables::*;
use crate::ec::EcDecoder;

pub(crate) const MAX_NB_SUBFR: usize = 4;
const MAX_FRAME_LENGTH: usize = 320;
const MAX_SUB_FRAME_LENGTH: usize = 80;
const LTP_ORDER: usize = 5;
pub(crate) const TYPE_NO_VOICE_ACTIVITY: i32 = 0;
const TYPE_VOICED: i32 = 2;

/// How a frame's gains and LTP parameters depend on the previous frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CondCoding {
    Independently,
    IndependentlyNoLtpScaling,
    Conditionally,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LostFlag {
    Normal,
    Lost,
    Lbrr,
}

#[derive(Clone, Default)]
struct SideInfo {
    gains_indices: [i8; MAX_NB_SUBFR],
    ltp_index: [i8; MAX_NB_SUBFR],
    nlsf_indices: [i8; MAX_LPC_ORDER + 1],
    lag_index: i32,
    contour_index: i32,
    signal_type: i32,
    quant_offset_type: i32,
    nlsf_interp_coef_q2: i32,
    per_index: i32,
    ltp_scale_index: i32,
    seed: i32,
}

#[derive(Clone, Default)]
pub(crate) struct DecoderControl {
    pitch_l: [i32; MAX_NB_SUBFR],
    gains_q16: [i32; MAX_NB_SUBFR],
    pred_coef_q12: [[i16; MAX_LPC_ORDER]; 2],
    ltp_coef_q14: [i16; LTP_ORDER * MAX_NB_SUBFR],
    ltp_scale_q14: i32,
}

#[derive(Clone, Default)]
struct PlcState {
    pitch_l_q8: i32,
    ltp_coef_q14: [i16; LTP_ORDER],
    prev_lpc_q12: [i16; MAX_LPC_ORDER],
    last_frame_lost: bool,
    rand_seed: i32,
    rand_scale_q14: i16,
    conc_energy: i32,
    conc_energy_shift: i32,
    prev_ltp_scale_q14: i32,
    prev_gain_q16: [i32; 2],
    fs_khz: i32,
    nb_subfr: usize,
    subfr_length: usize,
}

#[derive(Clone)]
struct CngState {
    exc_buf_q14: [i32; MAX_FRAME_LENGTH],
    smth_nlsf_q15: [i16; MAX_LPC_ORDER],
    synth_state: [i32; MAX_LPC_ORDER],
    smth_gain_q16: i32,
    rand_seed: i32,
    fs_khz: i32,
}

/// State of one SILK channel (`silk_decoder_state`).
#[derive(Clone)]
pub(crate) struct ChannelDecoder {
    prev_gain_q16: i32,
    exc_q14: [i32; MAX_FRAME_LENGTH],
    pub(crate) slpc_q14_buf: [i32; MAX_LPC_ORDER],
    pub(crate) out_buf: [i16; MAX_FRAME_LENGTH + 2 * MAX_SUB_FRAME_LENGTH],
    pub(crate) lag_prev: i32,
    pub(crate) last_gain_index: i8,
    pub(crate) fs_khz: i32,
    fs_api_hz: i32,
    pub(crate) nb_subfr: usize,
    pub(crate) frame_length: usize,
    subfr_length: usize,
    ltp_mem_length: usize,
    lpc_order: usize,
    prev_nlsf_q15: [i16; MAX_LPC_ORDER],
    pub(crate) first_frame_after_reset: bool,
    pitch_lag_low_bits_icdf: &'static [u8],
    pitch_contour_icdf: &'static [u8],
    pub(crate) n_frames_decoded: usize,
    pub(crate) n_frames_per_packet: usize,
    ec_prev_signal_type: i32,
    ec_prev_lag_index: i32,
    pub(crate) vad_flags: [bool; 3],
    pub(crate) lbrr_flag: bool,
    pub(crate) lbrr_flags: [bool; 3],
    pub(crate) resampler: Resampler,
    nlsf_cb: &'static NlsfCodebook,
    indices: SideInfo,
    cng: CngState,
    loss_cnt: i32,
    pub(crate) prev_signal_type: i32,
    plc: PlcState,
}

impl ChannelDecoder {
    /// `silk_init_decoder`.
    pub(crate) fn new() -> Self {
        let mut dec = Self {
            prev_gain_q16: 65_536,
            exc_q14: [0; MAX_FRAME_LENGTH],
            slpc_q14_buf: [0; MAX_LPC_ORDER],
            out_buf: [0; MAX_FRAME_LENGTH + 2 * MAX_SUB_FRAME_LENGTH],
            lag_prev: 0,
            last_gain_index: 0,
            fs_khz: 0,
            fs_api_hz: 0,
            nb_subfr: 0,
            frame_length: 0,
            subfr_length: 0,
            ltp_mem_length: 0,
            lpc_order: 0,
            prev_nlsf_q15: [0; MAX_LPC_ORDER],
            first_frame_after_reset: true,
            pitch_lag_low_bits_icdf: &UNIFORM4_I_CDF,
            pitch_contour_icdf: &PITCH_CONTOUR_NB_I_CDF,
            n_frames_decoded: 0,
            n_frames_per_packet: 0,
            ec_prev_signal_type: 0,
            ec_prev_lag_index: 0,
            vad_flags: [false; 3],
            lbrr_flag: false,
            lbrr_flags: [false; 3],
            resampler: Resampler::new(16_000, 48_000),
            nlsf_cb: &NLSF_CB_NB_MB,
            indices: SideInfo::default(),
            cng: CngState {
                exc_buf_q14: [0; MAX_FRAME_LENGTH],
                smth_nlsf_q15: [0; MAX_LPC_ORDER],
                synth_state: [0; MAX_LPC_ORDER],
                smth_gain_q16: 0,
                rand_seed: 0,
                fs_khz: 0,
            },
            loss_cnt: 0,
            prev_signal_type: 0,
            plc: PlcState::default(),
        };
        dec.cng_reset();
        dec.plc_reset();
        dec
    }

    /// `silk_decoder_set_fs`.
    pub(crate) fn set_fs(&mut self, fs_khz: i32, fs_api_hz: i32) {
        self.subfr_length = 5 * fs_khz as usize;
        let frame_length = self.nb_subfr * self.subfr_length;
        if self.fs_khz != fs_khz || self.fs_api_hz != fs_api_hz {
            self.resampler = Resampler::new(fs_khz * 1000, fs_api_hz);
            self.fs_api_hz = fs_api_hz;
        }
        if self.fs_khz != fs_khz || frame_length != self.frame_length {
            let full = self.nb_subfr == MAX_NB_SUBFR;
            self.pitch_contour_icdf = match (fs_khz == 8, full) {
                (true, true) => &PITCH_CONTOUR_NB_I_CDF,
                (true, false) => &PITCH_CONTOUR_10_MS_NB_I_CDF,
                (false, true) => &PITCH_CONTOUR_I_CDF,
                (false, false) => &PITCH_CONTOUR_10_MS_I_CDF,
            };
            if self.fs_khz != fs_khz {
                self.ltp_mem_length = 20 * fs_khz as usize;
                if fs_khz == 16 {
                    self.lpc_order = 16;
                    self.nlsf_cb = &NLSF_CB_WB;
                    self.pitch_lag_low_bits_icdf = &UNIFORM8_I_CDF;
                } else {
                    self.lpc_order = 10;
                    self.nlsf_cb = &NLSF_CB_NB_MB;
                    self.pitch_lag_low_bits_icdf = if fs_khz == 12 {
                        &UNIFORM6_I_CDF
                    } else {
                        &UNIFORM4_I_CDF
                    };
                }
                self.first_frame_after_reset = true;
                self.lag_prev = 100;
                self.last_gain_index = 10;
                self.prev_signal_type = TYPE_NO_VOICE_ACTIVITY;
                self.out_buf.fill(0);
                self.slpc_q14_buf.fill(0);
            }
            self.fs_khz = fs_khz;
            self.frame_length = frame_length;
        }
    }

    /// `silk_decode_indices`.
    pub(crate) fn decode_indices(
        &mut self,
        dec: &mut EcDecoder<'_>,
        frame_index: usize,
        decode_lbrr: bool,
        cond: CondCoding,
    ) {
        let ix = if decode_lbrr || self.vad_flags[frame_index] {
            dec.icdf(&TYPE_OFFSET_VAD_I_CDF, 8) as i32 + 2
        } else {
            dec.icdf(&TYPE_OFFSET_NO_VAD_I_CDF, 8) as i32
        };
        let ind = &mut self.indices;
        ind.signal_type = ix >> 1;
        ind.quant_offset_type = ix & 1;
        if cond == CondCoding::Conditionally {
            ind.gains_indices[0] = dec.icdf(&DELTA_GAIN_I_CDF, 8) as i8;
        } else {
            let st = ind.signal_type as usize;
            let msb = dec.icdf(&GAIN_I_CDF[st * 8..st * 8 + 8], 8) as i32;
            let lsb = dec.icdf(&UNIFORM8_I_CDF, 8) as i32;
            ind.gains_indices[0] = ((msb << 3) + lsb) as i8;
        }
        for i in 1..self.nb_subfr {
            ind.gains_indices[i] = dec.icdf(&DELTA_GAIN_I_CDF, 8) as i8;
        }
        let cb = self.nlsf_cb;
        let first = (ind.signal_type >> 1) as usize * cb.n_vectors;
        ind.nlsf_indices[0] = dec.icdf(&cb.cb1_icdf[first..], 8) as i8;
        let (ec_ix, _) = nlsf_unpack(cb, ind.nlsf_indices[0] as usize);
        for i in 0..cb.order {
            let mut ix = dec.icdf(&cb.ec_icdf[ec_ix[i]..], 8) as i32;
            if ix == 0 {
                ix -= dec.icdf(&NLSF_EXT_I_CDF, 8) as i32;
            } else if ix == 8 {
                ix += dec.icdf(&NLSF_EXT_I_CDF, 8) as i32;
            }
            ind.nlsf_indices[i + 1] = (ix - 4) as i8;
        }
        ind.nlsf_interp_coef_q2 = if self.nb_subfr == MAX_NB_SUBFR {
            dec.icdf(&NLSF_INTERPOLATION_FACTOR_I_CDF, 8) as i32
        } else {
            4
        };
        if ind.signal_type == TYPE_VOICED {
            let mut absolute = true;
            if cond == CondCoding::Conditionally && self.ec_prev_signal_type == TYPE_VOICED {
                let delta = dec.icdf(&PITCH_DELTA_I_CDF, 8) as i32;
                if delta > 0 {
                    ind.lag_index = self.ec_prev_lag_index + delta - 9;
                    absolute = false;
                }
            }
            if absolute {
                ind.lag_index = dec.icdf(&PITCH_LAG_I_CDF, 8) as i32 * (self.fs_khz >> 1);
                ind.lag_index += dec.icdf(self.pitch_lag_low_bits_icdf, 8) as i32;
            }
            self.ec_prev_lag_index = ind.lag_index;
            ind.contour_index = dec.icdf(self.pitch_contour_icdf, 8) as i32;
            ind.per_index = dec.icdf(&LTP_PER_INDEX_I_CDF, 8) as i32;
            let table: &[u8] = match ind.per_index {
                0 => &LTP_GAIN_I_CDF_0,
                1 => &LTP_GAIN_I_CDF_1,
                _ => &LTP_GAIN_I_CDF_2,
            };
            for k in 0..self.nb_subfr {
                ind.ltp_index[k] = dec.icdf(table, 8) as i8;
            }
            ind.ltp_scale_index = if cond == CondCoding::Independently {
                dec.icdf(&LTPSCALE_I_CDF, 8) as i32
            } else {
                0
            };
        }
        self.ec_prev_signal_type = ind.signal_type;
        ind.seed = dec.icdf(&UNIFORM4_I_CDF, 8) as i32;
    }

    pub(crate) fn signal_and_offset(&self) -> (i32, i32) {
        (self.indices.signal_type, self.indices.quant_offset_type)
    }

    /// `silk_decode_frame`. Writes `frame_length` samples to `out`.
    pub(crate) fn decode_frame(
        &mut self,
        dec: &mut EcDecoder<'_>,
        out: &mut [i16],
        lost: LostFlag,
        cond: CondCoding,
    ) -> usize {
        let mut ctrl = DecoderControl::default();
        let mut l = self.frame_length;
        if lost == LostFlag::Normal
            || (lost == LostFlag::Lbrr && self.lbrr_flags[self.n_frames_decoded])
        {
            let mut pulses = [0_i32; MAX_FRAME_LENGTH + 16];
            self.decode_indices(dec, self.n_frames_decoded, lost == LostFlag::Lbrr, cond);
            decode_pulses(
                dec,
                &mut pulses,
                self.indices.signal_type,
                self.indices.quant_offset_type,
                self.frame_length,
            );
            self.decode_parameters(&mut ctrl, cond);
            l = self.frame_length;
            self.decode_core(&mut ctrl, &mut out[..l], &pulses);
            self.plc(&mut ctrl, &mut out[..l], false);
            self.loss_cnt = 0;
            self.prev_signal_type = self.indices.signal_type;
            self.first_frame_after_reset = false;
        } else {
            self.plc(&mut ctrl, &mut out[..l], true);
        }
        let mv_len = self.ltp_mem_length - self.frame_length;
        self.out_buf
            .copy_within(self.frame_length..self.frame_length + mv_len, 0);
        self.out_buf[mv_len..mv_len + self.frame_length].copy_from_slice(&out[..self.frame_length]);
        self.plc_glue_frames(&mut out[..l]);
        self.cng(&ctrl, &mut out[..l]);
        self.lag_prev = ctrl.pitch_l[self.nb_subfr - 1];
        l
    }

    /// `silk_decode_parameters`.
    fn decode_parameters(&mut self, ctrl: &mut DecoderControl, cond: CondCoding) {
        gains_dequant(
            &mut ctrl.gains_q16,
            &self.indices.gains_indices,
            &mut self.last_gain_index,
            cond == CondCoding::Conditionally,
            self.nb_subfr,
        );
        let order = self.lpc_order;
        let nlsf = nlsf_decode(&self.indices.nlsf_indices, self.nlsf_cb);
        nlsf2a(&mut ctrl.pred_coef_q12[1], &nlsf, order);
        if self.first_frame_after_reset {
            self.indices.nlsf_interp_coef_q2 = 4;
        }
        if self.indices.nlsf_interp_coef_q2 < 4 {
            let mut nlsf0 = [0_i16; MAX_LPC_ORDER];
            for i in 0..order {
                let prev = i32::from(self.prev_nlsf_q15[i]);
                nlsf0[i] = (prev
                    + ((self.indices.nlsf_interp_coef_q2 * (i32::from(nlsf[i]) - prev)) >> 2))
                    as i16;
            }
            nlsf2a(&mut ctrl.pred_coef_q12[0], &nlsf0, order);
        } else {
            ctrl.pred_coef_q12[0] = ctrl.pred_coef_q12[1];
        }
        self.prev_nlsf_q15[..order].copy_from_slice(&nlsf[..order]);
        if self.loss_cnt != 0 {
            const BWE_AFTER_LOSS_Q16: i32 = 63_570;
            bwexpander(&mut ctrl.pred_coef_q12[0][..order], BWE_AFTER_LOSS_Q16);
            bwexpander(&mut ctrl.pred_coef_q12[1][..order], BWE_AFTER_LOSS_Q16);
        }
        if self.indices.signal_type == TYPE_VOICED {
            decode_pitch(
                self.indices.lag_index,
                self.indices.contour_index,
                &mut ctrl.pitch_l,
                self.fs_khz,
                self.nb_subfr,
            );
            let cbk: &[i8] = match self.indices.per_index {
                0 => &LTP_GAIN_VQ_0,
                1 => &LTP_GAIN_VQ_1,
                _ => &LTP_GAIN_VQ_2,
            };
            for k in 0..self.nb_subfr {
                let ix = self.indices.ltp_index[k] as usize;
                for i in 0..LTP_ORDER {
                    ctrl.ltp_coef_q14[k * LTP_ORDER + i] =
                        (i32::from(cbk[ix * LTP_ORDER + i]) << 7) as i16;
                }
            }
            ctrl.ltp_scale_q14 =
                i32::from(LTPSCALES_TABLE_Q14[self.indices.ltp_scale_index as usize]);
        } else {
            ctrl.pitch_l = [0; MAX_NB_SUBFR];
            ctrl.ltp_coef_q14 = [0; LTP_ORDER * MAX_NB_SUBFR];
            self.indices.per_index = 0;
            ctrl.ltp_scale_q14 = 0;
        }
    }

    /// `silk_decode_core`: excitation, long-term and short-term synthesis.
    fn decode_core(&mut self, ctrl: &mut DecoderControl, xq: &mut [i16], pulses: &[i32]) {
        const QUANT_LEVEL_ADJUST_Q10: i32 = 80;
        const OFFSETS_Q10: [[i32; 2]; 2] = [[100, 240], [32, 100]];
        let offset_q10 = OFFSETS_Q10[(self.indices.signal_type >> 1) as usize]
            [self.indices.quant_offset_type as usize];
        let nlsf_interpolation = self.indices.nlsf_interp_coef_q2 < 4;
        let mut rand_seed = self.indices.seed;
        for i in 0..self.frame_length {
            rand_seed = rand(rand_seed);
            let mut exc = pulses[i] << 14;
            match exc.cmp(&0) {
                Ordering::Greater => exc -= QUANT_LEVEL_ADJUST_Q10 << 4,
                Ordering::Less => exc += QUANT_LEVEL_ADJUST_Q10 << 4,
                Ordering::Equal => {}
            }
            exc += offset_q10 << 4;
            if rand_seed < 0 {
                exc = -exc;
            }
            self.exc_q14[i] = exc;
            rand_seed = rand_seed.wrapping_add(pulses[i]);
        }

        let order = self.lpc_order;
        let subfr = self.subfr_length;
        let ltp_mem = self.ltp_mem_length;
        let mut slpc = [0_i32; MAX_SUB_FRAME_LENGTH + MAX_LPC_ORDER];
        slpc[..MAX_LPC_ORDER].copy_from_slice(&self.slpc_q14_buf);
        let mut s_ltp = [0_i16; MAX_FRAME_LENGTH];
        let mut s_ltp_q15 = [0_i32; 2 * MAX_FRAME_LENGTH];
        let mut res_q14 = [0_i32; MAX_SUB_FRAME_LENGTH];
        let mut s_ltp_buf_idx = ltp_mem;
        let mut lag = 0_i32;
        for k in 0..self.nb_subfr {
            let a_q12 = ctrl.pred_coef_q12[k >> 1];
            let mut signal_type = self.indices.signal_type;
            let gain_q10 = ctrl.gains_q16[k] >> 6;
            let mut inv_gain_q31 = inverse32_varq(ctrl.gains_q16[k], 47);
            let gain_adj_q16 = if ctrl.gains_q16[k] != self.prev_gain_q16 {
                let adj = div32_varq(self.prev_gain_q16, ctrl.gains_q16[k], 16);
                for value in &mut slpc[..MAX_LPC_ORDER] {
                    *value = smulww(adj, *value);
                }
                adj
            } else {
                1 << 16
            };
            self.prev_gain_q16 = ctrl.gains_q16[k];

            if self.loss_cnt != 0
                && self.prev_signal_type == TYPE_VOICED
                && self.indices.signal_type != TYPE_VOICED
                && k < MAX_NB_SUBFR / 2
            {
                let b = &mut ctrl.ltp_coef_q14[k * LTP_ORDER..(k + 1) * LTP_ORDER];
                b.fill(0);
                b[LTP_ORDER / 2] = 4096;
                signal_type = TYPE_VOICED;
                ctrl.pitch_l[k] = self.lag_prev;
            }
            let b_q14: [i16; LTP_ORDER] = ctrl.ltp_coef_q14[k * LTP_ORDER..(k + 1) * LTP_ORDER]
                .try_into()
                .unwrap_or([0; LTP_ORDER]);

            if signal_type == TYPE_VOICED {
                lag = ctrl.pitch_l[k];
                if k == 0 || (k == 2 && nlsf_interpolation) {
                    let start_idx = ltp_mem - lag as usize - order - LTP_ORDER / 2;
                    if k == 2 {
                        self.out_buf[ltp_mem..ltp_mem + 2 * subfr]
                            .copy_from_slice(&xq[..2 * subfr]);
                    }
                    let src = start_idx + k * subfr;
                    lpc_analysis_filter(
                        &mut s_ltp[start_idx..],
                        &self.out_buf[src..],
                        &a_q12[..order],
                        ltp_mem - start_idx,
                    );
                    if k == 0 {
                        inv_gain_q31 = smulwb(inv_gain_q31, ctrl.ltp_scale_q14) << 2;
                    }
                    for i in 0..(lag as usize + LTP_ORDER / 2) {
                        s_ltp_q15[s_ltp_buf_idx - i - 1] =
                            smulwb(inv_gain_q31, i32::from(s_ltp[ltp_mem - i - 1]));
                    }
                } else if gain_adj_q16 != 1 << 16 {
                    for i in 0..(lag as usize + LTP_ORDER / 2) {
                        let idx = s_ltp_buf_idx - i - 1;
                        s_ltp_q15[idx] = smulww(gain_adj_q16, s_ltp_q15[idx]);
                    }
                }
            }

            let exc = &self.exc_q14[k * subfr..(k + 1) * subfr];
            let res: &[i32] = if signal_type == TYPE_VOICED {
                let mut pred = s_ltp_buf_idx + LTP_ORDER / 2 - lag as usize;
                for i in 0..subfr {
                    let mut ltp_pred_q13 = 2;
                    for (j, &b) in b_q14.iter().enumerate() {
                        ltp_pred_q13 = smlawb(ltp_pred_q13, s_ltp_q15[pred - j], i32::from(b));
                    }
                    pred += 1;
                    res_q14[i] = exc[i].wrapping_add(ltp_pred_q13.wrapping_shl(1));
                    s_ltp_q15[s_ltp_buf_idx] = res_q14[i].wrapping_shl(1);
                    s_ltp_buf_idx += 1;
                }
                &res_q14[..subfr]
            } else {
                exc
            };

            for i in 0..subfr {
                let mut lpc_pred_q10 = (order >> 1) as i32;
                for j in 0..order {
                    lpc_pred_q10 = smlawb(
                        lpc_pred_q10,
                        slpc[MAX_LPC_ORDER + i - j - 1],
                        i32::from(a_q12[j]),
                    );
                }
                slpc[MAX_LPC_ORDER + i] = res[i].wrapping_add(lpc_pred_q10.wrapping_shl(4));
                xq[k * subfr + i] =
                    sat16(rshift_round(smulww(slpc[MAX_LPC_ORDER + i], gain_q10), 8)) as i16;
            }
            slpc.copy_within(subfr..subfr + MAX_LPC_ORDER, 0);
        }
        self.slpc_q14_buf.copy_from_slice(&slpc[..MAX_LPC_ORDER]);
    }

    fn plc_reset(&mut self) {
        self.plc.pitch_l_q8 = (self.frame_length as i32) << 7;
        self.plc.prev_gain_q16 = [65_536; 2];
        self.plc.subfr_length = 20;
        self.plc.nb_subfr = 2;
    }

    /// `silk_PLC`.
    fn plc(&mut self, ctrl: &mut DecoderControl, frame: &mut [i16], lost: bool) {
        if self.fs_khz != self.plc.fs_khz {
            self.plc_reset();
            self.plc.fs_khz = self.fs_khz;
        }
        if lost {
            self.plc_conceal(ctrl, frame);
            self.loss_cnt += 1;
        } else {
            self.plc_update(ctrl);
        }
    }

    fn plc_update(&mut self, ctrl: &DecoderControl) {
        const V_PITCH_GAIN_START_MIN_Q14: i32 = 11_469;
        const V_PITCH_GAIN_START_MAX_Q14: i32 = 15_565;
        let nb = self.nb_subfr;
        self.prev_signal_type = self.indices.signal_type;
        let plc = &mut self.plc;
        let mut ltp_gain_q14 = 0_i32;
        if self.indices.signal_type == TYPE_VOICED {
            let mut j = 0;
            while j * self.subfr_length < ctrl.pitch_l[nb - 1] as usize {
                if j == nb {
                    break;
                }
                let base = (nb - 1 - j) * LTP_ORDER;
                let tmp: i32 = ctrl.ltp_coef_q14[base..base + LTP_ORDER]
                    .iter()
                    .map(|&c| i32::from(c))
                    .sum();
                if tmp > ltp_gain_q14 {
                    ltp_gain_q14 = tmp;
                    plc.ltp_coef_q14
                        .copy_from_slice(&ctrl.ltp_coef_q14[base..base + LTP_ORDER]);
                    plc.pitch_l_q8 = ctrl.pitch_l[nb - 1 - j] << 8;
                }
                j += 1;
            }
            plc.ltp_coef_q14 = [0; LTP_ORDER];
            plc.ltp_coef_q14[LTP_ORDER / 2] = ltp_gain_q14 as i16;
            if ltp_gain_q14 < V_PITCH_GAIN_START_MIN_Q14 {
                let scale_q10 = (V_PITCH_GAIN_START_MIN_Q14 << 10) / ltp_gain_q14.max(1);
                for c in &mut plc.ltp_coef_q14 {
                    *c = (smulbb(i32::from(*c), scale_q10) >> 10) as i16;
                }
            } else if ltp_gain_q14 > V_PITCH_GAIN_START_MAX_Q14 {
                let scale_q14 = (V_PITCH_GAIN_START_MAX_Q14 << 14) / ltp_gain_q14.max(1);
                for c in &mut plc.ltp_coef_q14 {
                    *c = (smulbb(i32::from(*c), scale_q14) >> 14) as i16;
                }
            }
        } else {
            plc.pitch_l_q8 = (self.fs_khz * 18) << 8;
            plc.ltp_coef_q14 = [0; LTP_ORDER];
        }
        let order = self.lpc_order;
        plc.prev_lpc_q12[..order].copy_from_slice(&ctrl.pred_coef_q12[1][..order]);
        plc.prev_ltp_scale_q14 = ctrl.ltp_scale_q14;
        plc.prev_gain_q16 = [ctrl.gains_q16[nb - 2], ctrl.gains_q16[nb - 1]];
        plc.subfr_length = self.subfr_length;
        plc.nb_subfr = nb;
    }

    fn plc_conceal(&mut self, ctrl: &mut DecoderControl, frame: &mut [i16]) {
        const HARM_ATT_Q15: [i32; 2] = [32_440, 31_130];
        const RAND_ATTENUATE_V_Q15: [i32; 2] = [31_130, 26_214];
        const RAND_ATTENUATE_UV_Q15: [i32; 2] = [32_440, 29_491];
        const RAND_BUF_SIZE: usize = 128;
        // SILK_FIX_CONST(0.99, 16)
        const BWE_COEF_Q16: i32 = 64_881;
        const PITCH_DRIFT_FAC_Q16: i32 = 655;
        const MAX_PITCH_LAG_MS: i32 = 18;

        let order = self.lpc_order;
        let ltp_mem = self.ltp_mem_length;
        let prev_gain_q10 = [
            self.plc.prev_gain_q16[0] >> 6,
            self.plc.prev_gain_q16[1] >> 6,
        ];
        if self.first_frame_after_reset {
            self.plc.prev_lpc_q12 = [0; MAX_LPC_ORDER];
        }
        let psub = self.plc.subfr_length;
        let pnb = self.plc.nb_subfr;
        let mut exc_buf = [0_i16; 2 * MAX_SUB_FRAME_LENGTH];
        for k in 0..2 {
            for i in 0..psub {
                exc_buf[k * psub + i] =
                    sat16(smulww(self.exc_q14[i + (k + pnb - 2) * psub], prev_gain_q10[k]) >> 8)
                        as i16;
            }
        }
        let (energy1, shift1) = sum_sqr_shift(&exc_buf[..psub]);
        let (energy2, shift2) = sum_sqr_shift(&exc_buf[psub..2 * psub]);
        let rand_offset = if (energy1 >> shift2) < (energy2 >> shift1) {
            ((pnb - 1) * psub).saturating_sub(RAND_BUF_SIZE)
        } else {
            (pnb * psub).saturating_sub(RAND_BUF_SIZE)
        };

        let att = (self.loss_cnt as usize).min(1);
        let harm_gain_q15 = HARM_ATT_Q15[att];
        let mut rand_gain_q15 = if self.prev_signal_type == TYPE_VOICED {
            RAND_ATTENUATE_V_Q15[att]
        } else {
            RAND_ATTENUATE_UV_Q15[att]
        };
        bwexpander(&mut self.plc.prev_lpc_q12[..order], BWE_COEF_Q16);
        let a_q12 = self.plc.prev_lpc_q12;
        let mut rand_scale_q14 = self.plc.rand_scale_q14;
        if self.loss_cnt == 0 {
            rand_scale_q14 = 1 << 14;
            if self.prev_signal_type == TYPE_VOICED {
                for &b in &self.plc.ltp_coef_q14 {
                    rand_scale_q14 = rand_scale_q14.wrapping_sub(b);
                }
                rand_scale_q14 = rand_scale_q14.max(3277);
                rand_scale_q14 =
                    (smulbb(i32::from(rand_scale_q14), self.plc.prev_ltp_scale_q14) >> 14) as i16;
            } else {
                let inv_gain_q30 = lpc_inverse_pred_gain(&self.plc.prev_lpc_q12[..order]);
                let mut down_scale_q30 = ((1 << 30) >> 3).min(inv_gain_q30);
                down_scale_q30 = ((1 << 30) >> 8).max(down_scale_q30);
                down_scale_q30 <<= 3;
                rand_gain_q15 = smulwb(down_scale_q30, rand_gain_q15) >> 14;
            }
        }

        let mut rand_seed = self.plc.rand_seed;
        let mut lag = rshift_round(self.plc.pitch_l_q8, 8);
        let mut s_ltp_buf_idx = ltp_mem;
        let mut s_ltp = [0_i16; MAX_FRAME_LENGTH];
        let mut s_ltp_q14 = [0_i32; 2 * MAX_FRAME_LENGTH];
        let idx = ltp_mem - lag as usize - order - LTP_ORDER / 2;
        lpc_analysis_filter(
            &mut s_ltp[idx..],
            &self.out_buf[idx..],
            &a_q12[..order],
            ltp_mem - idx,
        );
        let inv_gain_q30 = inverse32_varq(self.plc.prev_gain_q16[1], 46).min(i32::MAX >> 1);
        for i in idx + order..ltp_mem {
            s_ltp_q14[i] = smulwb(inv_gain_q30, i32::from(s_ltp[i]));
        }

        for _ in 0..self.nb_subfr {
            let mut pred = s_ltp_buf_idx + LTP_ORDER / 2 - lag as usize;
            let b_q14 = self.plc.ltp_coef_q14;
            for _ in 0..self.subfr_length {
                let mut ltp_pred_q12 = 2;
                for (j, &b) in b_q14.iter().enumerate() {
                    ltp_pred_q12 = smlawb(ltp_pred_q12, s_ltp_q14[pred - j], i32::from(b));
                }
                pred += 1;
                rand_seed = rand(rand_seed);
                let ridx = ((rand_seed >> 25) & (RAND_BUF_SIZE as i32 - 1)) as usize;
                s_ltp_q14[s_ltp_buf_idx] = smlawb(
                    ltp_pred_q12,
                    self.exc_q14[rand_offset + ridx],
                    i32::from(rand_scale_q14),
                )
                .wrapping_shl(2);
                s_ltp_buf_idx += 1;
            }
            for b in &mut self.plc.ltp_coef_q14 {
                *b = (smulbb(harm_gain_q15, i32::from(*b)) >> 15) as i16;
            }
            rand_scale_q14 = (smulbb(i32::from(rand_scale_q14), rand_gain_q15) >> 15) as i16;
            self.plc.pitch_l_q8 = smlawb(
                self.plc.pitch_l_q8,
                self.plc.pitch_l_q8,
                PITCH_DRIFT_FAC_Q16,
            );
            self.plc.pitch_l_q8 = self
                .plc
                .pitch_l_q8
                .min((MAX_PITCH_LAG_MS * self.fs_khz) << 8);
            lag = rshift_round(self.plc.pitch_l_q8, 8);
        }

        let base = ltp_mem - MAX_LPC_ORDER;
        s_ltp_q14[base..ltp_mem].copy_from_slice(&self.slpc_q14_buf);
        for i in 0..self.frame_length {
            let mut lpc_pred_q10 = (order >> 1) as i32;
            for j in 0..order {
                lpc_pred_q10 = smlawb(
                    lpc_pred_q10,
                    s_ltp_q14[base + MAX_LPC_ORDER + i - j - 1],
                    i32::from(a_q12[j]),
                );
            }
            let pos = base + MAX_LPC_ORDER + i;
            s_ltp_q14[pos] = s_ltp_q14[pos].wrapping_add(lpc_pred_q10.wrapping_shl(4));
            frame[i] = sat16(rshift_round(smulww(s_ltp_q14[pos], prev_gain_q10[1]), 8)) as i16;
        }
        let end = base + self.frame_length;
        self.slpc_q14_buf
            .copy_from_slice(&s_ltp_q14[end..end + MAX_LPC_ORDER]);
        self.plc.rand_seed = rand_seed;
        self.plc.rand_scale_q14 = rand_scale_q14;
        ctrl.pitch_l = [lag; MAX_NB_SUBFR];
    }

    /// `silk_PLC_glue_frames`: smooths the energy jump after concealment.
    fn plc_glue_frames(&mut self, frame: &mut [i16]) {
        let plc = &mut self.plc;
        if self.loss_cnt != 0 {
            let (energy, shift) = sum_sqr_shift(frame);
            plc.conc_energy = energy;
            plc.conc_energy_shift = shift;
            plc.last_frame_lost = true;
            return;
        }
        if plc.last_frame_lost {
            let (mut energy, energy_shift) = sum_sqr_shift(frame);
            match energy_shift.cmp(&plc.conc_energy_shift) {
                Ordering::Greater => plc.conc_energy >>= energy_shift - plc.conc_energy_shift,
                Ordering::Less => energy >>= plc.conc_energy_shift - energy_shift,
                Ordering::Equal => {}
            }
            if energy > plc.conc_energy {
                let lz = clz32(plc.conc_energy) - 1;
                plc.conc_energy = plc.conc_energy.wrapping_shl(lz as u32);
                energy >>= (24 - lz).max(0);
                let frac_q24 = plc.conc_energy / energy.max(1);
                let mut gain_q16 = sqrt_approx(frac_q24) << 4;
                let slope_q16 = (((1 << 16) - gain_q16) / frame.len() as i32) << 2;
                for sample in frame.iter_mut() {
                    *sample = smulwb(gain_q16, i32::from(*sample)) as i16;
                    gain_q16 += slope_q16;
                    if gain_q16 > 1 << 16 {
                        break;
                    }
                }
            }
        }
        plc.last_frame_lost = false;
    }

    fn cng_reset(&mut self) {
        let step = i32::from(i16::MAX) / (self.lpc_order as i32 + 1);
        let mut acc = 0;
        for value in &mut self.cng.smth_nlsf_q15[..self.lpc_order] {
            acc += step;
            *value = acc as i16;
        }
        self.cng.smth_gain_q16 = 0;
        self.cng.rand_seed = 3_176_576;
    }

    /// `silk_CNG`: comfort noise during packet loss.
    fn cng(&mut self, ctrl: &DecoderControl, frame: &mut [i16]) {
        const CNG_BUF_MASK_MAX: i32 = 255;
        const CNG_GAIN_SMTH_Q16: i32 = 4634;
        const CNG_NLSF_SMTH_Q16: i32 = 16_348;
        if self.fs_khz != self.cng.fs_khz {
            self.cng_reset();
            self.cng.fs_khz = self.fs_khz;
        }
        let order = self.lpc_order;
        let cng = &mut self.cng;
        if self.loss_cnt == 0 && self.prev_signal_type == TYPE_NO_VOICE_ACTIVITY {
            for i in 0..order {
                let diff = i32::from(self.prev_nlsf_q15[i]) - i32::from(cng.smth_nlsf_q15[i]);
                cng.smth_nlsf_q15[i] =
                    (i32::from(cng.smth_nlsf_q15[i]) + smulwb(diff, CNG_NLSF_SMTH_Q16)) as i16;
            }
            let mut max_gain_q16 = 0;
            let mut subfr = 0;
            for i in 0..self.nb_subfr {
                if ctrl.gains_q16[i] > max_gain_q16 {
                    max_gain_q16 = ctrl.gains_q16[i];
                    subfr = i;
                }
            }
            let sl = self.subfr_length;
            cng.exc_buf_q14.copy_within(0..(self.nb_subfr - 1) * sl, sl);
            cng.exc_buf_q14[..sl].copy_from_slice(&self.exc_q14[subfr * sl..(subfr + 1) * sl]);
            for i in 0..self.nb_subfr {
                cng.smth_gain_q16 +=
                    smulwb(ctrl.gains_q16[i] - cng.smth_gain_q16, CNG_GAIN_SMTH_Q16);
            }
        }
        if self.loss_cnt != 0 {
            let length = frame.len();
            let mut sig = [0_i32; MAX_FRAME_LENGTH + MAX_LPC_ORDER];
            let mut exc_mask = CNG_BUF_MASK_MAX;
            while exc_mask > length as i32 {
                exc_mask >>= 1;
            }
            let mut seed = cng.rand_seed;
            for i in 0..length {
                seed = rand(seed);
                let idx = ((seed >> 24) & exc_mask) as usize;
                sig[MAX_LPC_ORDER + i] =
                    i32::from(sat16(smulww(cng.exc_buf_q14[idx], cng.smth_gain_q16 >> 4)) as i16);
            }
            cng.rand_seed = seed;
            let mut a_q12 = [0_i16; MAX_LPC_ORDER];
            nlsf2a(&mut a_q12, &cng.smth_nlsf_q15, order);
            sig[..MAX_LPC_ORDER].copy_from_slice(&cng.synth_state);
            for i in 0..length {
                let mut sum_q6 = (order >> 1) as i32;
                for j in 0..order {
                    sum_q6 = smlawb(sum_q6, sig[MAX_LPC_ORDER + i - j - 1], i32::from(a_q12[j]));
                }
                sig[MAX_LPC_ORDER + i] =
                    sig[MAX_LPC_ORDER + i].wrapping_add(sum_q6.wrapping_shl(4));
                frame[i] = sat16(i32::from(frame[i]) + rshift_round(sum_q6, 6)) as i16;
            }
            cng.synth_state
                .copy_from_slice(&sig[length..length + MAX_LPC_ORDER]);
        } else {
            cng.synth_state[..order].fill(0);
        }
    }
}

/// `silk_gains_dequant`.
fn gains_dequant(
    gain_q16: &mut [i32; MAX_NB_SUBFR],
    ind: &[i8; MAX_NB_SUBFR],
    prev_ind: &mut i8,
    conditional: bool,
    nb_subfr: usize,
) {
    // ((65536 * (((88 - 2) * 128) / 6)) / 63) and ((2 * 128) / 6 + 16 * 128)
    const INV_SCALE_Q16: i32 = (65_536 * ((86 * 128) / 6)) / 63;
    const OFFSET: i32 = (2 * 128) / 6 + 16 * 128;
    let mut prev = i32::from(*prev_ind);
    for k in 0..nb_subfr {
        if k == 0 && !conditional {
            prev = i32::from(ind[k]).max(prev - 16);
        } else {
            let ind_tmp = i32::from(ind[k]) - 4;
            let threshold = 2 * 36 - 64 + prev;
            if ind_tmp > threshold {
                prev += (ind_tmp << 1) - threshold;
            } else {
                prev += ind_tmp;
            }
        }
        prev = prev.clamp(0, 63);
        gain_q16[k] = log2lin((smulwb(INV_SCALE_Q16, prev) + OFFSET).min(3967));
    }
    *prev_ind = prev as i8;
}

/// `silk_decode_pitch`.
fn decode_pitch(
    lag_index: i32,
    contour: i32,
    pitch: &mut [i32; MAX_NB_SUBFR],
    fs_khz: i32,
    nb_subfr: usize,
) {
    let (table, cbk_size): (&[i8], usize) = match (fs_khz == 8, nb_subfr == MAX_NB_SUBFR) {
        (true, true) => (&CB_LAGS_STAGE2, 11),
        (true, false) => (&CB_LAGS_STAGE2_10_MS, 3),
        (false, true) => (&CB_LAGS_STAGE3, 34),
        (false, false) => (&CB_LAGS_STAGE3_10_MS, 12),
    };
    let min_lag = 2 * fs_khz;
    let max_lag = 18 * fs_khz;
    let lag = min_lag + lag_index;
    for (k, value) in pitch.iter_mut().take(nb_subfr).enumerate() {
        let entry = i32::from(table[k * cbk_size + contour as usize]);
        *value = limit(lag + entry, min_lag, max_lag);
    }
}

/// `silk_decode_pulses` with the shell decoder and sign decoding.
pub(crate) fn decode_pulses(
    dec: &mut EcDecoder<'_>,
    pulses: &mut [i32],
    signal_type: i32,
    quant_offset_type: i32,
    frame_length: usize,
) {
    const SHELL: usize = 16;
    const MAX_PULSES: usize = 16;
    let rate_level = dec.icdf(&RATE_LEVELS_I_CDF[(signal_type >> 1) as usize * 9..], 8);
    let mut iter = frame_length / SHELL;
    if iter * SHELL < frame_length {
        iter += 1;
    }
    let mut sum_pulses = [0_usize; 20];
    let mut n_lshifts = [0_usize; 20];
    let row = |r: usize| &PULSES_PER_BLOCK_I_CDF[r * 18..r * 18 + 18];
    for i in 0..iter {
        sum_pulses[i] = dec.icdf(row(rate_level), 8);
        while sum_pulses[i] == MAX_PULSES + 1 {
            n_lshifts[i] += 1;
            let offset = usize::from(n_lshifts[i] == 10);
            sum_pulses[i] = dec.icdf(&row(9)[offset..], 8);
        }
    }
    for i in 0..iter {
        let block = &mut pulses[i * SHELL..(i + 1) * SHELL];
        if sum_pulses[i] > 0 {
            shell_decoder(block, dec, sum_pulses[i]);
        } else {
            block.fill(0);
        }
    }
    for i in 0..iter {
        if n_lshifts[i] > 0 {
            for value in &mut pulses[i * SHELL..(i + 1) * SHELL] {
                let mut abs_q = *value;
                for _ in 0..n_lshifts[i] {
                    abs_q = (abs_q << 1) + dec.icdf(&LSB_I_CDF, 8) as i32;
                }
                *value = abs_q;
            }
            sum_pulses[i] |= n_lshifts[i] << 5;
        }
    }
    // silk_decode_signs
    let base = (7 * (quant_offset_type + 2 * signal_type)) as usize;
    let blocks = (frame_length + SHELL / 2) >> 4;
    let mut icdf = [0_u8; 2];
    for i in 0..blocks {
        let p = sum_pulses[i];
        if p > 0 {
            icdf[0] = SIGN_I_CDF[base + (p & 0x1f).min(6)];
            for value in &mut pulses[i * SHELL..(i + 1) * SHELL] {
                if *value > 0 {
                    let bit = dec.icdf(&icdf, 8) as i32;
                    *value *= (bit << 1) - 1;
                }
            }
        }
    }
}

fn decode_split(dec: &mut EcDecoder<'_>, p: usize, table: &[u8]) -> (usize, usize) {
    if p > 0 {
        let offset = usize::from(SHELL_CODE_TABLE_OFFSETS[p]);
        let child1 = dec.icdf(&table[offset..], 8);
        (child1, p - child1)
    } else {
        (0, 0)
    }
}

fn shell_decoder(out: &mut [i32], dec: &mut EcDecoder<'_>, pulses4: usize) {
    let t0: &[u8] = &SHELL_CODE_TABLE0;
    let t1: &[u8] = &SHELL_CODE_TABLE1;
    let t2: &[u8] = &SHELL_CODE_TABLE2;
    let t3: &[u8] = &SHELL_CODE_TABLE3;
    let mut p3 = [0_usize; 2];
    let mut p2 = [0_usize; 4];
    let mut p1 = [0_usize; 8];
    let mut p0 = [0_usize; 16];
    (p3[0], p3[1]) = decode_split(dec, pulses4, t3);
    (p2[0], p2[1]) = decode_split(dec, p3[0], t2);
    (p1[0], p1[1]) = decode_split(dec, p2[0], t1);
    (p0[0], p0[1]) = decode_split(dec, p1[0], t0);
    (p0[2], p0[3]) = decode_split(dec, p1[1], t0);
    (p1[2], p1[3]) = decode_split(dec, p2[1], t1);
    (p0[4], p0[5]) = decode_split(dec, p1[2], t0);
    (p0[6], p0[7]) = decode_split(dec, p1[3], t0);
    (p2[2], p2[3]) = decode_split(dec, p3[1], t2);
    (p1[4], p1[5]) = decode_split(dec, p2[2], t1);
    (p0[8], p0[9]) = decode_split(dec, p1[4], t0);
    (p0[10], p0[11]) = decode_split(dec, p1[5], t0);
    (p1[6], p1[7]) = decode_split(dec, p2[3], t1);
    (p0[12], p0[13]) = decode_split(dec, p1[6], t0);
    (p0[14], p0[15]) = decode_split(dec, p1[7], t0);
    for (o, &p) in out.iter_mut().zip(&p0) {
        *o = p as i32;
    }
}
