use resample::SharpResampler;

const OVERSAMPLING: u32 = 4;

/// Largest magnitude of one channel after oversampling.
#[derive(Clone)]
pub(crate) struct TruePeak {
    resampler: SharpResampler,
    output: Vec<f64>,
    peak: f64,
}

impl TruePeak {
    pub(crate) fn new() -> Self {
        Self {
            resampler: SharpResampler::new(OVERSAMPLING, 1).expect("the ratio 4 is supported"),
            output: Vec::new(),
            peak: 0.0,
        }
    }

    pub(crate) fn push(&mut self, samples: &[f64]) {
        self.output.clear();
        self.resampler.push(samples, &mut self.output);
        self.peak = largest(self.peak, &self.output);
    }

    pub(crate) fn finish(self) -> f64 {
        let mut output = Vec::new();
        self.resampler.finish(&mut output);
        largest(self.peak, &output)
    }
}

fn largest(peak: f64, samples: &[f64]) -> f64 {
    samples
        .iter()
        .fold(peak, |peak, value| peak.max(value.abs()))
}
