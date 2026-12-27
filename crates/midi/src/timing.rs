use crate::{Division, Event, Format, MidiFile};

/// Tempo until a file sets one, in microseconds per quarter note: 120 beats a
/// minute.
pub const DEFAULT_TEMPO: u32 = 500_000;

/// Puts the events of tracks that play together in one time order. Events at
/// the same tick keep the order of their tracks. End-of-track events give way
/// to a single one at the last tick.
pub fn merge_tracks(tracks: &[Vec<Event>]) -> Vec<(u64, &Event)> {
    let mut merged: Vec<_> = tracks.iter().flat_map(|track| with_ticks(track)).collect();
    merged.sort_by_key(|(tick, _)| *tick);
    let end = merged
        .iter()
        .rev()
        .find(|(_, event)| event.kind.is_end_of_track())
        .copied();
    merged.retain(|(_, event)| !event.kind.is_end_of_track());
    if let Some((tick, event)) = end {
        let last = merged.last().map_or(0, |(last, _)| *last);
        merged.push((tick.max(last), event));
    }
    merged
}

/// Events of one track with their tick from its start.
fn with_ticks(track: &[Event]) -> impl Iterator<Item = (u64, &Event)> {
    track.iter().scan(0_u64, |tick, event| {
        *tick += u64::from(event.delta);
        Some((*tick, event))
    })
}

/// The time in seconds of every tick, from the tempo events of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct TempoMap {
    /// First tick, its time, and the seconds per tick from there on.
    changes: Vec<(u64, f64, f64)>,
}

impl TempoMap {
    /// Uses the tempo events of all tracks, or, in a file of independent
    /// sequences, those of the first.
    pub fn new(file: &MidiFile) -> Self {
        let ticks = match file.division {
            Division::TicksPerQuarter(ticks) => f64::from(ticks),
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } => {
                let rate = if frames_per_second == 29 {
                    30_000.0 / 1001.0
                } else {
                    f64::from(frames_per_second)
                };
                return Self {
                    changes: vec![(0, 0.0, 1.0 / (rate * f64::from(ticks_per_frame)))],
                };
            }
        };
        let seconds_per_tick = |tempo: u32| f64::from(tempo) * 1e-6 / ticks;
        let mut map = Self {
            changes: vec![(0, 0.0, seconds_per_tick(DEFAULT_TEMPO))],
        };
        let tracks = match file.format {
            Format::Sequential => &file.tracks[..file.tracks.len().min(1)],
            _ => &file.tracks[..],
        };
        for (tick, event) in merge_tracks(tracks) {
            if let Some(tempo) = event.kind.tempo() {
                let time = map.seconds(tick);
                if map.changes.last().is_some_and(|last| last.0 == tick) {
                    map.changes.pop();
                }
                map.changes.push((tick, time, seconds_per_tick(tempo)));
            }
        }
        map
    }

    pub fn seconds(&self, tick: u64) -> f64 {
        let index = self.changes.partition_point(|change| change.0 <= tick);
        let (start, time, length) = self.changes[index - 1];
        time + (tick - start) as f64 * length
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelMessage, EventKind, meta};

    fn tempo(delta: u32, tempo: u32) -> Event {
        Event {
            delta,
            kind: EventKind::Meta {
                kind: meta::SET_TEMPO,
                data: tempo.to_be_bytes()[1..].to_vec(),
            },
        }
    }

    fn note(delta: u32, key: u8) -> Event {
        Event {
            delta,
            kind: EventKind::Channel {
                channel: 0,
                message: ChannelMessage::NoteOn { key, velocity: 1 },
            },
        }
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

    #[test]
    fn tempo_changes_in_any_track_move_later_ticks() {
        let mut file = MidiFile {
            format: Format::Parallel,
            division: Division::TicksPerQuarter(100),
            tracks: vec![
                vec![note(0, 1)],
                vec![tempo(200, 1_000_000), tempo(100, 250_000)],
            ],
        };
        let map = TempoMap::new(&file);
        for (tick, want) in [(0, 0.0), (100, 0.5), (200, 1.0), (300, 2.0), (400, 2.25)] {
            assert!((map.seconds(tick) - want).abs() < 1e-12, "{tick}");
        }
        file.format = Format::Sequential;
        assert!((TempoMap::new(&file).seconds(400) - 2.0).abs() < 1e-12);
        file.division = Division::Smpte {
            frames_per_second: 25,
            ticks_per_frame: 40,
        };
        assert!((TempoMap::new(&file).seconds(1500) - 1.5).abs() < 1e-12);
    }

    #[test]
    fn a_tempo_at_the_first_tick_replaces_the_default() {
        let file = MidiFile {
            format: Format::SingleTrack,
            division: Division::TicksPerQuarter(100),
            tracks: vec![vec![tempo(0, 1_000_000)]],
        };
        assert_eq!(TempoMap::new(&file).seconds(50), 0.5);
    }

    #[test]
    fn merging_keeps_track_order_at_equal_ticks() {
        let tracks = [
            vec![note(0, 1), note(10, 2), end(0)],
            vec![note(5, 3), note(5, 4), end(30)],
        ];
        let merged = merge_tracks(&tracks);
        let ticks: Vec<_> = merged.iter().map(|(tick, _)| *tick).collect();
        assert_eq!(ticks, [0, 5, 10, 10, 40]);
        assert_eq!(merged[2].1, &tracks[0][1]);
        assert_eq!(merged[3].1, &tracks[1][1]);
        assert!(merged[4].1.kind.is_end_of_track());
    }
}
