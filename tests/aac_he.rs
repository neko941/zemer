//! HE-AAC (SBR and parametric stereo) and multichannel AAC, checked against
//! FFmpeg 6.1 output. The fixtures and their provenance are described in
//! `tests/fixtures/README.md`.

use std::{fs, fs::File, io::Cursor, path::PathBuf};

use aac::{AacDecoder, AacFrameDecoder, Mp4AacDecoder};
use zemer_core::{AudioDecoder, Samples};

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

fn decode_all(decoder: &mut dyn AudioDecoder) -> Vec<f32> {
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(1000).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("AAC decodes to float32");
        };
        pcm.extend_from_slice(samples);
    }
    pcm
}

/// The signal-to-error ratio of `actual` against `expected`, in decibels.
fn snr(actual: &[f32], expected: &[f32]) -> f64 {
    assert_eq!(actual.len(), expected.len());
    let (signal, error) = actual
        .iter()
        .zip(expected)
        .fold((0.0, 0.0), |(s, e), (a, b)| {
            let (a, b) = (f64::from(*a), f64::from(*b));
            (s + b * b, e + (a - b) * (a - b))
        });
    10.0 * (signal / error.max(1e-30)).log10()
}

fn decode_adts(name: &str) -> (AacDecoder<File>, Vec<f32>) {
    let mut decoder = AacDecoder::new(File::open(fixture(name)).unwrap()).unwrap();
    let pcm = decode_all(&mut decoder);
    assert_eq!(decoder.concealed_frames(), 0, "{name}");
    (decoder, pcm)
}

#[test]
fn decodes_he_aac_with_implicit_sbr_like_ffmpeg() {
    let (decoder, pcm) = decode_adts("he-44k-stereo.aac");
    // ADTS signals the 22.05 kHz AAC-LC core; the SBR data doubles the rate.
    assert_eq!(decoder.info().sample_rate, 22_050);
    assert!(decoder.sbr());
    assert!(!decoder.parametric_stereo());
    let spec = decoder.spec();
    assert_eq!((spec.sample_rate(), spec.channels()), (44_100, 2));
    assert_eq!(spec.speaker_mask(), Some(0x3));
    let expected = reference("he-44k-stereo.f32");
    assert!(snr(&pcm, &expected) > 90.0, "{}", snr(&pcm, &expected));
}

#[test]
fn decodes_he_aac_v2_parametric_stereo_like_ffmpeg() {
    let (decoder, pcm) = decode_adts("hev2-44k-stereo.aac");
    // A mono core with PS data gives two channels.
    assert_eq!(decoder.info().channels, 1);
    assert!(decoder.sbr());
    assert!(decoder.parametric_stereo());
    let spec = decoder.spec();
    assert_eq!((spec.sample_rate(), spec.channels()), (44_100, 2));
    let expected = reference("hev2-44k-stereo.f32");
    // The left channel matches FFmpeg closely; FFmpeg's phase parameters
    // differ slightly in the right, below -45 dB.
    assert!(snr(&pcm, &expected) > 45.0, "{}", snr(&pcm, &expected));
    let left: Vec<f32> = pcm.iter().step_by(2).copied().collect();
    let expected_left: Vec<f32> = expected.iter().step_by(2).copied().collect();
    assert!(snr(&left, &expected_left) > 90.0);
}

#[test]
fn mono_he_aac_without_signalling_decodes_to_two_channels() {
    // Where nothing says that the stream carries no PS data, a mono stream
    // with SBR is decoded as HE-AAC v2 would be, as FFmpeg does: the mono
    // signal in both channels.
    let (decoder, pcm) = decode_adts("he-44k-mono.aac");
    assert!(decoder.sbr());
    assert!(decoder.parametric_stereo());
    assert_eq!(decoder.spec().channels(), 2);
    for frame in pcm.chunks_exact(2) {
        assert_eq!(frame[0], frame[1]);
    }
    let expected = reference("he-44k-mono.f32");
    assert!(snr(&pcm, &expected) > 70.0, "{}", snr(&pcm, &expected));
}

#[test]
fn decodes_5_1_in_wave_channel_order() {
    let (decoder, pcm) = decode_adts("lc-48k-5.1.aac");
    assert!(!decoder.sbr());
    let spec = decoder.spec();
    assert_eq!((spec.sample_rate(), spec.channels()), (48_000, 6));
    // FL FR FC LFE SL SR.
    assert_eq!(spec.speaker_mask(), Some(0x60F));
    let expected = reference("lc-48k-5.1.f32");
    assert!(snr(&pcm, &expected) > 110.0, "{}", snr(&pcm, &expected));
    // Each channel carries its own tone, so a swapped channel would show.
    for channel in 0..6 {
        let actual: Vec<f32> = pcm.iter().skip(channel).step_by(6).copied().collect();
        let wanted: Vec<f32> = expected.iter().skip(channel).step_by(6).copied().collect();
        assert!(snr(&actual, &wanted) > 100.0, "channel {channel}");
    }
}

#[test]
fn decodes_explicitly_signalled_he_aac_v2_in_mp4() {
    let mut decoder =
        Mp4AacDecoder::new(File::open(fixture("hev2-44k-stereo-explicit.m4a")).unwrap()).unwrap();
    // Hierarchical signalling: audio object type 29 over a 22.05 kHz core.
    assert_eq!(decoder.info().decoder_config, [0xeb, 0x8a, 0x08, 0x00]);
    assert!(decoder.sbr());
    assert!(decoder.parametric_stereo());
    let spec = decoder.spec();
    assert_eq!((spec.sample_rate(), spec.channels()), (44_100, 2));
    let pcm = decode_all(&mut decoder);
    assert_eq!(decoder.concealed_frames(), 0);
    let expected = reference("hev2-44k-stereo-explicit.f32");
    assert!(snr(&pcm, &expected) > 45.0, "{}", snr(&pcm, &expected));
}

#[test]
fn frame_decoder_knows_explicit_sbr_before_decoding() {
    // AOT 5 (SBR), core at 22.05 kHz, stereo, extension rate 44.1 kHz.
    let decoder = AacFrameDecoder::from_audio_specific_config(&[0x2b, 0x92, 0x08, 0x00]).unwrap();
    assert!(decoder.sbr());
    assert_eq!(decoder.core_sample_rate(), 22_050);
    assert_eq!(decoder.spec().sample_rate(), 44_100);
    assert_eq!(decoder.frames_per_packet(), 2048);

    // Backward compatible signalling that SBR is absent: AAC-LC at 44.1 kHz
    // stereo, then the SBR sync extension with sbrPresentFlag 0.
    let decoder =
        AacFrameDecoder::from_audio_specific_config(&[0x12, 0x10, 0x56, 0xe5, 0x00]).unwrap();
    assert!(!decoder.sbr());
    assert_eq!(decoder.spec().sample_rate(), 44_100);
    assert_eq!(decoder.frames_per_packet(), 1024);
}

#[test]
fn frame_decoder_finds_implicit_sbr_in_the_first_frame() {
    let bytes = fs::read(fixture("he-44k-stereo.aac")).unwrap();
    // AAC-LC, 22.05 kHz, stereo: what a container that does not signal SBR
    // gives.
    let mut decoder = AacFrameDecoder::from_audio_specific_config(&[0x13, 0x90]).unwrap();
    assert_eq!(decoder.spec().sample_rate(), 22_050);
    let frame_len = (usize::from(bytes[3] & 0x03) << 11)
        | (usize::from(bytes[4]) << 3)
        | usize::from(bytes[5] >> 5);
    let header_len = if bytes[1] & 0x01 != 0 { 7 } else { 9 };
    let block = decoder.decode(&bytes[header_len..frame_len]).unwrap();
    assert!(decoder.sbr());
    assert_eq!(decoder.spec().sample_rate(), 44_100);
    assert_eq!(block.frames(), 2048);
    assert_eq!(block.spec().sample_rate(), 44_100);
}

#[test]
fn concealment_keeps_the_sbr_frame_length() {
    // A corrupted frame in the middle of an HE-AAC stream is replaced by
    // 2048 silent frames, so the stream keeps its length.
    let mut bytes = fs::read(fixture("he-44k-stereo.aac")).unwrap();
    let (_, clean) = decode_adts("he-44k-stereo.aac");
    let mut pos = 0;
    for _ in 0..5 {
        pos += (usize::from(bytes[pos + 3] & 0x03) << 11)
            | (usize::from(bytes[pos + 4]) << 3)
            | usize::from(bytes[pos + 5] >> 5);
    }
    let len = (usize::from(bytes[pos + 3] & 0x03) << 11)
        | (usize::from(bytes[pos + 4]) << 3)
        | usize::from(bytes[pos + 5] >> 5);
    assert!(len > 8);
    // The first element becomes a coupling channel element, which the
    // decoder does not decode.
    bytes[pos + 7] = 0x40;
    let mut decoder = AacDecoder::new(Cursor::new(bytes)).unwrap();
    let pcm = decode_all(&mut decoder);
    assert!(decoder.concealed_frames() >= 1);
    assert_eq!(pcm.len(), clean.len());
}
