impl HirariCore {
    /// Turns the selected notes of one track into a repeating arpeggio
    /// pattern across their span, in one native undo step.
    ///
    /// The request is JSON: `track_id`, `note_indexes` (canonical editor
    /// indexes, the same ones `midi_notes_json` and the piano-roll
    /// selection use), `rate` (beats per step, 0.0625..=4.0), `pattern`
    /// (`up`, `down`, `updown`, `downup` or `as_played`), `octaves`
    /// (1..=4) and `gate` (0.05..=1.0 of a step). The selected notes
    /// define the chord and the span (earliest start to latest end);
    /// they are replaced by step notes starting at the span start, each
    /// held for `rate * gate` beats. Pitch patterns use unique pitches
    /// in ascending order and repeat across octaves (octave shifts that
    /// leave 0..=127 are skipped); `as_played` keeps the request's
    /// selection order. Refusals leave the notes untouched and record
    /// no undo entry.
    pub fn arpeggiate_midi_selection_json(&self, request_json: &str) -> String {
        let request: serde_json::Value = match serde_json::from_str(request_json) {
            Ok(value) => value,
            Err(_) => return arpeggiator_error_json("invalid_request"),
        };
        let Some(track_id) = request["track_id"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| value != 0)
        else {
            return arpeggiator_error_json("invalid_request");
        };
        let Some(index_values) = request["note_indexes"].as_array() else {
            return arpeggiator_error_json("invalid_request");
        };
        let mut indexes_ordered: Vec<usize> = Vec::with_capacity(index_values.len());
        for value in index_values {
            let Some(index) = value.as_u64().and_then(|value| usize::try_from(value).ok()) else {
                return arpeggiator_error_json("invalid_request");
            };
            indexes_ordered.push(index);
        }
        if indexes_ordered.is_empty() {
            return arpeggiator_error_json("empty_selection");
        }
        let rate = request["rate"].as_f64().unwrap_or(f64::NAN);
        if !rate.is_finite() || !(0.0625..=4.0).contains(&rate) {
            return arpeggiator_error_json("invalid_rate");
        }
        let octaves = request["octaves"].as_u64().unwrap_or(0);
        if !(1..=4).contains(&octaves) {
            return arpeggiator_error_json("invalid_octaves");
        }
        let gate = request["gate"].as_f64().unwrap_or(f64::NAN);
        if !gate.is_finite() || !(0.05..=1.0).contains(&gate) {
            return arpeggiator_error_json("invalid_gate");
        }
        let pattern = match request["pattern"].as_str() {
            Some("up") => "up",
            Some("down") => "down",
            Some("updown") => "updown",
            Some("downup") => "downup",
            Some("as_played") => "as_played",
            _ => return arpeggiator_error_json("invalid_pattern"),
        };

        let failure = std::cell::Cell::new("arp_rejected");
        let report = std::cell::Cell::new((0usize, 0usize));
        let removed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut canonical: Vec<usize> = (0..notes.len()).collect();
            canonical.sort_by_key(|&index| {
                (
                    notes[index].track_id,
                    notes[index].start_sample,
                    notes[index].pitch,
                )
            });
            let mut selected: Vec<usize> = Vec::new();
            for &index in &indexes_ordered {
                if let Some(&storage) = canonical.get(index) {
                    if notes[storage].track_id == track_id && !selected.contains(&storage) {
                        selected.push(storage);
                    }
                }
            }
            if selected.is_empty() {
                failure.set("no_selection");
                return false;
            }
            let mut sorted_selected = selected.clone();
            sorted_selected.sort_unstable();
            let start_sample = sorted_selected
                .iter()
                .map(|&storage| notes[storage].start_sample)
                .min()
                .unwrap_or(0);
            let end_sample = sorted_selected
                .iter()
                .map(|&storage| {
                    notes[storage]
                        .start_sample
                        .saturating_add(notes[storage].length_samples)
                })
                .max()
                .unwrap_or(0);
            if end_sample <= start_sample {
                failure.set("empty_span");
                return false;
            }
            let start_beat = self.samples_to_beats(start_sample);
            let end_beat = self.samples_to_beats(end_sample);
            let span = end_beat - start_beat;
            if !span.is_finite() || span <= 0.0 {
                failure.set("empty_span");
                return false;
            }
            let steps = (span / rate + 1.0e-9).floor() as usize;
            if steps == 0 {
                failure.set("empty_span");
                return false;
            }
            if steps > 4096 {
                failure.set("too_many_steps");
                return false;
            }
            // (base pitch, velocity) pairs: unique pitches ascending for
            // pitch patterns, selection order for as_played.
            let mut base: Vec<(u8, u8)> = Vec::new();
            if pattern == "as_played" {
                for &storage in &selected {
                    let note = &notes[storage];
                    if !base.iter().any(|&(pitch, _)| pitch == note.pitch) {
                        base.push((note.pitch, note.velocity));
                    }
                }
            } else {
                let mut pitches: Vec<(u8, u8)> = selected
                    .iter()
                    .map(|&storage| (notes[storage].pitch, notes[storage].velocity))
                    .collect();
                pitches.sort_by_key(|&(pitch, _)| pitch);
                for (pitch, velocity) in pitches {
                    if base.last().is_none_or(|&(last, _)| last != pitch) {
                        base.push((pitch, velocity));
                    }
                }
            }
            if base.is_empty() {
                failure.set("empty_selection");
                return false;
            }
            let mut ascending: Vec<(u8, u8, u8)> = Vec::new();
            for octave in 0..octaves {
                let shift = octave * 12;
                for &(pitch, velocity) in &base {
                    let shifted = u16::from(pitch) + shift as u16;
                    if shifted <= 127 {
                        ascending.push((shifted as u8, velocity, pitch));
                    }
                }
            }
            let sequence: Vec<(u8, u8, u8)> = match pattern {
                "down" => ascending.iter().rev().copied().collect(),
                "updown" => {
                    let mut sequence = ascending.clone();
                    if ascending.len() > 2 {
                        sequence.extend(ascending[1..ascending.len() - 1].iter().rev().copied());
                    }
                    sequence
                }
                "downup" => {
                    let mut sequence: Vec<(u8, u8, u8)> = ascending.iter().rev().copied().collect();
                    if ascending.len() > 2 {
                        sequence.extend(ascending[1..ascending.len() - 1].iter().copied());
                    }
                    sequence
                }
                _ => ascending,
            };
            if sequence.is_empty() {
                failure.set("no_valid_pitches");
                return false;
            }
            let mut arp_notes = Vec::with_capacity(steps);
            for step in 0..steps {
                let (pitch, velocity, base_pitch) = sequence[step % sequence.len()];
                let step_start_beat = start_beat + step as f64 * rate;
                let step_start = self.beats_to_samples(step_start_beat);
                let step_end = self
                    .beats_to_samples(step_start_beat + rate * gate)
                    .max(step_start.saturating_add(1));
                let template = selected
                    .iter()
                    .copied()
                    .find(|&storage| notes[storage].pitch == base_pitch)
                    .unwrap_or(sorted_selected[0]);
                let mut note = notes[template].clone();
                note.pitch = pitch;
                note.velocity = velocity;
                note.start_sample = step_start;
                note.length_samples = step_end.saturating_sub(step_start).max(1);
                note.note_expression.clear();
                arp_notes.push(note);
            }
            let mut next = Vec::with_capacity(notes.len() + arp_notes.len());
            for (index, note) in notes.iter().enumerate() {
                if sorted_selected.binary_search(&index).is_err() {
                    next.push(note.clone());
                }
            }
            next.extend(arp_notes);
            *notes = next;
            report.set((steps, sequence.len()));
            removed.set(sorted_selected.len());
            true
        });
        if !applied {
            return arpeggiator_error_json(failure.get());
        }
        let (steps, _) = report.get();
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "pattern": pattern,
            "steps": steps,
            "notes_inserted": steps,
            "removed": removed.get(),
        })
        .to_string()
    }
}

fn arpeggiator_error_json(code: &str) -> String {
    serde_json::json!({"ok": false, "code": code}).to_string()
}

#[cfg(test)]
mod arpeggiator_tests {
    use crate::project_contracts::MidiNoteContract;
    use crate::HirariCore;

    fn arp_note(
        track_id: u32,
        pitch: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> MidiNoteContract {
        MidiNoteContract {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
            muted: false,}
    }

    fn request(
        track: u32,
        indexes: Vec<usize>,
        rate: f64,
        pattern: &str,
        octaves: u32,
        gate: f64,
    ) -> String {
        serde_json::json!({
            "track_id": track,
            "note_indexes": indexes,
            "rate": rate,
            "pattern": pattern,
            "octaves": octaves,
            "gate": gate,
        })
        .to_string()
    }

    fn seed_chord(core: &HirariCore, track: u32, start: u64, length: u64) {
        assert!(core.replace_midi_note_contracts(
            vec![
                arp_note(track, 60, start, length),
                arp_note(track, 64, start, length),
                arp_note(track, 67, start, length),
            ],
            false
        ));
    }

    #[test]
    fn arpeggiator_turns_a_held_chord_into_a_pattern_with_one_undo() {
        let core = HirariCore::new_offline().expect("offline core");
        assert!(core.set_tempo(120.0));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(1.0);
        let length = core.beats_to_samples(3.0) - start;
        seed_chord(&core, track, start, length);

        let response =
            core.arpeggiate_midi_selection_json(&request(track, vec![0, 1, 2], 0.25, "up", 1, 0.5));
        let value: serde_json::Value = serde_json::from_str(&response).expect("response JSON");
        assert_eq!(value["ok"], true, "{response}");
        assert_eq!(value["steps"], 8);
        assert_eq!(value["notes_inserted"], 8);
        assert_eq!(value["removed"], 3);
        let notes: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        assert_eq!(notes.len(), 8);
        let pitches: Vec<u8> = notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![60, 64, 67, 60, 64, 67, 60, 64]);
        for (step, note) in notes.iter().enumerate() {
            let beat = core.samples_to_beats(note.start_sample);
            assert!((beat - (1.0 + step as f64 * 0.25)).abs() < 0.002, "{beat}");
            let end = core.samples_to_beats(note.start_sample + note.length_samples);
            assert!((end - (beat + 0.125)).abs() < 0.002, "{end}");
            assert_eq!(note.velocity, 100);
        }

        core.undo();
        let restored: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        assert_eq!(restored.len(), 3);
        assert_eq!(
            restored.iter().map(|note| note.pitch).collect::<Vec<_>>(),
            vec![60, 64, 67]
        );
    }

    #[test]
    fn arpeggiator_patterns_octaves_as_played_and_refusals() {
        let core = HirariCore::new_offline().expect("offline core");
        assert!(core.set_tempo(120.0));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(1.0);
        seed_chord(&core, track, start, length);

        // Down over two octaves starts on the highest octave's top note.
        let response = core.arpeggiate_midi_selection_json(&request(
            track,
            vec![0, 1, 2],
            0.25,
            "down",
            2,
            1.0,
        ));
        let value: serde_json::Value = serde_json::from_str(&response).expect("response JSON");
        assert_eq!(value["ok"], true, "{response}");
        let notes: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let pitches: Vec<u8> = notes.iter().take(4).map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![79, 76, 72, 67]);
        core.undo();

        // Up-down repeats the endpoints once rather than doubling them.
        let response = core.arpeggiate_midi_selection_json(&request(
            track,
            vec![0, 1, 2],
            0.25,
            "updown",
            1,
            1.0,
        ));
        let value: serde_json::Value = serde_json::from_str(&response).expect("response JSON");
        assert_eq!(value["ok"], true, "{response}");
        let notes: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let pitches: Vec<u8> = notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![60, 64, 67, 64]);
        core.undo();

        // as_played follows the request's selection order, not pitch order.
        let response = core.arpeggiate_midi_selection_json(&request(
            track,
            vec![2, 1, 0],
            0.25,
            "as_played",
            1,
            1.0,
        ));
        let value: serde_json::Value = serde_json::from_str(&response).expect("response JSON");
        assert_eq!(value["ok"], true, "{response}");
        let notes: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let pitches: Vec<u8> = notes.iter().take(3).map(|note| note.pitch).collect();
        assert_eq!(pitches, vec![67, 64, 60]);
        core.undo();

        let before = core.midi_notes_json();
        let invalid_rate: serde_json::Value = serde_json::from_str(
            &core.arpeggiate_midi_selection_json(&request(track, vec![0], 0.0, "up", 1, 0.5)),
        )
        .expect("response JSON");
        assert_eq!(invalid_rate["ok"], false);
        assert_eq!(invalid_rate["code"], "invalid_rate");
        let no_selection: serde_json::Value = serde_json::from_str(
            &core.arpeggiate_midi_selection_json(&request(track, vec![99], 0.25, "up", 1, 0.5)),
        )
        .expect("response JSON");
        assert_eq!(no_selection["code"], "no_selection");
        assert_eq!(core.midi_notes_json(), before);
    }
}
