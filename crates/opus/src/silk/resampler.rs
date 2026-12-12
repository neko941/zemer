//! SILK's upsampler from the internal rate (8, 12 or 16 kHz) to 48 kHz
//! (the reference decoder's `silk_resampler` with the IIR/FIR method).
// Translated from the RFC 6716 reference decoder (Copyright (c) 2006-2012
// IETF Trust and Skype Limited, BSD license); see LICENSES/NOTICE.

use super::fixed::{rshift_round, sat16, smlawb, smulwb, smulww};
use super::tables::{RESAMPLER_FRAC_FIR_12, RESAMPLER_UP2_HQ_0, RESAMPLER_UP2_HQ_1};

const ORDER_FIR_12: usize = 8;
const MAX_BATCH_SIZE_MS: usize = 10;

#[derive(Clone)]
pub(crate) struct Resampler {
    s_iir: [i32; 6],
    s_fir: [i16; ORDER_FIR_12],
    delay_buf: [i16; 48],
    copy: bool,
    batch_size: usize,
    inv_ratio_q16: i32,
    fs_in_khz: usize,
    fs_out_khz: usize,
    input_delay: usize,
}

impl Resampler {
    /// A resampler from `fs_in` Hz (8, 12 or 16 kHz) to `fs_out` Hz.
    pub(crate) fn new(fs_in: i32, fs_out: i32) -> Self {
        // Decoder delays from the reference `delay_matrix_dec`, indexed by
        // input rate (8, 12, 16 kHz) and output rate (8, 12, 16, 24, 48 kHz).
        const DELAY: [[u8; 5]; 3] = [[4, 0, 2, 0, 0], [0, 9, 4, 7, 4], [0, 3, 12, 7, 7]];
        let rate_id = |r: i32| match r {
            8000 => 0,
            12_000 => 1,
            16_000 => 2,
            24_000 => 3,
            _ => 4,
        };
        let input_delay = usize::from(DELAY[rate_id(fs_in)][rate_id(fs_out)]);
        let fs_in_khz = (fs_in / 1000) as usize;
        let up2x = 1;
        let mut inv_ratio_q16 = ((fs_in << (14 + up2x)) / fs_out) << 2;
        while smulww(inv_ratio_q16, fs_out) < (fs_in << up2x) {
            inv_ratio_q16 += 1;
        }
        Self {
            s_iir: [0; 6],
            s_fir: [0; ORDER_FIR_12],
            delay_buf: [0; 48],
            copy: fs_in == fs_out,
            batch_size: fs_in_khz * MAX_BATCH_SIZE_MS,
            inv_ratio_q16,
            fs_in_khz,
            fs_out_khz: (fs_out / 1000) as usize,
            input_delay,
        }
    }

    /// Resamples `input` into `out`, which holds `input.len() * out/in` samples.
    pub(crate) fn process(&mut self, out: &mut [i16], input: &[i16]) {
        let n_samples = self.fs_in_khz - self.input_delay;
        let delay = self.input_delay;
        self.delay_buf[delay..delay + n_samples].copy_from_slice(&input[..n_samples]);
        let head: Vec<i16> = self.delay_buf[..self.fs_in_khz].to_vec();
        let tail = &input[n_samples..input.len() - delay];
        let split = self.fs_out_khz;
        if self.copy {
            out[..head.len()].copy_from_slice(&head);
            out[split..split + tail.len()].copy_from_slice(tail);
        } else {
            let (first, rest) = out.split_at_mut(split);
            self.iir_fir(first, &head);
            self.iir_fir(rest, tail);
        }
        self.delay_buf[..delay].copy_from_slice(&input[input.len() - delay..]);
    }

    fn up2_hq(state: &mut [i32; 6], out: &mut [i16], input: &[i16]) {
        for (k, &sample) in input.iter().enumerate() {
            let in32 = i32::from(sample) << 10;
            let section = |s: &mut [i32], coefs: &[i16; 3], x: i32| -> i32 {
                let y = x.wrapping_sub(s[0]);
                let xx = smulwb(y, i32::from(coefs[0]));
                let out1 = s[0].wrapping_add(xx);
                s[0] = x.wrapping_add(xx);
                let y = out1.wrapping_sub(s[1]);
                let xx = smulwb(y, i32::from(coefs[1]));
                let out2 = s[1].wrapping_add(xx);
                s[1] = out1.wrapping_add(xx);
                let y = out2.wrapping_sub(s[2]);
                let xx = smlawb(y, y, i32::from(coefs[2]));
                let out1 = s[2].wrapping_add(xx);
                s[2] = out2.wrapping_add(xx);
                out1
            };
            let even = section(&mut state[0..3], &RESAMPLER_UP2_HQ_0, in32);
            out[2 * k] = sat16(rshift_round(even, 10)) as i16;
            let odd = section(&mut state[3..6], &RESAMPLER_UP2_HQ_1, in32);
            out[2 * k + 1] = sat16(rshift_round(odd, 10)) as i16;
        }
    }

    fn iir_fir(&mut self, out: &mut [i16], mut input: &[i16]) {
        let mut buf = vec![0_i16; 2 * self.batch_size + ORDER_FIR_12];
        buf[..ORDER_FIR_12].copy_from_slice(&self.s_fir);
        let increment = self.inv_ratio_q16;
        let mut out_pos = 0;
        let mut n_in;
        loop {
            n_in = input.len().min(self.batch_size);
            Self::up2_hq(&mut self.s_iir, &mut buf[ORDER_FIR_12..], &input[..n_in]);
            let max_index_q16 = (n_in as i32) << 17;
            let mut index_q16 = 0_i32;
            while index_q16 < max_index_q16 {
                let table_index = smulwb(index_q16 & 0xffff, 12) as usize;
                let b = &buf[(index_q16 >> 16) as usize..];
                let fir = |row: usize, col: usize| i32::from(RESAMPLER_FRAC_FIR_12[row * 4 + col]);
                let mut res_q15 = 0_i32;
                for col in 0..4 {
                    res_q15 = res_q15.wrapping_add(i32::from(b[col]) * fir(table_index, col));
                }
                for col in 0..4 {
                    res_q15 = res_q15
                        .wrapping_add(i32::from(b[4 + col]) * fir(11 - table_index, 3 - col));
                }
                out[out_pos] = sat16(rshift_round(res_q15, 15)) as i16;
                out_pos += 1;
                index_q16 += increment;
            }
            input = &input[n_in..];
            if input.is_empty() {
                break;
            }
            buf.copy_within(n_in << 1..(n_in << 1) + ORDER_FIR_12, 0);
        }
        // RFC 8251 section 5: keep ORDER_FIR_12 16-bit samples of state.
        self.s_fir
            .copy_from_slice(&buf[n_in << 1..(n_in << 1) + ORDER_FIR_12]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsamples_dc_to_dc() {
        let mut r = Resampler::new(16_000, 48_000);
        let input = vec![1000_i16; 320];
        let mut out = vec![0_i16; 960];
        r.process(&mut out, &input);
        r.process(&mut out, &input);
        assert!(
            out[400..].iter().all(|&s| (s - 1000).abs() < 8),
            "{:?}",
            &out[400..410]
        );
    }

    #[test]
    fn output_length_matches_ratio() {
        for fs in [8000, 12_000, 16_000] {
            let mut r = Resampler::new(fs, 48_000);
            let n = fs as usize / 50;
            let mut out = vec![i16::MAX; n * 48_000 / fs as usize];
            r.process(&mut out, &vec![0; n]);
            assert!(out.iter().all(|&s| s == 0));
        }
    }
}
