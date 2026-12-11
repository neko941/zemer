//! ZIP reading, extraction and creation. Fixture provenance is described in
//! `tests/fixtures/README.md`.

use std::{
    fs,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use zip::{DosDateTime, ExtractOptions, Method, ZipArchive, ZipError, ZipWriter};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/zip")
        .join(name)
}

fn open(name: &str) -> ZipArchive<File> {
    ZipArchive::new(File::open(fixture(name)).unwrap()).unwrap()
}

fn temporary_dir() -> PathBuf {
    std::env::temp_dir().join(format!(
        "zemer-zip-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ))
}

fn read_entry<R: Read + std::io::Seek>(archive: &mut ZipArchive<R>, name: &str) -> Vec<u8> {
    let index = archive
        .entries()
        .iter()
        .position(|entry| entry.name() == name)
        .unwrap_or_else(|| panic!("{name} is listed"));
    let mut out = Vec::new();
    archive.copy_entry(index, &mut out).unwrap();
    out
}

/// The same generated text and noise as `tests/scripts/make_zip_fixtures.py`.
fn fixture_text() -> Vec<u8> {
    (0..4000)
        .flat_map(|i| {
            format!("line {i:05}: the quick brown fox jumps over the lazy dog\n").into_bytes()
        })
        .collect()
}

fn fixture_noise() -> Vec<u8> {
    let mut state = 12_345_u64;
    (0..70_000)
        .map(|_| {
            state = (state * 1_103_515_245 + 12_345) & 0x7FFF_FFFF;
            (state >> 16) as u8
        })
        .collect()
}

#[test]
fn reads_python_zipfile_archive() {
    let mut archive = open("python-mixed.zip");
    assert_eq!(archive.comment(), b"zemer fixture");
    let names: Vec<_> = archive
        .entries()
        .iter()
        .map(|entry| entry.name().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "docs/",
            "docs/stored.txt",
            "docs/text.txt",
            "noise.bin",
            "empty.txt",
            "m\u{fa}sica/\u{f1}and\u{fa}.txt"
        ]
    );
    let text = &archive.entries()[2];
    assert_eq!(text.method(), Method::Deflated);
    assert_eq!(
        text.modified(),
        DosDateTime {
            year: 2001,
            month: 2,
            day: 3,
            hour: 4,
            minute: 5,
            second: 6
        }
    );
    assert!(archive.entries()[0].is_directory());
    archive.test().unwrap();
    assert_eq!(
        read_entry(&mut archive, "docs/stored.txt"),
        b"stored contents\n"
    );
    assert_eq!(read_entry(&mut archive, "docs/text.txt"), fixture_text());
    assert_eq!(read_entry(&mut archive, "noise.bin"), fixture_noise());
    assert_eq!(read_entry(&mut archive, "empty.txt"), b"");
    assert_eq!(
        read_entry(&mut archive, "m\u{fa}sica/\u{f1}and\u{fa}.txt"),
        "\u{f1}".repeat(100).into_bytes()
    );
}

#[test]
fn reads_zip64_fields_streamed_entries_and_prefixed_archives() {
    let mut archive = open("python-zip64-extra.zip");
    assert_eq!(
        read_entry(&mut archive, "big-header.txt"),
        &fixture_text()[..5_000]
    );

    let mut archive = open("infozip-streamed.zip");
    let expected = "streamed through a pipe\n".repeat(300).into_bytes();
    assert_eq!(read_entry(&mut archive, "-"), expected);

    for name in ["infozip-fz.zip", "infozip-fz-prefixed.zip"] {
        let mut archive = open(name);
        assert_eq!(
            read_entry(&mut archive, "hello.txt"),
            b"hello zip64\n",
            "{name}"
        );
    }
}

#[test]
fn test_reports_a_crc_mismatch() {
    let mut archive = open("python-bad-crc.zip");
    assert!(matches!(
        archive.test(),
        Err(ZipError::Invalid("CRC-32 mismatch"))
    ));
}

#[test]
fn extraction_refuses_unsafe_and_colliding_names_before_writing() {
    for name in ["python-unsafe-names.zip", "python-case-collision.zip"] {
        let dir = temporary_dir();
        let result = open(name).extract_to(&dir, ExtractOptions::default());
        assert!(
            matches!(result, Err(ZipError::UnsafePath(_))),
            "{name}: {result:?}"
        );
        assert!(!dir.exists(), "{name}: nothing is written");
    }
}

fn build_archive() -> Vec<u8> {
    let when = DosDateTime {
        year: 2024,
        month: 6,
        day: 30,
        hour: 23,
        minute: 59,
        second: 58,
    };
    let mut writer = ZipWriter::new(Cursor::new(Vec::new())).unwrap();
    writer.add_directory("album", when).unwrap();
    let text = fixture_text();
    writer
        .add_file(
            "album/notes.txt",
            &text[..],
            text.len() as u64,
            when,
            Method::Deflated,
        )
        .unwrap();
    let noise = fixture_noise();
    writer
        .add_file(
            "album/noise.bin",
            &noise[..],
            noise.len() as u64,
            when,
            Method::Deflated,
        )
        .unwrap();
    writer
        .add_file(
            "album/\u{e9}t\u{e9}.txt",
            &b"summer"[..],
            6,
            when,
            Method::Stored,
        )
        .unwrap();
    writer
        .add_file("empty", &b""[..], 0, when, Method::Deflated)
        .unwrap();
    writer.finish(b"made by zemer").unwrap().into_inner()
}

#[test]
fn writer_output_reads_back_and_extracts() {
    let bytes = build_archive();
    let mut archive = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
    archive.test().unwrap();
    assert_eq!(archive.comment(), b"made by zemer");
    assert_eq!(read_entry(&mut archive, "album/notes.txt"), fixture_text());
    assert!(archive.entries()[1].compressed_size() < fixture_text().len() as u64 / 10);
    assert_eq!(archive.entries()[1].modified().second, 58);

    let dir = temporary_dir();
    let files = archive.extract_to(&dir, ExtractOptions::default()).unwrap();
    assert_eq!(files, 4);
    assert_eq!(
        fs::read(dir.join("album/noise.bin")).unwrap(),
        fixture_noise()
    );
    assert_eq!(
        fs::read(dir.join("album/\u{e9}t\u{e9}.txt")).unwrap(),
        b"summer"
    );
    assert_eq!(fs::read(dir.join("empty")).unwrap(), b"");

    fs::write(dir.join("album/notes.txt"), b"edited").unwrap();
    let again = archive.extract_to(&dir, ExtractOptions::default());
    assert!(matches!(again, Err(ZipError::Exists(_))), "{again:?}");
    assert_eq!(fs::read(dir.join("album/notes.txt")).unwrap(), b"edited");
    archive
        .extract_to(&dir, ExtractOptions { overwrite: true })
        .unwrap();
    assert_eq!(
        fs::read(dir.join("album/notes.txt")).unwrap(),
        fixture_text()
    );
    let leftovers: Vec<_> = fs::read_dir(dir.join("album"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".zemer-partial"))
        .collect();
    assert!(leftovers.is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn writer_rejects_unsafe_and_duplicate_names() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new())).unwrap();
    let when = DosDateTime::default();
    for name in ["/abs", "../up", "a/../b", "back\\slash", ""] {
        assert!(
            writer
                .add_file(name, &b""[..], 0, when, Method::Stored)
                .is_err(),
            "{name}"
        );
    }
    writer
        .add_file("same", &b""[..], 0, when, Method::Stored)
        .unwrap();
    assert!(
        writer
            .add_file("same", &b""[..], 0, when, Method::Stored)
            .is_err()
    );
    assert!(
        writer
            .add_file("short", &b"abc"[..], 4, when, Method::Stored)
            .is_err()
    );
}

#[test]
fn many_entries_use_zip64_end_records() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new())).unwrap();
    for index in 0..70_000 {
        writer
            .add_file(
                &format!("{index}"),
                &b""[..],
                0,
                DosDateTime::default(),
                Method::Stored,
            )
            .unwrap();
    }
    let bytes = writer.finish(b"").unwrap().into_inner();
    assert!(bytes.windows(4).any(|window| window == b"PK\x06\x06"));
    let archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.entries().len(), 70_000);
    assert_eq!(archive.entries()[69_999].name(), "69999");
}

fn run_python(script: &str, archive: &Path) -> String {
    let python = std::env::var("ZEMER_ZIP_PYTHON").unwrap_or_else(|_| "python3".to_owned());
    let output = Command::new(python)
        .args(["-I", "-c", script])
        .arg(archive)
        .output()
        .expect("Python 3 runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Checks zemer's archives with Python's `zipfile` module, an independent
/// reader. Needs Python 3; run with `--ignored`.
#[test]
#[ignore = "needs Python 3"]
fn python_zipfile_reads_zemer_archives() {
    let dir = temporary_dir();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("zemer.zip");
    fs::write(&path, build_archive()).unwrap();
    let listing = run_python(
        "import sys, zipfile\n\
         z = zipfile.ZipFile(sys.argv[1])\n\
         assert z.testzip() is None\n\
         for i in z.infolist(): print(i.filename, i.file_size, i.compress_type)\n",
        &path,
    );
    assert_eq!(
        listing,
        format!(
            "album/ 0 0\nalbum/notes.txt {} 8\nalbum/noise.bin 70000 8\nalbum/\u{e9}t\u{e9}.txt 6 0\nempty 0 8\n",
            fixture_text().len()
        )
    );
    fs::remove_dir_all(&dir).unwrap();
}
