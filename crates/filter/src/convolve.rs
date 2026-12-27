use std::f64::consts::PI;

/// Returns the first `length` samples of `signal` convolved with `impulse`,
/// as if both were surrounded by silence.
///
/// Uses overlap-add with an FFT, two blocks at a time: with a real impulse
/// response, one block can travel as the real part and the next as the
/// imaginary part of the same transform.
pub fn convolve(signal: &[f64], impulse: &[f64], length: usize) -> Vec<f64> {
    let mut output = vec![0.0; length];
    if signal.is_empty() || impulse.is_empty() {
        return output;
    }
    // The shorter input is the one transformed once.
    let (signal, impulse) = if signal.len() < impulse.len() {
        (impulse, signal)
    } else {
        (signal, impulse)
    };
    let signal = &signal[..signal.len().min(length)];
    let impulse = &impulse[..impulse.len().min(length)];
    if signal.is_empty() {
        return output;
    }
    if impulse.len() <= 32 {
        for (start, x) in signal.iter().enumerate() {
            for (out, h) in output[start..].iter_mut().zip(impulse) {
                *out += x * h;
            }
        }
        return output;
    }

    let full = (signal.len() + impulse.len() - 1).next_power_of_two();
    let size = (4 * impulse.len()).next_power_of_two().min(full);
    let step = size - impulse.len() + 1;
    let transform = Transform::new(size);
    let mut spectrum = vec![[0.0; 2]; size];
    for (bin, h) in spectrum.iter_mut().zip(impulse) {
        bin[0] = h / size as f64;
    }
    transform.forward(&mut spectrum);

    let mut work = vec![[0.0; 2]; size];
    for (pair, blocks) in signal.chunks(2 * step).enumerate() {
        let (even, odd) = blocks.split_at(blocks.len().min(step));
        work.fill([0.0; 2]);
        for (value, x) in work.iter_mut().zip(even) {
            value[0] = *x;
        }
        for (value, x) in work.iter_mut().zip(odd) {
            value[1] = *x;
        }
        transform.forward(&mut work);
        for (value, h) in work.iter_mut().zip(&spectrum) {
            *value = multiply(*value, *h);
        }
        transform.inverse(&mut work);
        let start = 2 * step * pair;
        for (out, value) in output[start..].iter_mut().zip(&work) {
            *out += value[0];
        }
        if start + step < length {
            for (out, value) in output[start + step..].iter_mut().zip(&work) {
                *out += value[1];
            }
        }
    }
    output
}

fn multiply(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

/// Radix-2 FFT that leaves the spectrum in bit-reversed order, which is all a
/// product of two spectra needs. The inverse is not scaled.
struct Transform {
    /// `exp(-2 pi i k / size)` for the first half of the circle.
    twiddles: Vec<[f64; 2]>,
}

/// Transforms up to this many values run stage by stage; longer ones split
/// first, so that the parts stay in the processor's cache.
const CACHED: usize = 1 << 12;

impl Transform {
    fn new(size: usize) -> Self {
        let twiddles = (0..size / 2)
            .map(|k| {
                let angle = -2.0 * PI * k as f64 / size as f64;
                [angle.cos(), angle.sin()]
            })
            .collect();
        Self { twiddles }
    }

    fn forward(&self, values: &mut [[f64; 2]]) {
        if values.len() < 2 {
            return;
        }
        if values.len() > CACHED {
            self.forward_stage(values);
            let (low, high) = values.split_at_mut(values.len() / 2);
            self.forward(low);
            self.forward(high);
            return;
        }
        let mut span = values.len();
        while span >= 2 {
            for group in values.chunks_exact_mut(span) {
                self.forward_stage(group);
            }
            span /= 2;
        }
    }

    fn forward_stage(&self, group: &mut [[f64; 2]]) {
        let stride = self.twiddles.len() * 2 / group.len();
        let (low, high) = group.split_at_mut(group.len() / 2);
        for ((a, b), w) in low
            .iter_mut()
            .zip(high)
            .zip(self.twiddles.iter().step_by(stride))
        {
            let difference = [a[0] - b[0], a[1] - b[1]];
            *a = [a[0] + b[0], a[1] + b[1]];
            *b = multiply(difference, *w);
        }
    }

    fn inverse(&self, values: &mut [[f64; 2]]) {
        if values.len() < 2 {
            return;
        }
        if values.len() > CACHED {
            let (low, high) = values.split_at_mut(values.len() / 2);
            self.inverse(low);
            self.inverse(high);
            self.inverse_stage(values);
            return;
        }
        let mut span = 2;
        while span <= values.len() {
            for group in values.chunks_exact_mut(span) {
                self.inverse_stage(group);
            }
            span *= 2;
        }
    }

    fn inverse_stage(&self, group: &mut [[f64; 2]]) {
        let stride = self.twiddles.len() * 2 / group.len();
        let (low, high) = group.split_at_mut(group.len() / 2);
        for ((a, b), w) in low
            .iter_mut()
            .zip(high)
            .zip(self.twiddles.iter().step_by(stride))
        {
            let turned = multiply(*b, [w[0], -w[1]]);
            *b = [a[0] - turned[0], a[1] - turned[1]];
            *a = [a[0] + turned[0], a[1] + turned[1]];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(length: usize, seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (state >> 40) as f64 / f64::from(1 << 23) - 1.0
            })
            .collect()
    }

    fn direct(signal: &[f64], impulse: &[f64], length: usize) -> Vec<f64> {
        (0..length)
            .map(|n| {
                (0..impulse.len())
                    .filter(|k| n >= *k && n - k < signal.len())
                    .map(|k| impulse[k] * signal[n - k])
                    .sum()
            })
            .collect()
    }

    #[test]
    fn matches_direct_convolution_at_every_shape() {
        for (signal, impulse) in [
            (1, 1),
            (5, 3),
            (33, 33),
            (1000, 33),
            (33, 1000),
            (3000, 200),
            (2049, 700),
        ] {
            let (x, h) = (noise(signal, 1), noise(impulse, 2));
            for length in [1, signal, signal + impulse - 1, signal + impulse + 40] {
                let got = convolve(&x, &h, length);
                let want = direct(&x, &h, length);
                assert_eq!(got.len(), length);
                for (g, w) in got.iter().zip(&want) {
                    assert!((g - w).abs() < 1e-11, "{signal} x {impulse}, {length}");
                }
            }
        }
    }

    #[test]
    fn large_transforms_split_correctly() {
        // One delayed impulse only moves the signal, through a long transform.
        let x = noise(40_000, 3);
        let mut h = vec![0.0; 9000];
        h[8999] = 0.5;
        let got = convolve(&x, &h, 48_999);
        assert!(got[..8999].iter().all(|v| v.abs() < 1e-12));
        for (g, w) in got[8999..].iter().zip(&x) {
            assert!((g - 0.5 * w).abs() < 1e-12);
        }
    }

    #[test]
    fn empty_inputs_give_silence() {
        assert_eq!(convolve(&[], &[1.0], 3), vec![0.0; 3]);
        assert_eq!(convolve(&[1.0], &[], 2), vec![0.0; 2]);
        assert!(convolve(&[1.0], &[1.0], 0).is_empty());
    }
}
