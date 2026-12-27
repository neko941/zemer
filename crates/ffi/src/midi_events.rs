//! The flat event list that crosses the language boundary; its layout is
//! described at [`zemer_midi_decode`](crate::zemer_midi_decode).

use midi::{ChannelMessage, Division, Event, EventKind, Format, MidiFile};

pub(crate) fn encode(file: &MidiFile) -> Result<Vec<u8>, String> {
    let format: u16 = match file.format {
        Format::SingleTrack => 0,
        Format::Parallel => 1,
        Format::Sequential => 2,
    };
    let division = match file.division {
        Division::TicksPerQuarter(ticks) => ticks,
        Division::Smpte {
            frames_per_second,
            ticks_per_frame,
        } => u16::from_be_bytes([frames_per_second.wrapping_neg(), ticks_per_frame]),
    };
    let mut output = Vec::new();
    output.extend(format.to_le_bytes());
    output.extend(division.to_le_bytes());
    output.extend(length(file.tracks.len())?);
    for (track, events) in file.tracks.iter().enumerate() {
        for event in events {
            let (status, data) = match &event.kind {
                EventKind::Channel { channel, message } => {
                    message.to_bytes(*channel).map_err(|e| e.to_string())?
                }
                EventKind::SystemExclusive(data) => (0xf0, data.clone()),
                EventKind::Escape(data) => (0xf7, data.clone()),
                EventKind::Meta { kind, data } => (0xff, [&[*kind], &data[..]].concat()),
            };
            output.extend(length(track)?);
            output.extend(event.delta.to_le_bytes());
            output.push(status);
            output.extend(length(data.len())?);
            output.extend(data);
        }
    }
    Ok(output)
}

fn length(value: usize) -> Result<[u8; 4], String> {
    u32::try_from(value)
        .map(u32::to_le_bytes)
        .map_err(|_| "the MIDI file is too large".to_owned())
}

pub(crate) fn decode(mut bytes: &[u8]) -> Result<MidiFile, String> {
    let format = match u16::from_le_bytes(take(&mut bytes)?) {
        0 => Format::SingleTrack,
        1 => Format::Parallel,
        2 => Format::Sequential,
        _ => return Err("unknown MIDI file format".to_owned()),
    };
    let word = u16::from_le_bytes(take(&mut bytes)?);
    let [high, low] = word.to_be_bytes();
    let division = if high >= 0x80 {
        Division::Smpte {
            frames_per_second: high.wrapping_neg(),
            ticks_per_frame: low,
        }
    } else {
        Division::TicksPerQuarter(word)
    };
    let tracks = u32::from_le_bytes(take(&mut bytes)?);
    if tracks > u32::from(u16::MAX) {
        return Err("too many tracks for a file".to_owned());
    }
    let mut tracks = vec![Vec::new(); tracks as usize];
    while !bytes.is_empty() {
        let track = u32::from_le_bytes(take(&mut bytes)?) as usize;
        let delta = u32::from_le_bytes(take(&mut bytes)?);
        let [status] = take(&mut bytes)?;
        let length = u32::from_le_bytes(take(&mut bytes)?) as usize;
        let (data, rest) = bytes.split_at_checked(length).ok_or_else(cut)?;
        bytes = rest;
        let kind = match (status, data) {
            (0xff, [kind, data @ ..]) => EventKind::Meta {
                kind: *kind,
                data: data.to_vec(),
            },
            (0xf0, _) => EventKind::SystemExclusive(data.to_vec()),
            (0xf7, _) => EventKind::Escape(data.to_vec()),
            _ => EventKind::Channel {
                channel: status & 0x0f,
                message: ChannelMessage::from_bytes(status, data).map_err(|e| e.to_string())?,
            },
        };
        tracks
            .get_mut(track)
            .ok_or("an event names a track that does not exist")?
            .push(Event { delta, kind });
    }
    Ok(MidiFile {
        format,
        division,
        tracks,
    })
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], String> {
    let (taken, rest) = bytes.split_first_chunk().ok_or_else(cut)?;
    *bytes = rest;
    Ok(*taken)
}

fn cut() -> String {
    "the list of MIDI events ends too early".to_owned()
}
