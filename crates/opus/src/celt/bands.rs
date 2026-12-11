//! CELT band shape decoding: PVQ, band splitting, folding, and stereo
//! (RFC 6716, sections 4.3.4 and 4.3.5).

use super::rate::{bits2pulses, get_pulses, pulse_cache, pulses2bits, pvq_v, u_table};
use super::tables::{EBANDS, LOGN, NB_EBANDS, QTHETA_OFFSET, QTHETA_OFFSET_TWOPHASE};
use crate::ec::{BITRES, EcDecoder, ilog};

pub(crate) const SPREAD_NONE: usize = 0;
pub(crate) const SPREAD_AGGRESSIVE: usize = 3;
const EPSILON: f32 = 1e-15;

#[inline]
pub(crate) fn lcg_rand(seed: u32) -> u32 {
    seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

fn isqrt32(value: u32) -> u32 {
    let mut root = (value as f64).sqrt() as u32;
    while root > 0 && root * root > value {
        root -= 1;
    }
    while (root + 1) * (root + 1) <= value {
        root += 1;
    }
    root
}

#[inline]
fn frac_mul16(a: i32, b: i32) -> i32 {
    (16_384 + i32::from(a as i16) * i32::from(b as i16)) >> 15
}

fn bitexact_cos(x: i32) -> i32 {
    let tmp = (4_096 + x * x) >> 13;
    let x2 = tmp;
    let x2 = (32_767 - x2) + frac_mul16(x2, -7_651 + frac_mul16(x2, 8_277 + frac_mul16(-626, x2)));
    1 + x2
}

fn bitexact_log2tan(isin: i32, icos: i32) -> i32 {
    let lc = ilog(icos as u32) as i32;
    let ls = ilog(isin as u32) as i32;
    let icos = icos << (15 - lc);
    let isin = isin << (15 - ls);
    (ls - lc) * (1 << 11) + frac_mul16(isin, frac_mul16(isin, -2_597) + 7_932)
        - frac_mul16(icos, frac_mul16(icos, -2_597) + 7_932)
}

/// Decodes a PVQ codeword index into pulse positions; returns the squared norm.
fn cwrsi(mut n: usize, mut k: usize, mut i: u64, y: &mut [i32]) -> f32 {
    let table = u_table();
    let u = |a: usize, b: usize| table.u(a, b).unwrap_or(u64::MAX);
    let mut yy = 0_f32;
    let mut pos = 0;
    while n > 2 {
        if k >= n {
            let mut p = u(n, k + 1);
            let negative = i >= p;
            if negative {
                i -= p;
            }
            let k0 = k;
            let q = u(n, n);
            if q > i {
                k = n;
                loop {
                    k -= 1;
                    p = u(k, n);
                    if p <= i {
                        break;
                    }
                }
            } else {
                p = u(n, k);
                while p > i {
                    k -= 1;
                    p = u(n, k);
                }
            }
            i -= p;
            let magnitude = (k0 - k) as i32;
            let value = if negative { -magnitude } else { magnitude };
            y[pos] = value;
            yy += (value * value) as f32;
        } else {
            let p = u(k, n);
            let q = u(k + 1, n);
            if p <= i && i < q {
                i -= p;
                y[pos] = 0;
            } else {
                let negative = i >= q;
                if negative {
                    i -= q;
                }
                let k0 = k;
                let mut p;
                loop {
                    k -= 1;
                    p = u(k, n);
                    if p <= i {
                        break;
                    }
                }
                i -= p;
                let magnitude = (k0 - k) as i32;
                let value = if negative { -magnitude } else { magnitude };
                y[pos] = value;
                yy += (value * value) as f32;
            }
        }
        pos += 1;
        n -= 1;
    }
    // n == 2
    let p = (2 * k + 1) as u64;
    let negative = i >= p;
    if negative {
        i -= p;
    }
    let k0 = k;
    k = ((i + 1) >> 1) as usize;
    if k != 0 {
        i -= (2 * k - 1) as u64;
    }
    let magnitude = (k0 - k) as i32;
    let value = if negative { -magnitude } else { magnitude };
    y[pos] = value;
    yy += (value * value) as f32;
    pos += 1;
    // n == 1
    let magnitude = k as i32;
    let value = if i != 0 { -magnitude } else { magnitude };
    y[pos] = value;
    yy += (value * value) as f32;
    yy
}

fn decode_pulses(dec: &mut EcDecoder<'_>, y: &mut [i32], n: usize, k: usize) -> f32 {
    let total = pvq_v(n, k).unwrap_or(u32::MAX);
    let index = dec.uint(total);
    cwrsi(n, k, u64::from(index), y)
}

fn exp_rotation1(x: &mut [f32], len: usize, stride: usize, c: f32, s: f32) {
    if len <= stride {
        return;
    }
    for i in 0..len - stride {
        let x1 = x[i];
        let x2 = x[i + stride];
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
    if len < 2 * stride + 1 {
        return;
    }
    for i in (0..=len - 2 * stride - 1).rev() {
        let x1 = x[i];
        let x2 = x[i + stride];
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
}

fn exp_rotation_inverse(x: &mut [f32], len: usize, stride: usize, k: usize, spread: usize) {
    const SPREAD_FACTOR: [usize; 3] = [15, 10, 5];
    if 2 * k >= len || spread == SPREAD_NONE {
        return;
    }
    let factor = SPREAD_FACTOR[spread - 1];
    let gain = len as f32 / (len + factor * k) as f32;
    let theta = 0.5 * gain * gain;
    let c = (0.5 * std::f32::consts::PI * theta).cos();
    let s = (0.5 * std::f32::consts::PI * (1.0 - theta)).cos();
    let mut stride2 = 0;
    if len >= 8 * stride {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * stride + (stride >> 2) < len {
            stride2 += 1;
        }
    }
    let sub = len / stride;
    for i in 0..stride {
        let block = &mut x[i * sub..(i + 1) * sub];
        if stride2 != 0 {
            exp_rotation1(block, sub, stride2, s, c);
        }
        exp_rotation1(block, sub, 1, c, s);
    }
}

pub(crate) fn renormalise_vector(x: &mut [f32], gain: f32) {
    let energy = EPSILON + x.iter().map(|v| v * v).sum::<f32>();
    let g = gain / energy.sqrt();
    for v in x {
        *v *= g;
    }
}

fn alg_unquant(
    x: &mut [f32],
    n: usize,
    k: usize,
    spread: usize,
    blocks: usize,
    dec: &mut EcDecoder<'_>,
    gain: f32,
) -> u32 {
    let mut iy = [0_i32; 176];
    let ryy = decode_pulses(dec, &mut iy[..n], n, k);
    let g = gain / ryy.sqrt();
    for (value, &pulse) in x[..n].iter_mut().zip(&iy[..n]) {
        *value = g * pulse as f32;
    }
    exp_rotation_inverse(x, n, blocks, k, spread);
    if blocks <= 1 {
        return 1;
    }
    let n0 = n / blocks;
    let mut mask = 0;
    for b in 0..blocks {
        if iy[b * n0..(b + 1) * n0].iter().any(|&v| v != 0) {
            mask |= 1 << b;
        }
    }
    mask
}

fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    let half = n0 >> 1;
    const SCALE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..stride {
        for j in 0..half {
            let a = SCALE * x[stride * 2 * j + i];
            let b = SCALE * x[stride * (2 * j + 1) + i];
            x[stride * 2 * j + i] = a + b;
            x[stride * (2 * j + 1) + i] = a - b;
        }
    }
}

const ORDERY_TABLE: [usize; 30] = [
    1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2, 10, 5,
];

fn deinterleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let n = n0 * stride;
    let mut tmp = [0_f32; 176];
    for i in 0..stride {
        let row = if hadamard {
            ORDERY_TABLE[stride - 2 + i]
        } else {
            i
        };
        for j in 0..n0 {
            tmp[row * n0 + j] = x[j * stride + i];
        }
    }
    x[..n].copy_from_slice(&tmp[..n]);
}

fn interleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let n = n0 * stride;
    let mut tmp = [0_f32; 176];
    for i in 0..stride {
        let row = if hadamard {
            ORDERY_TABLE[stride - 2 + i]
        } else {
            i
        };
        for j in 0..n0 {
            tmp[j * stride + i] = x[row * n0 + j];
        }
    }
    x[..n].copy_from_slice(&tmp[..n]);
}

fn compute_qn(n: i32, b: i32, offset: i32, pulse_cap: i32, stereo: bool) -> i32 {
    const EXP2_TABLE8: [i32; 8] = [
        16_384, 17_866, 19_483, 21_247, 23_170, 25_267, 27_554, 30_048,
    ];
    let mut n2 = 2 * n - 1;
    if stereo && n == 2 {
        n2 -= 1;
    }
    let mut qb = celt_sudiv(b + n2 * offset, n2);
    qb = qb.min(b - pulse_cap - (4 << BITRES));
    qb = qb.min(8 << BITRES);
    if qb < (1 << BITRES >> 1) {
        1
    } else {
        let qn = EXP2_TABLE8[(qb & 7) as usize] >> (14 - (qb >> BITRES));
        (qn + 1) >> 1 << 1
    }
}

#[inline]
fn celt_sudiv(n: i32, d: i32) -> i32 {
    n / d
}

pub(crate) struct BandCtx<'a, 'b> {
    pub(crate) dec: &'b mut EcDecoder<'a>,
    pub(crate) band: usize,
    pub(crate) intensity: usize,
    pub(crate) spread: usize,
    pub(crate) tf_change: i32,
    pub(crate) remaining_bits: i32,
    pub(crate) seed: u32,
}

struct Split {
    inv: bool,
    imid: i32,
    iside: i32,
    delta: i32,
    itheta: i32,
    qalloc: i32,
}

#[allow(clippy::too_many_arguments)]
fn compute_theta(
    ctx: &mut BandCtx<'_, '_>,
    n: usize,
    b: &mut i32,
    blocks: usize,
    blocks0: usize,
    lm: i32,
    stereo: bool,
    fill: &mut u32,
) -> Split {
    let n_i = n as i32;
    let pulse_cap = LOGN[ctx.band] + lm * (1 << BITRES);
    let offset = (pulse_cap >> 1)
        - if stereo && n == 2 {
            QTHETA_OFFSET_TWOPHASE
        } else {
            QTHETA_OFFSET
        };
    let mut qn = compute_qn(n_i, *b, offset, pulse_cap, stereo);
    if stereo && ctx.band >= ctx.intensity {
        qn = 1;
    }
    let tell = ctx.dec.tell_frac();
    let mut itheta = 0_i32;
    let mut inv = false;
    if qn != 1 {
        let qn_u = qn as u32;
        if stereo && n > 2 {
            let p0 = 3_u32;
            let x0 = qn_u / 2;
            let ft = p0 * (x0 + 1) + x0;
            let fs = ctx.dec.decode(ft);
            let x = if fs < (x0 + 1) * p0 {
                fs / p0
            } else {
                x0 + 1 + (fs - (x0 + 1) * p0)
            };
            let (fl, fh) = if x <= x0 {
                (p0 * x, p0 * (x + 1))
            } else {
                ((x - 1 - x0) + (x0 + 1) * p0, (x - x0) + (x0 + 1) * p0)
            };
            ctx.dec.update(fl, fh, ft);
            itheta = x as i32;
        } else if blocks0 > 1 || stereo {
            itheta = ctx.dec.uint(qn_u + 1) as i32;
        } else {
            let half = qn_u >> 1;
            let ft = (half + 1) * (half + 1);
            let fm = ctx.dec.decode(ft);
            let (theta, fl, fs);
            if fm < (half * (half + 1)) >> 1 {
                theta = (isqrt32(8 * fm + 1) - 1) >> 1;
                fs = theta + 1;
                fl = (theta * (theta + 1)) >> 1;
            } else {
                theta = (2 * (qn_u + 1) - isqrt32(8 * (ft - fm - 1) + 1)) >> 1;
                fs = qn_u + 1 - theta;
                fl = ft - (((qn_u + 1 - theta) * (qn_u + 2 - theta)) >> 1);
            }
            ctx.dec.update(fl, fl + fs, ft);
            itheta = theta as i32;
        }
        itheta = itheta * 16_384 / qn;
    } else if stereo {
        if *b > 2 << BITRES && ctx.remaining_bits > 2 << BITRES {
            inv = ctx.dec.bit_logp(2);
        }
        itheta = 0;
    }
    let qalloc = ctx.dec.tell_frac() - tell;
    *b -= qalloc;
    let (imid, iside, delta);
    if itheta == 0 {
        imid = 32_767;
        iside = 0;
        *fill &= (1 << blocks) - 1;
        delta = -16_384;
    } else if itheta == 16_384 {
        imid = 0;
        iside = 32_767;
        *fill &= ((1 << blocks) - 1) << blocks;
        delta = 16_384;
    } else {
        imid = bitexact_cos(itheta);
        iside = bitexact_cos(16_384 - itheta);
        delta = frac_mul16((n_i - 1) << 7, bitexact_log2tan(iside, imid));
    }
    Split {
        inv,
        imid,
        iside,
        delta,
        itheta,
        qalloc,
    }
}

fn quant_band_n1(
    ctx: &mut BandCtx<'_, '_>,
    x: &mut [f32],
    y: Option<&mut [f32]>,
    lowband_out: Option<&mut [f32]>,
) -> u32 {
    let decode_sign = |ctx: &mut BandCtx<'_, '_>| {
        let mut sign = 0;
        if ctx.remaining_bits >= 1 << BITRES {
            sign = ctx.dec.bits(1);
            ctx.remaining_bits -= 1 << BITRES;
        }
        if sign != 0 { -1.0 } else { 1.0 }
    };
    x[0] = decode_sign(ctx);
    if let Some(y) = y {
        y[0] = decode_sign(ctx);
    }
    if let Some(out) = lowband_out {
        out[0] = x[0];
    }
    1
}

#[allow(clippy::too_many_arguments)]
fn quant_partition(
    ctx: &mut BandCtx<'_, '_>,
    x: &mut [f32],
    n: usize,
    b: i32,
    blocks: usize,
    lowband: Option<&mut [f32]>,
    lm: i32,
    gain: f32,
    fill: u32,
) -> u32 {
    let band = ctx.band;
    let cache = pulse_cache().entry(lm, band);
    let max_cost = i32::from(cache[usize::from(cache[0])]);
    if lm != -1 && b > max_cost + 12 && n > 2 {
        let mut b = b;
        let mut fill = fill;
        let blocks0 = blocks;
        let n = n >> 1;
        let lm = lm - 1;
        if blocks == 1 {
            fill = (fill & 1) | (fill << 1);
        }
        let blocks = (blocks + 1) >> 1;
        let split = compute_theta(ctx, n, &mut b, blocks, blocks0, lm, false, &mut fill);
        let mid = split.imid as f32 / 32_768.0;
        let side = split.iside as f32 / 32_768.0;
        let mut delta = split.delta;
        let itheta = split.itheta;
        if blocks0 > 1 && (itheta & 0x3fff) != 0 {
            if itheta > 8_192 {
                delta -= delta >> (4 - lm);
            } else {
                delta = 0.min(delta + ((n as i32) << BITRES >> (5 - lm)));
            }
        }
        let mut mbits = 0.max(b.min((b - delta) / 2));
        let mut sbits = b - mbits;
        ctx.remaining_bits -= split.qalloc;
        let (xs, ys) = x.split_at_mut(n);
        let (mut low_x, mut low_y) = match lowband {
            Some(low) => {
                let (a, b) = low.split_at_mut(n);
                (Some(a), Some(b))
            }
            None => (None, None),
        };
        let mut rebalance = ctx.remaining_bits;
        let mut cm;
        if mbits >= sbits {
            cm = quant_partition(
                ctx,
                xs,
                n,
                mbits,
                blocks,
                low_x.as_deref_mut(),
                lm,
                gain * mid,
                fill,
            );
            rebalance = mbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            cm |= quant_partition(
                ctx,
                ys,
                n,
                sbits,
                blocks,
                low_y.as_deref_mut(),
                lm,
                gain * side,
                fill >> blocks,
            ) << (blocks0 >> 1);
        } else {
            cm = quant_partition(
                ctx,
                ys,
                n,
                sbits,
                blocks,
                low_y,
                lm,
                gain * side,
                fill >> blocks,
            ) << (blocks0 >> 1);
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 16_384 {
                mbits += rebalance - (3 << BITRES);
            }
            cm |= quant_partition(ctx, xs, n, mbits, blocks, low_x, lm, gain * mid, fill);
        }
        return cm;
    }

    let mut q = bits2pulses(band, lm, b);
    let mut curr_bits = pulses2bits(band, lm, q);
    ctx.remaining_bits -= curr_bits;
    while ctx.remaining_bits < 0 && q > 0 {
        ctx.remaining_bits += curr_bits;
        q -= 1;
        curr_bits = pulses2bits(band, lm, q);
        ctx.remaining_bits -= curr_bits;
    }
    if q != 0 {
        let k = get_pulses(q);
        return alg_unquant(x, n, k, ctx.spread, blocks, ctx.dec, gain);
    }
    let cm_mask: u32 = ((1_u64 << blocks) - 1) as u32;
    let fill = fill & cm_mask;
    if fill == 0 {
        x[..n].fill(0.0);
        return 0;
    }
    let cm = match lowband {
        None => {
            for value in &mut x[..n] {
                ctx.seed = lcg_rand(ctx.seed);
                *value = ((ctx.seed as i32) >> 20) as f32;
            }
            cm_mask
        }
        Some(low) => {
            for (value, &source) in x[..n].iter_mut().zip(low.iter()) {
                ctx.seed = lcg_rand(ctx.seed);
                let tmp = if ctx.seed & 0x8000 != 0 {
                    1.0 / 256.0
                } else {
                    -1.0 / 256.0
                };
                *value = source + tmp;
            }
            fill
        }
    };
    renormalise_vector(&mut x[..n], gain);
    cm
}

#[allow(clippy::too_many_arguments)]
fn quant_band(
    ctx: &mut BandCtx<'_, '_>,
    x: &mut [f32],
    n: usize,
    b: i32,
    blocks: usize,
    lowband: Option<&[f32]>,
    lm: i32,
    lowband_out: Option<&mut [f32]>,
    gain: f32,
    fill: u32,
) -> u32 {
    if n == 1 {
        return quant_band_n1(ctx, x, None, lowband_out);
    }
    let n0 = n;
    let mut n_b = n / blocks;
    let mut blocks_now = blocks;
    let long_blocks = blocks == 1;
    let mut tf_change = ctx.tf_change;
    let recombine = if tf_change > 0 { tf_change as usize } else { 0 };
    let mut fill = fill;
    let mut scratch = [0_f32; 176];
    let mut low: Option<&mut [f32]> = lowband.map(|source| {
        scratch[..n].copy_from_slice(&source[..n]);
        &mut scratch[..n]
    });

    const BIT_INTERLEAVE: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
    for k in 0..recombine {
        if let Some(low) = low.as_deref_mut() {
            haar1(low, n >> k, 1 << k);
        }
        fill = BIT_INTERLEAVE[(fill & 0xF) as usize] | (BIT_INTERLEAVE[(fill >> 4) as usize] << 2);
    }
    blocks_now >>= recombine;
    n_b <<= recombine;
    let mut time_divide = 0;
    while n_b & 1 == 0 && tf_change < 0 {
        if let Some(low) = low.as_deref_mut() {
            haar1(low, n_b, blocks_now);
        }
        fill |= fill << blocks_now;
        blocks_now <<= 1;
        n_b >>= 1;
        time_divide += 1;
        tf_change += 1;
    }
    let blocks0 = blocks_now;
    let n_b0 = n_b;
    if blocks0 > 1 {
        if let Some(low) = low.as_deref_mut() {
            deinterleave_hadamard(low, n_b >> recombine, blocks0 << recombine, long_blocks);
        }
    }
    let mut cm = quant_partition(ctx, x, n, b, blocks_now, low, lm, gain, fill);

    if blocks0 > 1 {
        interleave_hadamard(x, n_b0 >> recombine, blocks0 << recombine, long_blocks);
    }
    let mut n_b = n_b0;
    let mut blocks_now = blocks0;
    for _ in 0..time_divide {
        blocks_now >>= 1;
        n_b <<= 1;
        cm |= cm >> blocks_now;
        haar1(x, n_b, blocks_now);
    }
    const BIT_DEINTERLEAVE: [u32; 16] = [
        0x00, 0x03, 0x0C, 0x0F, 0x30, 0x33, 0x3C, 0x3F, 0xC0, 0xC3, 0xCC, 0xCF, 0xF0, 0xF3, 0xFC,
        0xFF,
    ];
    for k in 0..recombine {
        cm = BIT_DEINTERLEAVE[cm as usize];
        haar1(x, n0 >> k, 1 << k);
    }
    blocks_now <<= recombine;
    if let Some(out) = lowband_out {
        let scale = (n0 as f32).sqrt();
        for (o, &v) in out[..n0].iter_mut().zip(&x[..n0]) {
            *o = scale * v;
        }
    }
    cm & ((1_u64 << blocks_now) - 1) as u32
}

fn stereo_merge(x: &mut [f32], y: &mut [f32], mid: f32, n: usize) {
    let mut xp = 0_f32;
    let mut side = 0_f32;
    for j in 0..n {
        xp += y[j] * x[j];
        side += y[j] * y[j];
    }
    xp *= mid;
    let el = mid * mid + side - 2.0 * xp;
    let er = mid * mid + side + 2.0 * xp;
    if er < 6e-4 || el < 6e-4 {
        y[..n].copy_from_slice(&x[..n]);
        return;
    }
    let lgain = 1.0 / el.sqrt();
    let rgain = 1.0 / er.sqrt();
    for j in 0..n {
        let l = mid * x[j];
        let r = y[j];
        x[j] = lgain * (l - r);
        y[j] = rgain * (l + r);
    }
}

#[allow(clippy::too_many_arguments)]
fn quant_band_stereo(
    ctx: &mut BandCtx<'_, '_>,
    x: &mut [f32],
    y: &mut [f32],
    n: usize,
    b: i32,
    blocks: usize,
    lowband: Option<&[f32]>,
    lm: i32,
    lowband_out: Option<&mut [f32]>,
    fill: u32,
) -> u32 {
    if n == 1 {
        return quant_band_n1(ctx, x, Some(y), lowband_out);
    }
    let orig_fill = fill;
    let mut fill = fill;
    let mut b = b;
    let split = compute_theta(ctx, n, &mut b, blocks, blocks, lm, true, &mut fill);
    let mid = split.imid as f32 / 32_768.0;
    let side = split.iside as f32 / 32_768.0;
    let itheta = split.itheta;
    let cm;
    if n == 2 {
        let mut mbits = b;
        let sbits = if itheta != 0 && itheta != 16_384 {
            1 << BITRES
        } else {
            0
        };
        mbits -= sbits;
        let swap = itheta > 8_192;
        ctx.remaining_bits -= split.qalloc + sbits;
        let mut sign = 0;
        if sbits != 0 {
            sign = ctx.dec.bits(1);
        }
        let sign = 1.0 - 2.0 * sign as f32;
        if swap {
            cm = quant_band(
                ctx,
                y,
                n,
                mbits,
                blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                orig_fill,
            );
            x[0] = -sign * y[1];
            x[1] = sign * y[0];
        } else {
            cm = quant_band(
                ctx,
                x,
                n,
                mbits,
                blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                orig_fill,
            );
            y[0] = -sign * x[1];
            y[1] = sign * x[0];
        }
        x[0] *= mid;
        x[1] *= mid;
        y[0] *= side;
        y[1] *= side;
        let tmp = x[0];
        x[0] = tmp - y[0];
        y[0] += tmp;
        let tmp = x[1];
        x[1] = tmp - y[1];
        y[1] += tmp;
    } else {
        let mut mbits = 0.max(b.min((b - split.delta) / 2));
        let mut sbits = b - mbits;
        ctx.remaining_bits -= split.qalloc;
        let mut rebalance = ctx.remaining_bits;
        let mut mask;
        if mbits >= sbits {
            mask = quant_band(
                ctx,
                x,
                n,
                mbits,
                blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                fill,
            );
            rebalance = mbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            mask |= quant_band(
                ctx,
                y,
                n,
                sbits,
                blocks,
                None,
                lm,
                None,
                side,
                fill >> blocks,
            );
        } else {
            mask = quant_band(
                ctx,
                y,
                n,
                sbits,
                blocks,
                None,
                lm,
                None,
                side,
                fill >> blocks,
            );
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 16_384 {
                mbits += rebalance - (3 << BITRES);
            }
            mask |= quant_band(
                ctx,
                x,
                n,
                mbits,
                blocks,
                lowband,
                lm,
                lowband_out,
                1.0,
                fill,
            );
        }
        cm = mask;
    }
    if n != 2 {
        stereo_merge(x, y, mid, n);
    }
    if split.inv {
        for value in &mut y[..n] {
            *value = -*value;
        }
    }
    cm
}

pub(crate) struct BandParams<'t> {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) pulses: &'t [i32; NB_EBANDS],
    pub(crate) short_blocks: bool,
    pub(crate) spread: usize,
    pub(crate) dual_stereo: bool,
    pub(crate) intensity: usize,
    pub(crate) tf_res: &'t [i32; NB_EBANDS],
    pub(crate) total_bits: i32,
    pub(crate) balance: i32,
    pub(crate) lm: usize,
    pub(crate) coded_bands: usize,
}

/// Decodes every band's normalized shape into `x` (and `y` for stereo).
pub(crate) fn quant_all_bands(
    params: &BandParams<'_>,
    x_all: &mut [f32],
    mut y_all: Option<&mut [f32]>,
    collapse_masks: &mut [u8],
    dec: &mut EcDecoder<'_>,
    seed: &mut u32,
) {
    let BandParams {
        start,
        end,
        pulses,
        short_blocks,
        spread,
        mut dual_stereo,
        intensity,
        tf_res,
        total_bits,
        mut balance,
        lm,
        coded_bands,
    } = *params;
    let m = 1_usize << lm;
    let blocks = if short_blocks { m } else { 1 };
    let channels = if y_all.is_some() { 2 } else { 1 };
    let norm_offset = m * EBANDS[start];
    let norm_len = m * EBANDS[NB_EBANDS - 1] - norm_offset;
    let mut norm = vec![0_f32; norm_len];
    let mut norm2 = vec![0_f32; if channels == 2 { norm_len } else { 0 }];
    let mut lowband_offset = 0_usize;
    let mut update_lowband = true;
    let mut ctx = BandCtx {
        dec,
        band: 0,
        intensity,
        spread,
        tf_change: 0,
        remaining_bits: 0,
        seed: *seed,
    };
    let mut out_buf = [0_f32; 176];
    let mut out_buf2 = [0_f32; 176];
    let mut low_buf = [0_f32; 176];
    let mut low_buf2 = [0_f32; 176];

    for i in start..end {
        ctx.band = i;
        let last = i == end - 1;
        let band_start = m * EBANDS[i];
        let n = m * EBANDS[i + 1] - band_start;
        let tell = ctx.dec.tell_frac();
        if i != start {
            balance -= tell;
        }
        let remaining_bits = total_bits - tell - 1;
        ctx.remaining_bits = remaining_bits;
        let b = if i < coded_bands {
            let curr_balance = celt_sudiv(balance, 3.min((coded_bands - i) as i32));
            0.max(16_383.min((remaining_bits + 1).min(pulses[i] + curr_balance)))
        } else {
            0
        };
        if (band_start as isize - n as isize >= (m * EBANDS[start]) as isize || i == start + 1)
            && (update_lowband || lowband_offset == 0)
        {
            lowband_offset = i;
        }
        if i == start + 1 {
            let n1 = m * (EBANDS[start + 1] - EBANDS[start]);
            let n2 = m * (EBANDS[start + 2] - EBANDS[start + 1]);
            if n2 > n1 {
                norm.copy_within(2 * n1 - n2..n1, n1);
                if dual_stereo {
                    norm2.copy_within(2 * n1 - n2..n1, n1);
                }
            }
        }
        let tf_change = tf_res[i];
        ctx.tf_change = tf_change;

        let mut effective_lowband: Option<usize> = None;
        let (mut x_cm, mut y_cm);
        if lowband_offset != 0 && (spread != SPREAD_AGGRESSIVE || blocks > 1 || tf_change < 0) {
            let eff = (m * EBANDS[lowband_offset]).saturating_sub(norm_offset + n);
            effective_lowband = Some(eff);
            let mut fold_start = lowband_offset;
            loop {
                fold_start -= 1;
                if m * EBANDS[fold_start] <= eff + norm_offset {
                    break;
                }
            }
            let mut fold_end = lowband_offset - 1;
            loop {
                fold_end += 1;
                if !(fold_end < i && m * EBANDS[fold_end] < eff + norm_offset + n) {
                    break;
                }
            }
            x_cm = 0_u32;
            y_cm = 0_u32;
            let mut fold_i = fold_start;
            loop {
                x_cm |= u32::from(collapse_masks[fold_i * channels]);
                y_cm |= u32::from(collapse_masks[fold_i * channels + channels - 1]);
                fold_i += 1;
                if fold_i >= fold_end {
                    break;
                }
            }
        } else {
            x_cm = (1 << blocks) - 1;
            y_cm = x_cm;
        }

        if dual_stereo && i == intensity {
            dual_stereo = false;
            let limit = band_start - norm_offset;
            for j in 0..limit {
                norm[j] = 0.5 * (norm[j] + norm2[j]);
            }
        }

        let lowband1 = effective_lowband.map(|eff| {
            low_buf[..n].copy_from_slice(&norm[eff..eff + n]);
            &low_buf[..n]
        });
        let x = &mut x_all[band_start..band_start + n];
        let out_slot = (!last).then_some(&mut out_buf[..n]);
        if dual_stereo {
            let y = &mut y_all.as_deref_mut().expect("dual stereo has two channels")
                [band_start..band_start + n];
            let lowband2 = effective_lowband.map(|eff| {
                low_buf2[..n].copy_from_slice(&norm2[eff..eff + n]);
                &low_buf2[..n]
            });
            let out_slot2 = (!last).then_some(&mut out_buf2[..n]);
            x_cm = quant_band(
                &mut ctx,
                x,
                n,
                b / 2,
                blocks,
                lowband1,
                lm as i32,
                out_slot,
                1.0,
                x_cm,
            );
            y_cm = quant_band(
                &mut ctx,
                y,
                n,
                b / 2,
                blocks,
                lowband2,
                lm as i32,
                out_slot2,
                1.0,
                y_cm,
            );
            if !last {
                let dst = band_start - norm_offset;
                norm[dst..dst + n].copy_from_slice(&out_buf[..n]);
                norm2[dst..dst + n].copy_from_slice(&out_buf2[..n]);
            }
        } else {
            if let Some(y_full) = y_all.as_deref_mut() {
                let y = &mut y_full[band_start..band_start + n];
                x_cm = quant_band_stereo(
                    &mut ctx,
                    x,
                    y,
                    n,
                    b,
                    blocks,
                    lowband1,
                    lm as i32,
                    out_slot,
                    x_cm | y_cm,
                );
            } else {
                x_cm = quant_band(
                    &mut ctx,
                    x,
                    n,
                    b,
                    blocks,
                    lowband1,
                    lm as i32,
                    out_slot,
                    1.0,
                    x_cm | y_cm,
                );
            }
            y_cm = x_cm;
            if !last {
                let dst = band_start - norm_offset;
                norm[dst..dst + n].copy_from_slice(&out_buf[..n]);
            }
        }
        collapse_masks[i * channels] = x_cm as u8;
        collapse_masks[i * channels + channels - 1] = y_cm as u8;
        balance += pulses[i] + tell;
        update_lowband = b > (n as i32) << BITRES;
    }
    *seed = ctx.seed;
}

/// Fills collapsed short blocks with noise (RFC 6716, section 4.3.5).
#[allow(clippy::too_many_arguments)]
pub(crate) fn anti_collapse(
    x_all: &mut [f32],
    collapse_masks: &[u8],
    lm: usize,
    channels: usize,
    size: usize,
    start: usize,
    end: usize,
    log_e: &[f32],
    prev1: &[f32],
    prev2: &[f32],
    pulses: &[i32; NB_EBANDS],
    mut seed: u32,
) {
    for i in start..end {
        let n0 = EBANDS[i + 1] - EBANDS[i];
        let depth = ((1 + pulses[i]) as u32 / n0 as u32) >> lm;
        let thresh = 0.5 * (-0.125 * depth as f32).exp2();
        let sqrt_1 = 1.0 / ((n0 << lm) as f32).sqrt();
        for c in 0..channels {
            let mut p1 = prev1[c * NB_EBANDS + i];
            let mut p2 = prev2[c * NB_EBANDS + i];
            if channels == 1 {
                p1 = p1.max(prev1[NB_EBANDS + i]);
                p2 = p2.max(prev2[NB_EBANDS + i]);
            }
            let ediff = (log_e[c * NB_EBANDS + i] - p1.min(p2)).max(0.0);
            let mut r = 2.0 * (-ediff).exp2();
            if lm == 3 {
                r *= std::f32::consts::SQRT_2;
            }
            r = thresh.min(r) * sqrt_1;
            let base = c * size + (EBANDS[i] << lm);
            let band = &mut x_all[base..base + (n0 << lm)];
            let mut renormalize = false;
            for k in 0..1 << lm {
                if collapse_masks[i * channels + c] & (1 << k) == 0 {
                    for j in 0..n0 {
                        seed = lcg_rand(seed);
                        band[(j << lm) + k] = if seed & 0x8000 != 0 { r } else { -r };
                    }
                    renormalize = true;
                }
            }
            if renormalize {
                renormalise_vector(band, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwrsi_enumerates_every_codeword_once() {
        for (n, k) in [(2, 3), (3, 2), (4, 3), (5, 5), (6, 2)] {
            let total = pvq_v(n, k).unwrap();
            let mut seen = std::collections::HashSet::new();
            for index in 0..total {
                let mut y = vec![0; n];
                let yy = cwrsi(n, k, u64::from(index), &mut y);
                assert_eq!(y.iter().map(|v| v.unsigned_abs()).sum::<u32>() as usize, k);
                assert_eq!(yy as i32, y.iter().map(|v| v * v).sum::<i32>());
                assert!(seen.insert(y));
            }
        }
    }

    #[test]
    fn bitexact_cos_spans_quarter_circle() {
        assert_eq!(bitexact_cos(0), (32_767 + 1));
        assert!(bitexact_cos(8_192) > 23_000 && bitexact_cos(8_192) < 23_400);
    }
}
