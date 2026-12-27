//! Standard MIDI Files, written from the Standard MIDI Files 1.0 and MIDI 1.0
//! specifications.
//!
//! [`MidiFile`] reads and writes files of format 0, 1 and 2 without losing
//! events: meta events and system exclusive data that this crate does not
//! interpret are kept as bytes. [`TempoMap`] turns ticks into seconds, and
//! [`merge_tracks`] puts the events of several tracks in one time order.
//!
//! A MIDI file holds notes, not sound, so there is nothing here to decode to
//! PCM.

mod event;
mod read;
mod timing;
mod write;

use std::{error::Error, fmt};

pub use event::{ChannelMessage, Event, EventKind, TimeSignature, meta};
pub use timing::{DEFAULT_TEMPO, TempoMap, merge_tracks};

/// A MIDI file or event that cannot be read or written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MidiError(pub &'static str);

impl fmt::Display for MidiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Error for MidiError {}

/// How the tracks of a file relate to each other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// One track holding everything.
    SingleTrack,
    /// Tracks that play together.
    Parallel,
    /// Independent sequences.
    Sequential,
}

/// What one tick is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Division {
    /// Ticks in a quarter note, from 1 to 32767; tempo events set its length.
    TicksPerQuarter(u16),
    /// Ticks of fixed length: SMPTE frames per second (24, 25, 29 for 29.97
    /// drop-frame, or 30) and ticks in each frame.
    Smpte {
        frames_per_second: u8,
        ticks_per_frame: u8,
    },
}

/// A complete MIDI file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MidiFile {
    pub format: Format,
    pub division: Division,
    pub tracks: Vec<Vec<Event>>,
}

impl MidiFile {
    /// Parses the bytes of a file. Chunks of unknown type are skipped, as the
    /// specification asks.
    pub fn parse(bytes: &[u8]) -> Result<Self, MidiError> {
        read::parse(bytes)
    }

    /// Serialises the file, using running status. Each track is given exactly
    /// one end-of-track event, at its end; the time of any others goes to the
    /// event after them.
    pub fn to_bytes(&self) -> Result<Vec<u8>, MidiError> {
        write::to_bytes(self)
    }
}
