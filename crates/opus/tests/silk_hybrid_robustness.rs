//! SILK and hybrid packets built from pseudo-random payloads must decode,
//! or be rejected, without panicking, and concealment must follow them.

use opus::OpusPacketDecoder;

fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

#[test]
fn random_silk_and_hybrid_packets_do_not_panic() {
    let mut state = 0x5eed_u64;
    for channels in 1..=2 {
        let mut decoder = OpusPacketDecoder::new(channels).unwrap();
        for round in 0..4_000 {
            // Configurations 0-11 are SILK-only, 12-15 hybrid; mix in CELT
            // (16-31) so mode transitions are exercised too.
            let config = (next(&mut state) % 32) as u8;
            let stereo = u8::from(next(&mut state) % 2 == 1);
            let code = (next(&mut state) % 2) as u8;
            let len = 2 + (next(&mut state) % 160) as usize;
            let mut packet = vec![(config << 3) | (stereo << 2) | code];
            for _ in 1..len {
                packet.push(next(&mut state) as u8);
            }
            if code == 1 && packet.len() % 2 == 0 {
                packet.pop();
            }
            let mut out = Vec::new();
            match decoder.decode(&packet, &mut out) {
                Ok(samples) => assert_eq!(out.len(), samples * channels),
                Err(_) => assert!(out.is_empty()),
            }
            assert!(out.iter().all(|sample| sample.is_finite()));
            if round % 7 == 0 {
                let mut lost = Vec::new();
                decoder.decode_lost(960, &mut lost);
                assert!(lost.iter().all(|sample| sample.is_finite()));
            }
        }
    }
}
