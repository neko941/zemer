//! Fixed-point arithmetic used by the SILK decoder.
//!
//! These mirror the macros and inline functions of the RFC 6716 reference
//! decoder (`SigProc_FIX.h`, `macros.h`, `Inlines.h`) bit for bit, since
//! SILK output is defined by integer arithmetic. Operations the reference
//! allows to wrap use wrapping arithmetic here.
// Translated from the RFC 6716 reference decoder (Copyright (c) 2006-2012
// IETF Trust and Skype Limited, BSD license); see LICENSES/NOTICE.

/// `(a * (b as i16)) >> 16` with a 64-bit product.
#[inline]
pub(crate) fn smulwb(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b as i16)) >> 16) as i32
}

#[inline]
pub(crate) fn smlawb(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulwb(b, c))
}

#[inline]
pub(crate) fn smulbb(a: i32, b: i32) -> i32 {
    i32::from(a as i16) * i32::from(b as i16)
}

#[inline]
pub(crate) fn smlabb(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulbb(b, c))
}

#[inline]
pub(crate) fn smulww(a: i32, b: i32) -> i32 {
    smulwb(a, b).wrapping_add(a.wrapping_mul(rshift_round(b, 16)))
}

#[inline]
pub(crate) fn smlaww(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulww(b, c))
}

#[inline]
pub(crate) fn smmul(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 32) as i32
}

#[inline]
pub(crate) fn rshift_round(a: i32, shift: u32) -> i32 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}

#[inline]
pub(crate) fn rshift_round64(a: i64, shift: u32) -> i64 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}

#[inline]
pub(crate) fn sat16(a: i32) -> i32 {
    a.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

/// `silk_LIMIT`, which also accepts its bounds in either order.
#[inline]
pub(crate) fn limit(a: i32, l1: i32, l2: i32) -> i32 {
    if l1 > l2 {
        if a > l1 {
            l1
        } else if a < l2 {
            l2
        } else {
            a
        }
    } else if a > l2 {
        l2
    } else if a < l1 {
        l1
    } else {
        a
    }
}

#[inline]
pub(crate) fn lshift_sat32(a: i32, shift: u32) -> i32 {
    limit(a, i32::MIN >> shift, i32::MAX >> shift).wrapping_shl(shift)
}

/// The reference decoder's linear congruential generator.
#[inline]
pub(crate) fn rand(seed: i32) -> i32 {
    907_633_515_i32.wrapping_add(seed.wrapping_mul(196_314_165))
}

#[inline]
pub(crate) fn clz32(a: i32) -> i32 {
    (a as u32).leading_zeros() as i32
}

/// Leading zeros and the seven bits that follow the leading one.
#[inline]
fn clz_frac(a: i32) -> (i32, i32) {
    let lz = clz32(a);
    let rot = (24 - lz).rem_euclid(32) as u32;
    (lz, ((a as u32).rotate_right(rot) & 0x7f) as i32)
}

/// Approximate square root.
pub(crate) fn sqrt_approx(x: i32) -> i32 {
    if x <= 0 {
        return 0;
    }
    let (lz, frac_q7) = clz_frac(x);
    let mut y = if lz & 1 != 0 { 32_768 } else { 46_214 };
    y >>= lz >> 1;
    smlawb(y, y, smulbb(213, frac_q7))
}

/// Approximation of `(a << q_res) / b`.
pub(crate) fn div32_varq(a: i32, b: i32, q_res: i32) -> i32 {
    let a_headrm = clz32(a.wrapping_abs()) - 1;
    let mut a_nrm = a.wrapping_shl(a_headrm as u32);
    let b_headrm = clz32(b.wrapping_abs()) - 1;
    let b_nrm = b.wrapping_shl(b_headrm as u32);
    let b_inv = (i32::MAX >> 2) / (b_nrm >> 16);
    let mut result = smulwb(a_nrm, b_inv);
    a_nrm = a_nrm.wrapping_sub(smmul(b_nrm, result).wrapping_shl(3));
    result = smlawb(result, a_nrm, b_inv);
    let lshift = 29 + a_headrm - b_headrm - q_res;
    if lshift < 0 {
        lshift_sat32(result, (-lshift) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

/// Approximation of `(1 << q_res) / b`.
pub(crate) fn inverse32_varq(b: i32, q_res: i32) -> i32 {
    let b_headrm = clz32(b.wrapping_abs()) - 1;
    let b_nrm = b.wrapping_shl(b_headrm as u32);
    let b_inv = (i32::MAX >> 2) / (b_nrm >> 16);
    let mut result = b_inv.wrapping_shl(16);
    let err_q32 = ((1 << 29) - smulwb(b_nrm, b_inv)).wrapping_shl(3);
    result = smlaww(result, err_q32, b_inv);
    let lshift = 61 - b_headrm - q_res;
    if lshift <= 0 {
        lshift_sat32(result, (-lshift) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

/// Converts from a log scale in Q7 to linear.
pub(crate) fn log2lin(in_log_q7: i32) -> i32 {
    if in_log_q7 < 0 {
        return 0;
    }
    let out = 1_i32 << (in_log_q7 >> 7);
    let frac_q7 = in_log_q7 & 0x7f;
    let poly = smlawb(frac_q7, smulbb(frac_q7, 128 - frac_q7), -174);
    if in_log_q7 < 2048 {
        out.wrapping_add(out.wrapping_mul(poly) >> 7)
    } else {
        out.wrapping_add((out >> 7).wrapping_mul(poly))
    }
}

/// Chirps (bandwidth-expands) a Q12 filter in place.
pub(crate) fn bwexpander(ar: &mut [i16], mut chirp_q16: i32) {
    let chirp_minus_one_q16 = chirp_q16 - 65_536;
    let d = ar.len();
    for value in &mut ar[..d - 1] {
        *value = rshift_round(chirp_q16.wrapping_mul(i32::from(*value)), 16) as i16;
        chirp_q16 += rshift_round(chirp_q16.wrapping_mul(chirp_minus_one_q16), 16);
    }
    ar[d - 1] = rshift_round(chirp_q16.wrapping_mul(i32::from(ar[d - 1])), 16) as i16;
}

/// Chirps a 32-bit filter in place.
pub(crate) fn bwexpander_32(ar: &mut [i32], mut chirp_q16: i32) {
    let chirp_minus_one_q16 = chirp_q16 - 65_536;
    let d = ar.len();
    for value in &mut ar[..d - 1] {
        *value = smulww(chirp_q16, *value);
        chirp_q16 += rshift_round(chirp_q16.wrapping_mul(chirp_minus_one_q16), 16);
    }
    ar[d - 1] = smulww(chirp_q16, ar[d - 1]);
}

/// Energy of `x` with the right shift needed to keep it in 31 bits.
pub(crate) fn sum_sqr_shift(x: &[i16]) -> (i32, i32) {
    let len = x.len() as isize - 1;
    let sq = |i: isize| smulbb(i32::from(x[i as usize]), i32::from(x[i as usize]));
    let mut nrg: i32 = 0;
    let mut shft = 0;
    let mut i: isize = 0;
    while i < len {
        nrg = nrg.wrapping_add(sq(i)).wrapping_add(sq(i + 1));
        if nrg < 0 {
            nrg = ((nrg as u32) >> 2) as i32;
            shft = 2;
            i += 2;
            break;
        }
        i += 2;
    }
    while i < len {
        let tmp = sq(i).wrapping_add(sq(i + 1));
        nrg = (nrg as u32).wrapping_add((tmp as u32) >> shft) as i32;
        if nrg < 0 {
            nrg = ((nrg as u32) >> 2) as i32;
            shft += 2;
        }
        i += 2;
    }
    if i == len {
        let tmp = sq(i);
        nrg = (nrg as u32).wrapping_add((tmp as u32) >> shft) as i32;
    }
    if nrg as u32 & 0xC000_0000 != 0 {
        nrg = ((nrg as u32) >> 2) as i32;
        shft += 2;
    }
    (nrg, shft)
}

/// LPC analysis (whitening) filter. The first `b.len()` outputs are zero.
pub(crate) fn lpc_analysis_filter(out: &mut [i16], input: &[i16], b: &[i16], len: usize) {
    let d = b.len();
    for ix in d..len {
        let mut acc = 0_i32;
        for (j, &coef) in b.iter().enumerate() {
            acc = acc.wrapping_add(i32::from(input[ix - 1 - j]) * i32::from(coef));
        }
        let out32_q12 = (i32::from(input[ix]) << 12).wrapping_sub(acc);
        out[ix] = sat16(rshift_round(out32_q12, 12)) as i16;
    }
    out[..d].fill(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_shift_rounds_half_up() {
        assert_eq!(rshift_round(3, 1), 2);
        assert_eq!(rshift_round(-3, 1), -1);
        assert_eq!(rshift_round(0x18000, 16), 2);
    }

    #[test]
    fn inverse_matches_division() {
        let inv = inverse32_varq(65_536, 47);
        assert!((i64::from(inv) - (1_i64 << 31)).abs() < 4, "{inv}");
        // The reference approximation lands one step below the exact quotient.
        let q = div32_varq(65_536, 65_536, 16);
        assert!((q - 65_536).abs() <= 1, "{q}");
    }

    #[test]
    fn log2lin_powers_of_two() {
        assert_eq!(log2lin(7 << 7), 128);
        assert_eq!(log2lin(0), 1);
    }

    #[test]
    fn sqrt_approx_is_close() {
        let y = sqrt_approx(1 << 20);
        assert!((y - 1024).abs() < 16, "{y}");
    }
}
