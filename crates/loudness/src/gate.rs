use filter::SectionFilter;

use crate::{LoudnessError, k_weighting};

const ABSOLUTE_GATE: f64 = -70.0;
const RELATIVE_GATE: f64 = -10.0;
/// 100 ms steps in a 400 ms gating block. Blocks start one step apart.
const BLOCK: usize = 4;

/// Weighted power of each 100 ms, from which every block is summed.
pub(crate) struct Gate {
    filter: SectionFilter,
    weights: Vec<f64>,
    sample_rate: u64,
    /// Weighted energy and length in frames of each complete step.
    steps: Vec<(f64, u64)>,
    energy: f64,
    frames: u64,
    step_start: u64,
}

impl Gate {
    pub(crate) fn new(sample_rate: u32, weights: Vec<f64>) -> Result<Self, LoudnessError> {
        Ok(Self {
            filter: SectionFilter::new(&k_weighting(sample_rate)?, weights.len()),
            weights,
            sample_rate: u64::from(sample_rate),
            steps: Vec::new(),
            energy: 0.0,
            frames: 0,
            step_start: 0,
        })
    }

    /// First frame after step `index`; steps differ by a frame where 100 ms
    /// is not a whole number of them.
    fn step_end(&self, index: usize) -> u64 {
        (index as u64 + 1) * self.sample_rate / 10
    }

    /// Adds one block of channels of equal length, and overwrites them.
    pub(crate) fn push(&mut self, channels: &mut [Vec<f64>]) {
        let length = channels.first().map_or(0, Vec::len);
        for (index, samples) in channels.iter_mut().enumerate() {
            self.filter.process(index, samples);
        }
        let mut start = 0;
        while start < length {
            let end_of_step = self.step_end(self.steps.len());
            let count = (length - start).min((end_of_step - self.frames) as usize);
            for (samples, weight) in channels.iter().zip(&self.weights) {
                let power: f64 = samples[start..start + count].iter().map(|v| v * v).sum();
                self.energy += weight * power;
            }
            self.frames += count as u64;
            start += count;
            if self.frames == end_of_step {
                self.steps
                    .push((self.energy, self.frames - self.step_start));
                self.energy = 0.0;
                self.step_start = self.frames;
            }
        }
    }

    /// Mean weighted power of every run of `length` steps.
    fn powers(&self, length: usize) -> impl Iterator<Item = f64> {
        self.steps.windows(length).map(|steps| {
            let energy: f64 = steps.iter().map(|step| step.0).sum();
            let frames: u64 = steps.iter().map(|step| step.1).sum();
            energy / frames as f64
        })
    }

    pub(crate) fn blocks(&self) -> usize {
        (self.steps.len() + 1).saturating_sub(BLOCK)
    }

    /// Loudness of the loudest run of `length` steps.
    pub(crate) fn maximum(&self, length: usize) -> f64 {
        loudness(self.powers(length).fold(0.0, f64::max))
    }

    pub(crate) fn integrated(&self) -> f64 {
        let gated = |threshold: f64| {
            let (sum, count) = self
                .powers(BLOCK)
                .filter(|power| loudness(*power) > threshold)
                .fold((0.0, 0_u64), |(sum, count), power| (sum + power, count + 1));
            // No block left means silence, not an undefined level.
            loudness(sum / count.max(1) as f64)
        };
        let relative = gated(ABSOLUTE_GATE) + RELATIVE_GATE;
        gated(relative.max(ABSOLUTE_GATE))
    }
}

fn loudness(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}
