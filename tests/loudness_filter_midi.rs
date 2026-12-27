use std::{
    f64::consts::PI,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use midi::{ChannelMessage, Division, Event, EventKind, Format, MidiFile, meta};
use wav::{WavDecoder, write_wav};
use zemer_core::{
    AudioDecoder, AudioSpec, PcmBuffer, SampleFormat, Samples, convert_sample_format,
};

/// A folder that is removed again, also when the test fails.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("zemer-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn zemer(args: &[&str], paths: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zemer_test_cli"))
        .args(args)
        .args(paths)
        .output()
        .unwrap()
}

fn json(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// Value of a number in a flat JSON report.
fn number(json: &str, key: &str) -> f64 {
    let start = json.find(&format!("\"{key}\":")).unwrap() + key.len() + 3;
    let end = json[start..].find([',', '}']).unwrap() + start;
    json[start..end].parse().unwrap()
}

/// Two seconds of equal sines in both channels, as 24-bit PCM at 48 kHz.
fn write_tone(path: &Path, frequencies: &[f64], level_db: f64) {
    let amplitude = 10f64.powf(level_db / 20.0);
    let samples = (0..96_000)
        .flat_map(|i| {
            let phase = 2.0 * PI * f64::from(i) / 48_000.0;
            let value: f64 = frequencies.iter().map(|f| (phase * f).sin()).sum();
            [value * amplitude; 2]
        })
        .collect();
    let spec = AudioSpec::new(48_000, 2, SampleFormat::Float64).unwrap();
    let audio = PcmBuffer::new(spec, Samples::F64(samples)).unwrap();
    let audio = convert_sample_format(&audio, SampleFormat::PcmI24).unwrap();
    write_wav(File::create(path).unwrap(), &audio).unwrap();
}

/// Left channel of a WAVE file.
fn read_left(path: &Path) -> (AudioSpec, Vec<f64>) {
    let mut decoder = WavDecoder::new(File::open(path).unwrap()).unwrap();
    let spec = decoder.spec();
    let mut left = Vec::new();
    while let Some(block) = decoder.read_frames(4096).unwrap() {
        let block = convert_sample_format(&block, SampleFormat::Float64).unwrap();
        let Samples::F64(values) = block.samples() else {
            unreachable!()
        };
        left.extend(values.iter().step_by(2));
    }
    (spec, left)
}

/// Level in dB of one frequency over the last second.
fn level(samples: &[f64], frequency: f64, rate: f64) -> f64 {
    let samples = &samples[samples.len() - rate as usize..];
    let (mut re, mut im) = (0.0, 0.0);
    for (i, value) in samples.iter().enumerate() {
        let phase = 2.0 * PI * frequency * i as f64 / rate;
        re += value * phase.cos();
        im += value * phase.sin();
    }
    20.0 * (2.0 * f64::hypot(re, im) / samples.len() as f64).log10()
}

#[test]
fn loudness_reports_levels_and_silence() {
    let folder = Folder::new("loudness");
    let tone = folder.file("tone.wav");
    write_tone(&tone, &[1000.0], -23.0);
    let report = json(&zemer(&["loudness", "--json"], &[&tone]));
    assert!((number(&report, "integrated_lufs") + 23.0).abs() < 0.05);
    assert!((number(&report, "maximum_momentary_lufs") + 23.0).abs() < 0.05);
    assert!((number(&report, "true_peak_dbtp") + 23.0).abs() < 0.2);
    // Two seconds hold no 3 s window.
    assert!(report.contains("\"maximum_short_term_lufs\":null"));
    let text = json(&zemer(&["loudness"], &[&tone]));
    assert!(text.contains("integrated: -22.99 LUFS"), "{text}");
    assert!(text.contains("maximum_short_term: none"), "{text}");

    let silence = folder.file("silence.wav");
    write_tone(&silence, &[], 0.0);
    let report = json(&zemer(&["loudness", "--json"], &[&silence]));
    assert!(report.contains("\"integrated_lufs\":null,"), "{report}");
    assert!(report.contains("\"true_peak_dbtp\":null}"), "{report}");
}

#[test]
fn filter_removes_one_of_two_tones_and_keeps_the_format() {
    let folder = Folder::new("filter");
    let input = folder.file("input.wav");
    write_tone(&input, &[200.0, 6000.0], -20.0);
    for (name, options, low, high) in [
        (
            "low.wav",
            &["--low-pass", "1000", "--order", "4"][..],
            -20.0,
            -83.0,
        ),
        (
            "high.wav",
            &["--high-pass", "1000", "--order", "4"],
            -76.0,
            -20.0,
        ),
        ("band.wav", &["--band-pass", "100", "400"], -20.0, -72.0),
    ] {
        let output = folder.file(name);
        let args = [&["filter", "--json"], options].concat();
        let report = json(&zemer(&args, &[&input, &output]));
        assert!(report.contains("\"sample_format\":\"pcm_i24\""), "{report}");
        let (spec, samples) = read_left(&output);
        assert_eq!(spec.sample_format(), SampleFormat::PcmI24);
        assert_eq!(samples.len(), 96_000);
        let (got_low, got_high) = (
            level(&samples, 200.0, 48_000.0),
            level(&samples, 6000.0, 48_000.0),
        );
        assert!((got_low - low).abs() < 1.5, "{name}: {got_low}");
        assert!((got_high - high).abs() < 1.5, "{name}: {got_high}");
    }
    // An existing file stays, and a bad request writes nothing.
    let existing = folder.file("low.wav");
    let before = fs::read(&existing).unwrap();
    assert!(
        !zemer(&["filter", "--low-pass", "50"], &[&input, &existing])
            .status
            .success()
    );
    assert_eq!(fs::read(&existing).unwrap(), before);
    let new = folder.file("new.wav");
    for options in [
        &["filter", "--low-pass", "30000"][..],
        &["filter", "--low-pass", "100", "--high-pass", "50"],
        &["filter"],
    ] {
        assert!(!zemer(options, &[&input, &new]).status.success());
        assert!(!new.exists());
    }
}

#[test]
fn sharp_resampling_keeps_more_of_the_top() {
    let folder = Folder::new("resample");
    let input = folder.file("input.wav");
    write_tone(&input, &[14_400.0], -20.0);
    let convert = ["convert", "--format", "float64"];
    let rate = ["--output-sample-rate", "32000"];
    let mut levels = Vec::new();
    for filter in ["smooth", "sharp"] {
        let output = folder.file(filter);
        let args = [&convert[..], &rate, &["--resample-filter", filter]].concat();
        json(&zemer(&args, &[&input, &output]));
        let (spec, samples) = read_left(&output);
        assert_eq!((spec.sample_rate(), samples.len()), (32_000, 64_000));
        levels.push(level(&samples, 14_400.0, 32_000.0));
    }
    assert!((levels[0] + 23.4).abs() < 0.1, "{levels:?}");
    assert!((levels[1] + 20.7).abs() < 0.1, "{levels:?}");
    // The choice means nothing without a new rate.
    let args = [&convert[..], &["--resample-filter", "sharp"]].concat();
    assert!(!zemer(&args, &[&input, &folder.file("no")]).status.success());
}

#[test]
fn inspect_describes_a_midi_file() {
    let folder = Folder::new("midi");
    let event = |delta, kind| Event { delta, kind };
    let meta = |kind, data: &[u8]| EventKind::Meta {
        kind,
        data: data.to_vec(),
    };
    let note = |velocity| EventKind::Channel {
        channel: 9,
        message: ChannelMessage::NoteOn { key: 38, velocity },
    };
    let file = MidiFile {
        format: Format::Parallel,
        division: Division::TicksPerQuarter(480),
        tracks: vec![
            vec![
                event(0, meta(meta::SET_TEMPO, &[0x0f, 0x42, 0x40])),
                event(0, meta(meta::TIME_SIGNATURE, &[6, 3, 24, 8])),
            ],
            vec![
                event(0, meta(meta::TRACK_NAME, b"drums")),
                event(480, note(90)),
                event(240, note(0)),
            ],
        ],
    };
    let path = folder.file("song.mid");
    fs::write(&path, file.to_bytes().unwrap()).unwrap();
    let report = json(&zemer(&["inspect", "--json"], &[&path]));
    assert_eq!(
        report.trim_end(),
        "{\"format\":\"midi\",\"file_format\":1,\"ticks_per_quarter\":480,\"smpte_division\":null,\"duration_seconds\":1.500000,\"tempo_microseconds_per_quarter\":1000000,\"time_signature\":[6,8],\"tracks\":[{\"name\":null,\"notes\":0,\"events\":3,\"channels\":[]},{\"name\":\"drums\",\"notes\":1,\"events\":4,\"channels\":[9]}]}"
    );
    let text = json(&zemer(&["inspect"], &[&path]));
    assert!(text.contains("tempo: 60.00 beats per minute"), "{text}");
    assert!(text.contains("track 2: 1 notes, 4 events, drums"), "{text}");

    let mut bytes = fs::read(&path).unwrap();
    bytes.truncate(40);
    fs::write(&path, bytes).unwrap();
    let output = zemer(&["inspect", "--json"], &[&path]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid_data"));
}
