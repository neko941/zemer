MIDI files
----------

``zemer-midi`` reads and writes Standard MIDI Files of format 0, 1 and 2, with
time counted in ticks per quarter note or in SMPTE frames. It is written from
the Standard MIDI Files 1.0 and MIDI 1.0 specifications. A MIDI file holds
notes and not sound, so Zemer inspects it but does not convert it to audio.

Channel messages, meta events and system exclusive data all survive a read and
a write. Meta events that the crate does not interpret, such as key signatures
or sequencer data, keep their bytes. The reader accepts running status and
unknown chunks between tracks, and rejects truncated tracks, bad lengths and
data bytes above 127 with an error. The writer uses running status and adds an
end-of-track event where one is missing.

``TempoMap`` turns ticks into seconds across tempo changes, and
``merge_tracks`` puts the events of all tracks in one time order.

.. code-block:: console

   zemer inspect song.mid
   zemer inspect --json song.mid

The report gives the file format, the time division, the playing time, the
first tempo and time signature, and for each track its name, number of notes,
number of events and channels.

.. code-block:: rust

   use midi::{MidiFile, TempoMap};

   let file = MidiFile::parse(&std::fs::read("song.mid")?)?;
   let tempo = TempoMap::new(&file);
   println!("bar 2 starts at {} s", tempo.seconds(4 * 480));
