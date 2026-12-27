use std::{fmt::Write as _, fs::File, io::Read, path::Path};

use midi::{ChannelMessage, Division, EventKind, Format, MidiFile, TempoMap, merge_tracks, meta};

use super::{CliError, audio, report::json_string};

pub(super) struct MidiReport {
    file_format: u8,
    division: Division,
    seconds: f64,
    tempo: Option<u32>,
    time_signature: Option<(u8, u32)>,
    tracks: Vec<Track>,
}

struct Track {
    name: Option<String>,
    events: usize,
    notes: usize,
    channels: Vec<u8>,
}

/// Reports a file that starts like a MIDI file, and leaves others alone.
pub(super) fn inspect(path: &Path) -> Result<Option<MidiReport>, CliError> {
    let failed = |kind, error: &dyn std::fmt::Display| CliError {
        kind,
        message: format!("{}: {error}", path.display()),
    };
    let mut file = File::open(path).map_err(|error| failed("io", &error))?;
    if !audio::has_signature(&mut file, b"MThd").map_err(|error| failed("io", &error))? {
        return Ok(None);
    }
    let mut bytes = b"MThd".to_vec();
    file.read_to_end(&mut bytes)
        .map_err(|error| failed("io", &error))?;
    let file = MidiFile::parse(&bytes).map_err(|error| failed("invalid_data", &error))?;

    let events = file.tracks.iter().flatten();
    let tempo_map = TempoMap::new(&file);
    let last = |tracks| merge_tracks(tracks).last().map_or(0, |(tick, _)| *tick);
    let ticks = match file.format {
        // Independent sequences: the first one is timed.
        Format::Sequential => last(&file.tracks[..file.tracks.len().min(1)]),
        _ => last(&file.tracks),
    };
    Ok(Some(MidiReport {
        file_format: match file.format {
            Format::SingleTrack => 0,
            Format::Parallel => 1,
            Format::Sequential => 2,
        },
        division: file.division,
        seconds: tempo_map.seconds(ticks),
        tempo: events.clone().find_map(|event| event.kind.tempo()),
        time_signature: events
            .clone()
            .find_map(|event| event.kind.time_signature())
            .and_then(|s| Some((s.numerator, 1_u32.checked_shl(s.denominator_power.into())?))),
        tracks: file
            .tracks
            .iter()
            .map(|events| {
                let mut track = Track {
                    name: None,
                    events: events.len(),
                    notes: 0,
                    channels: Vec::new(),
                };
                for event in events {
                    match &event.kind {
                        EventKind::Meta {
                            kind: meta::TRACK_NAME,
                            data,
                        } if track.name.is_none() => {
                            track.name = Some(String::from_utf8_lossy(data).into_owned());
                        }
                        EventKind::Channel { channel, message } => {
                            if let ChannelMessage::NoteOn { velocity: 1.., .. } = message {
                                track.notes += 1;
                            }
                            if !track.channels.contains(channel) {
                                track.channels.push(*channel);
                            }
                        }
                        _ => {}
                    }
                }
                track.channels.sort_unstable();
                track
            })
            .collect(),
    }))
}

impl MidiReport {
    pub(super) fn print(&self) {
        println!("format: MIDI");
        println!("file_format: {}", self.file_format);
        match self.division {
            Division::TicksPerQuarter(ticks) => println!("ticks_per_quarter: {ticks}"),
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } => println!("smpte_division: {frames_per_second} x {ticks_per_frame}"),
        }
        println!("duration: {:.3} seconds", self.seconds);
        if let Some(tempo) = self.tempo {
            println!("tempo: {:.2} beats per minute", 6e7 / f64::from(tempo));
        }
        if let Some((numerator, denominator)) = self.time_signature {
            println!("time_signature: {numerator}/{denominator}");
        }
        println!("tracks: {}", self.tracks.len());
        for (index, track) in self.tracks.iter().enumerate() {
            println!(
                "track {}: {} notes, {} events{}",
                index + 1,
                track.notes,
                track.events,
                track
                    .name
                    .as_ref()
                    .map_or_else(String::new, |name| format!(", {name}"))
            );
        }
    }

    pub(super) fn json(&self) -> String {
        let (ticks, smpte) = match self.division {
            Division::TicksPerQuarter(ticks) => (ticks.to_string(), "null".to_owned()),
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } => (
                "null".to_owned(),
                format!("[{frames_per_second},{ticks_per_frame}]"),
            ),
        };
        let mut json = format!(
            "{{\"format\":\"midi\",\"file_format\":{},\"ticks_per_quarter\":{ticks},\"smpte_division\":{smpte},\"duration_seconds\":{:.6},\"tempo_microseconds_per_quarter\":{},\"time_signature\":{},\"tracks\":[",
            self.file_format,
            self.seconds,
            self.tempo
                .map_or_else(|| "null".to_owned(), |tempo| tempo.to_string()),
            self.time_signature
                .map_or_else(|| "null".to_owned(), |(n, d)| format!("[{n},{d}]")),
        );
        for (index, track) in self.tracks.iter().enumerate() {
            let _ = write!(
                json,
                "{}{{\"name\":{},\"notes\":{},\"events\":{},\"channels\":{:?}}}",
                if index > 0 { "," } else { "" },
                track
                    .name
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), |name| json_string(name)),
                track.notes,
                track.events,
                track.channels
            );
        }
        json.push_str("]}");
        json
    }
}
