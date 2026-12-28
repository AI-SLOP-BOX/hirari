use crate::ameui::*;

#[derive(Clone)]
struct ChordSpec {
    name: String,
    pitches: Vec<i32>,
    root_pc: u8,
    intervals: Vec<u8>,
}

fn parse_chord(value: &serde_json::Value) -> ChordSpec {
    ChordSpec {
        name: value["name"].as_str().unwrap_or("?").to_owned(),
        pitches: value["pitches"]
            .as_array()
            .map(|pitches| {
                pitches
                    .iter()
                    .filter_map(|pitch| pitch.as_i64().map(|p| p as i32))
                    .collect()
            })
            .unwrap_or_default(),
        root_pc: value["root_pc"].as_u64().unwrap_or(0).min(127) as u8,
        intervals: value["intervals"]
            .as_array()
            .map(|intervals| {
                intervals
                    .iter()
                    .filter_map(|interval| interval.as_u64().map(|i| i.min(127) as u8))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn chord_note(track_id: u32, pitch: u8, beat: f32, length: f32) -> PianoNote {
    PianoNote {
        track_id,
        region_id: 0,
        pitch,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_beat: beat,
        length_beats: length,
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

/// Inserts one or more chords as notes on the track and records their
/// harmony on the chord track. Notes are replaced once, so a multi-chord
/// progression is one note undo step (the chord-track entries keep the
/// existing per-entry undo behavior of the pad press).
fn insert_chords(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    track_id: u32,
    chords: &[(f32, ChordSpec)],
    length: f32,
) -> Option<usize> {
    let mut notes = notes_state.get();
    let before = notes.len();
    let mut added: Vec<(f64, &ChordSpec)> = Vec::new();
    for (beat, chord) in chords {
        let mut any = false;
        for pitch in &chord.pitches {
            let pitch = *pitch;
            if !(0..=127).contains(&pitch) {
                continue;
            }
            let pitch = pitch as u8;
            if notes.iter().any(|note| {
                note.track_id == track_id
                    && note.pitch == pitch
                    && (note.start_beat - *beat).abs() < 0.01
            }) {
                continue;
            }
            notes.push(chord_note(track_id, pitch, *beat, length));
            any = true;
        }
        if any {
            added.push((f64::from(*beat), chord));
        }
    }
    if added.is_empty() {
        return Some(0);
    }
    const TICKS_PER_BEAT: u64 = 960;
    for (beat, chord) in added {
        let tick = (beat * TICKS_PER_BEAT as f64) as u64;
        let _ = core.add_chord_event(tick, chord.root_pc, chord.intervals.clone(), &chord.name);
    }
    if replace_notes(core, notes_state, notes, None) {
        Some(notes_state.get().len() - before)
    } else {
        None
    }
}

impl HirariAmeApp {
    pub(crate) fn chord_pads_card_view(&self) -> View {
        let core = self.core.as_ref();
        let voicing = self.chord_pad_voicing.get().min(3);
        let pads_json = core
            .map(|core| core.chord_pads_voicing_json(voicing))
            .unwrap_or_default();
        let parsed: serde_json::Value =
            serde_json::from_str(&pads_json).unwrap_or(serde_json::Value::Null);
        let ok = parsed["ok"].as_bool().unwrap_or(false);
        let pads: Vec<(String, Vec<i32>, u8, Vec<u8>)> = parsed["pads"]
            .as_array()
            .map(|pads| {
                pads.iter()
                    .map(|pad| {
                        let name = pad["name"].as_str().unwrap_or("?").to_owned();
                        let pitches = pad["pitches"]
                            .as_array()
                            .map(|pitches| {
                                pitches
                                    .iter()
                                    .filter_map(|pitch| pitch.as_i64().map(|p| p as i32))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let root_pc = pad["root_pc"].as_u64().unwrap_or(0).min(127) as u8;
                        let intervals: Vec<u8> = pad["intervals"]
                            .as_array()
                            .map(|intervals| {
                                intervals
                                    .iter()
                                    .filter_map(|interval| {
                                        interval.as_u64().map(|i| i.min(127) as u8)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        (name, pitches, root_pc, intervals)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let progressions_json = core
            .map(|core| core.chord_progressions_json())
            .unwrap_or_default();
        let parsed_progressions: serde_json::Value =
            serde_json::from_str(&progressions_json).unwrap_or(serde_json::Value::Null);
        let progressions: Vec<(String, Vec<ChordSpec>)> = parsed_progressions["progressions"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let name = item["name"].as_str().unwrap_or("?").to_owned();
                        let chords = item["chords"]
                            .as_array()
                            .map(|chords| chords.iter().map(parse_chord).collect())
                            .unwrap_or_default();
                        (name, chords)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let next_json = core
            .map(|core| core.chord_assistant_next_json(None))
            .unwrap_or_default();
        let next_parsed: serde_json::Value =
            serde_json::from_str(&next_json).unwrap_or(serde_json::Value::Null);
        let next_ok = next_parsed["ok"].as_bool().unwrap_or(false);
        let next_current_name = next_parsed["current"]["name"]
            .as_str()
            .unwrap_or("?")
            .to_owned();
        let next_current_tick = next_parsed["current"]["tick"].as_u64().unwrap_or(0);
        let next_suggestions: Vec<(String, ChordSpec)> = next_parsed["suggestions"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let name = item["name"].as_str().unwrap_or("?").to_owned();
                        (name, parse_chord(item))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let detect_core = self.core.clone();
        let detect_notes = self.piano_notes.clone();
        let detect_track = self.piano_track.clone();
        let detect_clip = self.selected_clip.clone();
        let detect_locked = self.arrange_locked.clone();
        let detect_snap = self.arrange_snap_division.clone();
        let detect_status = self.chord_pad_status.clone();
        let detect_button = ButtonView::new("DETECT CHORDS")
            .action_id("chord_pads.detect_chords")
            .secondary()
            .tooltip("Detect chord symbols from the selected MIDI track's notes on the snap grid")
            .on_press(move |_| {
                if detect_locked.get() {
                    detect_status.set("CHORD PADS: ARRANGE LOCKED".to_owned());
                    return;
                }
                let Some(core) = &detect_core else {
                    detect_status.set("CHORD PADS UNAVAILABLE".to_owned());
                    return;
                };
                let track_id = detect_clip
                    .get()
                    .map(|(track, _)| track)
                    .unwrap_or_else(|| detect_track.get());
                if track_id == 0 {
                    detect_status.set("CHORD PADS: NO TRACK".to_owned());
                    return;
                }
                let grid = 4.0 / f64::from(detect_snap.get().max(1.0));
                let notes: Vec<PianoNote> = detect_notes
                    .get()
                    .into_iter()
                    .filter(|note| note.track_id == track_id && note.length_beats > 0.0)
                    .collect();
                if notes.is_empty() {
                    detect_status.set("CHORD DETECT: NO NOTES".to_owned());
                    return;
                }
                let start_beat = notes
                    .iter()
                    .map(|note| f64::from(note.start_beat))
                    .fold(f64::INFINITY, f64::min);
                let end_beat = notes
                    .iter()
                    .map(|note| f64::from(note.start_beat + note.length_beats))
                    .fold(f64::NEG_INFINITY, f64::max);
                let start = (start_beat / grid).floor() * grid;
                let end = (end_beat / grid).ceil() * grid;
                let request = serde_json::json!({
                    "track_id": track_id,
                    "start_beat": start,
                    "end_beat": end,
                    "grid_beats": grid,
                })
                .to_string();
                let response = core.detect_chords_from_midi_json(&request);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    detect_status.set(format!(
                        "CHORDS DETECTED: {}",
                        parsed["detected"].as_u64().unwrap_or(0)
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    detect_status.set(format!("CHORD DETECT: {code}"));
                }
            });

        let key_core = self.core.clone();
        let key_track = self.piano_track.clone();
        let key_clip = self.selected_clip.clone();
        let key_locked = self.arrange_locked.clone();
        let key_status = self.chord_pad_status.clone();
        let detect_key_button = ButtonView::new("DETECT KEY")
            .action_id("chord_pads.detect_key")
            .secondary()
            .tooltip("Detect and apply the project key from the selected MIDI track's notes")
            .on_press(move |_| {
                if key_locked.get() {
                    key_status.set("KEY DETECT: ARRANGE LOCKED".to_owned());
                    return;
                }
                let Some(core) = &key_core else {
                    key_status.set("CHORD PADS UNAVAILABLE".to_owned());
                    return;
                };
                let track_id = key_clip
                    .get()
                    .map(|(track, _)| track)
                    .unwrap_or_else(|| key_track.get());
                if track_id == 0 {
                    key_status.set("KEY DETECT: NO TRACK".to_owned());
                    return;
                }
                let response = core.detect_key_from_midi_track_json(track_id);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    let root = parsed["root"].as_i64().unwrap_or(0) as i32;
                    let scale_type = parsed["scale_type"].as_u64().unwrap_or(0) as u32;
                    if !crate::ameui::cards::tempo_card::apply_tonal_scale(
                        core,
                        root,
                        scale_type,
                        &key_status,
                    ) {
                        key_status.set("KEY DETECT: APPLY FAILED".to_owned());
                    }
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    key_status.set(format!("KEY DETECT: {code}"));
                }
            });

        let voicing_state = self.chord_pad_voicing.clone();
        let voicing_status = self.chord_pad_status.clone();
        let voicing_label = ["ROOT", "1ST", "2ND", "OPEN"][voicing as usize];
        let voicing_button = ButtonView::new(format!("VOICING {voicing_label}"))
            .action_id("chord_pads.voicing")
            .secondary()
            .tooltip("Cycle chord pad voicing: ROOT, 1ST, 2ND, OPEN")
            .on_press(move |_| {
                let next = (voicing_state.get() + 1) % 4;
                voicing_state.set(next);
                voicing_status.set(format!(
                    "CHORD PADS VOICING {}",
                    ["ROOT", "1ST", "2ND", "OPEN"][next as usize]
                ));
            });
        let mut rows = vec![View::HStack(vec![
            icon("chord"),
            View::Text("CHORD PADS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
            voicing_button.into(),
        ])];
        if ok && !pads.is_empty() {
            let mut pad_views: Vec<View> = Vec::with_capacity(pads.len());
            for (index, (name, pitches, root_pc, intervals)) in pads.iter().enumerate() {
                let pad_core = self.core.clone();
                let pad_notes = self.piano_notes.clone();
                let pad_track = self.piano_track.clone();
                let pad_selected = self.selected_clip.clone();
                let pad_locked = self.arrange_locked.clone();
                let pad_playhead = self.playhead_beats.clone();
                let pad_length = self.chord_length.clone();
                let pad_status = self.chord_pad_status.clone();
                let pad_name = name.clone();
                let pad_pitches = pitches.clone();
                let pad_root_pc = *root_pc;
                let pad_intervals = intervals.clone();
                let button = ButtonView::new(name.clone())
                    .action_id(format!("chord_pads.pad.{index}"))
                    .secondary()
                    .tooltip(format!(
                        "Insert {} at the playhead on the selected MIDI track",
                        name
                    ))
                    .on_press(move |_| {
                        if pad_locked.get() {
                            pad_status.set("CHORD PADS: ARRANGE LOCKED".to_owned());
                            return;
                        }
                        let Some(core) = &pad_core else {
                            pad_status.set("CHORD PADS UNAVAILABLE".to_owned());
                            return;
                        };
                        let track_id = pad_selected
                            .get()
                            .map(|(track, _)| track)
                            .unwrap_or_else(|| pad_track.get());
                        if track_id == 0 {
                            pad_status.set("CHORD PADS: NO TRACK".to_owned());
                            return;
                        }
                        let beat = pad_playhead.get().max(0.0) as f32;
                        let length = pad_length.get();
                        if !(0.0625..=64.0).contains(&length) {
                            pad_status.set("CHORD PADS: INVALID LENGTH".to_owned());
                            return;
                        }
                        let spec = ChordSpec {
                            name: pad_name.clone(),
                            pitches: pad_pitches.clone(),
                            root_pc: pad_root_pc,
                            intervals: pad_intervals.clone(),
                        };
                        match insert_chords(core, &pad_notes, track_id, &[(beat, spec)], length) {
                            Some(0) => {
                                pad_status.set(format!("CHORD PAD {pad_name} ALREADY AT {beat:.1}"))
                            }
                            Some(_) => pad_status.set(format!("CHORD PAD {pad_name} @ {beat:.1}")),
                            None => pad_status.set("CHORD PAD FAILED".to_owned()),
                        }
                    });
                pad_views.push(button.into());
            }
            rows.push(View::HStack(pad_views));
            if !progressions.is_empty() {
                rows.push(View::Caption("CHORD PROGRESSIONS".to_owned()));
                let mut progression_views: Vec<View> = Vec::with_capacity(progressions.len());
                for (index, (name, chords)) in progressions.iter().enumerate() {
                    let prog_core = self.core.clone();
                    let prog_notes = self.piano_notes.clone();
                    let prog_track = self.piano_track.clone();
                    let prog_selected = self.selected_clip.clone();
                    let prog_locked = self.arrange_locked.clone();
                    let prog_playhead = self.playhead_beats.clone();
                    let prog_length = self.chord_length.clone();
                    let prog_status = self.chord_pad_status.clone();
                    let prog_name = name.clone();
                    let prog_chords = chords.clone();
                    let button = ButtonView::new(name.clone())
                        .action_id(format!("chord_pads.progression.{index}"))
                        .secondary()
                        .tooltip(format!("Insert the {} progression at the playhead", name))
                        .on_press(move |_| {
                            if prog_locked.get() {
                                prog_status.set("CHORD PADS: ARRANGE LOCKED".to_owned());
                                return;
                            }
                            let Some(core) = &prog_core else {
                                prog_status.set("CHORD PADS UNAVAILABLE".to_owned());
                                return;
                            };
                            let track_id = prog_selected
                                .get()
                                .map(|(track, _)| track)
                                .unwrap_or_else(|| prog_track.get());
                            if track_id == 0 {
                                prog_status.set("CHORD PADS: NO TRACK".to_owned());
                                return;
                            }
                            let beat = prog_playhead.get().max(0.0) as f32;
                            let length = prog_length.get();
                            if !(0.0625..=64.0).contains(&length) {
                                prog_status.set("CHORD PADS: INVALID LENGTH".to_owned());
                                return;
                            }
                            let placements: Vec<(f32, ChordSpec)> = prog_chords
                                .iter()
                                .enumerate()
                                .map(|(step, chord)| (beat + step as f32 * length, chord.clone()))
                                .collect();
                            match insert_chords(core, &prog_notes, track_id, &placements, length) {
                                Some(0) => prog_status.set(format!(
                                    "CHORD PROGRESSION {prog_name} ALREADY AT {beat:.1}"
                                )),
                                Some(_) => prog_status
                                    .set(format!("CHORD PROGRESSION {prog_name} @ {beat:.1}")),
                                None => prog_status.set("CHORD PROGRESSION FAILED".to_owned()),
                            }
                        });
                    progression_views.push(button.into());
                }
                rows.push(View::HStack(progression_views));
            }
            if next_ok && !next_suggestions.is_empty() {
                rows.push(View::Caption(format!(
                    "NEXT CHORDS AFTER {next_current_name}"
                )));
                let mut next_views: Vec<View> = Vec::with_capacity(next_suggestions.len());
                for (index, (name, spec)) in next_suggestions.iter().enumerate() {
                    let next_core = self.core.clone();
                    let next_notes = self.piano_notes.clone();
                    let next_track = self.piano_track.clone();
                    let next_selected = self.selected_clip.clone();
                    let next_locked = self.arrange_locked.clone();
                    let next_length = self.chord_length.clone();
                    let next_status = self.chord_pad_status.clone();
                    let next_name = name.clone();
                    let next_spec = spec.clone();
                    let button = ButtonView::new(name.clone())
                        .action_id(format!("chord_pads.next_chord.{index}"))
                        .secondary()
                        .tooltip(format!(
                            "Insert the suggested next chord {} after {}",
                            name, next_current_name
                        ))
                        .on_press(move |_| {
                            if next_locked.get() {
                                next_status.set("CHORD PADS: ARRANGE LOCKED".to_owned());
                                return;
                            }
                            let Some(core) = &next_core else {
                                next_status.set("CHORD PADS UNAVAILABLE".to_owned());
                                return;
                            };
                            let track_id = next_selected
                                .get()
                                .map(|(track, _)| track)
                                .unwrap_or_else(|| next_track.get());
                            if track_id == 0 {
                                next_status.set("CHORD PADS: NO TRACK".to_owned());
                                return;
                            }
                            let length = next_length.get();
                            if !(0.0625..=64.0).contains(&length) {
                                next_status.set("CHORD PADS: INVALID LENGTH".to_owned());
                                return;
                            }
                            let beat = next_current_tick as f32 / 960.0 + length;
                            match insert_chords(
                                core,
                                &next_notes,
                                track_id,
                                &[(beat, next_spec.clone())],
                                length,
                            ) {
                                Some(0) => next_status
                                    .set(format!("NEXT CHORD {next_name} ALREADY AT {beat:.1}")),
                                Some(_) => {
                                    next_status.set(format!("NEXT CHORD {next_name} @ {beat:.1}"))
                                }
                                None => next_status.set("NEXT CHORD FAILED".to_owned()),
                            }
                        });
                    next_views.push(button.into());
                }
                rows.push(View::HStack(next_views));
            }
        } else {
            rows.push(View::Caption(
                "CHORD PADS NEED A PROJECT SCALE WITH AT LEAST THREE DEGREES".to_owned(),
            ));
        }
        // Scale Assistant suggestions for the edited track: top three
        // ranked scales, pressing one applies it as the project key.
        let suggestion_core = self.core.clone();
        let suggestion_track = self
            .selected_clip
            .get()
            .map(|(track, _)| track)
            .unwrap_or_else(|| self.piano_track.get());
        let suggestion_status = self.chord_pad_status.clone();
        let suggestion_response = self
            .core
            .as_ref()
            .map(|core| core.suggest_scales_from_track_json(suggestion_track, 3))
            .unwrap_or_default();
        let suggestion_json: serde_json::Value =
            serde_json::from_str(&suggestion_response).unwrap_or(serde_json::Value::Null);
        let suggestions = suggestion_json["suggestions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !suggestions.is_empty() {
            rows.push(readable_caption("SCALE ASSISTANT · SUGGESTED SCALES".to_owned()));
            let mut suggestion_buttons: Vec<View> = Vec::new();
            for (index, suggestion) in suggestions.iter().enumerate() {
                let root = suggestion["root"].as_u64().unwrap_or(0) as i32;
                let scale_index = suggestion["scale_index"].as_u64().unwrap_or(0) as u32;
                let root_name = suggestion["root_name"].as_str().unwrap_or("?").to_owned();
                let scale_name = suggestion["scale_name"].as_str().unwrap_or("?").to_owned();
                let outside = suggestion["outside_notes"].as_u64().unwrap_or(0);
                let label = format!("{root_name} {scale_name} · {outside} OUT");
                let core = suggestion_core.clone();
                let status = suggestion_status.clone();
                let applied_message = format!("SCALE SUGGESTION APPLIED: {root_name} {scale_name}");
                let locked = self.arrange_locked.clone();
                let button = ButtonView::new(label.clone())
                    .content(View::Text(label).font_size(11))
                    .action_id(format!("chord_pads.scale_suggestion.{index}"))
                    .secondary()
                    .tooltip("Apply this suggested scale as the project key")
                    .on_press(move |_| {
                        if locked.get() {
                            status.set("SCALE SUGGESTION: ARRANGE LOCKED".to_owned());
                            return;
                        }
                        let Some(core) = &core else {
                            status.set("CHORD PADS UNAVAILABLE".to_owned());
                            return;
                        };
                        if crate::ameui::cards::tempo_card::apply_tonal_scale(
                            core,
                            root,
                            scale_index,
                            &status,
                        ) {
                            status.set(applied_message.clone());
                        } else {
                            status.set("SCALE SUGGESTION FAILED".to_owned());
                        }
                    });
                suggestion_buttons.push(button.into());
            }
            rows.push(View::wrap(6, 6, suggestion_buttons));
        }
        rows.push(View::HStack(vec![
            detect_button.into(),
            detect_key_button.into(),
        ]));
        rows.push(View::Caption(self.chord_pad_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}
