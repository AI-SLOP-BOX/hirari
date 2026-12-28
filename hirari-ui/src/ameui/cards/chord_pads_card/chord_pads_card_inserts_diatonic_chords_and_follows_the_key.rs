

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

    #[test]
    fn detect_key_button_applies_major_minor_and_reports_missing_notes() {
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
                app.viewport_height.set(16000);
                let major_notes: Vec<PianoNote> = (0..4)
                    .flat_map(|beat| {
                        [60u8, 64, 67]
                            .into_iter()
                            .map(move |pitch| make_chord_note(track, pitch, beat as f32, 1.0))
                    })
                    .collect();
                let notes_state = app.piano_notes.clone();
                assert!(replace_notes(&core, &notes_state, major_notes, None));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 16000,
                    },
                )
                .unwrap();
                let detect = harness
                    .find_button_by_action("chord_pads.detect_key")
                    .expect("DETECT KEY button must paint");
                assert!(harness.click_button(detect).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "KEY C Major SIG none");
                assert_eq!(core.tonal_root(), 0);
                assert_eq!(core.tonal_scale_type(), 0);

                harness.refresh().unwrap();
                let minor_notes: Vec<PianoNote> = (0..4)
                    .flat_map(|beat| {
                        [57u8, 60, 64]
                            .into_iter()
                            .map(move |pitch| make_chord_note(track, pitch, beat as f32, 1.0))
                    })
                    .collect();
                assert!(replace_notes(&core, &notes_state, minor_notes, None));
                harness.refresh().unwrap();
                let detect = harness
                    .find_button_by_action("chord_pads.detect_key")
                    .expect("DETECT KEY button must repaint");
                assert!(harness.click_button(detect).unwrap());
                assert_eq!(harness.app().chord_pad_status.get(), "KEY A Minor SIG none");
                assert_eq!(core.tonal_root(), 9);
                assert_eq!(core.tonal_scale_type(), 1);

                harness.refresh().unwrap();
                assert!(replace_notes(&core, &notes_state, Vec::new(), None));
                harness.refresh().unwrap();
                let detect = harness
                    .find_button_by_action("chord_pads.detect_key")
                    .expect("DETECT KEY button must still paint");
                assert!(harness.click_button(detect).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "KEY DETECT: MIDI_NOTES_NOT_FOUND"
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
        
            muted: false,}
    }
}
