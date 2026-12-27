use std::f64::consts::PI;

use crate::{FilterError, Section};

const MAX_ORDER: usize = 24;

/// The part of the spectrum a filter lets through, in Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    LowPass(f64),
    HighPass(f64),
    /// Lower and upper edge.
    BandPass(f64, f64),
}

#[derive(Clone, Copy)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    fn scale(self, k: f64) -> Self {
        Self {
            re: self.re * k,
            im: self.im * k,
        }
    }
    fn add(self, other: Self) -> Self {
        Self {
            re: self.re + other.re,
            im: self.im + other.im,
        }
    }
    fn multiply(self, other: Self) -> Self {
        Self {
            re: self.re * other.re - self.im * other.im,
            im: self.re * other.im + self.im * other.re,
        }
    }
    fn divide(self, other: Self) -> Self {
        let square = other.re * other.re + other.im * other.im;
        self.multiply(Self {
            re: other.re / square,
            im: -other.im / square,
        })
    }
    fn sqrt(self) -> Self {
        let size = self.re.hypot(self.im);
        let re = ((size + self.re) / 2.0).max(0.0).sqrt();
        let im = ((size - self.re) / 2.0).max(0.0).sqrt();
        Self {
            re,
            im: im.copysign(self.im),
        }
    }
    fn magnitude(self) -> f64 {
        self.re.hypot(self.im)
    }
}

const ONE: Complex = Complex { re: 1.0, im: 0.0 };

/// Designs a digital Butterworth filter whose edges sit 3 dB down.
///
/// `order` is that of the low-pass prototype, from 1 to 24, so a band-pass
/// falls off at that order on both sides. The design is the usual one: analog
/// prototype, frequency transform with pre-warped edges, bilinear transform.
/// Sections with poles nearest the unit circle come last, which keeps the
/// levels inside the cascade low.
pub fn butterworth(
    order: usize,
    band: Band,
    sample_rate: f64,
) -> Result<Vec<Section>, FilterError> {
    if !(1..=MAX_ORDER).contains(&order) {
        return Err(FilterError("filter order must be from 1 to 24"));
    }
    let nyquist = sample_rate / 2.0;
    let inside = |f: f64| f > 0.0 && f < nyquist;
    let (low, high) = match band {
        Band::LowPass(f) | Band::HighPass(f) => (f, f),
        Band::BandPass(low, high) => (low, high),
    };
    if !(sample_rate.is_finite() && inside(low) && inside(high)) {
        return Err(FilterError(
            "filter frequencies must lie between 0 Hz and half the sample rate",
        ));
    }
    if matches!(band, Band::BandPass(..)) && low >= high {
        return Err(FilterError("the lower band edge must be below the upper"));
    }

    // Analog frequencies for the bilinear transform s = (1 - 1/z) / (1 + 1/z).
    let warp = |f: f64| (PI * f / sample_rate).tan();
    let prototype = (0..order).map(|k| {
        let angle = PI * (2 * k + order + 1) as f64 / (2 * order) as f64;
        // The middle pole of an odd order is exactly real.
        if 2 * k + 1 == order {
            Complex { re: -1.0, im: 0.0 }
        } else {
            Complex {
                re: angle.cos(),
                im: angle.sin(),
            }
        }
    });
    let mut poles = Vec::with_capacity(2 * order);
    // Zeros at 0 Hz (z = 1) and at half the sample rate (z = -1).
    let (zeros_at_dc, zeros_at_nyquist) = match band {
        Band::LowPass(f) => {
            poles.extend(prototype.map(|p| p.scale(warp(f))));
            (0, order)
        }
        Band::HighPass(f) => {
            poles.extend(prototype.map(|p| ONE.scale(warp(f)).divide(p)));
            (order, 0)
        }
        Band::BandPass(low, high) => {
            let (low, high) = (warp(low), warp(high));
            for p in prototype {
                let half = p.scale((high - low) / 2.0);
                let root = half
                    .multiply(half)
                    .add(Complex {
                        re: -low * high,
                        im: 0.0,
                    })
                    .sqrt();
                poles.push(half.add(root));
                poles.push(half.add(root.scale(-1.0)));
            }
            (order, order)
        }
    };
    for pole in &mut poles {
        *pole = ONE.add(*pole).divide(ONE.add(pole.scale(-1.0)));
    }

    let mut sections = pair(poles, zeros_at_dc, zeros_at_nyquist);
    // Unit gain in the pass band, put on the first section.
    let reference = match band {
        Band::LowPass(_) => 0.0,
        Band::HighPass(_) => nyquist,
        // The centre of the band after warping.
        Band::BandPass(low, high) => (warp(low) * warp(high)).sqrt().atan() * sample_rate / PI,
    };
    let gain = crate::frequency_response(&sections, &[reference], sample_rate)[0].magnitude();
    for b in &mut sections[0].b {
        *b /= gain;
    }
    Ok(sections)
}

/// Groups poles and zeros into sections. Starting from the pole nearest the
/// unit circle, each pole pair takes the nearest zeros still free; the
/// sections then run in the opposite order.
fn pair(poles: Vec<Complex>, mut at_dc: usize, mut at_nyquist: usize) -> Vec<Section> {
    // Complex poles come in conjugate pairs, so the upper half stands for both.
    const REAL: f64 = 1e-12;
    let closeness = |pole: &Complex| (1.0 - pole.magnitude()).abs();
    let mut complex: Vec<_> = poles.iter().copied().filter(|p| p.im > REAL).collect();
    let mut real: Vec<_> = poles
        .iter()
        .copied()
        .filter(|p| p.im.abs() <= REAL)
        .collect();
    complex.sort_by(|a, b| closeness(a).total_cmp(&closeness(b)));
    real.sort_by(|a, b| closeness(a).total_cmp(&closeness(b)));

    let mut denominators: Vec<(f64, Complex, [f64; 2])> = complex
        .iter()
        .map(|p| (closeness(p), *p, [-2.0 * p.re, p.re * p.re + p.im * p.im]))
        .collect();
    for two in real.chunks(2) {
        let (first, second) = (two[0], two.get(1).map_or(0.0, |p| p.re));
        denominators.push((
            closeness(&first),
            first,
            [-(first.re + second), first.re * second],
        ));
    }
    denominators.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut sections: Vec<Section> = denominators
        .into_iter()
        .map(|(_, pole, a)| {
            // Each zero contributes a factor (1 - z0/z).
            let mut b = [1.0, 0.0, 0.0];
            let zeros = if a[1] == 0.0 { 1 } else { 2 };
            for _ in 0..zeros {
                let near_dc = at_nyquist == 0 || (at_dc > 0 && pole.re >= 0.0);
                let zero = if near_dc {
                    at_dc = at_dc.saturating_sub(1);
                    1.0
                } else {
                    at_nyquist -= 1;
                    -1.0
                };
                b = [b[0], b[1] - zero * b[0], b[2] - zero * b[1]];
            }
            Section { b, a }
        })
        .collect();
    sections.reverse();
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frequency_response;

    fn decibels(sections: &[Section], frequency: f64) -> f64 {
        20.0 * frequency_response(sections, &[frequency], 48_000.0)[0]
            .magnitude()
            .log10()
    }

    #[test]
    fn every_order_has_its_edges_three_decibels_down() {
        let half = -10.0 * 2f64.log10();
        for order in 1..=8 {
            let low = butterworth(order, Band::LowPass(1200.0), 48_000.0).unwrap();
            let high = butterworth(order, Band::HighPass(1200.0), 48_000.0).unwrap();
            let band = butterworth(order, Band::BandPass(500.0, 4000.0), 48_000.0).unwrap();
            assert_eq!(low.len(), order.div_ceil(2));
            assert_eq!(band.len(), order);
            for (sections, edge) in [
                (&low, 1200.0),
                (&high, 1200.0),
                (&band, 500.0),
                (&band, 4000.0),
            ] {
                let level = decibels(sections, edge);
                assert!((level - half).abs() < 1e-6, "order {order}: {level}");
            }
            assert!(decibels(&low, 0.0).abs() < 1e-9);
            assert!(decibels(&high, 24_000.0).abs() < 1e-9);
        }
    }

    #[test]
    fn second_order_low_pass_matches_the_closed_form() {
        // With k = tan(pi f / fs): b0 = k^2 / (1 + sqrt(2) k + k^2).
        let k = (PI * 1000.0 / 48_000.0).tan();
        let d = 1.0 + 2f64.sqrt() * k + k * k;
        let got = butterworth(2, Band::LowPass(1000.0), 48_000.0).unwrap()[0];
        let want = [
            k * k / d,
            2.0 * k * k / d,
            k * k / d,
            2.0 * (k * k - 1.0) / d,
            (1.0 - 2f64.sqrt() * k + k * k) / d,
        ];
        for (g, w) in got.b.iter().chain(&got.a).zip(want) {
            assert!((g - w).abs() < 1e-13);
        }
    }

    #[test]
    fn wide_first_order_band_pass_has_real_poles() {
        let sections = butterworth(1, Band::BandPass(20.0, 15_000.0), 48_000.0).unwrap();
        assert_eq!(sections.len(), 1);
        assert!(decibels(&sections, 1000.0) > -0.1);
        assert!(decibels(&sections, 0.001) < -80.0);
    }

    #[test]
    fn rejects_impossible_designs() {
        for (order, band) in [
            (0, Band::LowPass(100.0)),
            (25, Band::LowPass(100.0)),
            (2, Band::LowPass(0.0)),
            (2, Band::HighPass(24_000.0)),
            (2, Band::LowPass(f64::NAN)),
            (2, Band::BandPass(500.0, 500.0)),
        ] {
            assert!(butterworth(order, band, 48_000.0).is_err());
        }
    }
}
