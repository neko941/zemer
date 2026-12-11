//! Optional decoding check over the external RFC 8251 Opus test vectors.
//!
//! Set `ZEMER_OPUS_TESTVECTORS` to the extracted `opus_newvectors` directory,
//! then run
//! `cargo test --release -p zemer-tests --test opus_rfc8251_decode -- --ignored --nocapture`.
//!
//! Each `.bit` record holds a big-endian packet length, the encoder's final
//! range coder state, and the packet. The check decodes every packet to
//! 48 kHz stereo and mono, compares the decoder's final range with the
//! encoder's, and measures the signal-to-noise ratio against the better of
//! the two stereo references, `.dec` and `m.dec`; mono output is measured
//! against their channel average. The SNR is this project's own measure, not the
//! RFC's `opus_compare` tool, so it is reported rather than used as a pass
//! threshold. Set `ZEMER_OPUS_DUMP` to a directory to also write each
//! vector's stereo and mono output as `vNNs.raw` and `vNNm.raw` (16-bit
//! little-endian), ready for the RFC's `opus_compare` tool. The corpus stays
//! outside the repository.

use std::{env, fs, path::Path};

use opus::{Mode, OpusPacket, OpusPacketDecoder};

struct Packet {
    bytes: Vec<u8>,
    final_range: u32,
}

fn read_vector(path: &Path) -> Vec<Packet> {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut packets = Vec::new();
    let mut cursor = 0;
    while cursor + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
        let final_range = u32::from_be_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap());
        let start = cursor + 8;
        let end = (start + len).min(bytes.len());
        packets.push(Packet {
            bytes: bytes[start..end].to_vec(),
            final_range,
        });
        cursor = end;
    }
    packets
}

fn read_pcm16(path: &Path) -> Vec<f64> {
    fs::read(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .chunks_exact(2)
        .map(|pair| f64::from(i16::from_le_bytes([pair[0], pair[1]])))
        .collect()
}

#[derive(Default)]
struct Outcome {
    packets: usize,
    silk: usize,
    hybrid: usize,
    celt: usize,
    lost: usize,
    range_checked: usize,
    range_matched: usize,
    failed: usize,
    pcm: Vec<f64>,
}

fn decode(packets: &[Packet], channels: usize) -> Outcome {
    let mut decoder = OpusPacketDecoder::new(channels).unwrap();
    let mut outcome = Outcome::default();
    let mut last_samples = 960;
    for packet in packets {
        outcome.packets += 1;
        let mut out = Vec::new();
        if packet.bytes.is_empty() {
            outcome.lost += 1;
            decoder.decode_lost(last_samples, &mut out);
        } else {
            if let Ok(parsed) = OpusPacket::parse(&packet.bytes) {
                match parsed.toc().mode() {
                    Mode::Silk => outcome.silk += 1,
                    Mode::Hybrid => outcome.hybrid += 1,
                    Mode::Celt => outcome.celt += 1,
                }
            }
            match decoder.decode(&packet.bytes, &mut out) {
                Ok(samples) => {
                    last_samples = samples;
                    outcome.range_checked += 1;
                    if decoder.final_range() == packet.final_range {
                        outcome.range_matched += 1;
                    }
                }
                Err(_) => {
                    outcome.failed += 1;
                    let samples = OpusPacket::parse(&packet.bytes)
                        .map(|parsed| parsed.duration_samples_48k())
                        .unwrap_or(last_samples);
                    decoder.decode_lost(samples, &mut out);
                }
            }
        }
        outcome.pcm.extend(out.iter().map(|&sample| {
            (f64::from(sample) * 32_768.0)
                .round()
                .clamp(-32_768.0, 32_767.0)
        }));
    }
    outcome
}

/// Averages a stereo reference to mono, as a mono decode of a stereo
/// stream is compared.
fn downmix(stereo: &[f64]) -> Vec<f64> {
    stereo
        .chunks_exact(2)
        .map(|pair| 0.5 * (pair[0] + pair[1]))
        .collect()
}

fn snr_db(reference: &[f64], decoded: &[f64]) -> f64 {
    let len = reference.len().min(decoded.len());
    let (mut signal, mut noise) = (0.0, 0.0);
    for (a, b) in reference[..len].iter().zip(&decoded[..len]) {
        signal += a * a;
        noise += (a - b) * (a - b);
    }
    if noise == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (signal / noise).log10()
    }
}

#[test]
#[ignore = "requires the external RFC 8251 corpus; see the module docs"]
fn rfc8251_vectors_decode_report() {
    let directory = env::var_os("ZEMER_OPUS_TESTVECTORS")
        .expect("set ZEMER_OPUS_TESTVECTORS to the extracted opus_newvectors directory");
    let directory = Path::new(&directory);
    println!("vector  packets  silk hybrid  celt lost  failed  range ok  snr stereo  snr mono");
    for vector in 1..=12 {
        let packets = read_vector(&directory.join(format!("testvector{vector:02}.bit")));
        let stereo = decode(&packets, 2);
        let mono = decode(&packets, 1);
        let reference = read_pcm16(&directory.join(format!("testvector{vector:02}.dec")));
        let reference_alt = read_pcm16(&directory.join(format!("testvector{vector:02}m.dec")));
        if let Some(dump) = env::var_os("ZEMER_OPUS_DUMP") {
            for (pcm, suffix) in [(&mono.pcm, "m"), (&stereo.pcm, "s")] {
                let bytes: Vec<u8> = pcm.iter().flat_map(|&v| (v as i16).to_le_bytes()).collect();
                let name = format!("v{vector:02}{suffix}.raw");
                fs::write(Path::new(&dump).join(name), bytes).unwrap();
            }
        }
        println!(
            "{vector:6} {:8} {:5} {:6} {:5} {:4} {:7} {:5}/{:<5} {:9.2} {:9.2}  len {}/{}",
            stereo.packets,
            stereo.silk,
            stereo.hybrid,
            stereo.celt,
            stereo.lost,
            stereo.failed,
            stereo.range_matched,
            stereo.range_checked,
            snr_db(&reference, &stereo.pcm).max(snr_db(&reference_alt, &stereo.pcm)),
            snr_db(&downmix(&reference), &mono.pcm)
                .max(snr_db(&downmix(&reference_alt), &mono.pcm)),
            stereo.pcm.len(),
            reference.len(),
        );
    }
}
