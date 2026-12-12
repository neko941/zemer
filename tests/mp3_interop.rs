//! MPEG audio decoding checked against FFmpeg 6.1 output. The fixtures and
//! their provenance are described in `tests/fixtures/README.md`.

use std::{fs, io::Cursor, path::PathBuf};

use mp3::Mp3Decoder;
use zemer_core::{AudioDecoder, Samples};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mp3")
        .join(name)
}

fn reference(name: &str) -> Vec<f32> {
    fs::read(fixture(name))
        .unwrap()
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect()
}

fn decode_bytes(bytes: Vec<u8>, chunk: usize) -> (Vec<f32>, u16, u32) {
    let mut decoder = Mp3Decoder::new(Cursor::new(bytes)).unwrap();
    let spec = decoder.spec();
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(chunk).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("MPEG audio decodes to float32");
        };
        assert!(block.frames() <= chunk);
        pcm.extend_from_slice(samples);
    }
    assert_eq!(decoder.concealed_frames(), 0);
    (pcm, spec.channels(), spec.sample_rate())
}

fn max_difference(actual: &[f32], expected: &[f32]) -> f32 {
    actual
        .iter()
        .zip(expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn decodes_every_layer_and_version_like_ffmpeg() {
    let cases = [
        ("lame-cbr-44k-stereo.mp3", 2, 44_100, 1e-5),
        ("mpeg2-22k-mono.mp3", 1, 22_050, 1e-5),
        ("mpeg25-8k-mono.mp3", 1, 8_000, 1e-5),
        ("shine-32k-stereo-noxing.mp3", 2, 32_000, 1e-5),
        // FFmpeg's layer 2 decoder is fixed-point.
        ("layer2-48k-stereo.mp2", 2, 48_000, 1e-4),
    ];
    for (name, channels, rate, tolerance) in cases {
        let expected = reference(&name.replace(".mp3", ".f32").replace(".mp2", ".f32"));
        for chunk in [1_000, 4_096] {
            let (actual, decoded_channels, decoded_rate) =
                decode_bytes(fs::read(fixture(name)).unwrap(), chunk);
            assert_eq!((decoded_channels, decoded_rate), (channels, rate), "{name}");
            assert_eq!(actual.len(), expected.len(), "{name}: decoded length");
            let worst = max_difference(&actual, &expected);
            assert!(worst < tolerance, "{name}: largest difference {worst}");
        }
    }
}

#[test]
fn reads_id3v2_text_and_lame_gapless_fields() {
    let file = fs::File::open(fixture("lame-cbr-44k-stereo.mp3")).unwrap();
    let decoder = Mp3Decoder::new(file).unwrap();
    assert_eq!(decoder.metadata().values("TITLE"), ["Zemer test tone"]);
    assert_eq!(decoder.metadata().values("ARTIST"), ["Zemer"]);
    let info = decoder.info();
    assert_eq!((info.version, info.layer), ("1", 3));
    assert!(info.has_xing_tag);
    assert_eq!(info.encoder_delay, 1105);
    assert_eq!(info.total_frames, Some(17_640));
    assert!(
        info.encoder
            .as_deref()
            .is_some_and(|name| name.starts_with("Lavc"))
    );
}

#[test]
fn skips_leading_junk_and_stops_at_a_truncated_final_frame() {
    let original = fs::read(fixture("mpeg2-22k-mono.mp3")).unwrap();
    let expected = reference("mpeg2-22k-mono.f32");

    let mut state = 0x1234_5678_u32;
    let mut junk: Vec<u8> = (0..3_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state & 0x7f) as u8
        })
        .collect();
    junk.extend_from_slice(&original);
    let (actual, _, _) = decode_bytes(junk, 4_096);
    assert_eq!(actual.len(), expected.len());
    assert!(max_difference(&actual, &expected) < 1e-5);

    let truncated = original[..original.len() - 50].to_vec();
    let (actual, _, _) = decode_bytes(truncated, 4_096);
    assert!(actual.len() < expected.len());
    assert!(actual.len() > expected.len() / 2);
    assert!(max_difference(&actual, &expected[..actual.len()]) < 1e-5);
}

#[test]
fn rejects_input_without_mpeg_audio_frames() {
    assert!(Mp3Decoder::new(Cursor::new(vec![0u8; 10_000])).is_err());
    assert!(Mp3Decoder::new(Cursor::new(b"RIFF\0\0\0\0WAVE".to_vec())).is_err());
}
