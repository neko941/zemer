use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use wav::WavDecoder;
use zemer_core::{AudioDecoder, Samples};

static NEXT_PATH: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "zemer-bincue-{}-{}-{name}",
        std::process::id(),
        NEXT_PATH.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn zemer(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_zemer_test_cli"))
        .args(args)
        .output()
        .unwrap()
}

fn bcd(value: u64) -> u8 {
    (((value / 10) << 4) | (value % 10)) as u8
}

/// A Mode 1 sector: sync, BCD address (with the 150-sector offset), mode
/// byte and 2048 bytes of user data. EDC and ECC are left as zero; the
/// extractor does not read them.
fn mode1_sector(lba: u64, user: &[u8]) -> Vec<u8> {
    let mut sector = vec![0_u8; 2352];
    sector[1..11].fill(0xFF);
    let address = lba + 150;
    sector[12] = bcd(address / 75 / 60);
    sector[13] = bcd(address / 75 % 60);
    sector[14] = bcd(address % 75);
    sector[15] = 1;
    sector[16..2064].copy_from_slice(user);
    sector
}

fn user_data(sector: u64) -> Vec<u8> {
    (0..2048)
        .map(|byte| (byte as u64 * 31 + sector * 7) as u8)
        .collect()
}

fn audio_samples(count: usize, seed: i32) -> Vec<i16> {
    (0..count)
        .map(|index| ((index as i32 * 97 + seed * 1_003) % 65_536 - 32_768) as i16)
        .collect()
}

fn wav_samples(path: &Path) -> Vec<i16> {
    let mut decoder = WavDecoder::new(fs::File::open(path).unwrap()).unwrap();
    assert_eq!(decoder.spec().sample_rate(), 44_100);
    assert_eq!(decoder.spec().channels(), 2);
    let mut samples = Vec::new();
    while let Some(block) = decoder.read_frames(4096).unwrap() {
        let Samples::I16(values) = block.samples() else {
            panic!("expected 16-bit samples");
        };
        samples.extend_from_slice(values);
    }
    samples
}

#[test]
fn inspects_and_extracts_a_mixed_mode_image() {
    let dir = temp_dir("mixed");
    let mut image = Vec::new();
    for sector in 0..20 {
        image.extend(mode1_sector(sector, &user_data(sector)));
    }
    let track2 = audio_samples(20 * 588 * 2, 2);
    let track3 = audio_samples(10 * 588 * 2, 3);
    image.extend(track2.iter().flat_map(|sample| sample.to_le_bytes()));
    image.extend(track3.iter().flat_map(|sample| sample.to_le_bytes()));
    fs::write(dir.join("disc.bin"), &image).unwrap();
    let track4 = audio_samples(5 * 588 * 2, 4);
    fs::write(
        dir.join("extra.bin"),
        track4
            .iter()
            .flat_map(|sample| sample.to_be_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(
        dir.join("disc.cue"),
        "TITLE \"Mixed\"\r\nFILE \"disc.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Song\"\r\n    FLAGS DCP\r\n    INDEX 00 00:00:20\r\n    INDEX 01 00:00:22\r\n  TRACK 03 AUDIO\r\n    INDEX 01 00:00:40\r\nFILE \"extra.bin\" MOTOROLA\r\n  TRACK 04 AUDIO\r\n    PREGAP 00:00:05\r\n    INDEX 01 00:00:00\r\n",
    )
    .unwrap();

    let inspect = zemer(&[
        "bincue".as_ref(),
        "inspect".as_ref(),
        "--json".as_ref(),
        dir.join("disc.cue").as_os_str(),
    ]);
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let json = String::from_utf8(inspect.stdout).unwrap();
    assert!(json.contains("\"track_count\":4"), "{json}");
    assert!(json.contains("{\"number\":2,\"mode\":\"AUDIO\",\"file\":\"disc.bin\",\"sectors\":20,\"disc_index1\":22,\"pregap\":0,\"postgap\":0,\"indices\":[{\"index\":0,\"sector\":0},{\"index\":1,\"sector\":2}]}"), "{json}");
    assert!(json.contains("{\"number\":4,\"mode\":\"AUDIO\",\"file\":\"extra.bin\",\"sectors\":5,\"disc_index1\":55,\"pregap\":5"), "{json}");

    let output = dir.join("tracks");
    let extract = zemer(&[
        "bincue".as_ref(),
        "extract".as_ref(),
        dir.join("disc.cue").as_os_str(),
        output.as_os_str(),
    ]);
    assert!(
        extract.status.success(),
        "{}",
        String::from_utf8_lossy(&extract.stderr)
    );
    let cooked = fs::read(output.join("01 - Data.iso")).unwrap();
    assert_eq!(cooked, (0..20).flat_map(user_data).collect::<Vec<_>>());
    assert_eq!(
        fs::read(output.join("01 - Data.bin")).unwrap(),
        image[..20 * 2352]
    );
    assert_eq!(wav_samples(&output.join("02 - Song.wav")), track2);
    assert_eq!(wav_samples(&output.join("03 - Track 03.wav")), track3);
    assert_eq!(wav_samples(&output.join("04 - Track 04.wav")), track4);
    let sheet = fs::read_to_string(output.join("tracks.cue")).unwrap();
    assert!(
        sheet.contains("FILE \"01 - Data.bin\" BINARY\n  TRACK 01 MODE1/2352"),
        "{sheet}"
    );
    assert!(sheet.contains("FILE \"02 - Song.wav\" WAVE\n  TRACK 02 AUDIO\n    TITLE \"Song\"\n    FLAGS DCP\n    INDEX 00 00:00:00\n    INDEX 01 00:00:02"), "{sheet}");
    assert!(
        sheet.contains("TRACK 04 AUDIO\n    PREGAP 00:00:05\n    INDEX 01 00:00:00"),
        "{sheet}"
    );

    let again = zemer(&[
        "bincue".as_ref(),
        "extract".as_ref(),
        dir.join("disc.cue").as_os_str(),
        output.as_os_str(),
    ]);
    assert!(!again.status.success());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_missing_files_and_partial_sectors() {
    let dir = temp_dir("errors");
    fs::write(
        dir.join("disc.cue"),
        "FILE \"disc.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    let missing = zemer(&[
        "bincue".as_ref(),
        "inspect".as_ref(),
        dir.join("disc.cue").as_os_str(),
    ]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("disc.bin"));
    fs::write(dir.join("disc.bin"), vec![0; 2352 + 4]).unwrap();
    let partial = zemer(&[
        "bincue".as_ref(),
        "inspect".as_ref(),
        dir.join("disc.cue").as_os_str(),
    ]);
    assert!(!partial.status.success());
    assert!(String::from_utf8_lossy(&partial.stderr).contains("whole 2352-byte sector"));
    fs::write(dir.join("disc.bin"), vec![1; 2352]).unwrap();
    fs::write(
        dir.join("data.cue"),
        "FILE \"disc.bin\" BINARY\n TRACK 01 MODE1/2352\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    let output = dir.join("out");
    let not_mode1 = zemer(&[
        "bincue".as_ref(),
        "extract".as_ref(),
        dir.join("data.cue").as_os_str(),
        output.as_os_str(),
    ]);
    assert!(!not_mode1.status.success());
    assert!(!output.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn creates_an_image_from_iso_and_wave_tracks() {
    let dir = temp_dir("create");
    let source = dir.join("files");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("readme.txt"), b"liner notes").unwrap();
    let iso = dir.join("data.iso");
    let created_iso = zemer(&[
        "iso".as_ref(),
        "create".as_ref(),
        iso.as_os_str(),
        source.as_os_str(),
    ]);
    assert!(created_iso.status.success());

    let samples = audio_samples(44_100 * 2 + 1_000, 9);
    let wav = dir.join("song.wav");
    {
        use zemer_core::{AudioEncoder, AudioSpec, PcmBuffer, SampleFormat};
        let spec = AudioSpec::new(44_100, 2, SampleFormat::PcmI16).unwrap();
        let mut writer = wav::WavWriter::new(fs::File::create(&wav).unwrap(), spec).unwrap();
        writer
            .write_block(&PcmBuffer::new(spec, Samples::I16(samples.clone())).unwrap())
            .unwrap();
        AudioEncoder::finish(&mut writer).unwrap();
    }

    let cue = dir.join("album.cue");
    let create = zemer(&[
        "bincue".as_ref(),
        "create".as_ref(),
        "--json".as_ref(),
        cue.as_os_str(),
        iso.as_os_str(),
        wav.as_os_str(),
    ]);
    assert!(
        create.status.success(),
        "{}",
        String::from_utf8_lossy(&create.stderr)
    );
    let json = String::from_utf8(create.stdout).unwrap();
    assert!(json.contains("\"operation\":\"bincue_create\""), "{json}");
    assert!(json.contains("\"mode\":\"MODE1/2048\""), "{json}");
    let text = fs::read_to_string(&cue).unwrap();
    assert!(
        text.contains("FILE \"album (Track 01).bin\" BINARY\n  TRACK 01 MODE1/2048"),
        "{text}"
    );
    assert!(
        text.contains("FILE \"album (Track 02).bin\" BINARY\n  TRACK 02 AUDIO\n    TITLE \"song\""),
        "{text}"
    );
    assert_eq!(
        fs::read(dir.join("album (Track 01).bin")).unwrap(),
        fs::read(&iso).unwrap()
    );
    let audio = fs::read(dir.join("album (Track 02).bin")).unwrap();
    assert_eq!(audio.len() % 2352, 0);
    let expected = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect::<Vec<_>>();
    assert_eq!(audio[..expected.len()], expected);
    assert!(audio[expected.len()..].iter().all(|byte| *byte == 0));

    let refused = zemer(&[
        "bincue".as_ref(),
        "create".as_ref(),
        cue.as_os_str(),
        wav.as_os_str(),
    ]);
    assert!(!refused.status.success());
    let bad_input = zemer(&[
        "bincue".as_ref(),
        "create".as_ref(),
        dir.join("other.cue").as_os_str(),
        dir.join("files").join("readme.txt").as_os_str(),
    ]);
    assert!(!bad_input.status.success());
    assert!(!dir.join("other.cue").exists());
    assert!(!dir.join("other (Track 01).bin").exists());
    let _ = fs::remove_dir_all(&dir);
}
