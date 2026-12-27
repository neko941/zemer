use crate::MidiError;

/// Meta event types defined by the specification.
pub mod meta {
    pub const SEQUENCE_NUMBER: u8 = 0x00;
    pub const TEXT: u8 = 0x01;
    pub const COPYRIGHT: u8 = 0x02;
    pub const TRACK_NAME: u8 = 0x03;
    pub const INSTRUMENT_NAME: u8 = 0x04;
    pub const LYRIC: u8 = 0x05;
    pub const MARKER: u8 = 0x06;
    pub const CUE_POINT: u8 = 0x07;
    pub const CHANNEL_PREFIX: u8 = 0x20;
    pub const END_OF_TRACK: u8 = 0x2f;
    pub const SET_TEMPO: u8 = 0x51;
    pub const SMPTE_OFFSET: u8 = 0x54;
    pub const TIME_SIGNATURE: u8 = 0x58;
    pub const KEY_SIGNATURE: u8 = 0x59;
    pub const SEQUENCER_SPECIFIC: u8 = 0x7f;
}

/// One event and the ticks since the event before it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub delta: u32,
    pub kind: EventKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EventKind {
    /// A message on one of the channels 0 to 15.
    Channel {
        channel: u8,
        message: ChannelMessage,
    },
    /// System exclusive data after the `F0` byte, normally ending in `F7`.
    SystemExclusive(Vec<u8>),
    /// Bytes to send as they are, from an `F7` event.
    Escape(Vec<u8>),
    /// A meta event with its type, see [`meta`], and its data.
    Meta { kind: u8, data: Vec<u8> },
}

/// Channel messages of MIDI 1.0. Values run from 0 to 127 except for the
/// pitch bend, which runs to 16383 with 8192 at rest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChannelMessage {
    NoteOff {
        key: u8,
        velocity: u8,
    },
    /// Velocity 0 also ends a note.
    NoteOn {
        key: u8,
        velocity: u8,
    },
    KeyPressure {
        key: u8,
        pressure: u8,
    },
    ControlChange {
        controller: u8,
        value: u8,
    },
    ProgramChange {
        program: u8,
    },
    ChannelPressure {
        pressure: u8,
    },
    PitchBend {
        value: u16,
    },
}

impl ChannelMessage {
    /// Data bytes that follow a status byte from `0x80` to `0xEF`.
    pub(crate) fn data_length(status: u8) -> usize {
        if matches!(status >> 4, 0xc | 0xd) {
            1
        } else {
            2
        }
    }

    /// Builds a message from its status byte and data bytes.
    pub fn from_bytes(status: u8, data: &[u8]) -> Result<Self, MidiError> {
        if !(0x80..0xf0).contains(&status) {
            return Err(MidiError("not a channel message status"));
        }
        if data.len() != Self::data_length(status) {
            return Err(MidiError("wrong number of data bytes in a message"));
        }
        if data.iter().any(|byte| *byte > 127) {
            return Err(MidiError("message data bytes must be below 128"));
        }
        let second = data.get(1).copied().unwrap_or(0);
        Ok(match status >> 4 {
            0x8 => Self::NoteOff {
                key: data[0],
                velocity: second,
            },
            0x9 => Self::NoteOn {
                key: data[0],
                velocity: second,
            },
            0xa => Self::KeyPressure {
                key: data[0],
                pressure: second,
            },
            0xb => Self::ControlChange {
                controller: data[0],
                value: second,
            },
            0xc => Self::ProgramChange { program: data[0] },
            0xd => Self::ChannelPressure { pressure: data[0] },
            _ => Self::PitchBend {
                value: (u16::from(second) << 7) | u16::from(data[0]),
            },
        })
    }

    /// High half of the status byte, the data bytes and how many of them count.
    fn parts(self) -> (u8, [u8; 2], usize) {
        match self {
            Self::NoteOff { key, velocity } => (0x80, [key, velocity], 2),
            Self::NoteOn { key, velocity } => (0x90, [key, velocity], 2),
            Self::KeyPressure { key, pressure } => (0xa0, [key, pressure], 2),
            Self::ControlChange { controller, value } => (0xb0, [controller, value], 2),
            Self::ProgramChange { program } => (0xc0, [program, 0], 1),
            Self::ChannelPressure { pressure } => (0xd0, [pressure, 0], 1),
            Self::PitchBend { value } => {
                // A value above 14 bits leaves a high byte that fails the check.
                let high = u8::try_from(value >> 7).unwrap_or(u8::MAX);
                (0xe0, [(value & 0x7f) as u8, high], 2)
            }
        }
    }

    /// Status byte and data bytes on a channel from 0 to 15.
    pub fn to_bytes(self, channel: u8) -> Result<(u8, Vec<u8>), MidiError> {
        let (status, data, length) = self.parts();
        if channel > 15 {
            return Err(MidiError("MIDI channels run from 0 to 15"));
        }
        if data.iter().any(|byte| *byte > 127) {
            return Err(MidiError("a MIDI message value is out of range"));
        }
        Ok((status | channel, data[..length].to_vec()))
    }
}

/// A time signature meta event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeSignature {
    pub numerator: u8,
    /// The written denominator is 2 to this power.
    pub denominator_power: u8,
    pub clocks_per_click: u8,
    pub thirty_seconds_per_quarter: u8,
}

impl EventKind {
    /// Tempo in microseconds per quarter note, if this sets one.
    pub fn tempo(&self) -> Option<u32> {
        match self {
            Self::Meta {
                kind: meta::SET_TEMPO,
                data,
            } => match data[..] {
                [a, b, c] => Some(u32::from_be_bytes([0, a, b, c])),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn time_signature(&self) -> Option<TimeSignature> {
        match self {
            Self::Meta {
                kind: meta::TIME_SIGNATURE,
                data,
            } => match data[..] {
                [
                    numerator,
                    denominator_power,
                    clocks_per_click,
                    thirty_seconds_per_quarter,
                ] => Some(TimeSignature {
                    numerator,
                    denominator_power,
                    clocks_per_click,
                    thirty_seconds_per_quarter,
                }),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn is_end_of_track(&self) -> bool {
        matches!(
            self,
            Self::Meta {
                kind: meta::END_OF_TRACK,
                ..
            }
        )
    }
}
