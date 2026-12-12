//! AAC-LC decoding checked against FFmpeg 6.1 output. The fixtures and their
//! provenance are described in `tests/fixtures/README.md`.

use std::{fs, io::Cursor, path::PathBuf};

use aac::{AacDecoder, AacFrameDecoder};
use zemer_core::{AudioDecoder, AudioError, Samples};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/aac")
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
    let mut decoder = AacDecoder::new(Cursor::new(bytes)).unwrap();
    let spec = decoder.spec();
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(chunk).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("AAC decodes to float32");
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

/// Splits an ADTS stream without leading tags into its frames.
fn adts_frames(bytes: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    let mut pos = 0;
    while pos + 7 <= bytes.len() {
        assert_eq!((bytes[pos], bytes[pos + 1] & 0xf6), (0xff, 0xf0));
        let len = (usize::from(bytes[pos + 3] & 0x03) << 11)
            | (usize::from(bytes[pos + 4]) << 3)
            | usize::from(bytes[pos + 5] >> 5);
        frames.push(&bytes[pos..pos + len]);
        pos += len;
    }
    assert_eq!(pos, bytes.len());
    frames
}

#[test]
fn decodes_adts_like_ffmpeg() {
    let cases = [
        ("lc-44k-stereo.aac", 2, 44_100),
        ("lc-22k-mono.aac", 1, 22_050),
        ("lc-48k-stereo.aac", 2, 48_000),
    ];
    for (name, channels, rate) in cases {
        let expected = reference(&name.replace(".aac", ".f32"));
        for chunk in [1_000, 4_096] {
            let (actual, decoded_channels, decoded_rate) =
                decode_bytes(fs::read(fixture(name)).unwrap(), chunk);
            assert_eq!((decoded_channels, decoded_rate), (channels, rate), "{name}");
            assert_eq!(actual.len(), expected.len(), "{name}: decoded length");
            let worst = max_difference(&actual, &expected);
            assert!(worst < 5e-5, "{name}: largest difference {worst}");
        }
    }
}

#[test]
fn reads_id3v2_text_and_adts_header_fields() {
    let file = fs::File::open(fixture("lc-44k-stereo.aac")).unwrap();
    let decoder = AacDecoder::new(file).unwrap();
    assert_eq!(decoder.metadata().values("TITLE"), ["Zemer test tone"]);
    assert_eq!(decoder.metadata().values("ARTIST"), ["Zemer"]);
    let info = decoder.info();
    assert_eq!(
        (
            info.mpeg_version,
            info.object_type,
            info.sample_rate,
            info.channels
        ),
        (4, 2, 44_100, 2)
    );
    assert!(!info.has_crc);
}

#[test]
fn accepts_crc_protected_mpeg2_headers() {
    let original = fs::read(fixture("lc-22k-mono.aac")).unwrap();
    let mut rewritten = Vec::new();
    for frame in adts_frames(&original) {
        let len = frame.len() + 2;
        let mut header = frame[..7].to_vec();
        // MPEG-2 identifier, CRC present, frame length two bytes longer.
        header[1] = (header[1] | 0x08) & !0x01;
        header[3] = (header[3] & !0x03) | (len >> 11) as u8;
        header[4] = (len >> 3) as u8;
        header[5] = (header[5] & 0x1f) | ((len as u8 & 0x07) << 5);
        rewritten.extend_from_slice(&header);
        rewritten.extend_from_slice(&[0x12, 0x34]);
        rewritten.extend_from_slice(&frame[7..]);
    }
    let decoder = AacDecoder::new(Cursor::new(rewritten.clone())).unwrap();
    assert_eq!(decoder.info().mpeg_version, 2);
    assert!(decoder.info().has_crc);
    let (expected, _, _) = decode_bytes(original, 4_096);
    let (actual, _, _) = decode_bytes(rewritten, 4_096);
    assert_eq!(actual, expected);
}

#[test]
fn raw_frames_with_an_audio_specific_config_match_adts() {
    let bytes = fs::read(fixture("lc-48k-stereo.aac")).unwrap();
    // AAC-LC (object type 2), 48 kHz (index 3), two channels.
    let mut decoder = AacFrameDecoder::from_audio_specific_config(&[0x11, 0x90]).unwrap();
    assert_eq!(
        (decoder.spec().sample_rate(), decoder.spec().channels()),
        (48_000, 2)
    );
    let mut actual = Vec::new();
    for frame in adts_frames(&bytes) {
        let block = decoder.decode(&frame[7..]).unwrap();
        assert_eq!(block.frames(), 1_024);
        let Samples::F32(samples) = block.samples() else {
            panic!("AAC decodes to float32");
        };
        actual.extend_from_slice(samples);
    }
    let (expected, _, _) = decode_bytes(bytes, 4_096);
    assert_eq!(actual, expected);
}

#[test]
fn skips_leading_junk_and_drops_a_truncated_final_frame() {
    let original = fs::read(fixture("lc-48k-stereo.aac")).unwrap();
    let frames = adts_frames(&original);
    let mut bytes = b"not audio \xff\xf1 junk".to_vec();
    bytes.extend_from_slice(&original);
    let last = frames.last().unwrap().len();
    bytes.truncate(bytes.len() - last / 2);
    let (actual, _, _) = decode_bytes(bytes, 4_096);
    let expected = reference("lc-48k-stereo.f32");
    let kept = (frames.len() - 1) * 1_024 * 2;
    assert_eq!(actual.len(), kept);
    assert!(max_difference(&actual, &expected[..kept]) < 5e-5);
}

#[test]
fn rejects_input_without_adts_frames_and_other_profiles() {
    assert!(matches!(
        AacDecoder::new(Cursor::new(vec![0u8; 4096])),
        Err(AudioError::InvalidFormat(_))
    ));
    let mut main_profile = fs::read(fixture("lc-48k-stereo.aac")).unwrap();
    let positions: Vec<usize> = {
        let mut pos = 0;
        adts_frames(&main_profile)
            .iter()
            .map(|frame| {
                let start = pos;
                pos += frame.len();
                start
            })
            .collect()
    };
    for pos in positions {
        main_profile[pos + 2] &= 0x3f;
    }
    assert!(matches!(
        AacDecoder::new(Cursor::new(main_profile)),
        Err(AudioError::Unsupported(_))
    ));
}
