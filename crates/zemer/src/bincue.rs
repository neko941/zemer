use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use cue::{CUEFile, CUETimeStamp, CUETrack, CueFileType, DiscSheet, TrackLayout, TrackMode};
use wav::{WavContainer, WavDecoder, WavWriter};
use zemer_core::{
    AudioDecoder, AudioEncoder, AudioSpec, Metadata, PcmBuffer, SampleFormat, Samples,
};

const USAGE: &str = "usage: zemer bincue inspect [--json] <image.cue> | zemer bincue extract [--json] <image.cue> <new-output-dir> | zemer bincue create [--json] <output.cue> <track.wav|track.iso>...";
const AUDIO_SECTOR: usize = 2352;
const MODE1_SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
const MAX_FILENAME_TITLE_BYTES: usize = 200;

pub struct BincueReport {
    pub action: &'static str,
    pub cue_path: PathBuf,
    pub tracks: Vec<BincueTrack>,
    pub outputs: Vec<PathBuf>,
}

pub struct BincueTrack {
    pub number: usize,
    pub mode: &'static str,
    pub file: String,
    pub sectors: u64,
    pub disc_index1: u64,
    pub pregap: u64,
    pub postgap: u64,
    pub indices: Vec<(u8, u64)>,
}

pub fn run(args: &[OsString]) -> Result<BincueReport, String> {
    let args = args
        .iter()
        .filter(|argument| argument.as_os_str() != "--json")
        .collect::<Vec<_>>();
    match args.first().and_then(|argument| argument.to_str()) {
        Some("inspect") if args.len() == 2 => inspect(Path::new(args[1])),
        Some("extract") if args.len() == 3 => extract(Path::new(args[1]), Path::new(args[2])),
        Some("create") if args.len() >= 3 => {
            let inputs = args[2..].iter().map(Path::new).collect::<Vec<_>>();
            create(Path::new(args[1]), &inputs)
        }
        _ => Err(USAGE.to_owned()),
    }
}

struct Loaded {
    disc: DiscSheet,
    paths: Vec<PathBuf>,
    layout: Vec<TrackLayout>,
}

fn load(cue_path: &Path) -> Result<Loaded, String> {
    let mut bytes = Vec::new();
    File::open(cue_path)
        .map_err(|error| format!("{}: {error}", cue_path.display()))?
        .take(cue::MAX_CUE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", cue_path.display()))?;
    let disc =
        DiscSheet::parse(&bytes).map_err(|error| format!("{}: {error}", cue_path.display()))?;
    let parent = cue_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut paths = Vec::with_capacity(disc.sheet.files.len());
    let mut sizes = Vec::with_capacity(disc.sheet.files.len());
    for name in &disc.sheet.files {
        let path = parent.join(name.replace('\\', "/"));
        let metadata = fs::metadata(&path).map_err(|error| {
            format!(
                "{}: FILE {name} cannot be read: {error}",
                cue_path.display()
            )
        })?;
        if !metadata.is_file() {
            return Err(format!("{}: FILE {name} is not a file", cue_path.display()));
        }
        sizes.push(metadata.len());
        paths.push(path);
    }
    let layout = disc
        .layout(&sizes)
        .map_err(|error| format!("{}: {error}", cue_path.display()))?;
    Ok(Loaded {
        disc,
        paths,
        layout,
    })
}

fn track_reports(loaded: &Loaded) -> Vec<BincueTrack> {
    loaded
        .layout
        .iter()
        .map(|track| BincueTrack {
            number: track.number,
            mode: track.mode.name(),
            file: loaded.disc.sheet.files[track.file].clone(),
            sectors: track.sectors,
            disc_index1: track.disc_index1,
            pregap: track.pregap,
            postgap: track.postgap,
            indices: track.indices.clone(),
        })
        .collect()
}

fn inspect(cue_path: &Path) -> Result<BincueReport, String> {
    let loaded = load(cue_path)?;
    Ok(BincueReport {
        action: "inspect",
        cue_path: cue_path.to_owned(),
        tracks: track_reports(&loaded),
        outputs: Vec::new(),
    })
}

fn extract(cue_path: &Path, output_dir: &Path) -> Result<BincueReport, String> {
    let loaded = load(cue_path)?;
    fs::create_dir(output_dir).map_err(|error| format!("{}: {error}", output_dir.display()))?;
    let mut created = Vec::new();
    let result = extract_tracks(&loaded, output_dir, &mut created);
    if let Err(error) = result {
        for path in created.iter().rev() {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(output_dir);
        return Err(error);
    }
    Ok(BincueReport {
        action: "extract",
        cue_path: cue_path.to_owned(),
        tracks: track_reports(&loaded),
        outputs: created,
    })
}

fn extract_tracks(
    loaded: &Loaded,
    output_dir: &Path,
    created: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let sheet = &loaded.disc.sheet;
    let mut output = DiscSheet {
        sheet: CUEFile {
            files: Vec::new(),
            title: sheet.title.clone(),
            performer: sheet.performer.clone(),
            catalog: sheet.catalog.clone(),
            text_file: sheet.text_file.clone(),
            songwriter: sheet.songwriter.clone(),
            tracks: Vec::new(),
            comments: sheet.comments.clone(),
        },
        file_types: Vec::new(),
        modes: Vec::new(),
    };
    for layout in &loaded.layout {
        let source_track = &sheet.tracks[layout.number - 1].1;
        let source = &loaded.paths[layout.file];
        let mut input =
            File::open(source).map_err(|error| format!("{}: {error}", source.display()))?;
        input
            .seek(SeekFrom::Start(layout.bytes.start))
            .map_err(|error| format!("{}: {error}", source.display()))?;
        let mut input = input.take(layout.bytes.end - layout.bytes.start);
        let file_type = loaded.disc.file_types[layout.file];
        let name = if layout.mode == TrackMode::Audio {
            let title = source_track
                .title
                .clone()
                .unwrap_or_else(|| format!("Track {:02}", layout.number));
            let name = format!("{:02} - {}.wav", layout.number, safe_filename(&title));
            let path = output_dir.join(&name);
            let mut metadata = Metadata::default();
            metadata.insert("TITLE", title);
            if let Some(performer) = source_track.performer.as_ref().or(sheet.performer.as_ref()) {
                metadata.insert("ARTIST", performer.clone());
            }
            let file = create_new(&path)?;
            created.push(path.clone());
            write_audio(&mut input, source, file, &path, file_type, &metadata)?;
            output.file_types.push(CueFileType::Wave);
            name
        } else {
            let name = format!("{:02} - Data.bin", layout.number);
            let path = output_dir.join(&name);
            let mut file = BufWriter::new(create_new(&path)?);
            created.push(path.clone());
            std::io::copy(&mut input, &mut file)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            finish_file(file, &path)?;
            if matches!(layout.mode, TrackMode::Mode1_2048 | TrackMode::Mode1_2352) {
                let iso_name = format!("{:02} - Data.iso", layout.number);
                let iso_path = output_dir.join(&iso_name);
                let file = create_new(&iso_path)?;
                created.push(iso_path.clone());
                write_mode1_user_data(source, layout, file, &iso_path)?;
            }
            output.file_types.push(CueFileType::Binary);
            name
        };
        output.sheet.files.push(name);
        let mut track = source_track.clone();
        track.indices = layout
            .indices
            .iter()
            .map(|(index, sector)| Ok((*index, timestamp(*sector)?)))
            .collect::<Result<_, String>>()?;
        output
            .sheet
            .tracks
            .push((output.sheet.files.len() - 1, track));
        output.modes.push(layout.mode);
    }
    let cue_out = output_dir.join("tracks.cue");
    let text = output
        .to_cue_string()
        .map_err(|error| format!("{}: {error}", cue_out.display()))?;
    let mut file = create_new(&cue_out)?;
    created.push(cue_out.clone());
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}: {error}", cue_out.display()))
}

fn write_audio(
    input: &mut impl Read,
    source: &Path,
    file: File,
    path: &Path,
    file_type: CueFileType,
    metadata: &Metadata,
) -> Result<(), String> {
    let spec = AudioSpec::new(44_100, 2, SampleFormat::PcmI16)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut writer = WavWriter::new_with_metadata_and_container(
        BufWriter::new(file),
        spec,
        metadata,
        WavContainer::Riff,
    )
    .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut buffer = vec![0_u8; AUDIO_SECTOR * 64];
    loop {
        let count = read_full(input, &mut buffer)
            .map_err(|error| format!("{}: {error}", source.display()))?;
        if count == 0 {
            break;
        }
        if count % 4 != 0 {
            return Err(format!(
                "{}: audio track ends inside a sample",
                source.display()
            ));
        }
        let samples = buffer[..count]
            .chunks_exact(2)
            .map(|pair| match file_type {
                CueFileType::Motorola => i16::from_be_bytes([pair[0], pair[1]]),
                _ => i16::from_le_bytes([pair[0], pair[1]]),
            })
            .collect::<Vec<_>>();
        let block = PcmBuffer::new(spec, Samples::I16(samples))
            .map_err(|error| format!("{}: {error}", path.display()))?;
        writer
            .write_block(&block)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let writer = writer
        .finish()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    finish_file(writer, path)
}

/// Writes the 2048-byte user data of a Mode 1 track from INDEX 01 on, which
/// is the layout an ISO 9660 reader expects.
fn write_mode1_user_data(
    source: &Path,
    layout: &TrackLayout,
    file: File,
    path: &Path,
) -> Result<(), String> {
    let sector_size = layout.mode.sector_size();
    let index1 = layout
        .indices
        .iter()
        .find(|(index, _)| *index == 1)
        .map_or(0, |(_, sector)| *sector);
    let mut input = File::open(source).map_err(|error| format!("{}: {error}", source.display()))?;
    input
        .seek(SeekFrom::Start(layout.bytes.start + index1 * sector_size))
        .map_err(|error| format!("{}: {error}", source.display()))?;
    let mut input = input.take((layout.sectors - index1) * sector_size);
    let mut output = BufWriter::new(file);
    let mut sector = vec![0_u8; sector_size as usize];
    let mut number = index1;
    loop {
        let count = read_full(&mut input, &mut sector)
            .map_err(|error| format!("{}: {error}", source.display()))?;
        if count == 0 {
            break;
        }
        if count != sector.len() {
            return Err(format!("{}: track ends inside a sector", source.display()));
        }
        let user_data: &[u8] = if layout.mode == TrackMode::Mode1_2048 {
            &sector
        } else {
            if sector[..12] != MODE1_SYNC {
                return Err(format!(
                    "{}: track {} sector {number} has no sync pattern",
                    source.display(),
                    layout.number
                ));
            }
            match sector[15] {
                1 => &sector[16..16 + 2048],
                0 => &[0; 2048],
                _ => {
                    return Err(format!(
                        "{}: track {} sector {number} is not a Mode 1 sector",
                        source.display(),
                        layout.number
                    ));
                }
            }
        };
        output
            .write_all(user_data)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        number += 1;
    }
    finish_file(output, path)
}

fn create(cue_path: &Path, inputs: &[&Path]) -> Result<BincueReport, String> {
    if inputs.len() > 99 {
        return Err("a disc holds at most 99 tracks".to_owned());
    }
    let stem = cue_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| format!("{}: output name is not valid Unicode", cue_path.display()))?
        .to_owned();
    let parent = cue_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if fs::symlink_metadata(cue_path).is_ok() {
        return Err(format!("{}: output already exists", cue_path.display()));
    }
    let mut created = Vec::new();
    let result = create_tracks(cue_path, parent, &stem, inputs, &mut created);
    if let Err(error) = result {
        for path in created.iter().rev() {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    let mut report = inspect(cue_path)?;
    report.action = "create";
    report.outputs = created;
    Ok(report)
}

fn create_tracks(
    cue_path: &Path,
    parent: &Path,
    stem: &str,
    inputs: &[&Path],
    created: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let mut disc = DiscSheet {
        sheet: CUEFile::new(),
        file_types: Vec::new(),
        modes: Vec::new(),
    };
    disc.sheet.title = Some(stem.to_owned());
    for (position, input) in inputs.iter().enumerate() {
        let number = position + 1;
        let name = format!("{stem} (Track {number:02}).bin");
        let path = parent.join(&name);
        let extension = input
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let mut track = CUETrack::new();
        track.indices.push((1, CUETimeStamp::new(0, 0, 0)));
        let mode = match extension.as_deref() {
            Some("wav") => {
                let source =
                    File::open(input).map_err(|error| format!("{}: {error}", input.display()))?;
                let mut decoder = WavDecoder::new(source)
                    .map_err(|error| format!("{}: {error}", input.display()))?;
                let spec = decoder.spec();
                if spec.sample_rate() != 44_100
                    || spec.channels() != 2
                    || spec.sample_format() != SampleFormat::PcmI16
                {
                    return Err(format!(
                        "{}: CD audio must be 44.1 kHz 16-bit stereo PCM; convert it first",
                        input.display()
                    ));
                }
                track.title = decoder
                    .metadata()
                    .values("TITLE")
                    .first()
                    .cloned()
                    .or_else(|| {
                        input
                            .file_stem()
                            .and_then(|stem| stem.to_str())
                            .map(str::to_owned)
                    });
                track.performer = decoder.metadata().values("ARTIST").first().cloned();
                if disc.sheet.performer.is_none() {
                    disc.sheet.performer = track.performer.clone();
                }
                let mut output = BufWriter::new(create_new(&path)?);
                created.push(path.clone());
                let mut written = 0_u64;
                while let Some(block) = decoder
                    .read_frames(AUDIO_SECTOR * 16)
                    .map_err(|error| format!("{}: {error}", input.display()))?
                {
                    let Samples::I16(samples) = block.samples() else {
                        return Err(format!(
                            "{}: decoder returned non-16-bit samples",
                            input.display()
                        ));
                    };
                    let bytes = samples
                        .iter()
                        .flat_map(|sample| sample.to_le_bytes())
                        .collect::<Vec<_>>();
                    output
                        .write_all(&bytes)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    written += bytes.len() as u64;
                }
                if written == 0 {
                    return Err(format!("{}: audio track is empty", input.display()));
                }
                let padding =
                    (AUDIO_SECTOR as u64 - written % AUDIO_SECTOR as u64) % AUDIO_SECTOR as u64;
                output
                    .write_all(&vec![0; padding as usize])
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                finish_file(output, &path)?;
                TrackMode::Audio
            }
            Some("iso") => {
                let mut source =
                    File::open(input).map_err(|error| format!("{}: {error}", input.display()))?;
                let size = source
                    .metadata()
                    .map_err(|error| format!("{}: {error}", input.display()))?
                    .len();
                if size == 0 || size % 2048 != 0 {
                    return Err(format!(
                        "{}: an ISO image must be a whole number of 2048-byte sectors",
                        input.display()
                    ));
                }
                let mut output = BufWriter::new(create_new(&path)?);
                created.push(path.clone());
                let copied = std::io::copy(&mut source, &mut output)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if copied != size {
                    return Err(format!(
                        "{}: changed size while it was copied",
                        input.display()
                    ));
                }
                finish_file(output, &path)?;
                track.title = input
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_owned);
                TrackMode::Mode1_2048
            }
            _ => {
                return Err(format!(
                    "{}: tracks must be .wav (CD audio) or .iso (Mode 1 data)",
                    input.display()
                ));
            }
        };
        disc.sheet.files.push(name);
        disc.file_types.push(CueFileType::Binary);
        disc.sheet.tracks.push((position, track));
        disc.modes.push(mode);
    }
    let text = disc
        .to_cue_string()
        .map_err(|error| format!("{}: {error}", cue_path.display()))?;
    let mut file = create_new(cue_path)?;
    created.push(cue_path.to_owned());
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}: {error}", cue_path.display()))
}

fn create_new(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn finish_file(writer: BufWriter<File>, path: &Path) -> Result<(), String> {
    writer
        .into_inner()
        .map_err(|error| format!("{}: {error}", path.display()))?
        .sync_all()
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn read_full(input: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        let count = input.read(&mut buffer[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    Ok(filled)
}

fn timestamp(sector: u64) -> Result<CUETimeStamp, String> {
    let minutes = sector / (75 * 60);
    if minutes > u64::from(u8::MAX) {
        return Err("CUE timestamp exceeds the supported minute range".to_owned());
    }
    Ok(CUETimeStamp::new(
        minutes as u8,
        ((sector / 75) % 60) as u8,
        (sector % 75) as u8,
    ))
}

fn safe_filename(title: &str) -> String {
    let name = title
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    let name = name.trim().trim_end_matches('.');
    let mut end = 0;
    for (index, character) in name.char_indices() {
        let next = index + character.len_utf8();
        if next > MAX_FILENAME_TITLE_BYTES {
            break;
        }
        end = next;
    }
    if end == 0 {
        "Track".to_owned()
    } else {
        name[..end].to_owned()
    }
}
