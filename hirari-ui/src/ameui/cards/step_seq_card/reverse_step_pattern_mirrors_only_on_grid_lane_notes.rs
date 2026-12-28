

#[cfg(test)]
mod tests {
    use super::*;

    fn step_note(track_id: u32, pitch: u8, start_beat: f32) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat,
            length_beats: 0.2,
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
    fn reverse_step_pattern_mirrors_only_on_grid_lane_notes() {
        // 1/16 straight: step = 0.25 beats; lane pitches are the
        // card defaults. Index 0 -> step 0, index 1 -> step 5,
        // index 2 -> step 127 (all lane notes on grid).
        let lanes = [36u8, 38, 42, 46, 40, 45];
        let notes = vec![
            step_note(1, 36, 0.0),
            step_note(1, 38, 5.0 * 0.25),
            step_note(1, 36, 127.0 * 0.25),
            step_note(1, 36, 0.13),         // off-grid: untouched
            step_note(1, 60, 0.0),          // non-lane pitch
            step_note(1, 40, 128.0 * 0.25), // past the 128 window
            step_note(2, 36, 0.0),          // other track
        ];
        let full = [128u8; 6];
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &full, 0.25)
            .expect("three notes reverse");
        assert_eq!(count, 3);
        assert_eq!(reversed[0].start_beat, 127.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2].start_beat, 0.0);
        for index in 3..notes.len() {
            assert_eq!(reversed[index], notes[index], "index {index} untouched");
        }
        // Batch 472 per-lane windows: lane 0 (pitch 36) length 16
        // mirrors steps 0<->15 and leaves step 127 beyond its
        // window untouched; lane 1 (pitch 38) keeps the full
        // window. Lane-length cycler table pinned too.
        assert_eq!(next_lane_length(4), 8);
        assert_eq!(next_lane_length(16), 32);
        assert_eq!(next_lane_length(128), 4);
        assert_eq!(next_lane_length(0), 4);
        assert_eq!(next_lane_length(5), 8);
        let mut windowed = [128u8; 6];
        windowed[0] = 16;
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &windowed, 0.25)
            .expect("windowed reverse");
        assert_eq!(count, 2);
        assert_eq!(reversed[0].start_beat, 15.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2], notes[2], "beyond lane window untouched");
        // Unset lane entries (0) mirror across the full 128-step
        // window, exactly like an explicit full entry.
        let unset = [0u8; 6];
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &unset, 0.25)
            .expect("unset lanes reverse");
        assert_eq!(count, 3);
        assert_eq!(reversed[0].start_beat, 127.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2].start_beat, 0.0);
        // Nothing to reverse refuses: empty list, track 0, bad grid.
        assert_eq!(
            reverse_step_pattern_notes(&[], 1, &lanes, &full, 0.25),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&notes, 0, &lanes, &full, 0.25),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&notes, 1, &lanes, &full, 0.0),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&[step_note(1, 60, 0.0)], 1, &lanes, &full, 0.25),
            None
        );
    }

    #[test]
    fn step_seq_preset_match_and_apply() {
        let mut pattern = hirari_core_bridge::project::StepSequencerPatternContract {
            track_id: 1,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 32,
            feel: 2,
            lane_steps: [128; 6],
        };
        assert_eq!(
            step_seq_preset_match(&pattern),
            Some(0),
            "defaults match preset 0"
        );
        // Applying the matched preset changes nothing; resolution
        // and feel always survive a preset apply.
        assert!(!apply_step_seq_preset(&mut pattern, &STEP_SEQ_PRESETS[0]));
        assert!(apply_step_seq_preset(&mut pattern, &STEP_SEQ_PRESETS[1]));
        assert_eq!(pattern.lane_pitches, [36, 38, 42, 46, 39, 51]);
        assert_eq!(pattern.lane_steps, [16, 16, 128, 32, 32, 64]);
        assert_eq!((pattern.resolution, pattern.feel), (32, 2));
        assert_eq!(step_seq_preset_match(&pattern), Some(1));
        pattern.lane_pitches[0] = 35;
        assert_eq!(
            step_seq_preset_match(&pattern),
            None,
            "customized is custom"
        );
    }

    #[test]
    fn preset_button_applies_next_preset_and_commits() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let preset = harness
                    .find_button_by_action("step_seq.preset_cycle")
                    .expect("preset button must paint");
                assert!(harness.click_button(preset).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ PRESET BREAKBEAT");
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].lane_pitches, [36, 38, 42, 46, 39, 51]);
                assert_eq!(stored[0].lane_steps, [16, 16, 128, 32, 32, 64]);
                assert_eq!(
                    harness.app().step_seq_patterns.get()[0].lane_steps,
                    [16, 16, 128, 32, 32, 64],
                    "mirror moves only after the checked commit"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snap_lane_pitches_picks_nearest_with_collision_bump() {
        let defaults = [36u8, 38, 42, 46, 40, 45];
        // C major: 42 (F#) ties F/G -> down to 41; 46 (A#) ties
        // A/B -> down to 45, colliding with lane 6's 45 which
        // then bumps up to 47.
        assert_eq!(
            snap_lane_pitches_to_scale(&defaults, STEP_SEQ_SCALES[0].1),
            [36, 38, 41, 45, 40, 47]
        );
        // C pentatonic: 42 -> 43 (G nearer than E), 46 -> 45,
        // lane 6's 45 then bumps to 48.
        assert_eq!(
            snap_lane_pitches_to_scale(&defaults, STEP_SEQ_SCALES[2].1),
            [36, 38, 43, 45, 40, 48]
        );
        // Already in scale: identity.
        let diatonic = [36u8, 38, 41, 43, 45, 47];
        assert_eq!(
            snap_lane_pitches_to_scale(&diatonic, STEP_SEQ_SCALES[0].1),
            diatonic
        );
        // Top-of-range collision wraps downward: two lanes near
        // 127 in C major (127=G?, 127 pc7 in scale; use 126/127:
        // 126 pc6 -> nearest 127 (G? pc7) dist1 vs 125 pc5 dist1
        // tie -> down 125; craft explicit: pitches [127,127]-style
        // inputs are invalid patterns, so just pin range safety:
        // every output stays <= 127 and unique.
        let high =
            snap_lane_pitches_to_scale(&[120, 122, 124, 125, 126, 127], STEP_SEQ_SCALES[0].1);
        let mut deduped = high.to_vec();
        deduped.sort();
        deduped.dedup();
        assert_eq!(deduped.len(), 6, "snapped lanes stay unique: {high:?}");
        assert!(high.iter().all(|pitch| *pitch <= 127));
    }

    #[test]
    fn scale_button_snaps_pitches_through_checked_commit() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let scale = harness
                    .find_button_by_action("step_seq.scale_cycle")
                    .expect("scale button must paint");
                assert!(harness.click_button(scale).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ SCALE C MAJOR");
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].lane_pitches, [36, 38, 41, 45, 40, 47]);
                assert_eq!(harness.app().step_seq_scale.get(), 1);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn step_bar_boundaries_follow_the_meter_map() {
        // 4/4 at 1/16 straight (0.25 beats/step): bars land every
        // 16 steps, exactly on page edges — no mid-page breaks.
        let bars4 = [0.0f32, 4.0, 8.0, 12.0];
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25, 0, 16),
            Vec::<usize>::new()
        );
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25, 16, 16),
            Vec::<usize>::new()
        );
        // 3/4: bars every 12 steps; page 2 (steps 16..32) breaks
        // at absolute step 24 -> relative 8.
        let bars3 = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        assert_eq!(step_bar_boundaries(&bars3, 0.25, 0, 16), vec![12]);
        assert_eq!(step_bar_boundaries(&bars3, 0.25, 16, 16), vec![8]);
        // Triplet feel at 4/4: step = 0.25 * 2/3 beats; bars land
        // on step 24 — page 2 breaks at relative 8.
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25 * 2.0 / 3.0, 16, 16),
            vec![8]
        );
        // Degenerate guards: bad step grid, empty page.
        assert_eq!(step_bar_boundaries(&bars4, 0.0, 0, 16), Vec::<usize>::new());
        assert_eq!(
            step_bar_boundaries(&bars4, f64::NAN, 0, 16),
            Vec::<usize>::new()
        );
        assert_eq!(step_bar_boundaries(&bars4, 0.25, 0, 0), Vec::<usize>::new());
        assert_eq!(step_bar_boundaries(&[], 0.25, 0, 16), Vec::<usize>::new());
    }

    #[test]
    fn refused_pattern_commit_leaves_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                // Duplicate lane pitches: the core's uniqueness validation
                // refuses any payload carrying them, which forces the
                // checked commit down its failure path.
                let rejected = hirari_core_bridge::project::StepSequencerPatternContract {
                    track_id,
                    region_id: 0,
                    lane_pitches: [36, 36, 42, 46, 40, 45],
                    resolution: 16,
                    feel: 0,
                    lane_steps: [128; 6],
                };
                app.step_seq_patterns.set(vec![rejected.clone()]);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let mut probe = rejected.clone();
                probe.resolution = 32;
                assert!(
                    !core.set_step_sequencer_patterns_json(&serde_json::to_string(&probe).unwrap()),
                    "probe: duplicate lane pitches must refuse"
                );
                harness.app().transport_feedback.set(None);
                let cycle = harness
                    .find_button("1/16")
                    .expect("resolution cycler must paint");
                assert!(harness.click_button(cycle).unwrap());
                let patterns = harness.app().step_seq_patterns.get();
                assert_eq!(patterns.len(), 1);
                assert_eq!(
                    patterns[0].resolution, 16,
                    "refused commit must not move the mirror"
                );
                assert_eq!(patterns[0].lane_pitches, rejected.lane_pitches);
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Set step sequencer resolution FAILED")
                );

                // Success path: a valid pattern commits and only then
                // moves the mirror (and reports nothing).
                harness.app().step_seq_patterns.set(vec![
                    hirari_core_bridge::project::StepSequencerPatternContract {
                        track_id,
                        region_id: 0,
                        lane_pitches: [36, 38, 42, 46, 40, 45],
                        resolution: 16,
                        feel: 0,
                        lane_steps: [128; 6],
                    },
                ]);
                harness.refresh().unwrap();
                harness.app().transport_feedback.set(None);
                let cycle = harness
                    .find_button("1/16")
                    .expect("resolution cycler must repaint");
                assert!(harness.click_button(cycle).unwrap());
                let patterns = harness.app().step_seq_patterns.get();
                assert_eq!(patterns.len(), 1);
                assert_eq!(patterns[0].resolution, 32);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].resolution, 32);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn reverse_button_mirrors_pattern_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                // Lane notes at steps 0, 5 and 127 (0.25 beats at
                // 1/16 straight), lengths 0.2 beats.
                for (pitch, step) in [(36u8, 0.0f64), (38, 5.0), (36, 127.0)] {
                    let start = core.beats_to_samples(step * 0.25);
                    core.set_midi_note(
                        track_id,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(step * 0.25 + 0.2) - start,
                    );
                }
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let starts_of = |app: &HirariAmeApp| {
                    let mut starts: Vec<(u8, i64)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track_id)
                        .map(|note| (note.pitch, (note.start_beat * 100.0).round() as i64))
                        .collect();
                    starts.sort();
                    starts
                };
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 125)]
                );
                let reverse = harness
                    .find_button_by_action("step_seq.reverse_pattern")
                    .expect("reverse button must paint");
                assert!(harness.click_button(reverse).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ REVERSED: 3 NOTES");
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 3050)],
                    "steps mirror to 127/122/0 (x100 beats)"
                );

                // One engine undo restores the pattern, redo replays.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 125)]
                );
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 3050)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
