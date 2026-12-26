

    #[test]
    fn final_barline_ends_last_measure_inside_window() {
        // Batch 534: end = last measure start + prevailing
        // meter length; outside the window it does not paint.
        let measure = |beat: f32, number: i32| MeasureStart { beat, number };
        let measures = vec![measure(0.0, 1), measure(4.0, 2), measure(8.0, 3)];
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4)], &measures, 0.0, 64.0),
            Some(12.0)
        );
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4), (8.0, 3, 4)], &measures, 0.0, 64.0),
            Some(11.0),
            "prevailing meter at the last measure decides the length"
        );
        assert_eq!(
            notation_final_barline(&[], &measures, 0.0, 64.0),
            Some(12.0),
            "4/4 default"
        );
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4)], &measures, 16.0, 32.0),
            None
        );
        assert_eq!(notation_final_barline(&[(0.0, 4, 4)], &[], 0.0, 64.0), None);
    }

    #[test]
    fn change_barline_beats_collect_meter_and_key_changes() {
        // Batch 535: real meter changes + key events, deduped;
        // an initial 4/4 event and repeat meters do not count.
        let meters: Vec<(f64, u8, u8)> = vec![(0.0, 4, 4), (8.0, 3, 4), (12.0, 3, 4), (16.0, 6, 8)];
        let key = |beat: f64| hirari_core_bridge::project_contracts::KeySignatureEventContract {
            beat,
            fifths: 1,
            minor: false,
        };
        let beats = notation_change_barline_beats(&meters, &[key(8.0), key(20.0), key(0.0)]);
        assert_eq!(beats, vec![8.0, 16.0, 20.0]);
        assert!(notation_change_barline_beats(&[], &[]).is_empty());
        assert!(notation_change_barline_beats(&[(0.0, 4, 4)], &[]).is_empty());
    }

    #[test]
    fn chord_accidentals_stagger_highest_closest() {
        // Batch 536: simultaneous accidentals on adjacent steps
        // stagger left in descending-step order; singles stay.
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(68, 0.0, 1.0),
            render_test_note(67, 2.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].accidental, Some("#"), "F# paints");
        assert_eq!(layout[1].accidental, Some("#"), "G# paints");
        assert_eq!(layout[0].accidental_stagger, 11.0, "lower step shifts left");
        assert_eq!(layout[1].accidental_stagger, 0.0, "highest stays closest");
        assert_eq!(
            layout[2].accidental_stagger, 0.0,
            "single accidental unstaggered"
        );
    }

    #[test]
    fn stemlets_shorten_other_voice_stems_inside_beam_span() {
        // Batch 537: a voice-2 quarter inside a stem-down beamed
        // group stops just short of the beam; an opposite-
        // direction voice note keeps its full stem.
        assert_eq!(notation_stemlet_tip(100.0, true), 106.0);
        assert_eq!(notation_stemlet_tip(100.0, false), 94.0);
        let mut notes: Vec<NotationRenderNote> = [76u8, 74, 72, 71]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 * 0.5, 0.5))
            .collect();
        let mut secondary = render_test_note(72, 1.0, 1.0);
        secondary.voice = 1;
        notes.push(secondary);
        let mut outside = render_test_note(72, 4.0, 1.0);
        outside.voice = 1;
        notes.push(outside);
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        assert_eq!(groups.len(), 1, "one beam group: {groups:?}");
        let beam_y = notation_beam_tip_y_at(
            layout[4].x,
            layout[0].x,
            layout[0].stem_tip_y,
            layout[3].stem_tip_y,
            layout[3].x,
        );
        assert!(!layout[0].stem_up, "high group stems down");
        assert_eq!(
            layout[4].stem_tip_y,
            beam_y - 6.0,
            "voice-2 stem stops short of the beam"
        );
        assert_eq!(
            layout[5].stem_tip_y,
            layout[5].y + NOTATION_STEM_LENGTH,
            "outside the span the full stem remains"
        );
    }

    #[test]
    fn beam_groups_merge_across_staves_for_a_single_line() {
        // Batch 541: an ascending eighth line crossing middle C
        // inside one subdivision cell beams as ONE group across
        // both staves (bass run + treble singleton merge), with a
        // shared stem direction/tip for every member.
        let crossing: Vec<NotationRenderNote> = [(60u8, 0.0), (62, 0.5), (64, 1.0), (65, 1.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        let (layout, groups) = notation_layout_notes(&crossing, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 2, 3]],
            "one cross-staff group: {groups:?}"
        );
        assert!(layout.iter().all(|note| note.beamed), "every member beamed");
        // Converging stems (batch 541): bass members stem up and
        // treble members stem down into the shared gap beam, so
        // tips sit between the boundary heads instead of beyond
        // the outer staves.
        assert!(
            layout[0].stem_up && layout[1].stem_up && !layout[2].stem_up && !layout[3].stem_up,
            "bass up / treble down: {:?}",
            layout.iter().map(|note| note.stem_up).collect::<Vec<_>>()
        );
        assert!(
            layout[1].stem_tip_y < layout[1].y && layout[2].stem_tip_y > layout[2].y,
            "tips converge between the staves"
        );
        assert!(
            layout[0].steps < 2 && layout[3].steps >= 2,
            "the group really spans the staff boundary"
        );

        // Batch 855: a quarter (unbeamable) sounding AT the bass
        // run's last onset is an independent line that no longer
        // blocks the beamed eighth line from crossing the staff
        // boundary; the quarter itself stays outside the group.
        let mut two_lines: Vec<NotationRenderNote> = [(60u8, 0.0), (59, 0.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        two_lines.push(render_test_note(72, 0.5, 1.0));
        two_lines.push(render_test_note(65, 1.0, 0.5));
        two_lines.push(render_test_note(67, 1.5, 0.5));
        let (_, groups) = notation_layout_notes(&two_lines, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 3, 4]],
            "the beamed line merges across staves despite a simultaneous quarter: {groups:?}"
        );

        // Subdivision guard: the same crossing at the half-bar
        // boundary still breaks (batch 538 wins over the merge).
        let at_half_bar: Vec<NotationRenderNote> = [(60u8, 1.0), (59, 1.5), (64, 2.0), (65, 2.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&at_half_bar, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![2, 3], vec![0, 1]],
            "half-bar break keeps the two staff runs apart: {groups:?}"
        );
    }

    #[test]
    fn beam_groups_break_at_meter_subdivisions() {
        // Batch 538: eighth runs split at the half bar in 4/4,
        // sixteenth runs per beat, compound meters by three.
        assert_eq!(notation_beam_subdivision(&[], 0.0, 1), 2.0);
        assert_eq!(notation_beam_subdivision(&[], 0.0, 2), 1.0);
        assert_eq!(notation_beam_subdivision(&[(0.0, 6, 8)], 0.0, 1), 1.5);
        assert_eq!(notation_beam_subdivision(&[(0.0, 3, 4)], 0.0, 1), 1.0);
        assert_eq!(notation_beam_subdivision(&[(0.0, 3, 4)], 0.0, 2), 1.0);

        let eighths: Vec<NotationRenderNote> = (0..8)
            .map(|i| render_test_note(64, i as f64 * 0.5, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&eighths, &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]);

        let sixteenths: Vec<NotationRenderNote> = (0..8)
            .map(|i| render_test_note(64, i as f64 * 0.25, 0.25))
            .collect();
        let (_, groups) = notation_layout_notes(&sixteenths, &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]);

        // Compound 6/8: two groups of three eighths per bar.
        let compound: Vec<NotationRenderNote> = (0..6)
            .map(|i| render_test_note(64, i as f64 * 0.5, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&compound, &[0.0, 3.0], &[(0.0, 6, 8)]);
        assert_eq!(groups, vec![vec![0, 1, 2], vec![3, 4, 5]]);
    }

    #[test]
    fn stem_direction_table_follows_the_middle_line_rule() {
        // Treble staff (steps >= 2): up below the middle line (step 6),
        // down on/above it — including ledger pitches far above.
        for steps in [2, 3, 4, 5] {
            assert!(notation_stem_up_for_steps(steps), "treble step {steps} up");
        }
        for steps in [6, 7, 8, 9, 10, 12, 39] {
            assert!(
                !notation_stem_up_for_steps(steps),
                "treble step {steps} down"
            );
        }
        // Bass staff and the inter-staff gap: up on/above the bass
        // middle line (step -6, the shipped asymmetry), down below it.
        for steps in [1, 0, -1, -2, -5, -6] {
            assert!(notation_stem_up_for_steps(steps), "bass step {steps} up");
        }
        for steps in [-7, -8, -10, -12, -35] {
            assert!(!notation_stem_up_for_steps(steps), "bass step {steps} down");
        }
        // The middle lines themselves, pinned as shipped: treble B4
        // (step 6) down, bass D3 (step -6) up.
        assert!(!notation_stem_up_for_steps(6));
        assert!(notation_stem_up_for_steps(-6));
    }

    #[test]
    fn ledger_line_steps_cover_extreme_pitches_and_staff_interiors() {
        // MIDI 0 (C-1, step -35): every even line from just below the
        // bass staff out to the note — 12 lines, -12 through -34.
        let low = notation_ledger_line_steps(
            notation_note_spelling(0, KeySignatureContract::default()).steps,
        );
        assert_eq!(low.len(), 12);
        assert_eq!(low.first(), Some(&-12));
        assert_eq!(low.last(), Some(&-34));
        assert!(low.iter().all(|step| step % 2 == 0 && *step <= -12));
        // MIDI 127 (G9, step 39): 12 through 38 above the treble staff.
        let high = notation_ledger_line_steps(
            notation_note_spelling(127, KeySignatureContract::default()).steps,
        );
        assert_eq!(high.len(), 14);
        assert_eq!(high.first(), Some(&12));
        assert_eq!(high.last(), Some(&38));
        assert!(high.iter().all(|step| step % 2 == 0 && *step >= 12));

        let lines_for = |pitch: u8| {
            notation_ledger_line_steps(
                notation_note_spelling(pitch, KeySignatureContract::default()).steps,
            )
        };
        // Staff interiors need none (E4 bottom line, A3 bass top line,
        // G2 bass bottom line, D3 bass middle line).
        for pitch in [64u8, 77, 57, 43, 50] {
            assert!(lines_for(pitch).is_empty(), "pitch {pitch} inside a staff");
        }
        // Middle C (60) and the space-notes just past it own its line;
        // A5 (81) sits on the first treble ledger line, B5 (83) past it.
        assert_eq!(lines_for(60), vec![0]);
        assert_eq!(lines_for(62), vec![0]);
        // B3 sits in the space below the middle-C ledger line: no line
        // is drawn for a note that only hangs beneath it.
        assert_eq!(lines_for(59), Vec::<i32>::new());
        assert_eq!(lines_for(81), vec![12]);
        assert_eq!(lines_for(83), vec![12]);
        // E2 (40) is the first line below the bass staff.
        assert_eq!(lines_for(40), vec![-12]);
        assert_eq!(lines_for(41), Vec::<i32>::new());
    }

    #[test]
    fn duration_classes_drive_fill_flags_and_dots() {
        // (length, class, filled, flags, dotted, augmentation dots)
        let table: [(f64, NotationDurationClass, bool, u8, bool, u8); 15] = [
            (4.0, NotationDurationClass::Whole, false, 0, false, 0),
            (3.0, NotationDurationClass::Half, false, 0, true, 1),
            (2.0, NotationDurationClass::Half, false, 0, false, 0),
            // Batch 445: double-dotted (1.75x) paints two dots; the
            // class stays its base class, is_dotted stays single-dot.
            (3.5, NotationDurationClass::Half, false, 0, false, 2),
            (1.75, NotationDurationClass::Quarter, true, 0, false, 2),
            (1.5, NotationDurationClass::Quarter, true, 0, true, 1),
            (1.0, NotationDurationClass::Quarter, true, 0, false, 0),
            (0.875, NotationDurationClass::Eighth, true, 1, false, 2),
            (0.75, NotationDurationClass::Eighth, true, 1, true, 1),
            (0.5, NotationDurationClass::Eighth, true, 1, false, 0),
            (0.375, NotationDurationClass::Sixteenth, true, 2, true, 1),
            (0.25, NotationDurationClass::Sixteenth, true, 2, false, 0),
            (
                0.125,
                NotationDurationClass::ThirtySecond,
                true,
                3,
                false,
                0,
            ),
            (0.0, NotationDurationClass::Quarter, true, 0, false, 0),
            (f64::NAN, NotationDurationClass::Quarter, true, 0, false, 0),
        ];
        for (length, class, filled, flags, dotted, dots) in table {
            assert_eq!(notation_duration_class(length), class, "length {length}");
            assert_eq!(notation_head_filled(length), filled, "length {length}");
            assert_eq!(notation_flag_count(length), flags, "length {length}");
            assert_eq!(notation_is_dotted(length), dotted, "length {length}");
            assert_eq!(notation_augmentation_dots(length), dots, "length {length}");
        }
        assert_eq!(
            notation_duration_class(f64::NAN),
            NotationDurationClass::Quarter,
            "non-finite lengths degrade to a filled, stemmed quarter"
        );
    }

    #[test]
    fn duration_snap_within_join_tolerance_classes_as_the_boundary() {
        // The snap itself, both sides: within tolerance above a
        // boundary snaps down to it, a dotted length is untouched.
        assert_eq!(notation_snapped_length_beats(0.999_992_7), 1.0);
        assert_eq!(notation_snapped_length_beats(1.005), 1.0);
        assert_eq!(notation_snapped_length_beats(1.5), 1.5);
        assert_eq!(notation_snapped_length_beats(0.989), 0.989);

        // (length, class, filled, flags, dotted)
        let table: [(f64, NotationDurationClass, bool, u8, bool); 24] = [
            // Within tolerance below a threshold: counts as that class
            // (the audit case first: 22677 samples at 127 BPM/48 kHz).
            (0.999_992_7, NotationDurationClass::Quarter, true, 0, false),
            (1.999_985_4, NotationDurationClass::Half, false, 0, false),
            (3.999_999, NotationDurationClass::Whole, false, 0, false),
            (0.499_999, NotationDurationClass::Eighth, true, 1, false),
            (0.249_999, NotationDurationClass::Sixteenth, true, 2, false),
            (0.99, NotationDurationClass::Quarter, true, 0, false),
            // Within tolerance above a threshold: stays that class,
            // snapped to the boundary, so never also dotted.
            (4.005, NotationDurationClass::Whole, false, 0, false),
            (2.005, NotationDurationClass::Half, false, 0, false),
            (1.005, NotationDurationClass::Quarter, true, 0, false),
            (0.505, NotationDurationClass::Eighth, true, 1, false),
            (0.255, NotationDurationClass::Sixteenth, true, 2, false),
            // Just outside tolerance below: unchanged (shorter class).
            (3.989, NotationDurationClass::Half, false, 0, false),
            (1.989, NotationDurationClass::Quarter, true, 0, false),
            (0.989, NotationDurationClass::Eighth, true, 1, false),
            (0.489, NotationDurationClass::Sixteenth, true, 2, false),
            (0.239, NotationDurationClass::ThirtySecond, true, 3, false),
            // Just outside tolerance above: unchanged class, not dotted.
            (2.011, NotationDurationClass::Half, false, 0, false),
            (1.011, NotationDurationClass::Quarter, true, 0, false),
            // Dotted lengths (1.5x base, incl. sloppy/near ones) are far
            // from every boundary: still dotted, never snapped up.
            (6.0, NotationDurationClass::Whole, false, 0, true),
            (1.5, NotationDurationClass::Quarter, true, 0, true),
            (0.75, NotationDurationClass::Eighth, true, 1, true),
            (0.375, NotationDurationClass::Sixteenth, true, 2, true),
            (0.1875, NotationDurationClass::ThirtySecond, true, 3, true),
            (1.499_99, NotationDurationClass::Quarter, true, 0, true),
        ];
        for (length, class, filled, flags, dotted) in table {
            assert_eq!(notation_duration_class(length), class, "length {length}");
            assert_eq!(notation_head_filled(length), filled, "length {length}");
            assert_eq!(notation_flag_count(length), flags, "length {length}");
            assert_eq!(notation_is_dotted(length), dotted, "length {length}");
        }
        // Degenerate lengths keep the shipped degrade through the snap.
        assert!(notation_head_filled(f64::NAN));
        assert_eq!(notation_flag_count(f64::NAN), 0);
        assert!(!notation_is_dotted(f64::NAN));
    }

    #[test]
    fn beam_groups_join_consecutive_same_staff_notes_and_break_cleanly() {
        let notes = vec![
            render_test_note(64, 0.0, 0.5),   // 0 E4 eighth
            render_test_note(65, 0.5, 0.5),   // 1 F4 eighth
            render_test_note(67, 1.0, 0.5),   // 2 G4 eighth -> group [0,1,2]
            render_test_note(69, 2.0, 1.0),   // 3 A4 quarter breaks the run
            render_test_note(71, 3.5, 0.5),   // 4 B4 eighth, barline at 4 breaks
            render_test_note(72, 4.0, 0.25),  // 5 C5 sixteenth after the bar
            render_test_note(74, 4.25, 0.25), // 6 D5 sixteenth -> group [5,6]
            render_test_note(76, 5.0, 0.5),   // 7 E5 eighth after a gap: alone
            render_test_note(72, 8.0, 0.5),   // 8 C5 chord tone (same onset)
            render_test_note(76, 8.0, 0.5),   // 9 E5 chord tone: both flagged
            render_test_note(77, 8.5, 0.5),   // 10 F5 eighth after the chord: alone
            render_test_note(40, 0.0, 0.5),   // 11 E2 bass eighth: own staff
        ];
        let groups = notation_beam_groups(&notes, &[0.0, 4.0, 8.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 2], vec![5, 6], vec![9, 8, 10]],
            "batch 450: the beat-8 chord beams with its neighbor as \
             one event (tones 9+8 in onset/steps-desc order + F5); \
             the bass eighth stays on its own staff and does not \
             break the treble run"
        );
        // Fractional onset slop from the samples round trip still joins.
        let sloppy = vec![
            render_test_note(64, 0.0, 0.499_999),
            render_test_note(65, 2.0, 0.5),
        ];
        assert!(
            notation_beam_groups(&sloppy, &[], &[]).is_empty(),
            "a real gap (1.5 beats) must not beam"
        );
        let abutting_sloppy = vec![
            render_test_note(64, 0.0, 0.499_999),
            render_test_note(65, 0.5, 0.5),
        ];
        assert_eq!(
            notation_beam_groups(&abutting_sloppy, &[], &[]),
            vec![vec![0, 1]],
            "sub-tolerance abutment joins"
        );
    }

    #[test]
    fn voices_force_stem_direction_and_never_mix() {
        // Batch 453: forced table + single-voice byte-identical rule.
        assert_eq!(notation_voice_forces_stem_up(0), None);
        assert_eq!(notation_voice_forces_stem_up(1), Some(false));
        assert_eq!(notation_voice_forces_stem_up(2), Some(true));
        assert_eq!(notation_voice_forces_stem_up(3), Some(false));
        assert_eq!(notation_voice_forces_stem_up(9), None);

        // Two voices on one staff, interleaved onsets: voice 1 stems
        // by the middle-line rule (E4 below -> up), voice 2 always
        // down, voice 3 always up — and no beam group mixes voices.
        let mut v = |pitch: u8, beat: f64, voice: u8| {
            let mut n = render_test_note(pitch, beat, 0.5);
            n.voice = voice;
            n
        };
        let notes = vec![
            v(64, 0.0, 0), // E4 v1
            v(67, 0.0, 1), // G4 v2 (same onset, different voice)
            v(65, 0.5, 0), // F4 v1
            v(69, 0.5, 1), // A4 v2
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(groups.len(), 2, "one beam group per voice: {groups:?}");
        assert!(groups.iter().all(|g| {
            let voices: std::collections::HashSet<u8> = g.iter().map(|&i| notes[i].voice).collect();
            voices.len() == 1
        }));
        // Voice 1: middle-line rule (E4/F4 below B4 -> up).
        assert!(layout[0].stem_up && layout[2].stem_up);
        // Voice 2: forced down regardless of pitch.
        assert!(!layout[1].stem_up && !layout[3].stem_up);
        // Different voices at one onset do NOT chord-share a stem.
        assert_eq!(layout[0].chord_stem_shared, None);
        assert_eq!(layout[1].chord_stem_shared, None);
        // Voice 3 forces up even high on the staff.
        let high = vec![v(84, 0.0, 2)];
        let (high_layout, _) = notation_layout_notes(&high, &[], &[]);
        assert!(high_layout[0].stem_up, "voice 3 (stored 2) stems up");
        // Voice 4 forces down even low on the staff.
        let low = vec![v(52, 0.0, 3)];
        let (low_layout, _) = notation_layout_notes(&low, &[], &[]);
        assert!(!low_layout[0].stem_up, "voice 4 (stored 3) stems down");
    }

    #[test]
    fn chord_beaming_shares_one_stem_per_event() {
        // Batch 450: chord tones beam as events sharing one stem.
        // E4+G4 chord (beat 0) + A4 (beat 0.5) + B4 (beat 1.0), all
        // eighths: one group, one stem per event, flags only on the
        // unbeamed remainder (none here).
        let notes = vec![
            render_test_note(64, 0.0, 0.5), // 0 E4 chord tone
            render_test_note(67, 0.0, 0.5), // 1 G4 chord tone
            render_test_note(69, 0.5, 0.5), // 2 A4
            render_test_note(71, 1.0, 0.5), // 3 B4
        ];
        let groups = notation_beam_groups(&notes, &[], &[]);
        // Chord tones ride in onset order (steps descending within
        // the onset: G4 before E4), matching the shipped ordering.
        assert_eq!(groups, vec![vec![1, 0, 2, 3]]);
        let (layout, _) = notation_layout_notes(&notes, &[], &[]);
        assert!(layout.iter().all(|n| n.beamed));
        // Exactly one stem owner per event: the chord owner is the
        // tone farthest from the treble middle line (step 6 = B4):
        // E4 (step 2, dist 4) vs G4 (step 4, dist 2) -> E4 owns.
        assert_eq!(layout[0].chord_stem_shared, None, "E4 owns the chord stem");
        assert_eq!(layout[1].chord_stem_shared, Some(0), "G4 shares E4's stem");
        assert_eq!(layout[2].chord_stem_shared, None);
        assert_eq!(layout[3].chord_stem_shared, None);
        // Shared stem geometry: one stem_x/tip for the whole event.
        assert_eq!(layout[1].stem_x, layout[0].stem_x);
        assert_eq!(layout[1].stem_tip_y, layout[0].stem_tip_y);
        // Beam quads: primary spans owner stems only — the chord
        // contributes ONE x position, not two.
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 1, "eighth run: primary only");
        assert_eq!(quads[0].points[0].0, layout[0].stem_x);
        assert_eq!(quads[0].points[1].0, layout[3].stem_x);

        // Mixed-length chord never beams: E4 eighth + G4 quarter at
        // the same onset stays flagged (two stems, both flagged).
        let mixed = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.0, 1.0),
            render_test_note(69, 1.0, 0.5),
        ];
        assert!(notation_beam_groups(&mixed, &[], &[]).is_empty());
        let (mixed_layout, _) = notation_layout_notes(&mixed, &[], &[]);
        // Unbeamed mixed chord still shares one stem (owner E4 by
        // distance), G4 flagged with no stem line of its own.
        assert_eq!(mixed_layout[1].chord_stem_shared, Some(0));

        // Unbeamed equal-length chord: one stem, flagged on owner.
        let pair = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.0, 0.5),
        ];
        let (pair_layout, pair_groups) = notation_layout_notes(&pair, &[], &[]);
        assert!(pair_groups.is_empty());
        assert_eq!(pair_layout[1].chord_stem_shared, Some(0));
        assert!(!pair_layout[0].beamed && !pair_layout[1].beamed);
    }

    #[test]
    fn tuplet_lengths_resolve_to_nominal_class_and_label_counts() {
        // Batch 446: triplet eighths (1/3 beat each) read as Eighth
        // class with label 3 and NO augmentation dots; quintuplet
        // eighths (0.4 beat) label 5; binary lengths never label.
        assert_eq!(
            notation_duration_class(1.0 / 3.0),
            NotationDurationClass::Eighth
        );
        assert_eq!(notation_tuplet_label_for(1.0 / 3.0), Some(3));
        assert_eq!(notation_augmentation_dots(1.0 / 3.0), 0);
        assert!(!notation_is_tuplet_length(0.5));
        assert_eq!(notation_tuplet_label_for(0.4), Some(5));
        assert_eq!(notation_duration_class(0.4), NotationDurationClass::Eighth);
        // Sextuplet sixteenths: 4/6 of 0.25 = 1/6 beat. The length is
        // ambiguous (also triplet sixteenths at the next base), so
        // candidates carry both counts and the RUN resolves it (see
        // the detection test); the length-only helper picks the
        // smallest count (3), matching notation_tuplet_nominal.
        assert_eq!(
            notation_tuplet_candidates(1.0 / 6.0),
            vec![
                (NotationDurationClass::Sixteenth, 3),
                (NotationDurationClass::Sixteenth, 6),
            ]
        );
        assert_eq!(notation_tuplet_label_for(1.0 / 6.0), Some(3));
        assert_eq!(
            notation_duration_class(1.0 / 6.0),
            NotationDurationClass::Sixteenth
        );
        // Triplet quarters (2/3 beat) label 3 as Quarter class.
        assert_eq!(notation_tuplet_label_for(2.0 / 3.0), Some(3));
        assert_eq!(
            notation_duration_class(2.0 / 3.0),
            NotationDurationClass::Quarter
        );
        // Ordinary dotted/binary lengths are not tuplets.
        assert_eq!(notation_tuplet_label_for(1.5), None);
        assert_eq!(notation_tuplet_label_for(0.75), None);
        assert_eq!(notation_tuplet_label_for(1.0), None);
    }

    #[test]
    fn tuplet_detection_requires_exact_abutting_equal_runs() {
        // Triplet eighths abutting: exactly one label on the first.
        let triplet = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
        ];
        let found = notation_tuplets(&triplet, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 3);
        // Batch 601: mixed-length triplet (quarter + eighth in
        // the time of a dotted quarter) labels 3 on the first.
        let mixed = vec![
            render_test_note(64, 0.0, 2.0 / 3.0),
            render_test_note(65, 2.0 / 3.0, 1.0 / 3.0),
        ];
        let found_mixed = notation_tuplets(&mixed, &[], &[]);
        assert_eq!(found_mixed.len(), 1, "mixed triplet: {found_mixed:?}");
        assert_eq!(found_mixed[&0].label, 3);
        assert_eq!(found_mixed[&0].members, vec![0, 1]);
        // Plain binary figures never label.
        let binary = vec![
            render_test_note(64, 0.0, 0.75),
            render_test_note(65, 0.75, 0.25),
            render_test_note(67, 1.0, 0.5),
            render_test_note(69, 1.5, 0.5),
        ];
        assert!(
            notation_tuplets(&binary, &[], &[]).is_empty(),
            "dotted-eighth + sixteenth + eighths stay binary"
        );
        // Two triplet eighths only: no label (run too short).
        let short = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(notation_tuplets(&short, &[], &[]).is_empty());
        // Four triplet-length eighths: the first THREE form the
        // tuplet (a run longer than the count labels its head
        // group — the 4th note is simply the next event).
        let four = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
            render_test_note(69, 1.0, 1.0 / 3.0),
        ];
        let found_four = notation_tuplets(&four, &[], &[]);
        assert_eq!(found_four.len(), 1);
        assert_eq!(found_four[&0].label, 3);
        // A gap breaks the run.
        let gapped = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 0.5, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(notation_tuplets(&gapped, &[], &[]).is_empty());
        // Barline inside the run breaks it.
        let barred = vec![
            render_test_note(64, 3.5, 1.0 / 3.0),
            render_test_note(65, 3.5 + 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 3.5 + 2.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(
            notation_tuplets(&barred, &[4.0], &[]).is_empty(),
            "barline inside a tuplet run must not label"
        );
        // Quintuplet: five 0.4-beat eighths abutting.
        let quint = (0..5)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) * 0.4, 0.4))
            .collect::<Vec<_>>();
        let found = notation_tuplets(&quint, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 5);
        // Ambiguous 1/6-beat members: a 3-run labels 3, a 6-run
        // labels 3 on the first three (smallest satisfiable count —
        // six in a row reads as two triplets, never one sextuplet,
        // under this painter's rule).
        let amb3 = (0..3)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) / 6.0, 1.0 / 6.0))
            .collect::<Vec<_>>();
        let found = notation_tuplets(&amb3, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 3);
        let amb6 = (0..6)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) / 6.0, 1.0 / 6.0))
            .collect::<Vec<_>>();
        let found6 = notation_tuplets(&amb6, &[], &[]);
        assert_eq!(
            found6[&0].label, 3,
            "six in a row still labels the first triplet"
        );

        // Layout carries the digit on the first member only.
        let (layout, _) = notation_layout_notes(&triplet, &[], &[]);
        assert_eq!(layout[0].tuplet_label, Some(3));
        assert_eq!(layout[1].tuplet_label, None);
        assert_eq!(layout[2].tuplet_label, None);
    }

    #[test]
    fn lyric_paint_normalization_and_row_offsets() {
        // Batch 449: printable-lyric normalization + staff-row offsets.
        assert_eq!(notation_lyric_for_paint("la"), Some("la".to_owned()));
        assert_eq!(
            notation_lyric_for_paint("  hello world  "),
            Some("hello world".to_owned())
        );
        assert_eq!(notation_lyric_for_paint(""), None);
        assert_eq!(notation_lyric_for_paint("   \n\t  "), None);
        assert_eq!(notation_lyric_for_paint("bad\0lyric"), None);
        assert_eq!(notation_lyric_for_paint("line\nbreak"), None);
        // Interior spaces survive.
        assert_eq!(notation_lyric_for_paint("a b"), Some("a b".to_owned()));

        let geometry = test_geometry();
        // Treble: lyric row is a fixed gap below the treble bottom
        // line, independent of which treble step the note sits on.
        let treble_row = geometry.y_for_steps(6) + notation_lyric_offset_y(&geometry, 6);
        assert_eq!(
            treble_row,
            geometry.treble_bottom() + NOTATION_LYRIC_GAP_BELOW_STAFF
        );
        for steps in [2, 6, 10, 14] {
            let y = geometry.y_for_steps(steps) + notation_lyric_offset_y(&geometry, steps);
            assert_eq!(y, treble_row, "treble step {steps} shares the lyric row");
        }
        // Bass: fixed gap below the bass staff.
        let bass_row = geometry.y_for_steps(-6) + notation_lyric_offset_y(&geometry, -6);
        assert_eq!(
            bass_row,
            geometry.bass_top + 4.0 * geometry.line_w + NOTATION_LYRIC_GAP_BELOW_STAFF
        );
        for steps in [-10, -6, -2] {
            let y = geometry.y_for_steps(steps) + notation_lyric_offset_y(&geometry, steps);
            assert_eq!(y, bass_row, "bass step {steps} shares the lyric row");
        }
    }
