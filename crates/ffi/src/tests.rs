use std::ptr::{null, null_mut};

use super::*;

fn last_error() -> String {
    // SAFETY: the pointer is a valid string until the next failing call.
    unsafe { CStr::from_ptr(zemer_last_error()) }
        .to_str()
        .unwrap()
        .to_owned()
}

#[test]
fn filters_both_channels_from_silence() {
    let mut samples = [1.0, 0.0, 0.0, 4.0, 0.0, 0.0];
    let pole = [1.0, 0.0, 0.0, 1.0, -0.5, 0.0];
    // SAFETY: the pointers and lengths describe the arrays above.
    let status = unsafe { zemer_filter(samples.as_mut_ptr(), 2, 3, pole.as_ptr(), 1) };
    assert_eq!(status, 0);
    assert_eq!(samples, [1.0, 0.5, 0.25, 4.0, 2.0, 1.0]);
}

#[test]
fn refuses_null_pointers_and_bad_values_with_a_reason() {
    let mut result = 0.0;
    // SAFETY: null pointers are refused before use, and the rest is valid.
    unsafe {
        assert_eq!(zemer_loudness(null(), 2, 48_000, 48_000, &mut result), -1);
        assert_eq!(last_error(), "a pointer is null or misaligned");
        assert_eq!(
            zemer_loudness(null(), 2, usize::MAX, 48_000, &mut result),
            -1
        );
        assert_eq!(last_error(), "a length is too large");
        let short = [0.0; 10];
        assert_eq!(
            zemer_loudness(short.as_ptr(), 1, 10, 48_000, &mut result),
            -1
        );
        assert_eq!(last_error(), "loudness needs at least 400 ms of audio");
        assert_eq!(zemer_read_wav(null(), null_mut()), -1);
        assert_eq!(last_error(), "the path is null");
        assert_eq!(zemer_true_peak(null(), 1, 0, &mut result), 0);
        assert_eq!(result, f64::NEG_INFINITY);
        zemer_free_audio(null_mut());
        zemer_free_bytes(null_mut());
    }
}

#[test]
fn designs_resamples_and_convolves() {
    let mut sections = [0.0; 12];
    let mut count = 0;
    let samples = [1.0, 2.0, 3.0];
    let mut resampled = [0.0; 6];
    let mut convolved = [0.0; 4];
    // SAFETY: the pointers and lengths describe the arrays above.
    unsafe {
        let status = zemer_butterworth(
            2,
            2,
            500.0,
            2000.0,
            48_000.0,
            sections.as_mut_ptr(),
            2,
            &mut count,
        );
        assert_eq!((status, count), (0, 2));
        assert_eq!((sections[3], sections[9]), (1.0, 1.0));
        let mut gain = [0.0; 2];
        let status = zemer_frequency_response(
            sections.as_ptr(),
            2,
            &1000.0,
            1,
            48_000.0,
            gain.as_mut_ptr(),
        );
        assert_eq!(status, 0);
        assert!((gain[0].hypot(gain[1]) - 1.0).abs() < 1e-3);
        let up = zemer_resample(samples.as_ptr(), 3, 2, 1, resampled.as_mut_ptr(), 6);
        assert_eq!(up, 0);
        assert_eq!(
            zemer_resample(samples.as_ptr(), 3, 2, 1, resampled.as_mut_ptr(), 5),
            -1
        );
        let impulse = [0.0, 1.0];
        let status = zemer_convolve(
            samples.as_ptr(),
            3,
            impulse.as_ptr(),
            2,
            convolved.as_mut_ptr(),
            4,
        );
        assert_eq!((status, convolved), (0, [0.0, 1.0, 2.0, 3.0]));
    }
}

#[test]
fn wave_files_round_trip_and_bad_audio_leaves_the_old_file() {
    let file = std::env::temp_dir().join(format!("zemer-ffi-é-{}.wav", std::process::id()));
    let path = CString::new(file.to_str().unwrap()).unwrap();
    let samples = [0.0, 0.5, -1.0, 0.25, -0.25, 1.0];
    let mut audio = ZemerAudio {
        samples: null_mut(),
        channels: 0,
        frames: 0,
        sample_rate: 0,
    };
    // SAFETY: the pointers and lengths describe the values above.
    unsafe {
        let status = zemer_write_wav(path.as_ptr(), samples.as_ptr(), 2, 3, 44_100, 24);
        assert_eq!(status, 0, "{}", last_error());
        let status = zemer_write_wav(path.as_ptr(), [2.0].as_ptr(), 1, 1, 44_100, 24);
        assert_eq!(status, -1);
        assert_eq!(zemer_read_wav(path.as_ptr(), &mut audio), 0);
        assert_eq!(
            (audio.channels, audio.frames, audio.sample_rate),
            (2, 3, 44_100)
        );
        let read = slice::from_raw_parts(audio.samples, 6).to_vec();
        for (got, want) in read.iter().zip(samples) {
            assert!((got - want).abs() < 2e-7);
        }
        zemer_free_audio(&mut audio);
        zemer_free_audio(&mut audio);
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
fn midi_files_cross_the_boundary_both_ways() {
    let mut file = b"MThd\x00\x00\x00\x06\x00\x01\x00\x01\x00\x60MTrk\x00\x00\x00\x13".to_vec();
    file.extend([0, 0xff, 3, 1, b'x', 0, 0x90, 60, 64, 96, 60, 0, 0, 0xc0, 5]);
    file.extend([0, 0xff, 0x2f, 0]);
    let mut events = ZemerBytes {
        data: null_mut(),
        length: 0,
    };
    let mut back = ZemerBytes {
        data: null_mut(),
        length: 0,
    };
    // SAFETY: the pointers and lengths describe the values above.
    unsafe {
        assert_eq!(zemer_midi_decode(file.as_ptr(), file.len(), &mut events), 0);
        let list = slice::from_raw_parts(events.data, events.length);
        assert_eq!(list[..8], [1, 0, 0x60, 0, 1, 0, 0, 0]);
        assert_eq!(zemer_midi_encode(events.data, events.length, &mut back), 0);
        assert_eq!(slice::from_raw_parts(back.data, back.length), file);
        assert_eq!(zemer_midi_encode(events.data, 9, &mut back), -1);
        zemer_free_bytes(&mut events);
        zemer_free_bytes(&mut back);
    }
}
