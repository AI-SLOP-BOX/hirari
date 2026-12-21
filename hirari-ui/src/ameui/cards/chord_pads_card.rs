//! Chord Pads card (MIDI page): eight diatonic chord pads for the
//! current project key that insert the chord's notes at the playhead on
//! the selected MIDI track (one undo entry per press).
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
    }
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
            View::Text("CHORD PADS".to_owned()),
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
        rows.push(View::HStack(vec![detect_button.into()]));
        rows.push(View::Caption(self.chord_pad_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_pads_card_inserts_diatonic_chords_and_follows_the_key() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.playhead_beats.set(1.0);
                app.chord_length.set(1.0);
                app.viewport_height.set(12000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();

                let notes = |app: &HirariAmeApp| -> Vec<(u8, f32, f32)> {
                    let mut notes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat, note.length_beats))
                        .collect();
                    notes.sort_by(|a, b| a.0.cmp(&b.0));
                    notes
                };
                let pad = harness
                    .find_button_by_action("chord_pads.pad.1")
                    .expect("Dm pad must paint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "CHORD PAD Dm @ 1.0");
                assert_eq!(
                    notes(harness.app()),
                    vec![(62, 1.0, 1.0), (65, 1.0, 1.0), (69, 1.0, 1.0)]
                );
                let chords: serde_json::Value =
                    serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
                let chords = chords.as_array().expect("chord events");
                assert_eq!(chords.len(), 1);
                assert_eq!(chords[0]["name"], "Dm");
                assert_eq!(chords[0]["root"], 2);
                assert_eq!(chords[0]["tick"], 960);
                assert_eq!(chords[0]["intervals"], serde_json::json!([0, 3, 7]));
                harness.refresh().unwrap();

                // A second press on the same beat is a duplicate no-op.
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "CHORD PAD Dm ALREADY AT 1.0"
                );
                harness.refresh().unwrap();

                // Undo removes the inserted notes; D major changes pad 0
                // from C to D.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert!(notes(harness.app()).is_empty());
                assert!(core.set_tonal_scale(2, 0));
                harness.app().refresh_arrange_state(&core);
                harness.refresh().unwrap();
                let d_pad = harness
                    .find_button_by_action("chord_pads.pad.0")
                    .expect("D pad must paint");
                assert!(harness.click_button(d_pad).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "CHORD PAD D @ 1.0");
                assert_eq!(
                    notes(harness.app()),
                    vec![(62, 1.0, 1.0), (66, 1.0, 1.0), (69, 1.0, 1.0)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn chord_pad_voicing_cycles_and_inserts_inverted_notes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.playhead_beats.set(1.0);
                app.chord_length.set(1.0);
                app.viewport_height.set(12000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();
                let voicing = harness
                    .find_button_by_action("chord_pads.voicing")
                    .expect("VOICING button must paint");
                assert!(harness.click_button(voicing).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "CHORD PADS VOICING 1ST"
                );
                assert_eq!(harness.app().chord_pad_voicing.get(), 1);
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("chord_pads.pad.0")
                    .expect("C pad must paint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "CHORD PAD C @ 1.0");
                let pitches: Vec<(u8, f32)> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.pitch, note.start_beat))
                    .collect();
                assert_eq!(
                    pitches,
                    vec![(64, 1.0), (67, 1.0), (72, 1.0)],
                    "first inversion must insert E G C"
                );
                let chords: serde_json::Value =
                    serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
                assert_eq!(chords[0]["name"], "C");
                assert_eq!(chords[0]["intervals"], serde_json::json!([0, 4, 7]));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn chord_progression_button_inserts_four_chords_and_one_undo_removes_them() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.playhead_beats.set(1.0);
                app.chord_length.set(1.0);
                app.viewport_height.set(14000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 14000,
                    },
                )
                .unwrap();

                let notes = |app: &HirariAmeApp| -> Vec<(u8, f32, f32)> {
                    let mut notes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat, note.length_beats))
                        .collect();
                    notes.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    notes
                };
                let button = harness
                    .find_button_by_action("chord_pads.progression.0")
                    .expect("Pop progression button must paint");
                assert!(harness.click_button(button).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "CHORD PROGRESSION Pop @ 1.0"
                );
                assert_eq!(
                    notes(harness.app()),
                    vec![
                        (60, 1.0, 1.0),
                        (64, 1.0, 1.0),
                        (67, 1.0, 1.0),
                        (67, 2.0, 1.0),
                        (71, 2.0, 1.0),
                        (74, 2.0, 1.0),
                        (69, 3.0, 1.0),
                        (72, 3.0, 1.0),
                        (76, 3.0, 1.0),
                        (65, 4.0, 1.0),
                        (69, 4.0, 1.0),
                        (72, 4.0, 1.0),
                    ]
                );
                let chords: serde_json::Value =
                    serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
                let chords = chords.as_array().expect("chord events");
                assert_eq!(chords.len(), 4);
                assert_eq!(chords[0]["name"], "C");
                assert_eq!(chords[0]["tick"], 960);
                assert_eq!(chords[1]["name"], "G");
                assert_eq!(chords[1]["tick"], 1920);
                assert_eq!(chords[2]["name"], "Am");
                assert_eq!(chords[2]["intervals"], serde_json::json!([0, 3, 7]));
                assert_eq!(chords[3]["name"], "F");
                assert_eq!(chords[3]["tick"], 3840);

                harness.refresh().unwrap();
                assert!(harness.click_button(button).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "CHORD PROGRESSION Pop ALREADY AT 1.0"
                );
                harness.refresh().unwrap();

                // The progression's notes are one undo step.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert!(notes(harness.app()).is_empty());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn next_chord_suggestions_follow_functional_harmony() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                assert!(core.add_chord_event(0, 0, vec![0, 4, 7], "C"));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.chord_length.set(1.0);
                app.viewport_height.set(16000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 16000,
                    },
                )
                .unwrap();
                assert!(harness.find_button("F").is_some());
                assert!(harness.find_button("G").is_some());
                assert!(harness.find_button("Am").is_some());
                assert!(harness.find_button("Dm").is_some());
                let suggestion = harness
                    .find_button_by_action("chord_pads.next_chord.0")
                    .expect("first next-chord suggestion must paint");
                assert!(harness.click_button(suggestion).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "NEXT CHORD F @ 1.0");
                let notes: Vec<(u8, f32)> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.pitch, note.start_beat))
                    .collect();
                assert_eq!(notes, vec![(65, 1.0), (69, 1.0), (72, 1.0)]);
                let chords: serde_json::Value =
                    serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
                let chords = chords.as_array().expect("chord events");
                assert_eq!(chords.len(), 2);
                assert_eq!(chords[1]["name"], "F");
                assert_eq!(chords[1]["tick"], 960);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn detect_chords_button_finds_chords_from_the_selected_midi_track() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.arrange_snap_division.set(4.0);
                app.viewport_height.set(16000);
                let seeded = vec![
                    make_chord_note(track, 60, 1.0, 2.0),
                    make_chord_note(track, 64, 1.0, 2.0),
                    make_chord_note(track, 67, 1.0, 2.0),
                    make_chord_note(track, 67, 3.0, 1.0),
                    make_chord_note(track, 71, 3.0, 1.0),
                    make_chord_note(track, 74, 3.0, 1.0),
                ];
                let notes_state = app.piano_notes.clone();
                assert!(replace_notes(&core, &notes_state, seeded, None));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 16000,
                    },
                )
                .unwrap();
                let detect = harness
                    .find_button_by_action("chord_pads.detect_chords")
                    .expect("DETECT CHORDS button must paint");
                assert!(harness.click_button(detect).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "CHORDS DETECTED: 2");
                let chords: serde_json::Value =
                    serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
                let chords = chords.as_array().expect("chord events");
                assert_eq!(chords.len(), 2);
                assert_eq!(chords[0]["name"], "C");
                assert_eq!(chords[0]["tick"], 960);
                assert_eq!(chords[1]["name"], "G");
                assert_eq!(chords[1]["tick"], 2880);

                harness.refresh().unwrap();
                let no_notes = harness.app().piano_notes.clone();
                assert!(replace_notes(&core, &no_notes, Vec::new(), None));
                harness.refresh().unwrap();
                let detect = harness
                    .find_button_by_action("chord_pads.detect_chords")
                    .expect("DETECT CHORDS button must repaint");
                assert!(harness.click_button(detect).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "CHORD DETECT: NO NOTES"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn make_chord_note(track_id: u32, pitch: u8, start_beat: f32, length_beats: f32) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat,
            length_beats,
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
        }
    }
}
