//! CUE sheets for disc images: BINARY and MOTOROLA files holding raw
//! sectors, with any CDRWIN track mode.

use crate::{
    CUEFile, CUETimeStamp, MAX_CUE_BYTES, cue_frame,
    model::validate_line_text,
    parse::{Kinds, parse_with},
};

/// The data type named on a FILE line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CueFileType {
    /// Raw sectors; audio samples are little-endian.
    Binary,
    /// Raw sectors; audio samples are big-endian.
    Motorola,
    Wave,
    Aiff,
    Mp3,
}

impl CueFileType {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_uppercase().as_str() {
            "BINARY" => Self::Binary,
            "MOTOROLA" => Self::Motorola,
            "WAVE" => Self::Wave,
            "AIFF" => Self::Aiff,
            "MP3" => Self::Mp3,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Binary => "BINARY",
            Self::Motorola => "MOTOROLA",
            Self::Wave => "WAVE",
            Self::Aiff => "AIFF",
            Self::Mp3 => "MP3",
        }
    }

    /// Whether the file holds raw sectors that a disc layout can address.
    pub const fn is_raw(self) -> bool {
        matches!(self, Self::Binary | Self::Motorola)
    }
}

/// The data type named on a TRACK line, which fixes its sector size.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrackMode {
    Audio,
    Cdg,
    Mode1_2048,
    Mode1_2352,
    Mode2_2336,
    Mode2_2352,
    Cdi2336,
    Cdi2352,
}

impl TrackMode {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_uppercase().as_str() {
            "AUDIO" => Self::Audio,
            "CDG" => Self::Cdg,
            "MODE1/2048" => Self::Mode1_2048,
            "MODE1/2352" => Self::Mode1_2352,
            "MODE2/2336" => Self::Mode2_2336,
            "MODE2/2352" => Self::Mode2_2352,
            "CDI/2336" => Self::Cdi2336,
            "CDI/2352" => Self::Cdi2352,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Audio => "AUDIO",
            Self::Cdg => "CDG",
            Self::Mode1_2048 => "MODE1/2048",
            Self::Mode1_2352 => "MODE1/2352",
            Self::Mode2_2336 => "MODE2/2336",
            Self::Mode2_2352 => "MODE2/2352",
            Self::Cdi2336 => "CDI/2336",
            Self::Cdi2352 => "CDI/2352",
        }
    }

    /// Bytes per sector as stored in the file.
    pub const fn sector_size(self) -> u64 {
        match self {
            Self::Audio | Self::Mode1_2352 | Self::Mode2_2352 | Self::Cdi2352 => 2352,
            Self::Cdg => 2448,
            Self::Mode1_2048 => 2048,
            Self::Mode2_2336 | Self::Cdi2336 => 2336,
        }
    }
}

/// A CUE sheet with its FILE and TRACK types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscSheet {
    pub sheet: CUEFile,
    /// One type per entry of `sheet.files`.
    pub file_types: Vec<CueFileType>,
    /// One mode per entry of `sheet.tracks`.
    pub modes: Vec<TrackMode>,
}

/// Where one track lives in its file and on the disc.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackLayout {
    /// Track number, 1-99.
    pub number: usize,
    /// Index into `sheet.files`.
    pub file: usize,
    pub mode: TrackMode,
    /// Byte range of the track in its file, from its first index (or the
    /// start of the file for a file's first track) to the next track.
    pub bytes: std::ops::Range<u64>,
    /// Sector of the track start relative to the file, in CUE frames.
    pub file_sector: u64,
    /// Sectors stored in the file.
    pub sectors: u64,
    /// Indices relative to the start of this track's byte range, in sectors.
    pub indices: Vec<(u8, u64)>,
    /// PREGAP sectors that are not stored in the file.
    pub pregap: u64,
    /// POSTGAP sectors that are not stored in the file.
    pub postgap: u64,
    /// Disc address (LBA, without the 150-sector lead-in offset) of INDEX 01.
    pub disc_index1: u64,
}

impl DiscSheet {
    /// Parses a UTF-8 or Shift-JIS sheet with any FILE and TRACK types.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_CUE_BYTES {
            return Err("CUE sheet exceeds the 16 MiB size limit".to_owned());
        }
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => {
                let (text, _, had_errors) = encoding_rs::SHIFT_JIS.decode(bytes);
                if had_errors {
                    return Err("CUE text is neither valid UTF-8 nor Shift-JIS".to_owned());
                }
                text.into_owned()
            }
        };
        let (sheet, file_kinds, track_kinds) = parse_with(&text, Kinds::Disc)?;
        let file_types = file_kinds
            .iter()
            .map(|kind| {
                CueFileType::parse(kind).ok_or_else(|| format!("unknown CUE FILE type {kind}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let modes = track_kinds
            .iter()
            .map(|kind| {
                TrackMode::parse(kind).ok_or_else(|| format!("unknown CUE TRACK type {kind}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            sheet,
            file_types,
            modes,
        })
    }

    /// Writes the sheet, checking the same limits as WAVE sheets.
    pub fn to_cue_string(&self) -> Result<String, String> {
        let sheet = &self.sheet;
        if sheet.files.is_empty()
            || sheet.files.len() > 99
            || sheet.tracks.is_empty()
            || sheet.tracks.len() > 99
            || self.file_types.len() != sheet.files.len()
            || self.modes.len() != sheet.tracks.len()
        {
            return Err("CUE output must have 1-99 tracks, each with a type and a FILE".to_owned());
        }
        for value in sheet
            .files
            .iter()
            .chain(sheet.title.iter())
            .chain(sheet.performer.iter())
            .chain(sheet.songwriter.iter())
            .chain(sheet.text_file.iter())
            .chain(sheet.comments.iter())
        {
            validate_line_text(value)?;
        }
        if sheet.files.iter().any(String::is_empty) {
            return Err("CUE FILE path is empty".to_owned());
        }
        if let Some(catalog) = &sheet.catalog {
            if catalog.len() != 13 || !catalog.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("CUE CATALOG must contain exactly 13 decimal digits".to_owned());
            }
        }
        let mut previous_file = 0;
        let mut files_with_tracks = vec![false; sheet.files.len()];
        for (file, track) in &sheet.tracks {
            if *file < previous_file || *file >= sheet.files.len() {
                return Err("CUE tracks must follow their FILE order".to_owned());
            }
            previous_file = *file;
            files_with_tracks[*file] = true;
            if !track.indices.iter().any(|(index, _)| *index == 1) {
                return Err("every CUE track needs INDEX 01".to_owned());
            }
            track.validate()?;
        }
        if files_with_tracks.contains(&false) {
            return Err("every CUE FILE needs at least one TRACK".to_owned());
        }
        let types = self.file_types.clone();
        let modes = self.modes.clone();
        let text = sheet.render(&|file| types[file].name(), &|track| modes[track].name());
        if text.len() > MAX_CUE_BYTES {
            return Err("CUE output exceeds the 16 MiB size limit".to_owned());
        }
        Ok(text)
    }

    /// Places every track in its file. `file_sizes` gives the byte length
    /// of each entry of `sheet.files`; only BINARY and MOTOROLA files can be
    /// laid out.
    pub fn layout(&self, file_sizes: &[u64]) -> Result<Vec<TrackLayout>, String> {
        let sheet = &self.sheet;
        if file_sizes.len() != sheet.files.len() {
            return Err("a size is needed for every CUE FILE".to_owned());
        }
        if let Some(position) = self.file_types.iter().position(|kind| !kind.is_raw()) {
            return Err(format!(
                "FILE {} is {}; only BINARY and MOTOROLA files hold raw sectors",
                sheet.files[position],
                self.file_types[position].name()
            ));
        }
        let first_index = |position: usize, first_in_file: bool| -> Result<u64, String> {
            if first_in_file {
                return Ok(0);
            }
            let track = &sheet.tracks[position].1;
            let timestamp = track
                .indices
                .iter()
                .find(|(index, _)| *index == 0)
                .or_else(|| track.indices.iter().find(|(index, _)| *index == 1))
                .map(|(_, timestamp)| *timestamp)
                .ok_or_else(|| format!("track {} is missing INDEX 01", position + 1))?;
            cue_frame(timestamp).map_err(str::to_owned)
        };
        let gap = |timestamp: Option<CUETimeStamp>| -> Result<u64, String> {
            timestamp.map_or(Ok(0), |timestamp| {
                cue_frame(timestamp).map_err(str::to_owned)
            })
        };
        let mut layouts: Vec<TrackLayout> = Vec::with_capacity(sheet.tracks.len());
        let mut disc_position = 0_u64;
        for (position, (file, track)) in sheet.tracks.iter().enumerate() {
            let number = position + 1;
            let mode = self.modes[position];
            let first_in_file = position == 0 || sheet.tracks[position - 1].0 != *file;
            let start_sector = first_index(position, first_in_file)?;
            let start_byte = if first_in_file {
                0
            } else {
                let previous = &layouts[position - 1];
                if start_sector < previous.file_sector {
                    return Err(format!("track {number} starts before track {}", number - 1));
                }
                previous.bytes.start
                    + (start_sector - previous.file_sector) * previous.mode.sector_size()
            };
            if !first_in_file {
                let previous = &mut layouts[position - 1];
                previous.bytes.end = start_byte;
                previous.sectors =
                    (start_byte - previous.bytes.start) / previous.mode.sector_size();
                if previous.sectors == 0 {
                    return Err(format!("track {} is empty", number - 1));
                }
            }
            let mut indices = Vec::with_capacity(track.indices.len());
            for (index, timestamp) in &track.indices {
                let sector = cue_frame(*timestamp).map_err(str::to_owned)?;
                if sector < start_sector {
                    return Err(format!(
                        "track {number} INDEX {index:02} lies before the track"
                    ));
                }
                indices.push((*index, sector - start_sector));
            }
            layouts.push(TrackLayout {
                number,
                file: *file,
                mode,
                bytes: start_byte..start_byte,
                file_sector: start_sector,
                sectors: 0,
                indices,
                pregap: gap(track.pre_gap)?,
                postgap: gap(track.post_gap)?,
                disc_index1: 0,
            });
            let last_in_file =
                position + 1 == sheet.tracks.len() || sheet.tracks[position + 1].0 != *file;
            if last_in_file {
                let layout = layouts.last_mut().unwrap();
                let size = file_sizes[*file];
                if size < start_byte {
                    return Err(format!("track {number} starts past the end of its FILE"));
                }
                let length = size - start_byte;
                if length % mode.sector_size() != 0 {
                    return Err(format!(
                        "FILE {} does not end on a whole {}-byte sector",
                        sheet.files[*file],
                        mode.sector_size()
                    ));
                }
                layout.bytes.end = size;
                layout.sectors = length / mode.sector_size();
                if layout.sectors == 0 {
                    return Err(format!("track {number} is empty"));
                }
            }
        }
        for layout in &mut layouts {
            for (index, sector) in &layout.indices {
                if *sector >= layout.sectors {
                    return Err(format!(
                        "track {} INDEX {index:02} lies past the end of the track",
                        layout.number
                    ));
                }
            }
            let index1 = layout
                .indices
                .iter()
                .find(|(index, _)| *index == 1)
                .map(|(_, sector)| *sector)
                .unwrap_or(0);
            disc_position += layout.pregap;
            layout.disc_index1 = disc_position + index1;
            disc_position += layout.sectors + layout.postgap;
        }
        Ok(layouts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &str = "REM made by hand\r\nTITLE \"Mixed\"\r\nFILE \"disc.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Song\"\r\n    PREGAP 00:00:10\r\n    INDEX 00 00:00:30\r\n    INDEX 01 00:00:32\r\n  TRACK 03 AUDIO\r\n    INDEX 01 00:01:00\r\nFILE \"extra.bin\" MOTOROLA\r\n  TRACK 04 MODE2/2336\r\n    INDEX 01 00:00:00\r\n";

    #[test]
    fn parses_and_writes_mixed_mode_sheets() {
        let disc = DiscSheet::parse(MIXED.as_bytes()).unwrap();
        assert_eq!(
            disc.file_types,
            [CueFileType::Binary, CueFileType::Motorola]
        );
        assert_eq!(
            disc.modes,
            [
                TrackMode::Mode1_2352,
                TrackMode::Audio,
                TrackMode::Audio,
                TrackMode::Mode2_2336
            ]
        );
        let text = disc.to_cue_string().unwrap();
        assert!(text.contains("FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352"));
        assert!(text.contains("FILE \"extra.bin\" MOTOROLA\n  TRACK 04 MODE2/2336"));
        assert_eq!(DiscSheet::parse(text.as_bytes()).unwrap(), disc);
        assert!(crate::parse_wav(MIXED.as_bytes()).is_err());
    }

    #[test]
    fn lays_out_tracks_in_one_file() {
        let disc = DiscSheet::parse(MIXED.as_bytes()).unwrap();
        let sizes = [90 * 2352, 2336 * 4];
        let layout = disc.layout(&sizes).unwrap();
        assert_eq!(layout.len(), 4);
        assert_eq!(layout[0].bytes, 0..30 * 2352);
        assert_eq!(layout[0].sectors, 30);
        assert_eq!(layout[1].bytes, 30 * 2352..75 * 2352);
        assert_eq!(layout[1].indices, [(0, 0), (1, 2)]);
        assert_eq!(layout[1].pregap, 10);
        assert_eq!(layout[1].disc_index1, 30 + 10 + 2);
        assert_eq!(layout[2].bytes, 75 * 2352..90 * 2352);
        assert_eq!(layout[2].disc_index1, 30 + 10 + 45);
        assert_eq!(layout[3].bytes, 0..2336 * 4);
        assert_eq!(layout[3].disc_index1, 30 + 10 + 45 + 15);
    }

    #[test]
    fn layout_uses_each_track_sector_size() {
        let text = "FILE \"a.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:05\n";
        let disc = DiscSheet::parse(text.as_bytes()).unwrap();
        let layout = disc.layout(&[5 * 2048 + 3 * 2352]).unwrap();
        assert_eq!(layout[0].bytes, 0..5 * 2048);
        assert_eq!(layout[1].bytes, 5 * 2048..5 * 2048 + 3 * 2352);
        assert!(disc.layout(&[5 * 2048 + 3 * 2352 + 1]).is_err());
        assert!(disc.layout(&[4 * 2048]).is_err());
    }

    #[test]
    fn rejects_unknown_types_and_files_without_raw_sectors() {
        let bad = "FILE \"a.bin\" BINARY\n TRACK 01 MODE3/2352\n INDEX 01 00:00:00\n";
        assert!(DiscSheet::parse(bad.as_bytes()).is_err());
        let wave = "FILE \"a.wav\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n";
        let disc = DiscSheet::parse(wave.as_bytes()).unwrap();
        assert!(disc.layout(&[2352]).is_err());
        let late = "FILE \"a.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:00:05\n";
        let disc = DiscSheet::parse(late.as_bytes()).unwrap();
        assert!(disc.layout(&[2352 * 5]).is_err());
        assert_eq!(disc.layout(&[2352 * 6]).unwrap()[0].disc_index1, 5);
    }
}
