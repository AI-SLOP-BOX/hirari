impl HirariCore {
    /// Detects chord symbols from a MIDI track's notes on a beat grid and
    /// merges them into the chord track in one chord-history entry.
    ///
    /// Request JSON: `track_id`, `start_beat`, `end_beat`, `grid_beats`.
    /// Each grid window collects the pitch classes of every note sounding
    /// in it; windows are matched against common triad, sixth, seventh and
    /// suspended/diminished/augmented/power-chord templates (exact pitch
    /// class set match, preferring the chord root in the lowest sounding
    /// pitch class). Consecutive windows with the same chord collapse to
    /// one event at the first window's tick (960 ticks per beat), so a
    /// held chord writes one symbol while a chord change writes a new one.
    /// Refusals leave the chord track untouched.
    pub fn detect_chords_from_midi_json(&self, request_json: &str) -> String {
        let request: serde_json::Value = match serde_json::from_str(request_json) {
            Ok(value) => value,
            Err(_) => return chord_detect_error_json("invalid_request"),
        };
        let Some(track_id) = request["track_id"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| value != 0)
        else {
            return chord_detect_error_json("invalid_request");
        };
        let start_beat = request["start_beat"].as_f64().unwrap_or(f64::NAN);
        let end_beat = request["end_beat"].as_f64().unwrap_or(f64::NAN);
        let grid_beats = request["grid_beats"].as_f64().unwrap_or(f64::NAN);
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || !grid_beats.is_finite()
            || start_beat < 0.0
            || end_beat <= start_beat
        {
            return chord_detect_error_json("invalid_range");
        }
        if !(0.125..=16.0).contains(&grid_beats) {
            return chord_detect_error_json("invalid_grid");
        }
        let cells = ((end_beat - start_beat) / grid_beats).ceil();
        if !cells.is_finite() || cells < 1.0 {
            return chord_detect_error_json("invalid_range");
        }
        if cells > 1024.0 {
            return chord_detect_error_json("too_many_windows");
        }
        let cells = cells as usize;
        let notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return chord_detect_error_json("state_unavailable"),
        };
        let track_notes: Vec<&crate::project_contracts::MidiNoteContract> = notes
            .iter()
            .filter(|note| note.track_id == track_id)
            .collect();
        if track_notes.is_empty() {
            return chord_detect_error_json("no_notes");
        }
        let mut events: Vec<crate::harmonic::ChordEvent> = Vec::new();
        let mut detected: Vec<serde_json::Value> = Vec::new();
        let mut last: Option<(u8, Vec<u8>, &'static str)> = None;
        for cell in 0..cells {
            let window_start = start_beat + cell as f64 * grid_beats;
            let window_end = window_start + grid_beats;
            let mut pcs = [false; 12];
            let mut any = false;
            for note in &track_notes {
                let note_start = self.samples_to_beats(note.start_sample);
                let note_end =
                    self.samples_to_beats(note.start_sample.saturating_add(note.length_samples));
                if note_start < window_end - 1.0e-6 && note_end > window_start + 1.0e-6 {
                    pcs[(note.pitch % 12) as usize] = true;
                    any = true;
                }
            }
            let found = if any {
                detect_chord_from_pitch_classes(&pcs)
            } else {
                None
            };
            if let Some((root, intervals, suffix)) = found {
                let changed =
                    last.as_ref()
                        .is_none_or(|(last_root, last_intervals, last_suffix)| {
                            *last_root != root
                                || *last_intervals != intervals
                                || *last_suffix != suffix
                        });
                if changed {
                    let tick = (window_start * 960.0).round().max(0.0) as u64;
                    let name = format!("{}{}", NOTE_NAMES[root as usize], suffix);
                    events.push(crate::harmonic::ChordEvent {
                        tick,
                        root,
                        intervals: intervals.clone(),
                        name: name.clone(),
                    });
                    detected.push(serde_json::json!({
                        "beat": window_start,
                        "tick": tick,
                        "root": root,
                        "intervals": intervals,
                        "name": name,
                    }));
                }
                last = Some((root, intervals, suffix));
            } else {
                last = None;
            }
        }
        if events.is_empty() {
            return serde_json::json!({
                "ok": true,
                "track_id": track_id,
                "detected": 0,
                "events": [],
            })
            .to_string();
        }
        let count = events.len();
        if !self.merge_chord_events(events) {
            return chord_detect_error_json("chord_merge_failed");
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "detected": count,
            "events": detected,
        })
        .to_string()
    }
}

impl HirariCore {
    /// Functional next-chord suggestions (Chord Assistant) after the
    /// chord-track event at or before `after_tick`, or after the last
    /// event when `None`.
    ///
    /// The current chord must be diatonic to the project key; its scale
    /// degree selects a short functional cadence (I -> IV/V/vi/ii,
    /// IV -> V/I/ii, V -> I/vi, vi -> IV/ii/V, other -> I/IV/V).
    /// Each suggested chord is built as a diatonic triad from the same
    /// scale degrees as the chord pads, so the names and pitches follow
    /// the project key and mode.
    pub fn chord_assistant_next_json(&self, after_tick: Option<u64>) -> String {
        let Ok(tonal) = self.tonal.lock() else {
            return chord_detect_error_json("tonal_unavailable");
        };
        let root = tonal.root_note.rem_euclid(12);
        let mask = tonal.scale_type.scale_mask();
        let scale_type_index = match tonal.scale_type {
            crate::tonal_sync::ScaleTypeRust::Major => 0,
            crate::tonal_sync::ScaleTypeRust::Minor => 1,
            crate::tonal_sync::ScaleTypeRust::HarmonicMinor => 2,
            crate::tonal_sync::ScaleTypeRust::MelodicMinor => 3,
            crate::tonal_sync::ScaleTypeRust::Dorian => 4,
            crate::tonal_sync::ScaleTypeRust::Phrygian => 5,
            crate::tonal_sync::ScaleTypeRust::Lydian => 6,
            crate::tonal_sync::ScaleTypeRust::Mixolydian => 7,
            crate::tonal_sync::ScaleTypeRust::Aeolian => 8,
            crate::tonal_sync::ScaleTypeRust::Locrian => 9,
            crate::tonal_sync::ScaleTypeRust::PentatonicMajor => 10,
            crate::tonal_sync::ScaleTypeRust::PentatonicMinor => 11,
        };
        let degrees: Vec<i32> = (0..12)
            .filter(|degree| (mask & (1u16 << degree)) != 0)
            .collect();
        if degrees.len() < 3 {
            return chord_detect_error_json("scale_too_sparse");
        }
        let current = {
            let Ok(track) = self.chord_track.lock() else {
                return chord_detect_error_json("state_unavailable");
            };
            match after_tick {
                Some(tick) => track
                    .iter()
                    .filter(|event| event.tick <= tick)
                    .max_by_key(|event| event.tick)
                    .cloned(),
                None => track.last().cloned(),
            }
        };
        let Some(current) = current else {
            return chord_detect_error_json("no_chord");
        };
        let Some(degree) = degrees
            .iter()
            .position(|&scale_degree| (root + scale_degree) % 12 == i32::from(current.root % 12))
        else {
            return chord_detect_error_json("not_diatonic");
        };
        let scale_length = degrees.len();
        let next_degrees: Vec<usize> = match degree {
            0 => vec![3, 4, 5, 1],
            3 => vec![4, 0, 1],
            4 => vec![0, 5],
            5 => vec![3, 1, 4],
            _ => vec![0, 3, 4],
        };
        let mut suggestions = Vec::with_capacity(next_degrees.len());
        for (index, base_degree) in next_degrees.iter().enumerate() {
            let chord_degree = base_degree % scale_length;
            let degree_value = chord_degree as i32;
            let root_pc = (root + degrees[chord_degree]) % 12;
            let third_pc =
                (root + degrees[((degree_value + 2) % scale_length as i32) as usize]) % 12;
            let fifth_pc =
                (root + degrees[((degree_value + 4) % scale_length as i32) as usize]) % 12;
            let third = (third_pc - root_pc).rem_euclid(12);
            let fifth = (fifth_pc - root_pc).rem_euclid(12);
            let (quality, suffix) = match (third, fifth) {
                (3, 7) => (1u32, "m"),
                (3, 6) => (2u32, "dim"),
                _ => (0u32, ""),
            };
            let root_midi = (60 + root_pc).clamp(0, 127);
            let pitches: Vec<i32> = [root_midi, root_midi + third, root_midi + fifth]
                .into_iter()
                .filter(|pitch| (0..=127).contains(pitch))
                .collect();
            suggestions.push(serde_json::json!({
                "index": index,
                "degree": chord_degree + 1,
                "root": root_midi,
                "root_pc": root_pc,
                "quality": quality,
                "name": format!("{}{}", NOTE_NAMES[root_pc as usize], suffix),
                "intervals": [0, third, fifth],
                "pitches": pitches,
            }));
        }
        serde_json::json!({
            "ok": true,
            "root": root,
            "scale_type": scale_type_index,
            "current": {
                "tick": current.tick,
                "name": current.name,
                "root": current.root,
                "degree": degree + 1,
            },
            "suggestions": suggestions,
        })
        .to_string()
    }
}

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

const CHORD_TEMPLATES: [(&[u8], &str); 15] = [
    (&[0, 7], "5"),
    (&[0, 4, 7], ""),
    (&[0, 3, 7], "m"),
    (&[0, 3, 6], "dim"),
    (&[0, 4, 8], "aug"),
    (&[0, 2, 7], "sus2"),
    (&[0, 5, 7], "sus4"),
    (&[0, 4, 7, 9], "6"),
    (&[0, 3, 7, 9], "m6"),
    (&[0, 4, 7, 10], "7"),
    (&[0, 4, 7, 11], "maj7"),
    (&[0, 3, 7, 10], "m7"),
    (&[0, 3, 6, 10], "m7b5"),
    (&[0, 3, 6, 9], "dim7"),
    (&[0, 3, 7, 11], "mMaj7"),
];

fn chord_detect_error_json(code: &str) -> String {
    serde_json::json!({"ok": false, "code": code}).to_string()
}

fn detect_chord_from_pitch_classes(pcs: &[bool; 12]) -> Option<(u8, Vec<u8>, &'static str)> {
    let observed: Vec<u8> = (0..12u8).filter(|&pc| pcs[pc as usize]).collect();
    if observed.len() < 2 {
        return None;
    }
    let lowest = observed[0];
    let mut best: Option<(usize, u8, &'static [u8], &'static str)> = None;
    for &(intervals, suffix) in &CHORD_TEMPLATES {
        if intervals.len() != observed.len() {
            continue;
        }
        for root in 0..12u8 {
            let template: Vec<u8> = intervals
                .iter()
                .map(|&interval| (root + interval) % 12)
                .collect();
            if !template.iter().all(|pc| observed.contains(pc)) {
                continue;
            }
            let score = intervals.len() * 10 + usize::from(root == lowest) * 5;
            if best.is_none_or(|(best_score, ..)| score > best_score) {
                best = Some((score, root, intervals, suffix));
            }
        }
    }
    best.map(|(_, root, intervals, suffix)| (root, intervals.to_vec(), suffix))
}

#[cfg(test)]
mod chord_detect_tests {
    use crate::project_contracts::MidiNoteContract;
    use crate::HirariCore;

    fn detect_note(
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

    fn chord_notes(
        track: u32,
        core: &HirariCore,
        pitches: &[u8],
        start_beat: f64,
        end_beat: f64,
    ) -> Vec<MidiNoteContract> {
        let start = core.beats_to_samples(start_beat);
        let length = core.beats_to_samples(end_beat) - start;
        pitches
            .iter()
            .map(|&pitch| detect_note(track, pitch, start, length))
            .collect()
    }

    fn request(track: u32, start: f64, end: f64, grid: f64) -> String {
        serde_json::json!({
            "track_id": track,
            "start_beat": start,
            "end_beat": end,
            "grid_beats": grid,
        })
        .to_string()
    }

    #[test]
    fn detects_chord_changes_from_midi_notes_and_merges_one_history_entry() {
        let core = HirariCore::new_offline().expect("offline core");
        assert!(core.set_tempo(120.0));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let mut notes = chord_notes(track, &core, &[60, 64, 67], 0.0, 4.0);
        notes.extend(chord_notes(track, &core, &[67, 71, 74], 4.0, 6.0));
        assert!(core.replace_midi_note_contracts(notes, false));

        let value: serde_json::Value = serde_json::from_str(
            &core.detect_chords_from_midi_json(&request(track, 0.0, 6.0, 1.0)),
        )
        .expect("detect JSON");
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["detected"], 2);
        assert_eq!(value["events"][0]["name"], "C");
        assert_eq!(value["events"][0]["tick"], 0);
        assert_eq!(
            value["events"][0]["intervals"],
            serde_json::json!([0, 4, 7])
        );
        assert_eq!(value["events"][1]["name"], "G");
        assert_eq!(value["events"][1]["tick"], 3840);
        let chords: serde_json::Value =
            serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
        let chords = chords.as_array().expect("chord events");
        assert_eq!(chords.len(), 2);
        assert_eq!(chords[0]["name"], "C");
        assert_eq!(chords[1]["name"], "G");
        assert_eq!(chords[1]["tick"], 3840);
    }

    #[test]
    fn detects_qualities_inversions_and_refusals() {
        let core = HirariCore::new_offline().expect("offline core");
        assert!(core.set_tempo(120.0));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let mut notes = chord_notes(track, &core, &[60, 63, 67], 0.0, 2.0);
        notes.extend(chord_notes(track, &core, &[64, 68, 71, 74], 2.0, 4.0));
        notes.extend(chord_notes(track, &core, &[64, 67, 72], 4.0, 6.0));
        notes.extend(chord_notes(track, &core, &[55, 59, 62], 6.0, 8.0));
        assert!(core.replace_midi_note_contracts(notes, false));
        let value: serde_json::Value = serde_json::from_str(
            &core.detect_chords_from_midi_json(&request(track, 0.0, 8.0, 1.0)),
        )
        .expect("detect JSON");
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["detected"], 4);
        let names: Vec<&str> = value["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|event| event["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["Cm", "E7", "C", "G"]);
        assert_eq!(
            value["events"][1]["intervals"],
            serde_json::json!([0, 4, 7, 10])
        );

        let empty_unrelated = core.detect_chords_from_midi_json(&request(9999, 0.0, 1.0, 1.0));
        let empty_unrelated: serde_json::Value =
            serde_json::from_str(&empty_unrelated).expect("response JSON");
        assert_eq!(empty_unrelated["ok"], false);
        assert_eq!(empty_unrelated["code"], "no_notes");
        let invalid_grid: serde_json::Value = serde_json::from_str(
            &core.detect_chords_from_midi_json(&request(track, 0.0, 8.0, 0.0)),
        )
        .expect("response JSON");
        assert_eq!(invalid_grid["code"], "invalid_grid");
        let too_many: serde_json::Value = serde_json::from_str(
            &core.detect_chords_from_midi_json(&request(track, 0.0, 2000.0, 1.0)),
        )
        .expect("response JSON");
        assert_eq!(too_many["code"], "too_many_windows");
    }

    #[test]
    fn chord_assistant_suggests_functional_next_chords_and_respects_after_tick() {
        let core = HirariCore::new_offline().expect("offline core");
        assert!(core.add_chord_event(0, 0, vec![0, 4, 7], "C"));
        assert!(core.add_chord_event(3840, 7, vec![0, 4, 7], "G"));
        let next: serde_json::Value =
            serde_json::from_str(&core.chord_assistant_next_json(Some(0))).expect("response JSON");
        assert_eq!(next["ok"], true, "{next}");
        assert_eq!(next["current"]["name"], "C");
        let names: Vec<&str> = next["suggestions"]
            .as_array()
            .expect("suggestions")
            .iter()
            .map(|item| item["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["F", "G", "Am", "Dm"]);
        assert_eq!(
            next["suggestions"][0]["pitches"],
            serde_json::json!([65, 69, 72])
        );
        assert_eq!(
            next["suggestions"][2]["intervals"],
            serde_json::json!([0, 3, 7])
        );
        let after_g: serde_json::Value =
            serde_json::from_str(&core.chord_assistant_next_json(Some(3840)))
                .expect("response JSON");
        let names: Vec<&str> = after_g["suggestions"]
            .as_array()
            .expect("suggestions")
            .iter()
            .map(|item| item["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["C", "Am"]);
        let last: serde_json::Value =
            serde_json::from_str(&core.chord_assistant_next_json(None)).expect("response JSON");
        assert_eq!(last["current"]["name"], "G");

        let empty = HirariCore::new_offline().expect("offline core");
        let no_chord: serde_json::Value =
            serde_json::from_str(&empty.chord_assistant_next_json(None)).expect("response JSON");
        assert_eq!(no_chord["code"], "no_chord");
        assert!(empty.add_chord_event(0, 1, vec![0, 4, 7], "C#"));
        let not_diatonic: serde_json::Value =
            serde_json::from_str(&empty.chord_assistant_next_json(None)).expect("response JSON");
        assert_eq!(not_diatonic["code"], "not_diatonic");
    }
}
