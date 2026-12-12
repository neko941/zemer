//! AAC in MP4/M4A files, checked against FFmpeg 6.1 output. The fixtures and
//! their provenance are described in `tests/fixtures/README.md`.

use std::{fs, io::Cursor, path::PathBuf};

use aac::Mp4AacDecoder;
use mp4::{AudioCodec, Mp4Reader};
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

fn decode(name: &str, chunk: usize) -> (Vec<f32>, Mp4AacDecoder<Cursor<Vec<u8>>>) {
    let mut decoder = Mp4AacDecoder::new(Cursor::new(fs::read(fixture(name)).unwrap())).unwrap();
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(chunk).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("AAC decodes to float32");
        };
        assert!(block.frames() <= chunk);
        pcm.extend_from_slice(samples);
    }
    assert_eq!(decoder.concealed_frames(), 0);
    (pcm, decoder)
}

fn max_difference(actual: &[f32], expected: &[f32]) -> f32 {
    actual
        .iter()
        .zip(expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn m4a_decodes_like_ffmpeg_and_trims_to_the_edit_list() {
    let expected = reference("lc-44k-stereo-m4a.f32");
    for chunk in [1_000, 4_096] {
        let (actual, decoder) = decode("lc-44k-stereo.m4a", chunk);
        let spec = decoder.spec();
        assert_eq!((spec.channels(), spec.sample_rate()), (2, 44_100));
        // 0.4 s at 44.1 kHz: the edit list removes the 1024 priming frames
        // and the padding of the last frame.
        assert_eq!(actual.len(), 17_640 * 2);
        assert_eq!(decoder.total_frames(), Some(17_640));
        let gapless = decoder.info().gapless.unwrap();
        assert_eq!(gapless.priming, 1024);
        // FFmpeg 6.1 removes the priming but keeps the final padding.
        assert!(expected.len() > actual.len());
        let worst = max_difference(&actual, &expected);
        assert!(worst < 5e-5, "largest difference {worst}");
    }
}

#[test]
fn m4a_tags_and_cover_art_become_metadata() {
    let (_, decoder) = decode("lc-44k-stereo.m4a", 4_096);
    let metadata = decoder.metadata();
    assert_eq!(metadata.values("TITLE"), ["Zemer M4A"]);
    assert_eq!(metadata.values("ARTIST"), ["Zemer Tests"]);
    assert_eq!(metadata.values("ALBUM"), ["Fixtures"]);
    assert_eq!(metadata.values("TRACKNUMBER"), ["2"]);
    assert_eq!(metadata.values("TRACKTOTAL"), ["5"]);
    assert_eq!(metadata.values("DATE"), ["2026"]);
    let pictures = metadata.pictures();
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].media_type(), "image/png");
    assert_eq!(pictures[0].picture_type(), 3);
    assert!(pictures[0].data().starts_with(b"\x89PNG"));
}

#[test]
fn fragmented_mp4_decodes_like_ffmpeg() {
    let expected = reference("lc-44k-stereo-fragmented-m4a.f32");
    let (actual, decoder) = decode("lc-44k-stereo-fragmented.m4a", 4_096);
    assert!(decoder.info().fragmented);
    assert_eq!(actual.len(), expected.len());
    let worst = max_difference(&actual, &expected);
    assert!(worst < 5e-5, "largest difference {worst}");
}

#[test]
fn reader_reports_the_track_and_its_samples() {
    let reader =
        Mp4Reader::new(Cursor::new(fs::read(fixture("lc-44k-stereo.m4a")).unwrap())).unwrap();
    assert_eq!(reader.tracks().len(), 1);
    let track = &reader.tracks()[0];
    assert_eq!(track.timescale, 44_100);
    assert_eq!((track.sample_rate, track.channels), (44_100, 2));
    let AudioCodec::Aac {
        object_type_indication,
        decoder_config,
    } = &track.codec
    else {
        panic!("the track is AAC");
    };
    assert_eq!(*object_type_indication, 0x40);
    // AAC-LC, 44.1 kHz, two channels.
    assert_eq!(decoder_config[..2], [0x12, 0x10]);
    assert_eq!(track.samples().len(), 19);
    let (last, rest) = track.samples().split_last().unwrap();
    assert!(rest.iter().all(|sample| sample.duration == 1024));
    // FFmpeg gives the final access unit only the duration still to play.
    assert!(last.duration < 1024);
}

#[test]
fn other_mp4_codecs_and_damaged_files_are_rejected() {
    let alac = fs::read(fixture("alac-44k-mono.m4a")).unwrap();
    let reader = Mp4Reader::new(Cursor::new(alac.clone())).unwrap();
    assert!(matches!(reader.tracks()[0].codec, AudioCodec::Alac(_)));
    assert!(matches!(
        Mp4AacDecoder::new(Cursor::new(alac)).err().unwrap(),
        AudioError::Unsupported(_)
    ));

    let m4a = fs::read(fixture("lc-44k-stereo.m4a")).unwrap();
    let moov = m4a.windows(4).position(|kind| kind == b"moov").unwrap();
    let truncated = m4a[..moov + 64].to_vec();
    assert!(Mp4AacDecoder::new(Cursor::new(truncated)).is_err());
    assert!(Mp4AacDecoder::new(Cursor::new(b"\0\0\0\x08junk".to_vec())).is_err());
    assert!(!mp4::sniff(b"RIFF\0\0\0\0WAVE"));
    assert!(mp4::sniff(&m4a[..8]));
}
