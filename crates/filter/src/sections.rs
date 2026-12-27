use std::f64::consts::PI;

use crate::FilterError;

/// One second-order section with `a0` normalised to 1:
/// `y[n] = b0 x[n] + b1 x[n-1] + b2 x[n-2] - a1 y[n-1] - a2 y[n-2]`.
///
/// A first-order filter is a section whose `b2` and `a2` are zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub b: [f64; 3],
    pub a: [f64; 2],
}

impl Section {
    /// Builds a section from numerator and denominator, dividing by `a[0]`.
    pub fn new(b: [f64; 3], a: [f64; 3]) -> Result<Self, FilterError> {
        let section = Self {
            b: b.map(|value| value / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
        };
        if section.b.iter().chain(&section.a).all(|v| v.is_finite()) {
            Ok(section)
        } else {
            Err(FilterError("filter coefficients must be finite"))
        }
    }

    /// Gain at 0 Hz.
    fn dc_gain(&self) -> f64 {
        self.b.iter().sum::<f64>() / (1.0 + self.a[0] + self.a[1])
    }
}

/// Runs a cascade of sections over any number of channels, keeping each
/// channel's state between calls (transposed direct form II).
#[derive(Clone, Debug)]
pub struct SectionFilter {
    sections: Vec<Section>,
    state: Vec<[f64; 2]>,
}

impl SectionFilter {
    pub fn new(sections: &[Section], channels: usize) -> Self {
        Self {
            sections: sections.to_vec(),
            state: vec![[0.0; 2]; sections.len() * channels],
        }
    }

    /// Filters the next samples of one channel in place.
    ///
    /// # Panics
    ///
    /// Panics if `channel` is not below the channel count given to `new`.
    pub fn process(&mut self, channel: usize, samples: &mut [f64]) {
        let count = self.sections.len();
        let state = &mut self.state[channel * count..(channel + 1) * count];
        run(&self.sections, state, samples);
    }
}

/// Runs up to four sections in each pass over the samples, since the
/// processor can work on several sections of a cascade at once.
fn run(sections: &[Section], state: &mut [[f64; 2]], samples: &mut [f64]) {
    let (fours, rest) = sections.split_at(sections.len() / 4 * 4);
    let (four_states, rest_states) = state.split_at_mut(fours.len());
    for (sections, state) in fours.chunks_exact(4).zip(four_states.chunks_exact_mut(4)) {
        pass::<4>(sections, state, samples);
    }
    match rest.len() {
        1 => pass::<1>(rest, rest_states, samples),
        2 => pass::<2>(rest, rest_states, samples),
        3 => pass::<3>(rest, rest_states, samples),
        _ => {}
    }
}

fn pass<const N: usize>(sections: &[Section], state: &mut [[f64; 2]], samples: &mut [f64]) {
    let sections: [Section; N] = std::array::from_fn(|i| sections[i]);
    let mut z: [[f64; 2]; N] = std::array::from_fn(|i| state[i]);
    for sample in samples {
        let mut x = *sample;
        for (section, z) in sections.iter().zip(&mut z) {
            let ([b0, b1, b2], [a1, a2]) = (section.b, section.a);
            let y = b0 * x + z[0];
            z[0] = b1 * x - a1 * y + z[1];
            z[1] = b2 * x - a2 * y;
            x = y;
        }
        *sample = x;
    }
    state.copy_from_slice(&z);
}

/// Samples added at each end by [`filter_zero_phase`]; the signal must be
/// longer than this.
pub fn zero_phase_padding(sections: &[Section]) -> usize {
    let first_order = |value: fn(&Section) -> f64| {
        sections
            .iter()
            .filter(|section| value(section) == 0.0)
            .count()
    };
    let shorter = first_order(|section| section.b[2]).min(first_order(|section| section.a[1]));
    3 * (2 * sections.len() + 1 - shorter)
}

/// Filters a complete signal forwards and then backwards, so that nothing is
/// delayed and the gain applies twice.
///
/// Each end is extended by the signal turned about its end point, and the
/// filter starts in the state a steady signal of that level would leave it in,
/// which keeps the ends free of start-up clicks.
pub fn filter_zero_phase(sections: &[Section], samples: &mut [f64]) -> Result<(), FilterError> {
    let pad = zero_phase_padding(sections);
    let length = samples.len();
    if length <= pad {
        return Err(FilterError(
            "the signal is too short to filter in both directions",
        ));
    }
    let (first, last) = (samples[0], samples[length - 1]);
    let mut work = Vec::with_capacity(length + 2 * pad);
    work.extend((1..=pad).rev().map(|i| 2.0 * first - samples[i]));
    work.extend_from_slice(samples);
    work.extend((1..=pad).map(|i| 2.0 * last - samples[length - 1 - i]));

    let steady = steady_state(sections);
    for _ in 0..2 {
        let start = work[0];
        let mut state: Vec<_> = steady
            .iter()
            .map(|state| state.map(|value| value * start))
            .collect();
        run(sections, &mut state, &mut work);
        work.reverse();
    }
    samples.copy_from_slice(&work[pad..pad + length]);
    Ok(())
}

/// State of every section after a constant input of 1.
fn steady_state(sections: &[Section]) -> Vec<[f64; 2]> {
    let mut input = 1.0;
    sections
        .iter()
        .map(|section| {
            let output = input * section.dc_gain();
            let z1 = section.b[2] * input - section.a[1] * output;
            let z0 = section.b[1] * input - section.a[0] * output + z1;
            input = output;
            [z0, z1]
        })
        .collect()
}

/// Complex gain of a filter at one frequency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Response {
    pub re: f64,
    pub im: f64,
}

impl Response {
    pub fn magnitude(self) -> f64 {
        self.re.hypot(self.im)
    }
}

/// Complex gain of a cascade at each frequency in Hz.
pub fn frequency_response(
    sections: &[Section],
    frequencies: &[f64],
    sample_rate: f64,
) -> Vec<Response> {
    let multiply = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    frequencies
        .iter()
        .map(|frequency| {
            let angle = -2.0 * PI * frequency / sample_rate;
            let z1 = (angle.cos(), angle.sin());
            let z2 = multiply(z1, z1);
            let polynomial =
                |c: [f64; 3]| (c[0] + c[1] * z1.0 + c[2] * z2.0, c[1] * z1.1 + c[2] * z2.1);
            let (re, im) = sections.iter().fold((1.0, 0.0), |gain, section| {
                let top = polynomial(section.b);
                let bottom = polynomial([1.0, section.a[0], section.a[1]]);
                let square = bottom.0 * bottom.0 + bottom.1 * bottom.1;
                multiply(gain, multiply(top, (bottom.0 / square, -bottom.1 / square)))
            });
            Response { re, im }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Band, butterworth};

    #[test]
    fn one_pole_decays_geometrically() {
        let pole = Section::new([1.0, 0.0, 0.0], [1.0, -0.5, 0.0]).unwrap();
        let mut samples = [1.0, 0.0, 0.0, 0.0];
        SectionFilter::new(&[pole], 1).process(0, &mut samples);
        assert_eq!(samples, [1.0, 0.5, 0.25, 0.125]);
    }

    #[test]
    fn blocks_and_channels_do_not_change_the_result() {
        let sections = butterworth(3, Band::LowPass(900.0), 48_000.0).unwrap();
        let input: Vec<f64> = (0..500).map(|i| f64::from(i * i % 97) - 48.0).collect();
        let mut whole = input.clone();
        SectionFilter::new(&sections, 1).process(0, &mut whole);

        let mut filter = SectionFilter::new(&sections, 2);
        let mut other = vec![7.0; 500];
        let mut pieces = input;
        for (piece, noise) in pieces.chunks_mut(37).zip(other.chunks_mut(37)) {
            filter.process(1, noise);
            filter.process(0, piece);
        }
        assert_eq!(pieces, whole);
    }

    #[test]
    fn zero_phase_keeps_a_straight_line_and_rejects_short_signals() {
        let sections = butterworth(2, Band::LowPass(1000.0), 48_000.0).unwrap();
        let line: Vec<f64> = (0..300).map(|i| 0.5 + f64::from(i) * 0.01).collect();
        let mut samples = line.clone();
        filter_zero_phase(&sections, &mut samples).unwrap();
        let middle = 100..200;
        for (got, want) in samples[middle.clone()].iter().zip(&line[middle]) {
            assert!((got - want).abs() < 1e-3);
        }
        let mut constant = vec![0.25; 64];
        filter_zero_phase(&sections, &mut constant).unwrap();
        assert!(constant.iter().all(|v| (v - 0.25).abs() < 1e-12));

        assert_eq!(zero_phase_padding(&sections), 9);
        assert!(filter_zero_phase(&sections, &mut [0.0; 9]).is_err());
        assert!(filter_zero_phase(&sections, &mut [0.0; 10]).is_ok());
    }

    #[test]
    fn response_matches_a_filtered_sine() {
        let sections = butterworth(2, Band::HighPass(3000.0), 48_000.0).unwrap();
        let response = frequency_response(&sections, &[0.0, 1000.0, 24_000.0], 48_000.0);
        assert!(response[0].magnitude() < 1e-12);
        assert!((response[2].magnitude() - 1.0).abs() < 1e-12);
        let mut sine: Vec<f64> = (0..48_000)
            .map(|i| (2.0 * PI * 1000.0 * f64::from(i) / 48_000.0).sin())
            .collect();
        SectionFilter::new(&sections, 1).process(0, &mut sine);
        let power = sine[24_000..].iter().map(|v| v * v).sum::<f64>() / 24_000.0;
        assert!(((2.0 * power).sqrt() - response[1].magnitude()).abs() < 1e-9);
    }

    #[test]
    fn rejects_a_zero_leading_coefficient() {
        assert!(Section::new([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).is_err());
    }
}
