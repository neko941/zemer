//! Normalized line spectral frequency (NLSF) decoding and conversion to
//! LPC coefficients (RFC 6716, sections 4.2.7.5.1 to 4.2.7.5.8).
// Translated from the RFC 6716 reference decoder (Copyright (c) 2006-2012
// IETF Trust and Skype Limited, BSD license); see LICENSES/NOTICE.

use std::cmp::Ordering;

use super::fixed::{
    bwexpander_32, clz32, inverse32_varq, limit, rshift_round, rshift_round64, sat16, smlawb,
    smmul, smulbb, sqrt_approx,
};
use super::tables::*;

pub(crate) const MAX_LPC_ORDER: usize = 16;
const NLSF_QUANT_MAX_AMPLITUDE: i32 = 4;
const NLSF_W_Q: i32 = 2;
const MAX_LPC_STABILIZE_ITERATIONS: i32 = 16;
/// `SILK_FIX_CONST(1.0 / MAX_PREDICTION_POWER_GAIN, 30)` with a gain of 1e4.
const MIN_INV_PRED_GAIN_Q30: i32 = 107_374;
/// `SILK_FIX_CONST(NLSF_QUANT_LEVEL_ADJ, 10)` with an adjustment of 0.1.
const NLSF_QUANT_LEVEL_ADJ_Q10: i32 = 102;

/// One of the two NLSF codebooks.
pub(crate) struct NlsfCodebook {
    pub(crate) n_vectors: usize,
    pub(crate) order: usize,
    pub(crate) quant_step_size_q16: i32,
    pub(crate) cb1_nlsf_q8: &'static [u8],
    pub(crate) cb1_icdf: &'static [u8],
    pub(crate) pred_q8: &'static [u8],
    pub(crate) ec_sel: &'static [u8],
    pub(crate) ec_icdf: &'static [u8],
    pub(crate) delta_min_q15: &'static [i16],
}

/// Codebook for narrowband and mediumband (order 10).
pub(crate) static NLSF_CB_NB_MB: NlsfCodebook = NlsfCodebook {
    n_vectors: 32,
    order: 10,
    // SILK_FIX_CONST(0.18, 16)
    quant_step_size_q16: 11_796,
    cb1_nlsf_q8: &NLSF_CB1_NB_MB_Q8,
    cb1_icdf: &NLSF_CB1_I_CDF_NB_MB,
    pred_q8: &NLSF_PRED_NB_MB_Q8,
    ec_sel: &NLSF_CB2_SELECT_NB_MB,
    ec_icdf: &NLSF_CB2_I_CDF_NB_MB,
    delta_min_q15: &NLSF_DELTA_MIN_NB_MB_Q15,
};

/// Codebook for wideband (order 16).
pub(crate) static NLSF_CB_WB: NlsfCodebook = NlsfCodebook {
    n_vectors: 32,
    order: 16,
    // SILK_FIX_CONST(0.15, 16)
    quant_step_size_q16: 9_830,
    cb1_nlsf_q8: &NLSF_CB1_WB_Q8,
    cb1_icdf: &NLSF_CB1_I_CDF_WB,
    pred_q8: &NLSF_PRED_WB_Q8,
    ec_sel: &NLSF_CB2_SELECT_WB,
    ec_icdf: &NLSF_CB2_I_CDF_WB,
    delta_min_q15: &NLSF_DELTA_MIN_WB_Q15,
};

/// Entropy-table offsets and predictor weights for a first-stage vector.
pub(crate) fn nlsf_unpack(cb: &NlsfCodebook, cb1_index: usize) -> ([usize; 16], [u8; 16]) {
    let mut ec_ix = [0_usize; 16];
    let mut pred_q8 = [0_u8; 16];
    let order = cb.order;
    let sel = &cb.ec_sel[cb1_index * order / 2..];
    for i in (0..order).step_by(2) {
        let entry = usize::from(sel[i / 2]);
        ec_ix[i] = ((entry >> 1) & 7) * (2 * NLSF_QUANT_MAX_AMPLITUDE as usize + 1);
        pred_q8[i] = cb.pred_q8[i + (entry & 1) * (order - 1)];
        ec_ix[i + 1] = ((entry >> 5) & 7) * (2 * NLSF_QUANT_MAX_AMPLITUDE as usize + 1);
        pred_q8[i + 1] = cb.pred_q8[i + ((entry >> 4) & 1) * (order - 1) + 1];
    }
    (ec_ix, pred_q8)
}

fn residual_dequant(indices: &[i8], pred_q8: &[u8], step_q16: i32, order: usize) -> [i16; 16] {
    let mut x_q10 = [0_i16; 16];
    let mut out_q10 = 0_i32;
    for i in (0..order).rev() {
        let pred_q10 = smulbb(out_q10, i32::from(pred_q8[i])) >> 8;
        out_q10 = i32::from(indices[i]) << 10;
        match out_q10.cmp(&0) {
            Ordering::Greater => out_q10 -= NLSF_QUANT_LEVEL_ADJ_Q10,
            Ordering::Less => out_q10 += NLSF_QUANT_LEVEL_ADJ_Q10,
            Ordering::Equal => {}
        }
        out_q10 = smlawb(pred_q10, out_q10, step_q16);
        x_q10[i] = out_q10 as i16;
    }
    x_q10
}

fn vq_weights_laroia(nlsf: &[i16], d: usize) -> [i16; 16] {
    let mut w = [0_i16; 16];
    let inv = |x: i32| (1 << (15 + NLSF_W_Q)) / x.max(1);
    let mut tmp1 = inv(i32::from(nlsf[0]));
    let mut tmp2 = inv(i32::from(nlsf[1]) - i32::from(nlsf[0]));
    w[0] = (tmp1 + tmp2).min(i32::from(i16::MAX)) as i16;
    let mut k = 1;
    while k < d - 1 {
        tmp1 = inv(i32::from(nlsf[k + 1]) - i32::from(nlsf[k]));
        w[k] = (tmp1 + tmp2).min(i32::from(i16::MAX)) as i16;
        tmp2 = inv(i32::from(nlsf[k + 2]) - i32::from(nlsf[k + 1]));
        w[k + 1] = (tmp1 + tmp2).min(i32::from(i16::MAX)) as i16;
        k += 2;
    }
    tmp1 = inv((1 << 15) - i32::from(nlsf[d - 1]));
    w[d - 1] = (tmp1 + tmp2).min(i32::from(i16::MAX)) as i16;
    w
}

/// Decodes the quantized NLSF vector from its codebook indices.
pub(crate) fn nlsf_decode(indices: &[i8; 17], cb: &NlsfCodebook) -> [i16; 16] {
    let order = cb.order;
    let mut nlsf = [0_i16; 16];
    let base = indices[0] as usize * order;
    for (value, &cb1) in nlsf.iter_mut().zip(&cb.cb1_nlsf_q8[base..base + order]) {
        *value = (i32::from(cb1) << 7) as i16;
    }
    let (_, pred_q8) = nlsf_unpack(cb, indices[0] as usize);
    let res_q10 = residual_dequant(&indices[1..], &pred_q8, cb.quant_step_size_q16, order);
    let w = vq_weights_laroia(&nlsf, order);
    for i in 0..order {
        let w_q9 = sqrt_approx(i32::from(w[i]) << (18 - NLSF_W_Q));
        let tmp = i32::from(nlsf[i]) + (i32::from(res_q10[i]) << 14) / w_q9;
        nlsf[i] = tmp.clamp(0, 32_767) as i16;
    }
    nlsf_stabilize(&mut nlsf[..order], cb.delta_min_q15);
    nlsf
}

/// Enforces the minimum spacing between NLSFs.
pub(crate) fn nlsf_stabilize(nlsf: &mut [i16], delta_min: &[i16]) {
    let l = nlsf.len();
    let dm = |i: usize| i32::from(delta_min[i]);
    for _ in 0..20 {
        let mut min_diff = i32::from(nlsf[0]) - dm(0);
        let mut index = 0;
        for i in 1..l {
            let diff = i32::from(nlsf[i]) - (i32::from(nlsf[i - 1]) + dm(i));
            if diff < min_diff {
                min_diff = diff;
                index = i;
            }
        }
        let diff = (1 << 15) - (i32::from(nlsf[l - 1]) + dm(l));
        if diff < min_diff {
            min_diff = diff;
            index = l;
        }
        if min_diff >= 0 {
            return;
        }
        if index == 0 {
            nlsf[0] = delta_min[0];
        } else if index == l {
            nlsf[l - 1] = ((1 << 15) - dm(l)) as i16;
        } else {
            let mut min_center = 0;
            for k in 0..index {
                min_center += dm(k);
            }
            min_center += dm(index) >> 1;
            let mut max_center = 1 << 15;
            for k in (index + 1..=l).rev() {
                max_center -= dm(k);
            }
            max_center -= dm(index) >> 1;
            let center = limit(
                rshift_round(i32::from(nlsf[index - 1]) + i32::from(nlsf[index]), 1),
                min_center,
                max_center,
            ) as i16;
            nlsf[index - 1] = (i32::from(center) - (dm(index) >> 1)) as i16;
            nlsf[index] = (i32::from(nlsf[index - 1]) + dm(index)) as i16;
        }
    }
    // Fall back to sorting, with the RFC 8251 section 7 saturation fix.
    nlsf.sort_unstable();
    nlsf[0] = i32::from(nlsf[0]).max(dm(0)) as i16;
    for i in 1..l {
        let floor = sat16(i32::from(nlsf[i - 1]) + dm(i));
        nlsf[i] = i32::from(nlsf[i]).max(floor) as i16;
    }
    nlsf[l - 1] = i32::from(nlsf[l - 1]).min((1 << 15) - dm(l)) as i16;
    for i in (0..l - 1).rev() {
        nlsf[i] = i32::from(nlsf[i]).min(i32::from(nlsf[i + 1]) - dm(i + 1)) as i16;
    }
}

fn find_poly(out: &mut [i32], c_lsf: &[i32], dd: usize) {
    const QA: u32 = 16;
    out[0] = 1 << QA;
    out[1] = -c_lsf[0];
    for k in 1..dd {
        let ftmp = c_lsf[2 * k];
        out[k + 1] = out[k - 1]
            .wrapping_shl(1)
            .wrapping_sub(rshift_round64(i64::from(ftmp) * i64::from(out[k]), QA) as i32);
        for n in (2..=k).rev() {
            out[n] = out[n].wrapping_add(
                out[n - 2].wrapping_sub(
                    rshift_round64(i64::from(ftmp) * i64::from(out[n - 1]), QA) as i32,
                ),
            );
        }
        out[1] = out[1].wrapping_sub(ftmp);
    }
}

/// Converts NLSFs to Q12 LPC coefficients.
pub(crate) fn nlsf2a(a_q12: &mut [i16], nlsf: &[i16], d: usize) {
    const QA: u32 = 16;
    const ORDERING16: [usize; 16] = [0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1];
    const ORDERING10: [usize; 10] = [0, 9, 6, 3, 4, 5, 8, 1, 2, 7];
    let ordering: &[usize] = if d == 16 { &ORDERING16 } else { &ORDERING10 };
    let mut cos_lsf = [0_i32; 16];
    for k in 0..d {
        let n = i32::from(nlsf[k]);
        let f_int = (n >> (15 - 7)) as usize;
        let f_frac = n - ((f_int as i32) << (15 - 7));
        let cos_val = i32::from(LSFCOS_TAB_FIX_Q12[f_int]);
        let delta = i32::from(LSFCOS_TAB_FIX_Q12[f_int + 1]) - cos_val;
        cos_lsf[ordering[k]] = rshift_round((cos_val << 8) + delta * f_frac, 20 - QA);
    }
    let dd = d / 2;
    let mut p = [0_i32; 9];
    let mut q = [0_i32; 9];
    let even: Vec<i32> = cos_lsf[..d].to_vec();
    find_poly(&mut p, &even, dd);
    find_poly(&mut q, &even[1..], dd);
    let mut a32 = [0_i32; 16];
    for k in 0..dd {
        let ptmp = p[k + 1].wrapping_add(p[k]);
        let qtmp = q[k + 1].wrapping_sub(q[k]);
        a32[k] = qtmp.wrapping_neg().wrapping_sub(ptmp);
        a32[d - k - 1] = qtmp.wrapping_sub(ptmp);
    }
    let mut iterations = 0;
    while iterations < 10 {
        let mut maxabs = 0_i32;
        let mut idx = 0;
        for (k, &value) in a32[..d].iter().enumerate() {
            let absval = value.wrapping_abs();
            if absval > maxabs {
                maxabs = absval;
                idx = k;
            }
        }
        maxabs = rshift_round(maxabs, QA + 1 - 12);
        if maxabs > i32::from(i16::MAX) {
            maxabs = maxabs.min(163_838);
            let sc_q16 = 65_470
                - ((maxabs - i32::from(i16::MAX)) << 14) / ((maxabs * (idx as i32 + 1)) >> 2);
            bwexpander_32(&mut a32[..d], sc_q16);
        } else {
            break;
        }
        iterations += 1;
    }
    if iterations == 10 {
        for k in 0..d {
            a_q12[k] = sat16(rshift_round(a32[k], QA + 1 - 12)) as i16;
            a32[k] = i32::from(a_q12[k]) << (QA + 1 - 12);
        }
    } else {
        for k in 0..d {
            a_q12[k] = rshift_round(a32[k], QA + 1 - 12) as i16;
        }
    }
    for i in 0..MAX_LPC_STABILIZE_ITERATIONS {
        if lpc_inverse_pred_gain(&a_q12[..d]) < MIN_INV_PRED_GAIN_Q30 {
            bwexpander_32(&mut a32[..d], 65_536 - (2 << i));
            for k in 0..d {
                a_q12[k] = rshift_round(a32[k], QA + 1 - 12) as i16;
            }
        } else {
            break;
        }
    }
}

/// Inverse prediction gain of a Q12 filter in Q30, or 0 when unstable.
pub(crate) fn lpc_inverse_pred_gain(a_q12: &[i16]) -> i32 {
    const QA: u32 = 24;
    // SILK_FIX_CONST(0.99975, QA)
    const A_LIMIT: i32 = 16_773_022;
    let order = a_q12.len();
    let mut a = [[0_i32; 16]; 2];
    let mut dc_resp = 0_i32;
    for (k, &coef) in a_q12.iter().enumerate() {
        dc_resp += i32::from(coef);
        a[order & 1][k] = i32::from(coef) << (QA - 12);
    }
    if dc_resp >= 4096 {
        return 0;
    }
    let mul32_frac_q =
        |x: i32, y: i32, q: u32| rshift_round64(i64::from(x) * i64::from(y), q) as i32;
    let mut new = order & 1;
    let mut inv_gain_q30: i32 = 1 << 30;
    for k in (1..order).rev() {
        if a[new][k] > A_LIMIT || a[new][k] < -A_LIMIT {
            return 0;
        }
        let rc_q31 = -(a[new][k] << (31 - QA));
        let rc_mult1_q30 = (1_i32 << 30) - smmul(rc_q31, rc_q31);
        let mult2q = 32 - clz32(rc_mult1_q30.abs());
        let rc_mult2 = inverse32_varq(rc_mult1_q30, mult2q + 30);
        inv_gain_q30 = smmul(inv_gain_q30, rc_mult1_q30) << 2;
        let old = new;
        new = k & 1;
        for n in 0..k {
            // RFC 8251 section 6: saturate, and treat 32-bit overflow as unstable.
            let tmp = a[old][n].saturating_sub(mul32_frac_q(a[old][k - n - 1], rc_q31, 31));
            let tmp64 = rshift_round64(i64::from(tmp) * i64::from(rc_mult2), mult2q as u32);
            if tmp64 > i64::from(i32::MAX) || tmp64 < i64::from(i32::MIN) {
                return 0;
            }
            a[new][n] = tmp64 as i32;
        }
    }
    if a[new][0] > A_LIMIT || a[new][0] < -A_LIMIT {
        return 0;
    }
    let rc_q31 = -(a[new][0] << (31 - QA));
    let rc_mult1_q30 = (1_i32 << 30) - smmul(rc_q31, rc_q31);
    smmul(inv_gain_q30, rc_mult1_q30) << 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evenly_spaced_nlsfs_give_a_stable_filter() {
        let mut nlsf = [0_i16; 16];
        for (i, value) in nlsf.iter_mut().enumerate() {
            *value = ((i as i32 + 1) * 32_768 / 17) as i16;
        }
        let mut a = [0_i16; 16];
        nlsf2a(&mut a, &nlsf, 16);
        assert!(a.iter().all(|&c| c.abs() < 512), "{a:?}");
        assert!(lpc_inverse_pred_gain(&a) > 1 << 29);
    }

    #[test]
    fn stabilize_spreads_collapsed_nlsfs() {
        let mut nlsf = [16_000_i16; 10];
        nlsf_stabilize(&mut nlsf, &NLSF_DELTA_MIN_NB_MB_Q15);
        for i in 1..10 {
            assert!(nlsf[i] - nlsf[i - 1] >= NLSF_DELTA_MIN_NB_MB_Q15[i]);
        }
    }
}
