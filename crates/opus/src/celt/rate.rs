//! CELT bit allocation (RFC 6716, section 4.3.3) and the PVQ pulse cache.

use std::sync::OnceLock;

use super::tables::{
    ALLOC_STEPS, BAND_ALLOCATION, CACHE_CAPS, EBANDS, FINE_OFFSET, LOG_MAX_PSEUDO, LOG2_FRAC_TABLE,
    LOGN, MAX_FINE_BITS, MAX_LM, MAX_PSEUDO, NB_EBANDS,
};
use crate::ec::{BITRES, EcDecoder};

/// Number of pulses represented by a pseudo-pulse index.
pub(crate) fn get_pulses(index: usize) -> usize {
    if index < 8 {
        index
    } else {
        (8 + (index & 7)) << ((index >> 3) - 1)
    }
}

/// Number of PVQ codewords `V(n, k)`, or `None` past 32 bits.
pub(crate) fn pvq_v(n: usize, k: usize) -> Option<u32> {
    let table = u_table();
    let sum = table.u(n, k)? + table.u(n, k + 1)?;
    u32::try_from(sum).ok()
}

/// Table of `U(n, k)` values used by PVQ enumeration, saturated above 32 bits.
pub(crate) struct UTable {
    rows: Vec<Vec<u64>>,
}

pub(crate) const U_MAX_N: usize = 208;
pub(crate) const U_MAX_K: usize = 260;

impl UTable {
    fn build() -> Self {
        const SAT: u64 = 1 << 40;
        let mut rows = vec![vec![0_u64; U_MAX_K + 2]; U_MAX_N + 1];
        rows[0][0] = 1;
        for n in 1..=U_MAX_N {
            for k in 1..=U_MAX_K + 1 {
                let value = rows[n - 1][k] + rows[n][k - 1] + rows[n - 1][k - 1];
                rows[n][k] = value.min(SAT);
            }
        }
        Self { rows }
    }

    /// `U(n, k)`, symmetric in its arguments.
    pub(crate) fn u(&self, n: usize, k: usize) -> Option<u64> {
        let (a, b) = if n <= U_MAX_N && k <= U_MAX_K + 1 {
            (n, k)
        } else if k <= U_MAX_N && n <= U_MAX_K + 1 {
            (k, n)
        } else {
            return None;
        };
        let value = self.rows[a][b];
        (value < 1 << 40).then_some(value)
    }
}

pub(crate) fn u_table() -> &'static UTable {
    static TABLE: OnceLock<UTable> = OnceLock::new();
    TABLE.get_or_init(UTable::build)
}

fn log2_frac(mut val: u32, frac: u32) -> i32 {
    let mut l = 32 - val.leading_zeros() as i32;
    if val & (val - 1) != 0 {
        if l > 16 {
            val = ((val - 1) >> (l - 16)) + 1;
        } else {
            val <<= 16 - l;
        }
        l = (l - 1) << frac;
        let mut frac = frac as i32;
        loop {
            let b = (val >> 16) as i32;
            l += b << frac as u32;
            val = (val + b as u32) >> b;
            val = (val * val + 0x7FFF) >> 15;
            if frac == 0 {
                break;
            }
            frac -= 1;
        }
        l + i32::from(val > 0x8000)
    } else {
        (l - 1) << frac
    }
}

/// Per-band PVQ bit-cost tables, indexed by `(LM + 1) * NB_EBANDS + band`.
pub(crate) struct PulseCache {
    index: Vec<usize>,
    bits: Vec<u8>,
}

impl PulseCache {
    fn build() -> Self {
        let rows = MAX_LM + 2;
        let mut index = vec![usize::MAX; rows * NB_EBANDS];
        let mut entries: Vec<(usize, usize, usize)> = Vec::new();
        let mut curr = 0_usize;
        for i in 0..rows {
            for j in 0..NB_EBANDS {
                let n = ((EBANDS[j + 1] - EBANDS[j]) << i) >> 1;
                let mut found = None;
                'search: for k in 0..=i {
                    for m in 0..NB_EBANDS {
                        if k == i && m >= j {
                            break;
                        }
                        if n == ((EBANDS[m + 1] - EBANDS[m]) << k) >> 1 {
                            found = Some(index[k * NB_EBANDS + m]);
                            break 'search;
                        }
                    }
                }
                if let Some(found) = found {
                    index[i * NB_EBANDS + j] = found;
                }
                if index[i * NB_EBANDS + j] == usize::MAX && n != 0 {
                    let mut k = 0;
                    while k < MAX_PSEUDO && pvq_v(n, get_pulses(k + 1)).is_some() {
                        k += 1;
                    }
                    index[i * NB_EBANDS + j] = curr;
                    entries.push((n, k, curr));
                    curr += k + 1;
                }
            }
        }
        let mut bits = vec![0_u8; curr];
        for &(n, max_k, offset) in &entries {
            bits[offset] = max_k as u8;
            for j in 1..=max_k {
                let k = get_pulses(j);
                let required = if n == 1 {
                    1 << BITRES
                } else {
                    log2_frac(pvq_v(n, k).expect("cached codebook fits"), BITRES)
                };
                bits[offset + j] = (required - 1) as u8;
            }
        }
        Self { index, bits }
    }

    /// Returns the cost table for `band` at the given split level.
    /// `lm` ranges from -1 (half-size) to 3.
    pub(crate) fn entry(&self, lm: i32, band: usize) -> &[u8] {
        let offset = self.index[(lm + 1) as usize * NB_EBANDS + band];
        let count = usize::from(self.bits[offset]);
        &self.bits[offset..=offset + count]
    }
}

pub(crate) fn pulse_cache() -> &'static PulseCache {
    static CACHE: OnceLock<PulseCache> = OnceLock::new();
    CACHE.get_or_init(PulseCache::build)
}

pub(crate) fn bits2pulses(band: usize, lm: i32, bits: i32) -> usize {
    let cache = pulse_cache().entry(lm, band);
    let mut lo = 0_usize;
    let mut hi = usize::from(cache[0]);
    let bits = bits - 1;
    for _ in 0..LOG_MAX_PSEUDO {
        let mid = (lo + hi + 1) >> 1;
        if i32::from(cache[mid]) >= bits {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let low_cost = if lo == 0 { -1 } else { i32::from(cache[lo]) };
    if bits - low_cost <= i32::from(cache[hi]) - bits {
        lo
    } else {
        hi
    }
}

pub(crate) fn pulses2bits(band: usize, lm: i32, pulses: usize) -> i32 {
    if pulses == 0 {
        0
    } else {
        i32::from(pulse_cache().entry(lm, band)[pulses]) + 1
    }
}

/// Maximum useful allocation of each band, in 1/8 bits.
pub(crate) fn init_caps(lm: usize, channels: usize) -> [i32; NB_EBANDS] {
    let mut caps = [0; NB_EBANDS];
    for (i, cap) in caps.iter_mut().enumerate() {
        let n = ((EBANDS[i + 1] - EBANDS[i]) << lm) as i32;
        *cap = ((i32::from(CACHE_CAPS[2 * lm + channels - 1][i]) + 64) * channels as i32 * n) >> 2;
    }
    caps
}

pub(crate) struct Allocation {
    pub(crate) coded_bands: usize,
    pub(crate) intensity: usize,
    pub(crate) dual_stereo: bool,
    pub(crate) balance: i32,
    pub(crate) pulses: [i32; NB_EBANDS],
    pub(crate) fine_quant: [i32; NB_EBANDS],
    pub(crate) fine_priority: [i32; NB_EBANDS],
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_allocation(
    start: usize,
    end: usize,
    offsets: &[i32; NB_EBANDS],
    cap: &[i32; NB_EBANDS],
    alloc_trim: i32,
    total: i32,
    channels: usize,
    lm: usize,
    dec: &mut EcDecoder<'_>,
) -> Allocation {
    let c = channels as i32;
    let lm_i = lm as i32;
    let mut total = total.max(0);
    let mut skip_start = start;
    let skip_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
    total -= skip_rsv;
    let mut intensity_rsv = 0;
    let mut dual_stereo_rsv = 0;
    if channels == 2 {
        intensity_rsv = LOG2_FRAC_TABLE[end - start];
        if intensity_rsv > total {
            intensity_rsv = 0;
        } else {
            total -= intensity_rsv;
            dual_stereo_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
            total -= dual_stereo_rsv;
        }
    }

    let mut bits1 = [0_i32; NB_EBANDS];
    let mut bits2 = [0_i32; NB_EBANDS];
    let mut thresh = [0_i32; NB_EBANDS];
    let mut trim_offset = [0_i32; NB_EBANDS];
    for j in start..end {
        let width = (EBANDS[j + 1] - EBANDS[j]) as i32;
        thresh[j] = (c << BITRES).max(((3 * width) << lm << BITRES) >> 4);
        trim_offset[j] =
            (c * width * (alloc_trim - 5 - lm_i) * (end - j - 1) as i32 * (1 << (lm + 3))) >> 6;
        if width << lm == 1 {
            trim_offset[j] -= c << BITRES;
        }
    }

    let nb_alloc_vectors = BAND_ALLOCATION.len();
    let mut lo = 1_i32;
    let mut hi = nb_alloc_vectors as i32 - 1;
    loop {
        let mut done = false;
        let mut psum = 0;
        let mid = (lo + hi) >> 1;
        for j in (start..end).rev() {
            let width = (EBANDS[j + 1] - EBANDS[j]) as i32;
            let mut bitsj = (c * width * i32::from(BAND_ALLOCATION[mid as usize][j])) << lm >> 2;
            if bitsj > 0 {
                bitsj = (bitsj + trim_offset[j]).max(0);
            }
            bitsj += offsets[j];
            if bitsj >= thresh[j] || done {
                done = true;
                psum += bitsj.min(cap[j]);
            } else if bitsj >= c << BITRES {
                psum += c << BITRES;
            }
        }
        if psum > total {
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
        if lo > hi {
            break;
        }
    }
    hi = lo;
    lo -= 1;
    for j in start..end {
        let width = (EBANDS[j + 1] - EBANDS[j]) as i32;
        let mut bits1j = (c * width * i32::from(BAND_ALLOCATION[lo as usize][j])) << lm >> 2;
        let mut bits2j = if hi as usize >= nb_alloc_vectors {
            cap[j]
        } else {
            (c * width * i32::from(BAND_ALLOCATION[hi as usize][j])) << lm >> 2
        };
        if bits1j > 0 {
            bits1j = (bits1j + trim_offset[j]).max(0);
        }
        if bits2j > 0 {
            bits2j = (bits2j + trim_offset[j]).max(0);
        }
        if lo > 0 {
            bits1j += offsets[j];
        }
        bits2j += offsets[j];
        if offsets[j] > 0 {
            skip_start = j;
        }
        bits2j = (bits2j - bits1j).max(0);
        bits1[j] = bits1j;
        bits2[j] = bits2j;
    }

    interp_bits2pulses(
        start,
        end,
        skip_start,
        &bits1,
        &bits2,
        &thresh,
        cap,
        total,
        skip_rsv,
        intensity_rsv,
        dual_stereo_rsv,
        channels,
        lm,
        dec,
    )
}

#[allow(clippy::too_many_arguments)]
fn interp_bits2pulses(
    start: usize,
    end: usize,
    skip_start: usize,
    bits1: &[i32; NB_EBANDS],
    bits2: &[i32; NB_EBANDS],
    thresh: &[i32; NB_EBANDS],
    cap: &[i32; NB_EBANDS],
    mut total: i32,
    skip_rsv: i32,
    mut intensity_rsv: i32,
    mut dual_stereo_rsv: i32,
    channels: usize,
    lm: usize,
    dec: &mut EcDecoder<'_>,
) -> Allocation {
    let c = channels as i32;
    let alloc_floor = c << BITRES;
    let stereo = i32::from(channels > 1);
    let log_m = (lm as i32) << BITRES;
    let mut lo = 0_i32;
    let mut hi = 1_i32 << ALLOC_STEPS;
    for _ in 0..ALLOC_STEPS {
        let mid = (lo + hi) >> 1;
        let mut psum = 0;
        let mut done = false;
        for j in (start..end).rev() {
            let tmp = bits1[j] + ((mid * bits2[j]) >> ALLOC_STEPS);
            if tmp >= thresh[j] || done {
                done = true;
                psum += tmp.min(cap[j]);
            } else if tmp >= alloc_floor {
                psum += alloc_floor;
            }
        }
        if psum > total {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let mut bits = [0_i32; NB_EBANDS];
    let mut psum = 0;
    let mut done = false;
    for j in (start..end).rev() {
        let mut tmp = bits1[j] + ((lo * bits2[j]) >> ALLOC_STEPS);
        if tmp < thresh[j] && !done {
            tmp = if tmp >= alloc_floor { alloc_floor } else { 0 };
        } else {
            done = true;
        }
        tmp = tmp.min(cap[j]);
        bits[j] = tmp;
        psum += tmp;
    }

    let mut coded_bands = end;
    loop {
        let j = coded_bands - 1;
        if j <= skip_start {
            total += skip_rsv;
            break;
        }
        let mut left = total - psum;
        let span = (EBANDS[coded_bands] - EBANDS[start]) as i32;
        let percoeff = left / span;
        left -= span * percoeff;
        let rem = (left - (EBANDS[j] - EBANDS[start]) as i32).max(0);
        let band_width = (EBANDS[coded_bands] - EBANDS[j]) as i32;
        let mut band_bits = bits[j] + percoeff * band_width + rem;
        if band_bits >= thresh[j].max(alloc_floor + (1 << BITRES)) {
            if dec.bit_logp(1) {
                break;
            }
            psum += 1 << BITRES;
            band_bits -= 1 << BITRES;
        }
        psum -= bits[j] + intensity_rsv;
        if intensity_rsv > 0 {
            intensity_rsv = LOG2_FRAC_TABLE[j - start];
        }
        psum += intensity_rsv;
        if band_bits >= alloc_floor {
            psum += alloc_floor;
            bits[j] = alloc_floor;
        } else {
            bits[j] = 0;
        }
        coded_bands -= 1;
    }

    let intensity = if intensity_rsv > 0 {
        start + dec.uint((coded_bands + 1 - start) as u32) as usize
    } else {
        0
    };
    if intensity <= start {
        total += dual_stereo_rsv;
        dual_stereo_rsv = 0;
    }
    let dual_stereo = dual_stereo_rsv > 0 && dec.bit_logp(1);

    let mut left = total - psum;
    let span = (EBANDS[coded_bands] - EBANDS[start]) as i32;
    let percoeff = left / span;
    left -= span * percoeff;
    for j in start..coded_bands {
        bits[j] += percoeff * (EBANDS[j + 1] - EBANDS[j]) as i32;
    }
    for j in start..coded_bands {
        let tmp = left.min((EBANDS[j + 1] - EBANDS[j]) as i32);
        bits[j] += tmp;
        left -= tmp;
    }

    let mut fine_quant = [0_i32; NB_EBANDS];
    let mut fine_priority = [0_i32; NB_EBANDS];
    let mut balance = 0;
    let mut j = start;
    while j < coded_bands {
        let n0 = (EBANDS[j + 1] - EBANDS[j]) as i32;
        let n = n0 << lm;
        let bit = bits[j] + balance;
        let mut excess;
        if n > 1 {
            excess = (bit - cap[j]).max(0);
            bits[j] = bit - excess;
            let den = c * n + i32::from(channels == 2 && n > 2 && !dual_stereo && j < intensity);
            let nclogn = den * (LOGN[j] + log_m);
            let mut offset = (nclogn >> 1) - den * FINE_OFFSET;
            if n == 2 {
                offset += den << BITRES >> 2;
            }
            if bits[j] + offset < (den * 2) << BITRES {
                offset += nclogn >> 2;
            } else if bits[j] + offset < (den * 3) << BITRES {
                offset += nclogn >> 3;
            }
            let mut ebits = (bits[j] + offset + (den << (BITRES - 1))).max(0);
            ebits = (ebits / den) >> BITRES;
            if c * ebits > bits[j] >> BITRES {
                ebits = bits[j] >> stereo >> BITRES;
            }
            ebits = ebits.min(MAX_FINE_BITS);
            fine_priority[j] = i32::from(ebits * (den << BITRES) >= bits[j] + offset);
            fine_quant[j] = ebits;
            bits[j] -= (c * ebits) << BITRES;
        } else {
            excess = (bit - (c << BITRES)).max(0);
            bits[j] = bit - excess;
            fine_quant[j] = 0;
            fine_priority[j] = 1;
        }
        if excess > 0 {
            let extra_fine =
                (excess >> (stereo + BITRES as i32)).min(MAX_FINE_BITS - fine_quant[j]);
            fine_quant[j] += extra_fine;
            let extra_bits = (extra_fine * c) << BITRES;
            fine_priority[j] = i32::from(extra_bits >= excess - balance);
            excess -= extra_bits;
        }
        balance = excess;
        j += 1;
    }
    while j < end {
        fine_quant[j] = bits[j] >> stereo >> BITRES;
        bits[j] = 0;
        fine_priority[j] = i32::from(fine_quant[j] < 1);
        j += 1;
    }

    Allocation {
        coded_bands,
        intensity,
        dual_stereo,
        balance,
        pulses: bits,
        fine_quant,
        fine_priority,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log2_frac_matches_powers_and_rounds_up() {
        assert_eq!(log2_frac(1, 3), 0);
        assert_eq!(log2_frac(2, 3), 8);
        assert_eq!(log2_frac(4, 3), 16);
        // log2(3) * 8 = 12.68, rounded up.
        assert_eq!(log2_frac(3, 3), 13);
    }

    #[test]
    fn pvq_counts_match_closed_forms() {
        assert_eq!(pvq_v(1, 5), Some(2));
        assert_eq!(pvq_v(2, 1), Some(4));
        assert_eq!(pvq_v(2, 3), Some(12));
        assert_eq!(pvq_v(3, 2), Some(18));
        assert_eq!(pvq_v(4, 1), Some(8));
    }

    #[test]
    fn pulse_cache_is_monotonic() {
        let cache = pulse_cache();
        for lm in -1..=3 {
            for band in 0..NB_EBANDS {
                if ((EBANDS[band + 1] - EBANDS[band]) << (lm + 1)) >> 1 < 2 {
                    continue;
                }
                let entry = cache.entry(lm, band);
                assert!(entry[0] > 0);
                assert!(
                    entry[1..].windows(2).all(|pair| pair[0] <= pair[1]),
                    "lm {lm} band {band}: {entry:?}"
                );
            }
        }
    }
}
