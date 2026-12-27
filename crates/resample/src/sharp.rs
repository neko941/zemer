use std::f64::consts::PI;

use crate::ResampleError;

const KAISER_BETA: f64 = 5.0;
/// Filter length on each side, in periods of the lower of the two rates.
const PERIODS: u64 = 10;
/// Bounds the filter table to about 64 MB; every pair of whole rates up to
/// 384 kHz fits.
const MAX_FACTOR: u64 = 384_000;

/// Converts one channel by the ratio `up / down` with a Kaiser-windowed sinc
/// whose edge sits at half the lower rate.
///
/// Compared with the default filter it keeps more of the top of the band and
/// lets a little more through just above it. The signal is taken to be silent
/// before its first and after its last sample.
#[derive(Clone, Debug)]
pub struct SharpResampler {
    up: u64,
    down: u64,
    /// Frames of input needed on each side of an output sample.
    reach: usize,
    /// One row of `2 * reach + 2` weights for each of the `up` phases.
    weights: Vec<f64>,
    /// Input not yet done with, starting `reach` samples before the input
    /// sample at or before the next output.
    pending: Vec<f64>,
    /// Input position of `pending[reach]`.
    position: u64,
    received: u64,
    produced: u64,
}

impl SharpResampler {
    /// `up` and `down` may be the two sample rates; common factors cancel.
    pub fn new(up: u32, down: u32) -> Result<Self, ResampleError> {
        if up == 0 || down == 0 {
            return Err(ResampleError("sample rates must be greater than zero"));
        }
        let divisor = gcd(up, down);
        let (up, down) = (u64::from(up / divisor), u64::from(down / divisor));
        let longest = up.max(down);
        if longest > MAX_FACTOR || longest > 64 * up.min(down) {
            return Err(ResampleError(
                "the sample rates are too far apart for the sharp filter",
            ));
        }
        let half = PERIODS * longest;
        let reach = (half / up) as usize;
        let row = 2 * reach + 2;
        let mut weights = vec![0.0; row * up as usize];
        // Tap t of the filter sits t - half steps of the common rate from its
        // centre. Input j samples after the one at or before an output of
        // phase p is j * up - p steps away.
        let bessel = bessel_i0(KAISER_BETA);
        let tap = |steps: i64| {
            let ratio = steps as f64 / half as f64;
            let window = bessel_i0(KAISER_BETA * (1.0 - ratio * ratio).max(0.0).sqrt()) / bessel;
            let x = steps as f64 / longest as f64;
            let sinc = if steps == 0 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            };
            window * sinc
        };
        let mut sum = 0.0;
        for phase in 0..up as usize {
            for column in 0..row {
                let steps = (column as i64 - reach as i64) * up as i64 - phase as i64;
                if steps.unsigned_abs() <= half {
                    let weight = tap(steps);
                    weights[phase * row + column] = weight;
                    sum += weight;
                }
            }
        }
        // A constant input keeps its value.
        for weight in &mut weights {
            *weight *= up as f64 / sum;
        }
        Ok(Self {
            up,
            down,
            reach,
            weights,
            pending: vec![0.0; reach],
            position: 0,
            received: 0,
            produced: 0,
        })
    }

    /// Output samples that `input` samples give in total.
    pub fn output_length(&self, input: u64) -> u64 {
        let length = (u128::from(input) * u128::from(self.up)).div_ceil(u128::from(self.down));
        u64::try_from(length).unwrap_or(u64::MAX)
    }

    /// Adds input and appends every output sample that is ready.
    pub fn push(&mut self, input: &[f64], output: &mut Vec<f64>) {
        self.pending.extend_from_slice(input);
        self.received += input.len() as u64;
        self.produce(u64::MAX, output);
    }

    /// Appends the output that was waiting for the end of the input.
    pub fn finish(mut self, output: &mut Vec<f64>) {
        let total = self.output_length(self.received);
        self.pending
            .resize(self.pending.len() + 2 * self.reach + 2, 0.0);
        self.produce(total, output);
    }

    fn produce(&mut self, total: u64, output: &mut Vec<f64>) {
        let row = 2 * self.reach + 2;
        let mut start = 0;
        while self.produced < total {
            let steps = u128::from(self.produced) * u128::from(self.down);
            let up = u128::from(self.up);
            let whole = (steps / up) as u64;
            let phase = (steps % up) as usize;
            let next = usize::try_from(whole - self.position).unwrap_or(usize::MAX);
            let Some(window) = next
                .checked_add(row)
                .and_then(|end| self.pending.get(next..end))
            else {
                // Skipped input may not have arrived yet.
                start = next.min(self.pending.len());
                break;
            };
            output.push(dot(window, &self.weights[phase * row..(phase + 1) * row]));
            self.produced += 1;
            start = next;
        }
        self.pending.drain(..start);
        self.position += start as u64;
    }
}

/// Resamples a complete channel; see [`SharpResampler`].
pub fn resample_sharp(input: &[f64], up: u32, down: u32) -> Result<Vec<f64>, ResampleError> {
    let mut resampler = SharpResampler::new(up, down)?;
    let length = usize::try_from(resampler.output_length(input.len() as u64))
        .map_err(|_| ResampleError("output frame count overflow"))?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(length)
        .map_err(|_| ResampleError("output frame count overflow"))?;
    resampler.push(input, &mut output);
    resampler.finish(&mut output);
    Ok(output)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    // Four running sums let the compiler use vector instructions.
    let mut sums = [0.0; 4];
    let (a4, a_rest) = a.split_at(a.len() / 4 * 4);
    let (b4, b_rest) = b.split_at(a4.len());
    for (x, y) in a4.chunks_exact(4).zip(b4.chunks_exact(4)) {
        for lane in 0..4 {
            sums[lane] += x[lane] * y[lane];
        }
    }
    let rest: f64 = a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum();
    sums.iter().sum::<f64>() + rest
}

/// Modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * f64::EPSILON / 4.0 {
        term *= quarter / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frequency: f64, rate: f64, length: usize) -> Vec<f64> {
        (0..length)
            .map(|i| (2.0 * PI * frequency * i as f64 / rate).sin())
            .collect()
    }

    #[test]
    fn equal_rates_keep_the_samples() {
        let input = sine(1000.0, 48_000.0, 200);
        for (got, want) in resample_sharp(&input, 48_000, 48_000)
            .unwrap()
            .iter()
            .zip(&input)
        {
            assert!((got - want).abs() < 1e-12);
        }
    }

    #[test]
    fn keeps_a_tone_and_its_time() {
        for (from, to) in [(44_100, 48_000), (48_000, 32_000), (48_000, 192_000)] {
            let input = sine(5000.0, f64::from(from), 4000);
            let output = resample_sharp(&input, to, from).unwrap();
            assert_eq!(output.len(), (4000 * to as usize).div_ceil(from as usize));
            let want = sine(5000.0, f64::from(to), output.len());
            let middle = output.len() / 4..output.len() * 3 / 4;
            for (g, w) in output[middle.clone()].iter().zip(&want[middle]) {
                assert!((g - w).abs() < 2e-3, "{from} to {to}: {g} {w}");
            }
        }
    }

    #[test]
    fn block_size_does_not_matter() {
        let input = sine(3000.0, 44_100.0, 3000);
        for (up, down) in [(160, 147), (1, 64), (3, 1), (2, 3)] {
            let whole = resample_sharp(&input, up, down).unwrap();
            for size in [1, 7, 1000] {
                let mut resampler = SharpResampler::new(up, down).unwrap();
                let mut pieces = Vec::new();
                for block in input.chunks(size) {
                    resampler.push(block, &mut pieces);
                }
                resampler.finish(&mut pieces);
                assert_eq!(pieces, whole, "{up}/{down} in blocks of {size}");
            }
        }
    }

    #[test]
    fn short_and_empty_inputs_and_bad_rates() {
        assert!(resample_sharp(&[], 2, 1).unwrap().is_empty());
        assert_eq!(resample_sharp(&[1.0], 2, 1).unwrap().len(), 2);
        assert!(resample_sharp(&[1.0], 0, 1).is_err());
        assert!(resample_sharp(&[1.0], 65, 1).is_err());
        assert!(resample_sharp(&[1.0], 400_001, 400_000).is_err());
    }
}
