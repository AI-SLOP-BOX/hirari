//! Arpeggiator card (MIDI page): transforms the selected piano-roll
//! chord into a repeating arpeggio pattern across its span (one undo).
use crate::ameui::*;

const RATE_LABELS: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];
const RATE_VALUES: [f64; 4] = [1.0, 0.5, 0.25, 0.125];
const PATTERN_LABELS: [&str; 5] = ["UP", "DOWN", "UP-DOWN", "DOWN-UP", "AS PLAYED"];
const PATTERN_VALUES: [&str; 5] = ["up", "down", "updown", "downup", "as_played"];
const GATE_STEPS: [u32; 4] = [25, 50, 75, 100];

impl HirariAmeApp {
    pub(crate) fn arpeggiator_card_view(&self) -> View {
        let rate_index = self.arp_rate_index.get().min(3);
        let pattern_index = self.arp_pattern_index.get().min(4);
        let octaves = self.arp_octaves.get().clamp(1, 4);
        let gate = self.arp_gate_percent.get().clamp(5, 100);
        let rate_label = RATE_LABELS[rate_index as usize];
        let pattern_label = PATTERN_LABELS[pattern_index as usize];

        let rate_state = self.arp_rate_index.clone();
        let rate_status = self.arpeggiator_status.clone();
        let rate_button = ButtonView::new(format!("RATE {rate_label}"))
            .action_id("arpeggiator.rate")
            .secondary()
            .tooltip("Cycle the arpeggio step rate")
            .on_press(move |_| {
                let next = (rate_state.get() + 1) % 4;
                rate_state.set(next);
                rate_status.set(format!("ARPEGGIATOR RATE {}", RATE_LABELS[next as usize]));
            });

        let pattern_state = self.arp_pattern_index.clone();
        let pattern_status = self.arpeggiator_status.clone();
        let pattern_button = ButtonView::new(format!("PATTERN {pattern_label}"))
            .action_id("arpeggiator.pattern")
            .secondary()
            .tooltip("Cycle the arpeggio note order")
            .on_press(move |_| {
                let next = (pattern_state.get() + 1) % 5;
                pattern_state.set(next);
                pattern_status.set(format!(
                    "ARPEGGIATOR PATTERN {}",
                    PATTERN_LABELS[next as usize]
                ));
            });

        let octave_state = self.arp_octaves.clone();
        let octave_status = self.arpeggiator_status.clone();
        let octave_button = ButtonView::new(format!("OCTAVES {octaves}"))
            .action_id("arpeggiator.octaves")
            .secondary()
            .tooltip("Cycle the arpeggio octave range")
            .on_press(move |_| {
                let next = octave_state.get().clamp(1, 4) % 4 + 1;
                octave_state.set(next);
                octave_status.set(format!("ARPEGGIATOR OCTAVES {next}"));
            });

        let gate_state = self.arp_gate_percent.clone();
        let gate_status = self.arpeggiator_status.clone();
        let gate_button = ButtonView::new(format!("GATE {gate}%"))
            .action_id("arpeggiator.gate")
            .secondary()
            .tooltip("Cycle the arpeggio gate length")
            .on_press(move |_| {
                let current = gate_state.get();
                let next = match GATE_STEPS.iter().position(|&step| step == current) {
                    Some(index) => GATE_STEPS[(index + 1) % GATE_STEPS.len()],
                    None => 75,
                };
                gate_state.set(next);
                gate_status.set(format!("ARPEGGIATOR GATE {next}%"));
            });

        let apply_core = self.core.clone();
        let apply_notes = self.piano_notes.clone();
        let apply_selected = self.selected_note.clone();
        let apply_multi = self.selected_notes.clone();
        let apply_track = self.piano_track.clone();
        let apply_clip = self.selected_clip.clone();
        let apply_locked = self.arrange_locked.clone();
        let apply_status = self.arpeggiator_status.clone();
        let apply_rate = self.arp_rate_index.clone();
        let apply_pattern = self.arp_pattern_index.clone();
        let apply_octaves = self.arp_octaves.clone();
        let apply_gate = self.arp_gate_percent.clone();
        let apply_button = ButtonView::new("ARPEGGIATE")
            .action_id("arpeggiator.apply")
            .secondary()
            .tooltip("Replace the selected notes with an arpeggio across their span (one undo)")
            .on_press(move |_| {
                if apply_locked.get() {
                    apply_status.set("ARPEGGIATOR: ARRANGE LOCKED".to_owned());
                    return;
                }
                let Some(core) = &apply_core else {
                    apply_status.set("ARPEGGIATOR UNAVAILABLE".to_owned());
                    return;
                };
                let track_id = apply_clip
                    .get()
                    .map(|(track, _)| track)
                    .unwrap_or_else(|| apply_track.get());
                if track_id == 0 {
                    apply_status.set("ARPEGGIATOR: NO TRACK".to_owned());
                    return;
                }
                let mut indexes = apply_multi.get();
                if let Some(primary) = apply_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                indexes.sort_unstable();
                indexes.dedup();
                if indexes.is_empty() {
                    apply_status.set("ARPEGGIATOR: NO NOTES SELECTED".to_owned());
                    return;
                }
                let rate_index = apply_rate.get().min(3) as usize;
                let pattern_index = apply_pattern.get().min(4) as usize;
                let octaves = apply_octaves.get().clamp(1, 4);
                let gate = f64::from(apply_gate.get().clamp(5, 100)) / 100.0;
                let request = serde_json::json!({
                    "track_id": track_id,
                    "note_indexes": indexes,
                    "rate": RATE_VALUES[rate_index],
                    "pattern": PATTERN_VALUES[pattern_index],
                    "octaves": octaves,
                    "gate": gate,
                })
                .to_string();
                let response = core.arpeggiate_midi_selection_json(&request);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    republish_notes_from_engine(core, &apply_notes);
                    apply_selected.set(None);
                    apply_multi.set(Vec::new());
                    apply_status.set(format!(
                        "ARPEGGIATED {} STEPS ({} NOTES)",
                        parsed["steps"], parsed["notes_inserted"]
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    apply_status.set(format!("ARPEGGIATOR: {code}"));
                }
            });

        let mut rows = vec![View::HStack(vec![
            icon("midi"),
            View::Text("ARPEGGIATOR".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
        ])];
        rows.push(View::Caption(format!(
            "RATE {rate_label} · PATTERN {pattern_label} · OCTAVES {octaves} · GATE {gate}%"
        )));
        rows.push(View::HStack(vec![
            rate_button.into(),
            pattern_button.into(),
            octave_button.into(),
            gate_button.into(),
        ]));
        rows.push(View::HStack(vec![apply_button.into()]));
        rows.push(View::Caption(self.arpeggiator_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arp_piano_note(track_id: u32, pitch: u8, start_beat: f32, length_beats: f32) -> PianoNote {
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

    #[test]
    fn arpeggiator_card_transforms_the_selected_chord_and_clears_selection() {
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
                app.show_arpeggiator.set(true);
                app.piano_track.set(track);
                app.viewport_height.set(16000);
                let seeded = vec![
                    arp_piano_note(track, 60, 1.0, 1.0),
                    arp_piano_note(track, 64, 1.0, 1.0),
                    arp_piano_note(track, 67, 1.0, 1.0),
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
                harness.app().selected_note.set(Some(0));
                harness.app().selected_notes.set(vec![1, 2]);
                harness.refresh().unwrap();
                let apply = harness
                    .find_button_by_action("arpeggiator.apply")
                    .expect("ARPEGGIATE button must paint");
                assert!(harness.click_button(apply).unwrap());
                assert_eq!(
                    harness.app().arpeggiator_status.get(),
                    "ARPEGGIATED 4 STEPS (4 NOTES)"
                );
                let notes: Vec<(u8, f32, f32)> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.pitch, note.start_beat, note.length_beats))
                    .collect();
                assert_eq!(notes.len(), 4);
                let pitches: Vec<u8> = notes.iter().map(|note| note.0).collect();
                assert_eq!(pitches, vec![60, 64, 67, 60]);
                for (step, &(_, start, length)) in notes.iter().enumerate() {
                    assert!((start - (1.0 + step as f32 * 0.25)).abs() < 0.01, "{start}");
                    assert!((length - 0.1875).abs() < 0.01, "{length}");
                }
                assert_eq!(harness.app().selected_note.get(), None);
                assert!(harness.app().selected_notes.get().is_empty());

                // The cycle buttons update their setting and status.
                harness.refresh().unwrap();
                let pattern = harness
                    .find_button_by_action("arpeggiator.pattern")
                    .expect("PATTERN button");
                assert!(harness.click_button(pattern).unwrap());
                assert_eq!(
                    harness.app().arpeggiator_status.get(),
                    "ARPEGGIATOR PATTERN DOWN"
                );

                // One undo restores the source chord.
                core.undo();
                republish_notes_from_engine(&core, &harness.app().piano_notes);
                let restored: Vec<u8> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| note.pitch)
                    .collect();
                assert_eq!(restored, vec![60, 64, 67]);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
