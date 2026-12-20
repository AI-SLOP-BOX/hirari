//! Chord Pads card (MIDI page): eight diatonic chord pads for the
//! current project key that insert the chord's notes at the playhead on
//! the selected MIDI track (one undo entry per press).
use crate::ameui::*;

impl HirariAmeApp {
    pub(crate) fn chord_pads_card_view(&self) -> View {
        let core = self.core.as_ref();
        let pads_json = core.map(|core| core.chord_pads_json()).unwrap_or_default();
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
        let mut rows = vec![View::HStack(vec![
            icon("chord"),
            View::Text("CHORD PADS".to_owned()),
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
                        let mut notes = pad_notes.get();
                        let before = notes.len();
                        for pitch in &pad_pitches {
                            let pitch = *pitch;
                            if !(0..=127).contains(&pitch) {
                                continue;
                            }
                            let pitch = pitch as u8;
                            if notes.iter().any(|note| {
                                note.track_id == track_id
                                    && note.pitch == pitch
                                    && (note.start_beat - beat).abs() < 0.01
                            }) {
                                continue;
                            }
                            notes.push(PianoNote {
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
                            });
                        }
                        if notes.len() == before {
                            pad_status.set(format!("CHORD PAD {pad_name} ALREADY AT {beat:.1}"));
                            return;
                        }
                        // Record the harmony on the chord track first so
                        // progression-aware tooling sees the same symbol as
                        // the inserted notes (the note replace is the last
                        // undo entry, matching the piano-roll CHORD button).
                        const TICKS_PER_BEAT: u64 = 960;
                        let tick = (f64::from(beat) * TICKS_PER_BEAT as f64) as u64;
                        let _ = core.add_chord_event(
                            tick,
                            pad_root_pc,
                            pad_intervals.clone(),
                            &pad_name,
                        );
                        if replace_notes(core, &pad_notes, notes, None) {
                            pad_status.set(format!("CHORD PAD {pad_name} @ {beat:.1}"));
                        } else {
                            pad_status.set("CHORD PAD FAILED".to_owned());
                        }
                    });
                pad_views.push(button.into());
            }
            rows.push(View::HStack(pad_views));
        } else {
            rows.push(View::Caption(
                "CHORD PADS NEED A PROJECT SCALE WITH AT LEAST THREE DEGREES".to_owned(),
            ));
        }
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
}
