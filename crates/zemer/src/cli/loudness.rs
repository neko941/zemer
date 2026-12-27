use std::{fmt::Write as _, path::PathBuf};

use loudness::{Loudness, LoudnessMeter};
use zemer_core::AudioError;

use super::{CliError, audio, report::json_string, usage_error};

pub(super) struct LoudnessReport {
    format: &'static str,
    sample_rate: u32,
    channels: u16,
    frames: u64,
    loudness: Loudness,
}

pub(super) fn run(args: &[std::ffi::OsString]) -> Result<LoudnessReport, CliError> {
    let mut paths = args.iter().filter(|arg| *arg != "--json");
    let (Some(path), None) = (paths.next(), paths.next()) else {
        return Err(usage_error());
    };
    let path = PathBuf::from(path);
    let failed = |message| audio::cli_audio_error(AudioError::Unsupported(message), &path);
    let mut input = audio::open_decoder(&path, None)?;
    let spec = input.decoder.spec();
    let mut meter = LoudnessMeter::new(spec).map_err(|error| failed(error.0))?;
    let mut frames = 0;
    while let Some(block) = input
        .decoder
        .read_frames(8192)
        .map_err(|error| audio::cli_audio_error(error, &path))?
    {
        frames += block.frames() as u64;
        meter.push(&block).map_err(|error| failed(error.0))?;
    }
    Ok(LoudnessReport {
        format: input.format,
        sample_rate: spec.sample_rate(),
        channels: spec.channels(),
        frames,
        loudness: meter.finish(),
    })
}

impl LoudnessReport {
    fn levels(&self) -> [(&'static str, &'static str, f64); 4] {
        let Loudness {
            integrated,
            maximum_momentary,
            maximum_short_term,
            true_peak,
        } = self.loudness;
        [
            ("integrated_lufs", "LUFS", integrated),
            ("maximum_momentary_lufs", "LUFS", maximum_momentary),
            ("maximum_short_term_lufs", "LUFS", maximum_short_term),
            ("true_peak_dbtp", "dBTP", true_peak),
        ]
    }

    pub(super) fn print(&self) {
        println!("format: {}", self.format.to_ascii_uppercase());
        println!("duration: {}/{} seconds", self.frames, self.sample_rate);
        for (name, unit, level) in self.levels() {
            let name = name.rsplit_once('_').map_or(name, |(name, _)| name);
            if level.is_finite() {
                println!("{name}: {level:.2} {unit}");
            } else {
                println!("{name}: none");
            }
        }
    }

    pub(super) fn json(&self) -> String {
        let mut json = format!(
            "{{\"format\":{},\"sample_rate\":{},\"channels\":{},\"frames\":{}",
            json_string(self.format),
            self.sample_rate,
            self.channels,
            self.frames
        );
        for (name, _, level) in self.levels() {
            // JSON has no infinity: silence has no level.
            let level = if level.is_finite() {
                format!("{level:.4}")
            } else {
                "null".to_owned()
            };
            let _ = write!(json, ",\"{name}\":{level}");
        }
        json.push('}');
        json
    }
}
