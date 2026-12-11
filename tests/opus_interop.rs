//! Ogg Opus decoding checked against libopus output. The fixtures and their
//! provenance are described in `tests/fixtures/README.md`.

use std::{
    fs,
    fs::File,
    io::{BufReader, Cursor},
    path::PathBuf,
};

use ogg::{NO_GRANULE_POSITION, OggPacketReader, OggPacketWriter};

use opus::{OpusDecoder, OpusPacketDecoder, OpusStreamReader};
use zemer_core::{AudioDecoder, Samples};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/opus")
        .join(name)
}

fn reference_pcm(name: &str) -> Vec<f32> {
    fs::read(fixture(&format!("{name}.f32")))
        .unwrap()
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect()
}

fn reference_ranges(name: &str) -> Vec<u32> {
    fs::read_to_string(fixture(&format!("{name}.ranges")))
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}

fn decode(name: &str, chunk: usize) -> (Vec<f32>, u16, Option<u32>) {
    let file = File::open(fixture(&format!("{name}.opus"))).unwrap();
    let mut decoder = OpusDecoder::new(BufReader::new(file)).unwrap();
    let spec = decoder.spec();
    assert_eq!(spec.sample_rate(), 48_000);
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(chunk).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("Opus decodes to float32");
        };
        assert!(block.frames() <= chunk);
        pcm.extend_from_slice(samples);
    }
    (pcm, spec.channels(), spec.speaker_mask())
}

fn assert_matches_reference(name: &str, channels: u16) {
    let expected = reference_pcm(name);
    for chunk in [1_000, 4_096] {
        let (actual, decoded_channels, _) = decode(name, chunk);
        assert_eq!(decoded_channels, channels);
        assert_eq!(actual.len(), expected.len(), "{name}: decoded length");
        let worst = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(worst < 1e-5, "{name}: largest sample error {worst}");
    }
}

fn assert_final_ranges(name: &str) {
    let file = File::open(fixture(&format!("{name}.opus"))).unwrap();
    let mut stream = OpusStreamReader::new(BufReader::new(file)).unwrap();
    let mut decoder = OpusPacketDecoder::new(usize::from(stream.head().channels)).unwrap();
    let mut ranges = Vec::new();
    let mut pcm = Vec::new();
    while let Some(audio) = stream.next_audio_packet().unwrap() {
        pcm.clear();
        decoder.decode(&audio.packet.bytes, &mut pcm).unwrap();
        ranges.push(decoder.final_range());
    }
    assert_eq!(ranges, reference_ranges(name), "{name}: final ranges");
}

#[test]
fn celt_mono_20ms_matches_libopus() {
    assert_final_ranges("opus-celt-mono-20ms");
    assert_matches_reference("opus-celt-mono-20ms", 1);
}

#[test]
fn celt_stereo_2_5ms_matches_libopus() {
    assert_final_ranges("opus-celt-stereo-2_5ms");
    assert_matches_reference("opus-celt-stereo-2_5ms", 2);
}

#[test]
fn celt_5_1_multistream_matches_libopus_in_wave_order() {
    assert_matches_reference("opus-celt-5_1-20ms", 6);
    let (_, _, mask) = decode("opus-celt-5_1-20ms", 4_096);
    assert_eq!(mask, Some(0x3F));
}

#[test]
fn end_trimming_follows_the_final_granule_position() {
    // The mono fixture was encoded from 0.51 s of audio, which is not a
    // whole number of 20 ms packets.
    let (pcm, _, _) = decode("opus-celt-mono-20ms", 4_096);
    assert_eq!(pcm.len(), 24_480);
}

#[test]
fn output_gain_scales_the_decoded_signal() {
    let name = "opus-celt-stereo-2_5ms";
    let mut reader = OggPacketReader::new(File::open(fixture(&format!("{name}.opus"))).unwrap());
    let mut writer = OggPacketWriter::new(Vec::new(), 0x5a45_4d45);
    let mut first = true;
    while let Some((mut packet, owns_granule)) = reader.next_packet_with_granule().unwrap() {
        if first {
            // -6 dB in Q7.8.
            packet.bytes[16..18].copy_from_slice(&(-1_536_i16).to_le_bytes());
            first = false;
        }
        let granule = if owns_granule {
            packet.page_granule_position
        } else {
            NO_GRANULE_POSITION
        };
        writer.write_packet(&packet.bytes, granule).unwrap();
    }
    writer.finish().unwrap();
    let bytes = writer.into_inner();

    let mut decoder = OpusDecoder::new(Cursor::new(bytes)).unwrap();
    let mut pcm = Vec::new();
    while let Some(block) = decoder.read_frames(4_096).unwrap() {
        let Samples::F32(samples) = block.samples() else {
            panic!("Opus decodes to float32");
        };
        pcm.extend_from_slice(samples);
    }
    let expected = reference_pcm(name);
    assert_eq!(pcm.len(), expected.len());
    let factor = 10_f32.powf(-6.0 / 20.0);
    for (actual, reference) in pcm.iter().zip(&expected) {
        assert!((actual - reference * factor).abs() < 1e-5);
    }
}
