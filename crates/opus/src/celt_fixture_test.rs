//! Compares CELT-only Ogg Opus decoding with reference PCM supplied through
//! `ZEMER_OPUS_CELT_FIXTURE` (an `.opus` file) and `ZEMER_OPUS_CELT_REFERENCE`
//! (interleaved little-endian f32 output of a reference decoder, pre-skip
//! already removed).

use std::fs::File;
use std::io::BufReader;

use crate::celt::CeltDecoder;
use crate::ec::EcDecoder;
use crate::{Mode, OpusPacket, OpusStreamReader};

#[test]
#[ignore = "needs ZEMER_OPUS_CELT_FIXTURE and ZEMER_OPUS_CELT_REFERENCE"]
fn celt_only_stream_matches_reference_pcm() {
    let fixture = std::env::var("ZEMER_OPUS_CELT_FIXTURE").expect("fixture path");
    let reference = std::env::var("ZEMER_OPUS_CELT_REFERENCE").expect("reference path");
    let mut reader = OpusStreamReader::new(BufReader::new(File::open(fixture).unwrap())).unwrap();
    let channels = usize::from(reader.head().channels);
    let pre_skip = usize::from(reader.head().pre_skip);
    let mut decoder = CeltDecoder::new(channels);
    let mut pcm = Vec::new();
    let mut log = Vec::new();
    while let Some(audio) = reader.next_audio_packet().unwrap() {
        let packet = OpusPacket::parse(&audio.packet.bytes).unwrap();
        assert_eq!(packet.toc().mode(), Mode::Celt);
        let size = usize::from(packet.toc().frame_samples_48k);
        decoder.set_end_band(usize::from(packet.toc().celt_end_band().unwrap()));
        let stream_channels = if packet.toc().stereo { 2 } else { 1 };
        for frame in packet.frames() {
            log.push((
                pcm.len() / channels,
                packet.toc().configuration,
                stream_channels,
                frame.len(),
            ));
            let mut out = vec![0.0; size * channels];
            let mut dec = EcDecoder::new(frame);
            decoder.decode(&mut dec, frame.len(), size, stream_channels, &mut out);
            pcm.extend_from_slice(&out);
            if std::env::var_os("ZEMER_OPUS_RANGES").is_some() {
                eprintln!("RANGE {} {}", log.len() - 1, decoder.final_range());
            }
        }
    }
    if let Some(path) = std::env::var_os("ZEMER_OPUS_DUMP") {
        let raw: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, raw).unwrap();
    }
    let bytes = std::fs::read(reference).unwrap();
    let expected: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let decoded = &pcm[pre_skip * channels..];
    let len = expected.len().min(decoded.len());
    let mut signal = 0.0_f64;
    let mut noise = 0.0_f64;
    let mut worst = 0.0_f32;
    for (a, b) in decoded[..len].iter().zip(&expected[..len]) {
        signal += f64::from(*b) * f64::from(*b);
        noise += f64::from(a - b) * f64::from(a - b);
        worst = worst.max((a - b).abs());
    }
    if let Some(bad) = decoded[..len]
        .iter()
        .zip(&expected[..len])
        .position(|(a, b)| (a - b).abs() > 1e-3)
    {
        let at = bad / channels + pre_skip;
        let idx = log.iter().rposition(|entry| entry.0 <= at).unwrap();
        eprintln!(
            "first divergence at sample {at}, frame {:?}, previous {:?}, next {:?}",
            log[idx],
            log.get(idx.wrapping_sub(1)),
            log.get(idx + 1)
        );
    }
    if std::env::var_os("ZEMER_OPUS_FRAME_ERRORS").is_some() {
        for entry in &log {
            let a = (entry.0.saturating_sub(pre_skip)) * channels;
            let size = [120, 240, 480, 960][usize::from(entry.1 & 3)] * channels;
            let b = (a + size).min(len);
            if a >= b {
                continue;
            }
            let err = decoded[a..b]
                .iter()
                .zip(&expected[a..b])
                .map(|(x, y)| (x - y).abs())
                .fold(0.0_f32, f32::max);
            if err > 1e-3 {
                eprintln!("frame at {} len {} err {err}", entry.0, entry.3);
            }
        }
    }
    let snr = 10.0 * (signal / noise.max(1e-30)).log10();
    eprintln!("samples {len}, snr {snr:.2} dB, worst {worst:e}");
    for probe in [0, 100, 1000, 10_000] {
        if probe + 4 < len {
            eprintln!(
                "{probe}: got {:?} want {:?}",
                &decoded[probe..probe + 4],
                &expected[probe..probe + 4]
            );
        }
    }
    assert!(snr > 60.0, "snr {snr:.2} dB");
}
