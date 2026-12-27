use crate::{Division, Event, EventKind, Format, MidiError, MidiFile, meta};

const LARGEST: u32 = 0x0fff_ffff;

pub(crate) fn to_bytes(file: &MidiFile) -> Result<Vec<u8>, MidiError> {
    if file.format == Format::SingleTrack && file.tracks.len() != 1 {
        return Err(MidiError("a format 0 MIDI file has exactly one track"));
    }
    let count =
        u16::try_from(file.tracks.len()).map_err(|_| MidiError("too many tracks for a file"))?;
    let format: u16 = match file.format {
        Format::SingleTrack => 0,
        Format::Parallel => 1,
        Format::Sequential => 2,
    };
    let division = match file.division {
        Division::TicksPerQuarter(ticks @ 1..=0x7fff) => ticks.to_be_bytes(),
        Division::Smpte {
            frames_per_second: rate @ (24 | 25 | 29 | 30),
            ticks_per_frame: ticks @ 1..,
        } => [rate.wrapping_neg(), ticks],
        _ => return Err(MidiError("invalid MIDI time division")),
    };
    let mut output = b"MThd\x00\x00\x00\x06".to_vec();
    output.extend(format.to_be_bytes());
    output.extend(count.to_be_bytes());
    output.extend(division);
    for track in &file.tracks {
        let data = track_bytes(track)?;
        let size = u32::try_from(data.len()).map_err(|_| MidiError("a MIDI track is too large"))?;
        output.extend(b"MTrk");
        output.extend(size.to_be_bytes());
        output.extend(data);
    }
    Ok(output)
}

fn track_bytes(events: &[Event]) -> Result<Vec<u8>, MidiError> {
    let mut output = Vec::new();
    let mut running = None;
    // Time of end-of-track events that were left out.
    let mut waiting = 0_u32;
    for event in events {
        let delta = waiting
            .checked_add(event.delta)
            .ok_or(MidiError("a MIDI event is too far from the one before"))?;
        if event.kind.is_end_of_track() {
            waiting = delta;
            continue;
        }
        waiting = 0;
        variable(&mut output, delta)?;
        match &event.kind {
            EventKind::Channel { channel, message } => {
                let (status, data) = message.to_bytes(*channel)?;
                if running != Some(status) {
                    output.push(status);
                    running = Some(status);
                }
                output.extend(data);
                continue;
            }
            EventKind::SystemExclusive(data) => {
                output.push(0xf0);
                block(&mut output, data)?;
            }
            EventKind::Escape(data) => {
                output.push(0xf7);
                block(&mut output, data)?;
            }
            EventKind::Meta { kind, data } => {
                if *kind > 127 {
                    return Err(MidiError("meta event types must be below 128"));
                }
                output.extend([0xff, *kind]);
                block(&mut output, data)?;
            }
        }
        running = None;
    }
    variable(&mut output, waiting)?;
    output.extend([0xff, meta::END_OF_TRACK, 0]);
    Ok(output)
}

fn block(output: &mut Vec<u8>, data: &[u8]) -> Result<(), MidiError> {
    variable(
        output,
        u32::try_from(data.len()).map_err(|_| MidiError("a MIDI event is too large"))?,
    )?;
    output.extend_from_slice(data);
    Ok(())
}

fn variable(output: &mut Vec<u8>, value: u32) -> Result<(), MidiError> {
    if value > LARGEST {
        return Err(MidiError("a number is too large for a MIDI file"));
    }
    for shift in [21, 14, 7] {
        if value >> shift != 0 {
            output.push((value >> shift) as u8 | 0x80);
        }
    }
    output.push((value & 0x7f) as u8);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChannelMessage;

    fn channel(delta: u32, channel: u8, message: ChannelMessage) -> Event {
        Event {
            delta,
            kind: EventKind::Channel { channel, message },
        }
    }

    fn note(delta: u32, key: u8, velocity: u8) -> Event {
        channel(delta, 0, ChannelMessage::NoteOn { key, velocity })
    }

    fn end(delta: u32) -> Event {
        Event {
            delta,
            kind: EventKind::Meta {
                kind: meta::END_OF_TRACK,
                data: Vec::new(),
            },
        }
    }

    fn file(events: Vec<Event>) -> MidiFile {
        MidiFile {
            format: Format::SingleTrack,
            division: Division::TicksPerQuarter(96),
            tracks: vec![events],
        }
    }

    #[test]
    fn variable_numbers_follow_the_table_in_the_specification() {
        let cases: [(u32, &[u8]); 8] = [
            (0, &[0]),
            (0x40, &[0x40]),
            (0x7f, &[0x7f]),
            (0x80, &[0x81, 0]),
            (0x2000, &[0xc0, 0]),
            (0x3fff, &[0xff, 0x7f]),
            (0x10_0000, &[0xc0, 0x80, 0]),
            (LARGEST, &[0xff, 0xff, 0xff, 0x7f]),
        ];
        for (value, want) in cases {
            let mut got = Vec::new();
            variable(&mut got, value).unwrap();
            assert_eq!(got, want);
        }
        assert!(variable(&mut Vec::new(), LARGEST + 1).is_err());
    }

    #[test]
    fn every_kind_of_event_survives() {
        let mut events = vec![
            Event {
                delta: 0,
                kind: EventKind::Meta {
                    kind: meta::SET_TEMPO,
                    data: vec![7, 0xa1, 0x20],
                },
            },
            note(3, 60, 100),
            note(200, 60, 0),
            channel(
                0,
                9,
                ChannelMessage::NoteOff {
                    key: 1,
                    velocity: 2,
                },
            ),
            channel(
                1,
                1,
                ChannelMessage::KeyPressure {
                    key: 1,
                    pressure: 2,
                },
            ),
            channel(
                1,
                2,
                ChannelMessage::ControlChange {
                    controller: 64,
                    value: 127,
                },
            ),
            channel(1, 3, ChannelMessage::ProgramChange { program: 12 }),
            channel(1, 4, ChannelMessage::ChannelPressure { pressure: 9 }),
            channel(1, 5, ChannelMessage::PitchBend { value: 16_383 }),
            Event {
                delta: 5,
                kind: EventKind::SystemExclusive(vec![0x7e, 0x7f, 9, 1, 0xf7]),
            },
            Event {
                delta: 5,
                kind: EventKind::Escape(vec![0xf3, 1]),
            },
            Event {
                delta: 0,
                kind: EventKind::Meta {
                    kind: 0x60,
                    data: vec![1; 300],
                },
            },
            end(20_000),
        ];
        let bytes = file(events.clone()).to_bytes().unwrap();
        assert_eq!(MidiFile::parse(&bytes).unwrap(), file(events.clone()));

        // A missing end is added, and one in the middle gives up its time.
        events.pop();
        events.insert(1, end(10));
        let parsed = MidiFile::parse(&file(events).to_bytes().unwrap()).unwrap();
        assert_eq!(parsed.tracks[0][1], note(13, 60, 100));
        assert_eq!(parsed.tracks[0].last(), Some(&end(0)));
    }

    #[test]
    fn repeated_status_bytes_are_left_out() {
        let bytes = file(vec![note(0, 60, 1), note(1, 61, 1)])
            .to_bytes()
            .unwrap();
        assert_eq!(bytes[22..], [0, 0x90, 60, 1, 1, 61, 1, 0, 0xff, 0x2f, 0]);
    }

    #[test]
    fn rejects_values_a_file_cannot_hold() {
        for event in [
            note(0, 128, 1),
            channel(0, 16, ChannelMessage::ProgramChange { program: 0 }),
            channel(0, 0, ChannelMessage::PitchBend { value: 16_384 }),
            note(LARGEST + 1, 1, 1),
        ] {
            assert!(file(vec![event]).to_bytes().is_err());
        }
        let mut two = file(Vec::new());
        two.tracks.push(Vec::new());
        assert!(two.to_bytes().is_err());
        two.format = Format::Parallel;
        two.division = Division::TicksPerQuarter(0x8000);
        assert!(two.to_bytes().is_err());
        two.division = Division::Smpte {
            frames_per_second: 25,
            ticks_per_frame: 40,
        };
        let bytes = two.to_bytes().unwrap();
        assert_eq!(MidiFile::parse(&bytes).unwrap().division, two.division);
    }

    #[test]
    fn damaged_files_give_errors_and_never_panic() {
        let good = file(vec![note(0, 60, 100), note(128, 60, 0), end(5)])
            .to_bytes()
            .unwrap();
        for length in 0..good.len() {
            assert!(MidiFile::parse(&good[..length]).is_err(), "{length}");
        }
        for at in 0..good.len() {
            for value in [0, 0x7f, 0x80, 0xf0, 0xf7, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = MidiFile::parse(&bad);
            }
        }
    }

    #[test]
    fn running_status_continues_after_a_meta_event_and_unknown_chunks_are_skipped() {
        let mut bytes = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60".to_vec();
        bytes.extend(b"XFIH\x00\x00\x00\x02ab");
        bytes.extend(b"MTrk\x00\x00\x00\x0f");
        bytes.extend([0, 0x90, 60, 1, 0, 0xff, 1, 1, b'x', 2, 60, 0, 0, 0xff, 0x2f]);
        assert!(MidiFile::parse(&bytes).is_err());
        let size = bytes.iter().position(|b| *b == b'k').unwrap() + 4;
        bytes[size] = 0x10;
        bytes.push(0);
        let parsed = MidiFile::parse(&bytes).unwrap();
        assert_eq!(parsed.tracks[0][2], note(2, 60, 0));
    }
}
