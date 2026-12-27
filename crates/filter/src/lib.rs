//! Filters for audio samples, written from textbook formulas.
//!
//! * [`butterworth`] designs low-pass, high-pass and band-pass filters as
//!   second-order sections ([`Section`]).
//! * [`SectionFilter`] runs sections over a stream; [`filter_zero_phase`] runs
//!   them forwards and backwards over a complete signal.
//! * [`frequency_response`] evaluates sections at chosen frequencies.
//! * [`convolve`] applies a long impulse response, such as a room, by FFT.
//!
//! Everything works on `f64` samples of any scale. The crate knows nothing of
//! files or sample formats.

mod convolve;
mod design;
mod sections;

use std::{error::Error, fmt};

pub use convolve::convolve;
pub use design::{Band, butterworth};
pub use sections::{
    Response, Section, SectionFilter, filter_zero_phase, frequency_response, zero_phase_padding,
};

/// A filter could not be designed or applied as asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterError(pub &'static str);

impl fmt::Display for FilterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Error for FilterError {}
