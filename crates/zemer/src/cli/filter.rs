use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
};

use filter::{Band, Section, SectionFilter};
use wav::{WavContainer, WavWriter};
use zemer_core::{
    AudioEncoder, AudioError, PcmBuffer, SampleFormat, Samples, convert_sample_format,
};

use super::{CliError, Report, audio, usage_error};

/// Filters any readable audio file into a WAVE file of the same sample format.
pub(super) fn run(args: &[OsString]) -> Result<(Report, PathBuf), CliError> {
    let mut args = args.iter();
    let number = |args: &mut std::slice::Iter<OsString>| {
        args.next()
            .and_then(|arg| arg.to_str())
            .and_then(|arg| arg.parse::<f64>().ok())
            .ok_or_else(usage_error)
    };
    let mut band = None;
    let mut order = None;
    let mut paths = Vec::new();
    while let Some(arg) = args.next() {
        let chosen = match arg.to_str() {
            Some("--json") => continue,
            Some("--low-pass") => Band::LowPass(number(&mut args)?),
            Some("--high-pass") => Band::HighPass(number(&mut args)?),
            Some("--band-pass") => Band::BandPass(number(&mut args)?, number(&mut args)?),
            Some("--order") => {
                let value = args
                    .next()
                    .and_then(|arg| arg.to_str())
                    .and_then(|arg| arg.parse::<usize>().ok())
                    .ok_or_else(usage_error)?;
                if order.replace(value).is_some() {
                    return Err(usage_error());
                }
                continue;
            }
            _ => {
                paths.push(PathBuf::from(arg));
                continue;
            }
        };
        if band.replace(chosen).is_some() {
            return Err(usage_error());
        }
    }
    let ([input, output], Some(band)) = (&paths[..], band) else {
        return Err(usage_error());
    };
    let source = audio::open_decoder(input, None)?;
    let sections = filter::butterworth(
        order.unwrap_or(2),
        band,
        f64::from(source.decoder.spec().sample_rate()),
    )
    .map_err(|error| CliError {
        kind: "usage",
        message: error.0.to_owned(),
    })?;
    // An existing file is never replaced, so only a file made here is removed.
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|error| CliError {
            kind: "io",
            message: format!("{}: {error}", output.display()),
        })?;
    match write(source, &sections, file, input) {
        Ok(report) => Ok((report, output.clone())),
        Err(error) => {
            let _ = fs::remove_file(output);
            Err(error)
        }
    }
}

fn write(
    mut source: audio::AudioInput,
    sections: &[Section],
    file: fs::File,
    input: &Path,
) -> Result<Report, CliError> {
    let failed = |error: AudioError| audio::cli_audio_error(error, input);
    let spec = source.decoder.spec();
    let metadata = audio::wave_metadata(source.decoder.metadata());
    let mut writer = WavWriter::new_with_metadata(file, spec, &metadata).map_err(failed)?;
    let channels = usize::from(spec.channels());
    let mut filter = SectionFilter::new(sections, channels);
    let mut channel_samples = Vec::new();
    let mut frames = 0;
    while let Some(block) = source.decoder.read_frames(8192).map_err(failed)? {
        if block.spec() != spec {
            return Err(failed(AudioError::Unsupported(
                "audio with changing specifications cannot be filtered",
            )));
        }
        frames += block.frames() as u64;
        let block = convert_sample_format(&block, SampleFormat::Float64)
            .map_err(|error| failed(error.into()))?;
        let float = block.spec();
        let Samples::F64(values) = block.samples() else {
            unreachable!("Float64 conversion returns Float64 samples")
        };
        let mut filtered = values.clone();
        for channel in 0..channels {
            channel_samples.clear();
            channel_samples.extend(values.iter().skip(channel).step_by(channels));
            filter.process(channel, &mut channel_samples);
            for (value, sample) in filtered
                .iter_mut()
                .skip(channel)
                .step_by(channels)
                .zip(&channel_samples)
            {
                *value = *sample;
            }
        }
        let filtered = PcmBuffer::new(float, Samples::F64(filtered))
            .and_then(|block| convert_sample_format(&block, spec.sample_format()))
            .map_err(|error| failed(error.into()))?;
        writer.write_block(&filtered).map_err(failed)?;
    }
    writer.finish().map_err(failed)?;
    Ok(Report {
        format: "wav",
        spec,
        frames,
        metadata,
        output_encoding: None,
        output_valid_bits: None,
        container: Some(WavContainer::Riff),
        companion_output: None,
    })
}
