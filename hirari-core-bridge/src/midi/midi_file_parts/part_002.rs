

/// Exports notes, clip-controller events, tempo changes, and time
/// signatures in one SMF transaction. Controllers land in the track
/// chunk of their `track_id` (a controllers-only track still gets a
/// chunk), encoded as pitch-bend/CC channel events on each event's
/// export channel, so an imported SMF's bend/CC lanes survive export
/// instead of being dropped with the notes-only path (and, on tracks
/// carrying notes, re-import onto the same lanes). Returns the number
/// of exported notes, matching
/// [`write_standard_midi_with_maps`].
pub fn write_standard_midi_with_maps_and_controllers(
    path: &Path,
    notes: &[MidiExportNote],
    controllers: &[MidiExportController],
    tempo_map: &[TempoEventContract],
    time_signature_map: &[TimeSignatureEventContract],
) -> Result<usize, String> {
    if path.as_os_str().is_empty()
        || notes.len() > MAX_NOTES
        || controllers.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS
    {
        return Err("invalid MIDI export path or note count".into());
    }
    let mut grouped = BTreeMap::<u32, Vec<MidiEvent>>::new();
    for positioned in notes {
        let note = &positioned.note;
        note.validate().map_err(|error| error.to_string())?;
        if !positioned.start_beat.is_finite()
            || !positioned.end_beat.is_finite()
            || positioned.start_beat < 0.0
            || positioned.end_beat < positioned.start_beat
        {
            return Err("invalid MIDI note beat position".into());
        }
        let start = beat_to_tick(positioned.start_beat)
            .ok_or_else(|| "MIDI note start is out of range".to_owned())?;
        let end = beat_to_tick(positioned.end_beat)
            .ok_or_else(|| "MIDI note end is out of range".to_owned())?
            .max(start.saturating_add(1));
        let channel = note.midi_channel;
        let entry = grouped.entry(note.track_id).or_default();
        entry.push(MidiEvent {
            tick: start,
            kind: EventKind::NoteOn,
            channel,
            pitch: note.pitch,
            velocity: note.velocity,
        });
        if !note.lyric.is_empty() {
            entry.push(MidiEvent {
                tick: start,
                kind: EventKind::Lyric(note.lyric.clone()),
                channel,
                pitch: 0,
                velocity: 0,
            });
        }
        entry.push(MidiEvent {
            tick: end,
            kind: EventKind::NoteOff,
            channel,
            pitch: note.pitch,
            velocity: 0,
        });
    }
    for positioned in controllers {
        let event = &positioned.event;
        event.validate().map_err(|error| error.to_string())?;
        if !positioned.start_beat.is_finite()
            || positioned.start_beat < 0.0
            || positioned.channel > 15
        {
            return Err("invalid MIDI controller beat position".into());
        }
        let tick = beat_to_tick(positioned.start_beat)
            .ok_or_else(|| "MIDI controller position is out of range".to_owned())?;
        let kind = match event.kind {
            ClipControllerKind::PitchBend => ImportedMidiControllerKind::PitchBend,
            ClipControllerKind::Cc { number } => ImportedMidiControllerKind::Cc { number },
        };
        grouped
            .entry(event.track_id)
            .or_default()
            .push(MidiEvent {
                tick,
                kind: EventKind::Controller(kind, event.value),
                channel: positioned.channel,
                pitch: 0,
                velocity: 0,
            });
    }

    let track_count = grouped.len().saturating_add(1);
    if track_count > usize::from(u16::MAX) {
        return Err("too many MIDI tracks".into());
    }
    let mut file_data = Vec::new();
    file_data.extend_from_slice(b"MThd");
    push_u32(&mut file_data, 6);
    push_u16(&mut file_data, 1);
    push_u16(&mut file_data, track_count as u16);
    push_u16(&mut file_data, PPQ as u16);
    file_data.extend_from_slice(&tempo_track(tempo_map, time_signature_map)?);

    for (_track_id, mut events) in grouped {
        // Note-offs precede note-ons at the same tick to avoid stuck/retriggered
        // voices in strict external MIDI readers.
        events.sort_by_key(|event| {
            let order = match &event.kind {
                EventKind::NoteOff => 0u8,
                EventKind::Lyric(_) => 1,
                EventKind::Controller(..) => 2,
                EventKind::NoteOn => 3,
            };
            (event.tick, order)
        });
        let mut encoded = Vec::new();
        let mut cursor = 0u32;
        for event in events {
            push_vlq(&mut encoded, event.tick.saturating_sub(cursor));
            match event.kind {
                EventKind::NoteOff => {
                    encoded.push(0x80 | event.channel);
                    encoded.push(event.pitch);
                    encoded.push(0);
                }
                EventKind::NoteOn => {
                    encoded.push(0x90 | event.channel);
                    encoded.push(event.pitch);
                    encoded.push(event.velocity);
                }
                EventKind::Lyric(text) => {
                    encoded.extend_from_slice(&[0xff, 0x05]);
                    push_vlq(&mut encoded, text.len() as u32);
                    encoded.extend_from_slice(text.as_bytes());
                }
                EventKind::Controller(kind, value) => match kind {
                    ImportedMidiControllerKind::PitchBend => {
                        // Validation bounds value to -8192..=8191, so the
                        // unsigned 14-bit pair always fits without clamping.
                        let raw = (value + 8192) as u32;
                        encoded.push(0xe0 | event.channel);
                        encoded.push((raw & 0x7f) as u8);
                        encoded.push(((raw >> 7) & 0x7f) as u8);
                    }
                    ImportedMidiControllerKind::Cc { number } => {
                        encoded.push(0xb0 | event.channel);
                        encoded.push(number);
                        encoded.push(value as u8);
                    }
                },
            }
            cursor = event.tick;
        }
        encoded.extend_from_slice(&[0, 0xff, 0x2f, 0]);
        file_data.extend_from_slice(&track_chunk(encoded));
    }

    let parent = crate::support_parent_dir::parent_or_dot(path);
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "MIDI export filename is invalid".to_owned())?;
    let temporary = parent.join(format!(".{name}.hirari-midi-{}.tmp", std::process::id()));
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&file_data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(notes.len())
}

#[cfg(test)]
#[path = "../midi_file_tests.rs"]
mod tests;

#[cfg(test)]
mod controller_tests {
    use super::{
        parse_standard_midi, write_standard_midi_with_maps_and_controllers, ImportedMidiController,
        ImportedMidiControllerKind, MidiExportController,
    };
    use crate::project_contracts::{
        ClipControllerEventContract, ClipControllerKind, TempoEventContract,
    };

    fn vlq(mut value: u32) -> Vec<u8> {
        let mut bytes = vec![(value & 0x7f) as u8];
        value >>= 7;
        while value != 0 {
            bytes.push(((value & 0x7f) as u8) | 0x80);
            value >>= 7;
        }
        bytes.reverse();
        bytes
    }

    fn event(delta: u32, bytes: &[u8]) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(bytes);
        out
    }

    /// Format-0 SMF (PPQ 480) with pitch bend on ch0/ch1, CC1/CC11 on
    /// ch0 (the second CC11 via running status), a programme change
    /// that must stay discarded, and one note spanning the events.
    fn smf_with_controllers() -> Vec<u8> {
        let mut track = Vec::new();
        track.extend(event(0, &[0xff, 0x03, 4, b'L', b'e', b'a', b'd']));
        // Bend ch0 center (raw 8192 -> 0) at tick 0.
        track.extend(event(0, &[0xe0, 0x00, 0x40]));
        // CC1 = 42 at tick 0.
        track.extend(event(0, &[0xb0, 1, 42]));
        // Programme change ch0 at tick 0: parsed, never retained.
        track.extend(event(0, &[0xc0, 7]));
        track.extend(event(0, &[0x90, 60, 100]));
        // Bend ch1 max (raw 16383 -> 8191) at tick 240.
        track.extend(event(240, &[0xe1, 0x7f, 0x7f]));
        // CC11 = 99 at tick 240, then running-status CC11 = 100 at 480.
        track.extend(event(0, &[0xb0, 11, 99]));
        track.extend(event(240, &[11, 100]));
        // Bend ch0 min (raw 0 -> -8192) at tick 720.
        track.extend(event(240, &[0xe0, 0x00, 0x00]));
        track.extend(event(240, &[0x80, 60, 0]));
        track.extend(event(0, &[0xff, 0x2f, 0]));

        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&480u16.to_be_bytes());
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(&track);
        out
    }

    #[test]
    fn smf_controllers_are_retained_with_values_ticks_and_channels() {
        let parsed = parse_standard_midi(&smf_with_controllers()).expect("SMF must parse");
        assert_eq!(parsed.tracks.len(), 1);
        let track = &parsed.tracks[0];
        assert_eq!(track.name, "Lead");
        assert_eq!(track.notes.len(), 1);
        assert_eq!(track.notes[0].start_tick, 0);
        assert_eq!(track.notes[0].end_tick, 960);
        assert_eq!(
            track.controllers,
            vec![
                ImportedMidiController {
                    tick: 0,
                    kind: ImportedMidiControllerKind::PitchBend,
                    value: 0,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 0,
                    kind: ImportedMidiControllerKind::Cc { number: 1 },
                    value: 42,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 240,
                    kind: ImportedMidiControllerKind::PitchBend,
                    value: 8191,
                    midi_channel: 1,
                },
                ImportedMidiController {
                    tick: 240,
                    kind: ImportedMidiControllerKind::Cc { number: 11 },
                    value: 99,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 480,
                    kind: ImportedMidiControllerKind::Cc { number: 11 },
                    value: 100,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 720,
                    kind: ImportedMidiControllerKind::PitchBend,
                    value: -8192,
                    midi_channel: 0,
                },
            ],
            "bend/CC events (incl. running status) retained in file order; \
             the programme change has no lane kind and stays discarded"
        );
    }

    fn export_controller(
        beat: f64,
        kind: ClipControllerKind,
        value: i32,
        channel: u8,
    ) -> MidiExportController {
        MidiExportController {
            event: ClipControllerEventContract {
                track_id: 7,
                region_id: 0,
                kind,
                sample: 0,
                value,
            },
            start_beat: beat,
            channel,
        }
    }

    #[test]
    fn exported_controllers_round_trip_through_the_parser() {
        let path = std::env::temp_dir()
            .join(format!("hirari-smf-export-controllers-{}.mid", std::process::id()));
        let controllers = [
            export_controller(0.0, ClipControllerKind::PitchBend, -8192, 0),
            export_controller(0.0, ClipControllerKind::Cc { number: 11 }, 99, 0),
            export_controller(0.5, ClipControllerKind::Cc { number: 1 }, 42, 5),
            export_controller(1.5, ClipControllerKind::PitchBend, 8191, 0),
        ];
        let count = write_standard_midi_with_maps_and_controllers(
            &path,
            &[],
            &controllers,
            &[TempoEventContract {
                beat: 0.0,
                bpm: 120.0,
                ramp: false,
            }],
            &[],
        )
        .expect("SMF export with controllers must succeed");
        assert_eq!(count, 0, "the export count stays the note count");
        let bytes = std::fs::read(&path).expect("read back exported SMF");
        let parsed = parse_standard_midi(&bytes).expect("exported SMF must parse");
        let _ = std::fs::remove_file(&path);
        assert_eq!(parsed.tracks.len(), 2, "conductor plus the controller track");
        assert_eq!(
            parsed.tracks[1].controllers,
            vec![
                ImportedMidiController {
                    tick: 0,
                    kind: ImportedMidiControllerKind::PitchBend,
                    value: -8192,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 0,
                    kind: ImportedMidiControllerKind::Cc { number: 11 },
                    value: 99,
                    midi_channel: 0,
                },
                ImportedMidiController {
                    tick: 240,
                    kind: ImportedMidiControllerKind::Cc { number: 1 },
                    value: 42,
                    midi_channel: 5,
                },
                ImportedMidiController {
                    tick: 720,
                    kind: ImportedMidiControllerKind::PitchBend,
                    value: 8191,
                    midi_channel: 0,
                },
            ],
            "bend/CC events must survive export -> parse with ticks, values and channels"
        );
    }

    #[test]
    fn an_out_of_range_export_channel_is_refused_without_publishing() {
        let path = std::env::temp_dir()
            .join(format!("hirari-smf-export-bad-channel-{}.mid", std::process::id()));
        let controllers = [export_controller(
            0.0,
            ClipControllerKind::Cc { number: 1 },
            42,
            16,
        )];
        assert!(write_standard_midi_with_maps_and_controllers(
            &path,
            &[],
            &controllers,
            &[TempoEventContract {
                beat: 0.0,
                bpm: 120.0,
                ramp: false,
            }],
            &[],
        )
        .is_err());
        assert!(!path.exists(), "a refused export must not publish a file");
    }

    #[test]
    fn smf_track_without_controllers_has_an_empty_controller_list() {
        let mut track = Vec::new();
        track.extend(event(0, &[0x90, 60, 100]));
        track.extend(event(480, &[0x80, 60, 0]));
        track.extend(event(0, &[0xff, 0x2f, 0]));
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MThd");
        bytes.extend_from_slice(&6u32.to_be_bytes());
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&480u16.to_be_bytes());
        bytes.extend_from_slice(b"MTrk");
        bytes.extend_from_slice(&(track.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&track);

        let parsed = parse_standard_midi(&bytes).expect("SMF must parse");
        assert_eq!(parsed.tracks[0].notes.len(), 1);
        assert!(parsed.tracks[0].controllers.is_empty());
    }
}
