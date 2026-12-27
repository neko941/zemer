//! Programme loudness and true peak after ITU-R BS.1770.
//!
//! [`LoudnessMeter`] measures a stream block by block. [`integrated_loudness`]
//! and [`true_peak`] measure complete channels in memory.
//!
//! Levels are in LUFS (the same unit as LKFS) and dBTP, relative to samples
//! of 1.0. Silence, or audio that never passes the absolute gate, measures
//! negative infinity.
//!
//! The weighting filter is given in BS.1770 as coefficients for 48 kHz. Other
//! rates use the same analog filter, recovered from those coefficients. True
//! peak uses four-times oversampling with
//! [`SharpResampler`](resample::SharpResampler) in place of the
//! interpolation filter that BS.1770 gives as an example.

mod gate;
mod peak;
mod weighting;

use std::{error::Error, fmt};

use zemer_pcm::{AudioSpec, PcmBuffer, SampleFormat, Samples, convert_sample_format};

use gate::Gate;
use peak::TruePeak;
pub use weighting::{channel_weights, k_weighting};

/// Audio that the meter cannot measure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoudnessError(pub &'static str);

impl fmt::Display for LoudnessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Error for LoudnessError {}

/// Result of a [`LoudnessMeter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// Gated loudness of the whole programme, in LUFS.
    pub integrated: f64,
    /// Highest loudness of any 400 ms, in LUFS, without gating.
    pub maximum_momentary: f64,
    /// Highest loudness of any 3 s, in LUFS, without gating.
    pub maximum_short_term: f64,
    /// Highest peak of the oversampled signal in any channel, in dBTP.
    pub true_peak: f64,
}

/// Measures a PCM stream, keeping ten numbers for each second of audio.
pub struct LoudnessMeter {
    spec: AudioSpec,
    gate: Gate,
    peaks: Vec<TruePeak>,
    planar: Vec<Vec<f64>>,
}

impl LoudnessMeter {
    /// Channels are weighted by the spec's speaker mask, see
    /// [`channel_weights`].
    pub fn new(spec: AudioSpec) -> Result<Self, LoudnessError> {
        let weights = channel_weights(spec.channels(), spec.speaker_mask())?;
        let channels = weights.len();
        Ok(Self {
            spec,
            gate: Gate::new(spec.sample_rate(), weights)?,
            peaks: vec![TruePeak::new(); channels],
            planar: vec![Vec::new(); channels],
        })
    }

    pub fn push(&mut self, block: &PcmBuffer) -> Result<(), LoudnessError> {
        if block.spec() != self.spec {
            return Err(LoudnessError("the audio specification changed"));
        }
        let converted = convert_sample_format(block, SampleFormat::Float64)
            .map_err(|_| LoudnessError("could not convert the samples to Float64"))?;
        let Samples::F64(values) = converted.samples() else {
            unreachable!("Float64 conversion returns Float64 samples")
        };
        if values.iter().any(|value| !value.is_finite()) {
            return Err(LoudnessError("the audio contains a non-finite sample"));
        }
        let channels = self.planar.len();
        for (index, samples) in self.planar.iter_mut().enumerate() {
            samples.clear();
            samples.extend(values.iter().skip(index).step_by(channels));
            self.peaks[index].push(samples);
        }
        self.gate.push(&mut self.planar);
        Ok(())
    }

    pub fn finish(self) -> Loudness {
        Loudness {
            integrated: self.gate.integrated(),
            maximum_momentary: self.gate.maximum(4),
            maximum_short_term: self.gate.maximum(30),
            true_peak: decibels(self.peaks.into_iter().map(TruePeak::finish)),
        }
    }
}

/// Integrated loudness in LUFS of complete channels of equal length, which
/// must hold at least 400 ms.
pub fn integrated_loudness(
    channels: &[&[f64]],
    sample_rate: u32,
    weights: &[f64],
) -> Result<f64, LoudnessError> {
    let frames = equal_length(channels)?;
    if weights.len() != channels.len() {
        return Err(LoudnessError("one weight is needed for each channel"));
    }
    let mut gate = Gate::new(sample_rate, weights.to_vec())?;
    let mut work = vec![Vec::new(); channels.len()];
    for start in (0..frames).step_by(4096) {
        let end = frames.min(start + 4096);
        for (samples, channel) in work.iter_mut().zip(channels) {
            samples.clear();
            samples.extend_from_slice(&channel[start..end]);
        }
        gate.push(&mut work);
    }
    if gate.blocks() == 0 {
        return Err(LoudnessError("loudness needs at least 400 ms of audio"));
    }
    Ok(gate.integrated())
}

/// Highest true peak in dBTP of complete channels of equal length.
pub fn true_peak(channels: &[&[f64]]) -> Result<f64, LoudnessError> {
    equal_length(channels)?;
    Ok(decibels(channels.iter().map(|channel| {
        let mut peak = TruePeak::new();
        for block in channel.chunks(4096) {
            peak.push(block);
        }
        peak.finish()
    })))
}

fn equal_length(channels: &[&[f64]]) -> Result<usize, LoudnessError> {
    let frames = channels
        .first()
        .ok_or(LoudnessError("no channels to measure"))?
        .len();
    if channels.iter().any(|channel| channel.len() != frames) {
        return Err(LoudnessError("channels must have the same length"));
    }
    Ok(frames)
}

fn decibels(peaks: impl Iterator<Item = f64>) -> f64 {
    20.0 * peaks.fold(0.0, f64::max).log10()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn tone(frequency: f64, level_db: f64, rate: u32, seconds: f64) -> Vec<f64> {
        let amplitude = 10f64.powf(level_db / 20.0);
        (0..(seconds * f64::from(rate)) as usize)
            .map(|i| amplitude * (2.0 * PI * frequency * i as f64 / f64::from(rate)).sin())
            .collect()
    }

    /// Stereo programme of 1 kHz sections at (level in dBFS, seconds).
    fn programme(sections: &[(f64, f64)], rate: u32) -> Vec<f64> {
        sections
            .iter()
            .flat_map(|(level, seconds)| tone(1000.0, *level, rate, *seconds))
            .collect()
    }

    fn stereo(samples: &[f64], rate: u32) -> f64 {
        integrated_loudness(&[samples, samples], rate, &[1.0, 1.0]).unwrap()
    }

    #[test]
    fn full_scale_997_hz_in_one_channel_reads_minus_3_01() {
        // The reference point stated in BS.1770.
        for rate in [32_000, 44_100, 48_000, 96_000, 192_000] {
            let sine = tone(997.0, 0.0, rate, 5.0);
            let level = integrated_loudness(&[&sine], rate, &[1.0]).unwrap();
            assert!((level + 3.01).abs() < 0.01, "{rate} Hz: {level}");
        }
    }

    #[test]
    fn meets_the_ebu_tech_3341_integrated_cases() {
        // Cases 1 to 5 of EBU Tech 3341, tolerance 0.1 LU.
        let cases: [(&[(f64, f64)], f64); 5] = [
            (&[(-23.0, 20.0)], -23.0),
            (&[(-33.0, 20.0)], -33.0),
            (&[(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)], -23.0),
            (
                &[
                    (-72.0, 10.0),
                    (-36.0, 10.0),
                    (-23.0, 60.0),
                    (-36.0, 10.0),
                    (-72.0, 10.0),
                ],
                -23.0,
            ),
            (&[(-26.0, 20.0), (-20.0, 20.1), (-26.0, 20.0)], -23.0),
        ];
        for (sections, want) in cases {
            let got = stereo(&programme(sections, 48_000), 48_000);
            assert!((got - want).abs() < 0.1, "{sections:?}: {got}");
        }
    }

    #[test]
    fn meets_the_ebu_five_channel_case() {
        // Case 6: -28, -24 and -30 dBFS on the front, centre and surrounds.
        let front = tone(1000.0, -28.0, 48_000, 20.0);
        let centre = tone(1000.0, -24.0, 48_000, 20.0);
        let surround = tone(1000.0, -30.0, 48_000, 20.0);
        let weights = channel_weights(5, None).unwrap();
        let level = integrated_loudness(
            &[&front, &front, &centre, &surround, &surround],
            48_000,
            &weights,
        )
        .unwrap();
        assert!((level + 23.0).abs() < 0.1, "{level}");
    }

    #[test]
    fn meets_the_ebu_true_peak_cases() {
        // Cases 15 to 19 of EBU Tech 3341, from 0.2 dB above to 0.4 below.
        let half = -6.0;
        for (period, degrees, amplitude, want) in [
            (4.0, 0.0, 0.5, half),
            (4.0, 45.0, 0.5, half),
            (6.0, 60.0, 0.5, half),
            (8.0, 67.5, 0.5, half),
            (4.0, 45.0, 1.41, 3.0),
        ] {
            let sine: Vec<f64> = (0..48_000)
                .map(|i| {
                    let phase = f64::from(i) * 2.0 * PI / period + f64::to_radians(degrees);
                    // 10 ms fades at both ends.
                    let fade = f64::from(i.min(47_999 - i)) / 480.0;
                    amplitude * phase.sin() * fade.min(1.0)
                })
                .collect();
            let level = true_peak(&[&sine, &sine]).unwrap();
            assert!(
                (want - 0.4..=want + 0.2).contains(&level),
                "period {period} at {degrees} degrees: {level}"
            );
        }
    }

    #[test]
    fn meets_the_ebu_momentary_and_short_term_cases() {
        // Cases 1 and 9: a steady tone, and a pattern that repeats every 3 s.
        let spec = AudioSpec::new(48_000, 2, SampleFormat::Float64).unwrap();
        let pattern = [(-20.0, 1.34), (-30.0, 1.66)].repeat(5);
        for sections in [&[(-23.0, 20.0)][..], &pattern] {
            let frames = programme(sections, 48_000)
                .iter()
                .flat_map(|v| [*v, *v])
                .collect();
            let mut meter = LoudnessMeter::new(spec).unwrap();
            meter
                .push(&PcmBuffer::new(spec, Samples::F64(frames)).unwrap())
                .unwrap();
            let level = meter.finish();
            assert!((level.maximum_short_term + 23.0).abs() < 0.1, "{level:?}");
            if sections.len() == 1 {
                assert!((level.maximum_momentary + 23.0).abs() < 0.1, "{level:?}");
            }
        }
    }

    #[test]
    fn meter_and_functions_agree_for_any_block_size() {
        let left = tone(440.0, -12.0, 44_100, 3.3);
        let right = tone(3000.0, -20.0, 44_100, 3.3);
        let spec = AudioSpec::new(44_100, 2, SampleFormat::Float64).unwrap();
        let frames: Vec<f64> = left
            .iter()
            .zip(&right)
            .flat_map(|(l, r)| [*l, *r])
            .collect();
        let integrated = integrated_loudness(&[&left, &right], 44_100, &[1.0, 1.0]).unwrap();
        let peak = true_peak(&[&left, &right]).unwrap();
        for size in [997, 44_100] {
            let mut meter = LoudnessMeter::new(spec).unwrap();
            for block in frames.chunks(2 * size) {
                meter
                    .push(&PcmBuffer::new(spec, Samples::F64(block.to_vec())).unwrap())
                    .unwrap();
            }
            let got = meter.finish();
            assert!((got.integrated - integrated).abs() < 1e-9);
            assert_eq!(got.true_peak, peak);
            assert!(got.maximum_momentary >= got.maximum_short_term - 1e-9);
            assert!((got.maximum_short_term - integrated).abs() < 0.1);
        }
    }

    #[test]
    fn silence_and_short_audio() {
        let silence = vec![0.0; 48_000];
        assert_eq!(stereo(&silence, 48_000), f64::NEG_INFINITY);
        assert_eq!(true_peak(&[&silence]).unwrap(), f64::NEG_INFINITY);
        let short = vec![0.1; 19_199];
        assert!(integrated_loudness(&[&short], 48_000, &[1.0]).is_err());
        assert!(integrated_loudness(&[&silence, &short], 48_000, &[1.0, 1.0]).is_err());
        assert!(integrated_loudness(&[], 48_000, &[]).is_err());
        assert!(integrated_loudness(&[&silence], 4000, &[1.0]).is_err());
    }
}
