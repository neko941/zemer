use crate::{ChannelMessage, Division, Event, EventKind, Format, MidiError, MidiFile};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], MidiError> {
        let (taken, rest) = self
            .0
            .split_at_checked(length)
            .ok_or(MidiError("the MIDI data ends too early"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, MidiError> {
        Ok(self.take(1)?[0])
    }

    /// A number of up to 28 bits, seven to a byte, highest first.
    fn variable(&mut self) -> Result<u32, MidiError> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            value = (value << 7) | u32::from(byte & 0x7f);
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(MidiError("a variable-length number is too long"))
    }

    fn block(&mut self) -> Result<Vec<u8>, MidiError> {
        let length = self.variable()? as usize;
        Ok(self.take(length)?.to_vec())
    }

    fn chunk(&mut self) -> Result<(&'a [u8], &'a [u8]), MidiError> {
        let name = self.take(4)?;
        let size = self.take(4)?;
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
        let size = usize::try_from(size).map_err(|_| MidiError("a MIDI chunk is too large"))?;
        Ok((name, self.take(size)?))
    }
}

pub(crate) fn parse(bytes: &[u8]) -> Result<MidiFile, MidiError> {
    let mut reader = Reader(bytes);
    if !bytes.starts_with(b"MThd") {
        return Err(MidiError("not a Standard MIDI File"));
    }
    let (_, header) = reader.chunk()?;
    let header = header
        .get(..6)
        .ok_or(MidiError("the MIDI header is too short"))?;
    let word = |at: usize| u16::from_be_bytes([header[at], header[at + 1]]);
    let format = match word(0) {
        0 => Format::SingleTrack,
        1 => Format::Parallel,
        2 => Format::Sequential,
        _ => return Err(MidiError("unknown MIDI file format")),
    };
    let division = division(word(4))?;
    let count = usize::from(word(2));
    let mut tracks = Vec::new();
    while tracks.len() < count {
        let (name, data) = reader.chunk()?;
        if name == b"MTrk" {
            tracks.push(track(data)?);
        }
    }
    Ok(MidiFile {
        format,
        division,
        tracks,
    })
}

fn division(word: u16) -> Result<Division, MidiError> {
    let [high, low] = word.to_be_bytes();
    if high < 0x80 {
        return if word == 0 {
            Err(MidiError("a MIDI file needs at least one tick per quarter"))
        } else {
            Ok(Division::TicksPerQuarter(word))
        };
    }
    // The frame rate is stored negated.
    let frames_per_second = high.wrapping_neg();
    if low == 0 || !matches!(frames_per_second, 24 | 25 | 29 | 30) {
        return Err(MidiError("unknown SMPTE time division"));
    }
    Ok(Division::Smpte {
        frames_per_second,
        ticks_per_frame: low,
    })
}

fn track(data: &[u8]) -> Result<Vec<Event>, MidiError> {
    let mut reader = Reader(data);
    let mut events = Vec::new();
    let mut running = None;
    while !reader.0.is_empty() {
        let delta = reader.variable()?;
        let first = reader.byte()?;
        let kind = match first {
            0xff => {
                // Some programs carry running status across meta events, which
                // the specification does not allow, so it is kept here.
                let kind = reader.byte()?;
                EventKind::Meta {
                    kind,
                    data: reader.block()?,
                }
            }
            0xf0 | 0xf7 => {
                running = None;
                let data = reader.block()?;
                if first == 0xf0 {
                    EventKind::SystemExclusive(data)
                } else {
                    EventKind::Escape(data)
                }
            }
            0xf1.. => return Err(MidiError("a MIDI file holds a system message")),
            _ => {
                let (status, start) = if first < 0x80 {
                    let status = running.ok_or(MidiError("a MIDI message has no status byte"))?;
                    (status, Some(first))
                } else {
                    (first, None)
                };
                running = Some(status);
                let missing = ChannelMessage::data_length(status) - usize::from(start.is_some());
                let mut bytes: Vec<u8> = start.into_iter().collect();
                bytes.extend_from_slice(reader.take(missing)?);
                EventKind::Channel {
                    channel: status & 0x0f,
                    message: ChannelMessage::from_bytes(status, &bytes)?,
                }
            }
        };
        events.push(Event { delta, kind });
    }
    Ok(events)
}
