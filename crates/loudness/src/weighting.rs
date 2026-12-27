use std::f64::consts::PI;

use filter::Section;

use crate::LoudnessError;

/// The two stages of the BS.1770 weighting at 48 kHz, as numerator and
/// denominator: a shelf for the effect of the head, then a high-pass.
const PUBLISHED: [([f64; 3], [f64; 2]); 2] = [
    (
        [1.53512485958697, -2.69169618940638, 1.19839281085285],
        [-1.69065929318241, 0.73248077421585],
    ),
    ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
];
const PUBLISHED_RATE: f64 = 48_000.0;

/// The K-weighting filter of BS.1770 for any sample rate from 8 kHz.
///
/// At 48 kHz these are the published coefficients. For other rates each stage
/// is taken back to its analog form through the bilinear transform and
/// brought forward again at the new rate, with its corner frequency kept.
pub fn k_weighting(sample_rate: u32) -> Result<[Section; 2], LoudnessError> {
    if sample_rate < 8000 {
        return Err(LoudnessError(
            "loudness needs a sample rate of 8 kHz or more",
        ));
    }
    Ok(PUBLISHED.map(|(b, [a1, a2])| {
        if sample_rate == PUBLISHED_RATE as u32 {
            return Section { b, a: [a1, a2] };
        }
        // With s = (1 - 1/z) / (1 + 1/z), the denominator's constant and
        // squared terms give the corner as k = tan(pi f / rate).
        let k = ((1.0 + a1 + a2) / (1.0 - a1 + a2)).sqrt();
        let corner = k.atan() * PUBLISHED_RATE / PI;
        let ratio = k / (PI * corner / f64::from(sample_rate)).tan();
        let convert = |[c0, c1, c2]: [f64; 3]| {
            let constant = c0 + c1 + c2;
            let linear = 2.0 * (c0 - c2) * ratio;
            let square = (c0 - c1 + c2) * ratio * ratio;
            [
                constant + linear + square,
                2.0 * (constant - square),
                constant - linear + square,
            ]
        };
        let (top, bottom) = (convert(b), convert([1.0, a1, a2]));
        Section {
            b: top.map(|value| value / bottom[0]),
            a: [bottom[1] / bottom[0], bottom[2] / bottom[0]],
        }
    }))
}

/// Weight of each channel in the loudness sum.
///
/// Side and surround channels count 1.41 times and the low-frequency channel
/// not at all; all others count once. Without a speaker mask, the usual WAVE
/// layouts are assumed: up to six channels as left, right, centre, low
/// frequency (six channels only), left and right surround, with four as two
/// front and two surround channels. More channels need a mask.
pub fn channel_weights(
    channels: u16,
    speaker_mask: Option<u32>,
) -> Result<Vec<f64>, LoudnessError> {
    const LOW_FREQUENCY: u32 = 0x8;
    const BACK: u32 = 0x30;
    const SIDE: u32 = 0x600;
    let mask = match (speaker_mask, channels) {
        (Some(mask), _) if mask.count_ones() == u32::from(channels) => mask,
        (_, 1) => 0x4,
        (_, 2) => 0x3,
        (_, 3) => 0x7,
        (_, 4) => 0x33,
        (_, 5) => 0x37,
        (_, 6) => 0x3f,
        _ => {
            return Err(LoudnessError(
                "loudness of more than six channels needs a speaker mask",
            ));
        }
    };
    // With side channels present, the back pair sits behind the 120 degrees
    // up to which BS.1770 gives the higher weight.
    let surround = if mask & SIDE != 0 { SIDE } else { BACK };
    Ok((0..32)
        .map(|bit| 1_u32 << bit)
        .filter(|speaker| mask & speaker != 0)
        .map(|speaker| match speaker {
            LOW_FREQUENCY => 0.0,
            _ if speaker & surround != 0 => 1.41,
            _ => 1.0,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use filter::frequency_response;

    #[test]
    fn other_rates_keep_the_published_response() {
        let frequencies = [20.0, 40.0, 100.0, 500.0, 1000.0, 2000.0, 4000.0];
        let gains = |rate| {
            frequency_response(&k_weighting(rate).unwrap(), &frequencies, f64::from(rate))
                .into_iter()
                .map(|r| 20.0 * r.magnitude().log10())
                .collect::<Vec<_>>()
        };
        let reference = gains(48_000);
        for rate in [44_100, 88_200, 96_000, 192_000] {
            for (got, want) in gains(rate).iter().zip(&reference) {
                assert!((got - want).abs() < 0.05, "{rate} Hz: {got} for {want}");
            }
        }
    }

    #[test]
    fn weights_follow_the_speakers() {
        assert_eq!(channel_weights(2, None).unwrap(), [1.0, 1.0]);
        assert_eq!(
            channel_weights(6, None).unwrap(),
            [1.0, 1.0, 1.0, 0.0, 1.41, 1.41]
        );
        assert_eq!(
            channel_weights(8, Some(0x63f)).unwrap(),
            [1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.41, 1.41]
        );
        assert!(channel_weights(8, None).is_err());
    }
}
