//! CELT layer decoder (RFC 6716, section 4.3).
//!
//! The decoder follows the normative bitstream description and uses a
//! floating-point synthesis path. Bitstream parsing is exact; the decoded
//! audio matches reference decoders within floating-point tolerance, which
//! is what RFC 6716 section 6 requires of a conformant decoder.

// Signal-processing loops index several parallel arrays by band or sample.
#![allow(clippy::needless_range_loop)]

mod bands;
mod rate;
mod tables;

use std::sync::OnceLock;

use bands::{BandParams, anti_collapse, quant_all_bands};
use rate::{compute_allocation, init_caps};
use tables::{
    BETA_COEF, BETA_INTRA, COMB_GAINS, COMBFILTER_MAXPERIOD, COMBFILTER_MINPERIOD, E_MEANS,
    E_PROB_MODEL, EBANDS, MAX_FINE_BITS, NB_EBANDS, OVERLAP, PRED_COEF, PREEMPH, SHORT_MDCT_SIZE,
    SMALL_ENERGY_ICDF, SPREAD_ICDF, TAPSET_ICDF, TF_SELECT_TABLE, TRIM_ICDF,
};

use crate::ec::{BITRES, EcDecoder};

const SPREAD_NORMAL: usize = 2;
/// Postfiltered output kept for the comb filter's look-back.
const HISTORY: usize = COMBFILTER_MAXPERIOD + 4;
/// Output is produced in the signal scale of a 16-bit PCM encoder.
const SIG_SCALE: f32 = 32_768.0;

pub(crate) fn window() -> &'static [f32; OVERLAP] {
    static WINDOW: OnceLock<[f32; OVERLAP]> = OnceLock::new();
    WINDOW.get_or_init(|| {
        let mut w = [0.0; OVERLAP];
        for (i, value) in w.iter_mut().enumerate() {
            let inner = (0.5 * std::f64::consts::PI * (i as f64 + 0.5) / OVERLAP as f64).sin();
            *value = (0.5 * std::f64::consts::PI * inner * inner).sin() as f32;
        }
        w
    })
}

/// Number of 2.5 ms blocks as a power of two for a frame of `samples` at 48 kHz.
pub(crate) fn frame_lm(samples: usize) -> Option<usize> {
    match samples {
        120 => Some(0),
        240 => Some(1),
        480 => Some(2),
        960 => Some(3),
        _ => None,
    }
}

fn laplace_decode(dec: &mut EcDecoder<'_>, fs0: u32, decay: u32) -> i32 {
    const MINP: u32 = 1;
    const NMIN: u32 = 16;
    let mut val = 0_i32;
    let fm = dec.decode_bin(15);
    let mut fl = 0_u32;
    let mut fs = fs0;
    if fm >= fs {
        val += 1;
        fl = fs;
        let ft = 32_768 - MINP * (2 * NMIN) - fs0;
        fs = ((ft * (16_384 - decay)) >> 15) + MINP;
        while fs > MINP && fm >= fl + 2 * fs {
            fs *= 2;
            fl += fs;
            fs = (((fs - 2 * MINP) * decay) >> 15) + MINP;
            val += 1;
        }
        if fs <= MINP {
            let di = (fm - fl) >> 1;
            val += di as i32;
            fl += 2 * di * MINP;
        }
        if fm < fl + fs {
            val = -val;
        } else {
            fl += fs;
        }
    }
    dec.update(fl, (fl + fs).min(32_768), 32_768);
    val
}

fn tf_decode(
    start: usize,
    end: usize,
    transient: bool,
    lm: usize,
    dec: &mut EcDecoder<'_>,
) -> [i32; NB_EBANDS] {
    let mut tf_res = [0_i32; NB_EBANDS];
    let mut budget = (dec.storage() * 8) as i32;
    let mut tell = dec.tell();
    let mut logp = if transient { 2 } else { 4 };
    let select_rsv = lm > 0 && tell + logp < budget;
    budget -= i32::from(select_rsv);
    let mut changed = 0;
    let mut curr = 0;
    for res in &mut tf_res[start..end] {
        if tell + logp <= budget {
            curr ^= i32::from(dec.bit_logp(logp as u32));
            tell = dec.tell();
            changed |= curr;
        }
        *res = curr;
        logp = if transient { 4 } else { 5 };
    }
    let base = 4 * usize::from(transient);
    let mut select = 0;
    if select_rsv
        && TF_SELECT_TABLE[lm][base + changed as usize]
            != TF_SELECT_TABLE[lm][base + 2 + changed as usize]
    {
        select = usize::from(dec.bit_logp(1));
    }
    for res in &mut tf_res[start..end] {
        *res = TF_SELECT_TABLE[lm][base + 2 * select + *res as usize];
    }
    tf_res
}

/// Applies the pitch comb filter in place over `buf[pos..pos + n]`, reading
/// earlier samples of `buf` as filter history.
#[allow(clippy::too_many_arguments)]
fn comb_filter(
    buf: &mut [f32],
    pos: usize,
    n: usize,
    t0: usize,
    t1: usize,
    g0: f32,
    g1: f32,
    tapset0: usize,
    tapset1: usize,
) {
    if g0 == 0.0 && g1 == 0.0 {
        return;
    }
    let t0 = t0.max(COMBFILTER_MINPERIOD);
    let t1 = t1.max(COMBFILTER_MINPERIOD);
    let [g00, g01, g02] = COMB_GAINS[tapset0].map(|g| g * g0);
    let [g10, g11, g12] = COMB_GAINS[tapset1].map(|g| g * g1);
    let overlap = if g0 == g1 && t0 == t1 && tapset0 == tapset1 {
        0
    } else {
        OVERLAP.min(n)
    };
    let w = window();
    for i in 0..overlap {
        let p = pos + i;
        let f = w[i] * w[i];
        let old = g00 * buf[p - t0]
            + g01 * (buf[p - t0 + 1] + buf[p - t0 - 1])
            + g02 * (buf[p - t0 + 2] + buf[p - t0 - 2]);
        let new = g10 * buf[p - t1]
            + g11 * (buf[p - t1 + 1] + buf[p - t1 - 1])
            + g12 * (buf[p - t1 + 2] + buf[p - t1 - 2]);
        buf[p] += (1.0 - f) * old + f * new;
    }
    if g1 == 0.0 {
        return;
    }
    for i in overlap..n {
        let p = pos + i;
        buf[p] += g10 * buf[p - t1]
            + g11 * (buf[p - t1 + 1] + buf[p - t1 - 1])
            + g12 * (buf[p - t1 + 2] + buf[p - t1 - 2]);
    }
}

/// Inverse MDCT of one block with CELT's low-overlap window, overlap-added
/// into `out[offset..offset + coefs.len() + OVERLAP]`.
fn imdct_add(coefs: &[f64], out: &mut [f32], offset: usize) {
    let ns = coefs.len();
    let y = zemer_core::transform::inverse_mdct(coefs).unwrap_or_else(|_| vec![0.0; 2 * ns]);
    let n0 = (ns - OVERLAP) / 2;
    let w = window();
    for j in 0..ns + OVERLAP {
        let gain = if j < OVERLAP {
            w[j]
        } else if j < ns {
            1.0
        } else {
            w[OVERLAP - 1 - (j - ns)]
        };
        out[offset + j] += (y[n0 + j] as f32) * gain;
    }
}

#[derive(Clone)]
struct ChannelState {
    /// Postfiltered, pre-deemphasis output history (most recent last).
    history: Vec<f32>,
    /// Windowed overlap tail of the previous frame.
    tail: [f32; OVERLAP],
    preemph_mem: f32,
}

impl ChannelState {
    fn new() -> Self {
        Self {
            history: vec![0.0; HISTORY],
            tail: [0.0; OVERLAP],
            preemph_mem: 0.0,
        }
    }
}

/// Stateful CELT decoder for one Opus stream (one or two channels).
#[derive(Clone)]
pub(crate) struct CeltDecoder {
    channels: usize,
    start: usize,
    end: usize,
    old_band_e: [f32; 2 * NB_EBANDS],
    old_log_e: [f32; 2 * NB_EBANDS],
    old_log_e2: [f32; 2 * NB_EBANDS],
    rng: u32,
    pf_period: usize,
    pf_gain: f32,
    pf_tapset: usize,
    pf_period_old: usize,
    pf_gain_old: f32,
    pf_tapset_old: usize,
    state: Vec<ChannelState>,
}

impl CeltDecoder {
    pub(crate) fn new(channels: usize) -> Self {
        let mut dec = Self {
            channels,
            start: 0,
            end: NB_EBANDS,
            old_band_e: [0.0; 2 * NB_EBANDS],
            old_log_e: [-28.0; 2 * NB_EBANDS],
            old_log_e2: [-28.0; 2 * NB_EBANDS],
            rng: 0,
            pf_period: 0,
            pf_gain: 0.0,
            pf_tapset: 0,
            pf_period_old: 0,
            pf_gain_old: 0.0,
            pf_tapset_old: 0,
            state: Vec::new(),
        };
        dec.reset();
        dec
    }

    /// Clears all inter-frame state, as on a decoder reset.
    pub(crate) fn reset(&mut self) {
        self.old_band_e = [0.0; 2 * NB_EBANDS];
        self.old_log_e = [-28.0; 2 * NB_EBANDS];
        self.old_log_e2 = [-28.0; 2 * NB_EBANDS];
        self.rng = 0;
        self.pf_period = 0;
        self.pf_gain = 0.0;
        self.pf_tapset = 0;
        self.pf_period_old = 0;
        self.pf_gain_old = 0.0;
        self.pf_tapset_old = 0;
        self.state = vec![ChannelState::new(); self.channels];
    }

    pub(crate) fn set_start_band(&mut self, start: usize) {
        self.start = start;
    }

    pub(crate) fn set_end_band(&mut self, end: usize) {
        self.end = end.clamp(1, NB_EBANDS);
    }

    /// Final range of the last decoded frame.
    pub(crate) fn final_range(&self) -> u32 {
        self.rng
    }

    /// Decodes one frame of `frame_size` samples per channel from `dec`,
    /// whose payload is `len` bytes, into interleaved `out`.
    ///
    /// `stream_channels` is the channel count signalled by the packet.
    pub(crate) fn decode(
        &mut self,
        dec: &mut EcDecoder<'_>,
        len: usize,
        frame_size: usize,
        stream_channels: usize,
        out: &mut [f32],
    ) {
        let Some(lm) = frame_lm(frame_size) else {
            out.fill(0.0);
            return;
        };
        if len <= 1 {
            self.decode_lost(frame_size, out);
            return;
        }
        let c_count = stream_channels.clamp(1, 2);
        let m = 1_usize << lm;
        let n = frame_size;
        let start = self.start;
        let end = self.end;

        if c_count == 1 {
            for i in 0..NB_EBANDS {
                self.old_band_e[i] = self.old_band_e[i].max(self.old_band_e[NB_EBANDS + i]);
            }
        }

        let mut total_bits = (len * 8) as i32;
        let mut tell = dec.tell();
        let silence = if tell >= total_bits {
            true
        } else if tell == 1 {
            dec.bit_logp(15)
        } else {
            false
        };
        if silence {
            dec.skip_to_end();
            tell = total_bits;
        }

        let mut pf_pitch = 0_usize;
        let mut pf_gain = 0.0_f32;
        let mut pf_tapset = 0_usize;
        if start == 0 && tell + 16 <= total_bits {
            if dec.bit_logp(1) {
                let octave = dec.uint(6);
                pf_pitch = ((16 << octave) + dec.bits(4 + octave) - 1) as usize;
                let qg = dec.bits(3);
                if dec.tell() + 2 <= total_bits {
                    pf_tapset = dec.icdf(&TAPSET_ICDF, 2);
                }
                pf_gain = 0.093_75 * (qg + 1) as f32;
            }
            tell = dec.tell();
        }

        let transient = if lm > 0 && tell + 3 <= total_bits {
            let t = dec.bit_logp(3);
            tell = dec.tell();
            t
        } else {
            false
        };
        let intra = if tell + 3 <= total_bits {
            dec.bit_logp(3)
        } else {
            false
        };

        self.unquant_coarse_energy(start, end, intra, dec, c_count, lm);
        let tf_res = tf_decode(start, end, transient, lm, dec);

        tell = dec.tell();
        let spread = if tell + 4 <= total_bits {
            dec.icdf(&SPREAD_ICDF, 5)
        } else {
            SPREAD_NORMAL
        };

        let cap = init_caps(lm, c_count);
        let mut offsets = [0_i32; NB_EBANDS];
        let mut dynalloc_logp = 6;
        total_bits <<= BITRES;
        let mut tell_frac = dec.tell_frac();
        for i in start..end {
            let width = ((c_count * (EBANDS[i + 1] - EBANDS[i])) << lm) as i32;
            let quanta = (width << BITRES).min((6 << BITRES).max(width));
            let mut loop_logp = dynalloc_logp;
            let mut boost = 0;
            while tell_frac + (loop_logp << BITRES) < total_bits && boost < cap[i] {
                let flag = dec.bit_logp(loop_logp as u32);
                tell_frac = dec.tell_frac();
                if !flag {
                    break;
                }
                boost += quanta;
                total_bits -= quanta;
                loop_logp = 1;
            }
            offsets[i] = boost;
            if boost > 0 {
                dynalloc_logp = 2.max(dynalloc_logp - 1);
            }
        }

        let alloc_trim = if tell_frac + (6 << BITRES) <= total_bits {
            dec.icdf(&TRIM_ICDF, 7) as i32
        } else {
            5
        };

        let mut bits = (((len * 8) as i32) << BITRES) - dec.tell_frac() - 1;
        let anti_collapse_rsv = if transient && lm >= 2 && bits >= ((lm as i32) + 2) << BITRES {
            1 << BITRES
        } else {
            0
        };
        bits -= anti_collapse_rsv;
        let alloc = compute_allocation(
            start, end, &offsets, &cap, alloc_trim, bits, c_count, lm, dec,
        );

        self.unquant_fine_energy(start, end, &alloc.fine_quant, dec, c_count);

        let mut x = vec![0.0_f32; c_count * n];
        let mut collapse = [0_u8; 2 * NB_EBANDS];
        let mut seed = self.rng;
        {
            let (x0, x1) = x.split_at_mut(n);
            let params = BandParams {
                start,
                end,
                pulses: &alloc.pulses,
                short_blocks: transient,
                spread,
                dual_stereo: alloc.dual_stereo,
                intensity: alloc.intensity,
                tf_res: &tf_res,
                total_bits: ((len * 8) as i32) * (1 << BITRES) - anti_collapse_rsv,
                balance: alloc.balance,
                lm,
                coded_bands: alloc.coded_bands,
            };
            quant_all_bands(
                &params,
                x0,
                (c_count == 2).then_some(x1),
                &mut collapse,
                dec,
                &mut seed,
            );
        }

        let anti_collapse_on = anti_collapse_rsv > 0 && dec.bits(1) != 0;
        let bits_left = (len * 8) as i32 - dec.tell();
        self.unquant_energy_finalise(
            start,
            end,
            &alloc.fine_quant,
            &alloc.fine_priority,
            bits_left,
            dec,
            c_count,
        );
        if anti_collapse_on {
            anti_collapse(
                &mut x,
                &collapse,
                lm,
                c_count,
                n,
                start,
                end,
                &self.old_band_e,
                &self.old_log_e,
                &self.old_log_e2,
                &alloc.pulses,
                seed,
            );
        }
        if silence {
            self.old_band_e[..c_count * NB_EBANDS].fill(-28.0);
        }

        // Denormalize into the MDCT spectrum of each output channel.
        let mut freq = vec![vec![0.0_f64; n]; self.channels];
        if !silence {
            let denorm = |xs: &[f32], band_e: &[f32], f: &mut [f64]| {
                for i in start..end {
                    let lg = (band_e[i] + E_MEANS[i]).min(32.0);
                    let g = lg.exp2();
                    for j in m * EBANDS[i]..m * EBANDS[i + 1] {
                        f[j] = f64::from(xs[j] * g);
                    }
                }
            };
            match (c_count, self.channels) {
                (1, _) => {
                    denorm(&x[..n], &self.old_band_e[..NB_EBANDS], &mut freq[0]);
                    for c in 1..self.channels {
                        freq[c] = freq[0].clone();
                    }
                }
                (_, 1) => {
                    let mut f2 = vec![0.0; n];
                    denorm(&x[..n], &self.old_band_e[..NB_EBANDS], &mut freq[0]);
                    denorm(&x[n..], &self.old_band_e[NB_EBANDS..], &mut f2);
                    for (a, b) in freq[0].iter_mut().zip(&f2) {
                        *a = 0.5 * (*a + b);
                    }
                }
                _ => {
                    for c in 0..2 {
                        denorm(
                            &x[c * n..(c + 1) * n],
                            &self.old_band_e[c * NB_EBANDS..],
                            &mut freq[c],
                        );
                    }
                }
            }
        }

        self.synthesize(&freq, transient, lm, n, pf_pitch, pf_gain, pf_tapset, out);

        if c_count == 1 {
            let (a, b) = self.old_band_e.split_at_mut(NB_EBANDS);
            b.copy_from_slice(a);
        }
        if transient {
            for i in 0..2 * NB_EBANDS {
                self.old_log_e[i] = self.old_log_e[i].min(self.old_band_e[i]);
            }
        } else {
            self.old_log_e2 = self.old_log_e;
            self.old_log_e = self.old_band_e;
        }
        for c in 0..2 {
            for i in (0..start).chain(end..NB_EBANDS) {
                self.old_band_e[c * NB_EBANDS + i] = 0.0;
                self.old_log_e[c * NB_EBANDS + i] = -28.0;
                self.old_log_e2[c * NB_EBANDS + i] = -28.0;
            }
        }
        self.rng = dec.rng();
    }

    /// Produces output for a missing frame by letting the previous frame
    /// decay to silence. This is a simple concealment, not the RFC's
    /// pitch-based one.
    pub(crate) fn decode_lost(&mut self, frame_size: usize, out: &mut [f32]) {
        let n = frame_size;
        let lm = frame_lm(n).unwrap_or(0);
        let freq = vec![vec![0.0_f64; n]; self.channels];
        let (period, gain, tapset) = (self.pf_period, self.pf_gain, self.pf_tapset);
        self.synthesize(&freq, false, lm, n, period, gain, tapset, out);
        for e in &mut self.old_band_e {
            *e -= 1.5;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn synthesize(
        &mut self,
        freq: &[Vec<f64>],
        transient: bool,
        lm: usize,
        n: usize,
        pf_pitch: usize,
        pf_gain: f32,
        pf_tapset: usize,
        out: &mut [f32],
    ) {
        let blocks = if transient { 1 << lm } else { 1 };
        let ns = n / blocks;
        let cc = self.channels;
        let mut block = vec![0.0_f64; ns];
        for (c, st) in self.state.iter_mut().enumerate() {
            let mut frame = vec![0.0_f32; n + OVERLAP];
            frame[..OVERLAP].copy_from_slice(&st.tail);
            for b in 0..blocks {
                for (k, value) in block.iter_mut().enumerate() {
                    *value = freq[c][k * blocks + b];
                }
                imdct_add(&block, &mut frame, b * ns);
            }
            st.tail.copy_from_slice(&frame[n..n + OVERLAP]);

            let mut buf = Vec::with_capacity(HISTORY + n);
            buf.extend_from_slice(&st.history);
            buf.extend_from_slice(&frame[..n]);
            let first = SHORT_MDCT_SIZE.min(n);
            comb_filter(
                &mut buf,
                HISTORY,
                first,
                self.pf_period_old,
                self.pf_period,
                self.pf_gain_old,
                self.pf_gain,
                self.pf_tapset_old,
                self.pf_tapset,
            );
            if lm != 0 {
                comb_filter(
                    &mut buf,
                    HISTORY + first,
                    n - first,
                    self.pf_period,
                    pf_pitch,
                    self.pf_gain,
                    pf_gain,
                    self.pf_tapset,
                    pf_tapset,
                );
            }
            st.history.copy_from_slice(&buf[n..]);

            let mut mem = st.preemph_mem;
            for (j, &sample) in buf[HISTORY..].iter().enumerate() {
                let tmp = sample + mem;
                mem = PREEMPH * tmp;
                out[j * cc + c] = tmp / SIG_SCALE;
            }
            st.preemph_mem = mem;
        }
        self.pf_period_old = self.pf_period;
        self.pf_gain_old = self.pf_gain;
        self.pf_tapset_old = self.pf_tapset;
        self.pf_period = pf_pitch;
        self.pf_gain = pf_gain;
        self.pf_tapset = pf_tapset;
        if lm != 0 {
            self.pf_period_old = self.pf_period;
            self.pf_gain_old = self.pf_gain;
            self.pf_tapset_old = self.pf_tapset;
        }
    }

    fn unquant_coarse_energy(
        &mut self,
        start: usize,
        end: usize,
        intra: bool,
        dec: &mut EcDecoder<'_>,
        channels: usize,
        lm: usize,
    ) {
        let model = &E_PROB_MODEL[lm][usize::from(intra)];
        let (coef, beta) = if intra {
            (0.0, BETA_INTRA)
        } else {
            (PRED_COEF[lm], BETA_COEF[lm])
        };
        let budget = (dec.storage() * 8) as i32;
        let mut prev = [0.0_f32; 2];
        for i in start..end {
            for c in 0..channels {
                let tell = dec.tell();
                let qi = if budget - tell >= 15 {
                    let pi = 2 * i.min(20);
                    laplace_decode(
                        dec,
                        u32::from(model[pi]) << 7,
                        u32::from(model[pi + 1]) << 6,
                    )
                } else if budget - tell >= 2 {
                    let qi = dec.icdf(&SMALL_ENERGY_ICDF, 2) as i32;
                    (qi >> 1) ^ -(qi & 1)
                } else if budget - tell >= 1 {
                    -i32::from(dec.bit_logp(1))
                } else {
                    -1
                };
                let q = qi as f32;
                let idx = c * NB_EBANDS + i;
                self.old_band_e[idx] = self.old_band_e[idx].max(-9.0);
                self.old_band_e[idx] = coef * self.old_band_e[idx] + prev[c] + q;
                prev[c] += q - beta * q;
            }
        }
    }

    fn unquant_fine_energy(
        &mut self,
        start: usize,
        end: usize,
        fine_quant: &[i32; NB_EBANDS],
        dec: &mut EcDecoder<'_>,
        channels: usize,
    ) {
        for i in start..end {
            let bits = fine_quant[i];
            if bits <= 0 {
                continue;
            }
            for c in 0..channels {
                let q2 = dec.bits(bits as u32) as f32;
                let offset = (q2 + 0.5) * (1 << (14 - bits)) as f32 / 16_384.0 - 0.5;
                self.old_band_e[c * NB_EBANDS + i] += offset;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn unquant_energy_finalise(
        &mut self,
        start: usize,
        end: usize,
        fine_quant: &[i32; NB_EBANDS],
        fine_priority: &[i32; NB_EBANDS],
        mut bits_left: i32,
        dec: &mut EcDecoder<'_>,
        channels: usize,
    ) {
        let c_i = channels as i32;
        for prio in 0..2 {
            for i in start..end {
                if bits_left < c_i {
                    break;
                }
                if fine_quant[i] >= MAX_FINE_BITS || fine_priority[i] != prio {
                    continue;
                }
                for c in 0..channels {
                    let q2 = dec.bits(1) as f32;
                    let offset = (q2 - 0.5) * (1 << (14 - fine_quant[i] - 1)) as f32 / 16_384.0;
                    self.old_band_e[c * NB_EBANDS + i] += offset;
                    bits_left -= 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_power_complementary() {
        let w = window();
        for i in 0..OVERLAP {
            let sum = w[i] * w[i] + w[OVERLAP - 1 - i] * w[OVERLAP - 1 - i];
            assert!((sum - 1.0).abs() < 1e-6);
        }
    }
}
