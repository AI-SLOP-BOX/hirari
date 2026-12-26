

    #[test]
    fn tempo_marks_follow_the_zoom_span() {
        let flat = vec![
            80.0, 120.0, 0.0, 111.0, 90.0, 0.0, 112.0, 80.0, 0.0, 207.0, 60.0, 0.0,
        ];
        let marks = notation_tempo_marks_span(&flat, 80.0, 32.0);
        assert_eq!(
            marks.iter().map(|mark| mark.beat).collect::<Vec<_>>(),
            vec![80.0, 111.0],
            "the 32-beat window ends at 112 (exclusive)"
        );
        let marks = notation_tempo_marks_span(&flat, 80.0, 128.0);
        assert_eq!(
            marks.iter().map(|mark| mark.beat).collect::<Vec<_>>(),
            vec![80.0, 111.0, 112.0, 207.0],
            "the 128-beat window reaches beat 208"
        );
    }

    #[test]
    fn rehearsal_marks_filter_window_sort_and_trim() {
        // Batch 497: arrange markers become score rehearsal marks
        // inside the painted window only.
        let marker = |id: u32, label: &str, beat: f64| ArrangeMarker {
            id,
            label: label.to_owned(),
            beat,
            color: [100, 100, 150],
            end_beat: None,
        };
        let markers = vec![
            marker(3, "  Chorus  ", 16.0),
            marker(1, "Intro", 0.0),
            marker(2, "Verse", 8.0),
            marker(4, "   ", 4.0),
            marker(5, "Far", 40.0),
            marker(6, "Nowhere", f64::NAN),
            marker(7, "Bridge", 16.0),
        ];
        let marks = notation_rehearsal_marks(&markers, 0.0, 32.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (0.0, "Intro"),
                (8.0, "Verse"),
                (16.0, "Bridge"),
                (16.0, "Chorus"),
            ],
            "window-filtered, trimmed, beat+label sorted: {marks:?}"
        );
        // The zoom span widens the painted window like tempo marks.
        let wide = notation_rehearsal_marks(&markers, 0.0, 128.0);
        assert_eq!(wide.len(), 5);
        assert_eq!(wide.last().unwrap().label, "Far");
        // A later window drops everything before it.
        assert!(notation_rehearsal_marks(&markers, 64.0, 64.0).is_empty());
        assert!(notation_rehearsal_marks(&[], 0.0, 64.0).is_empty());
    }

    #[test]
    fn notation_scene_revision_folds_the_view_state() {
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(64.0));
        let followed = notation_scene_revision(7);
        // Same piano revision, zoomed: the revision must move so a
        // paused canvas repaints.
        assert_eq!(notation_view_cycle_zoom(), 128.0);
        assert_ne!(notation_scene_revision(7), followed);
        // Manual scroll on top: moves again; re-engaging follow with
        // the same span/painted start returns to a followed token
        // distinct from the manual one only via the geometry start.
        notation_view_scroll_by(16.0);
        let manual = notation_scene_revision(7);
        assert_ne!(manual, followed);
        notation_view_toggle_follow();
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    fn render_test_note(pitch: u8, start_beat: f64, length_beats: f64) -> NotationRenderNote {
        let geometry = test_geometry();
        let spelling = notation_note_spelling(pitch, KeySignatureContract::default());
        NotationRenderNote {
            pitch,
            steps: spelling.steps,
            accidental: spelling.accidental,
            start_beat,
            length_beats,
            x: geometry.x_for_beat(start_beat),
            y: geometry.y_for_steps(spelling.steps),
            lyric: None,
            voice: 0,
            grace: false,
            velocity: 90,
            stem_up: None,
            articulation_mark: None,
            alter: spelling.alter,
            key_alter: spelling.key_alter,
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
        }
    }

    #[test]
    fn grace_notes_stand_alone_from_beams_chords_and_tuplets() {
        // Batch 539: a grace eighth at beat 0 beams into the
        // following abutting main run (but never chords with a
        // plain note sharing its onset — that mate stands alone
        // because the grace does not abut it).
        let mut grace = render_test_note(64, 0.0, 0.5);
        grace.grace = true;
        let chord_mate = render_test_note(65, 0.0, 0.5);
        let main1 = render_test_note(64, 0.5, 0.5);
        let main2 = render_test_note(67, 1.0, 0.5);
        let notes = vec![grace, chord_mate, main1, main2];
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert!(layout[0].grace);
        assert!(
            layout[0].beamed,
            "grace beams into the following run (batch 539): {groups:?}"
        );
        assert!(
            groups.iter().any(|group| group == &vec![0, 2, 3]),
            "grace + abutting mains beam together: {groups:?}"
        );
        assert!(
            groups.iter().all(|group| !group.contains(&1)),
            "the same-onset plain mate does not chord/beam with the grace: {groups:?}"
        );
        assert_eq!(
            layout[0].chord_stem_shared, None,
            "grace keeps its own stem (never a chord tone)"
        );
        // An isolated grace (no abutting eligible follower)
        // still stands alone with its flagged stem.
        let mut lone_grace = render_test_note(62, 0.0, 0.5);
        lone_grace.grace = true;
        let quarter = render_test_note(64, 1.0, 1.0);
        let (layout, groups) = notation_layout_notes(&[lone_grace, quarter], &[0.0, 4.0], &[]);
        assert!(
            !layout[0].beamed && groups.is_empty(),
            "isolated grace stands alone"
        );
        // Slash geometry: crosses the stem a quarter from the tip.
        let (from, to) = notation_grace_slash(100.0, 50.0, 28.0);
        assert_eq!(from, (97.0, 36.5));
        assert_eq!(to, (103.0, 30.5));
    }

    #[test]
    fn grace_chords_share_one_owner_stem_into_the_main_run() {
        // Same-onset grace tones form their own chord (never with
        // a plain tone): the tone farthest from the middle line
        // owns the shared stem, exactly like a plain chord, and
        // the grace chord beams as one event into the abutting
        // mains. The grace+plain mix pin stays in
        // `grace_notes_stand_alone_from_beams_chords_and_tuplets`.
        let mut grace_low = render_test_note(64, 0.0, 0.5); // E4, step 2
        grace_low.grace = true;
        let mut grace_high = render_test_note(67, 0.0, 0.5); // G4, step 4
        grace_high.grace = true;
        let notes = vec![
            grace_low,
            grace_high,
            render_test_note(69, 0.5, 0.5), // A4 main
            render_test_note(71, 1.0, 0.5), // B4 main
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        // Chord tones ride in onset order (steps descending: G4
        // before E4), matching plain-chord ordering.
        assert_eq!(
            groups,
            vec![vec![1, 0, 2, 3]],
            "grace chord beams as one event: {groups:?}"
        );
        assert!(layout.iter().all(|note| note.beamed));
        // Owner: E4 (step 2, dist 4 from the treble middle step 6)
        // vs G4 (step 4, dist 2) -> E4 owns; the painter draws the
        // stem+slash only for the owner (shared tones skip both).
        assert_eq!(
            layout[0].chord_stem_shared, None,
            "E4 grace owns the chord stem"
        );
        assert_eq!(
            layout[1].chord_stem_shared,
            Some(0),
            "G4 grace shares E4's stem"
        );
        assert_eq!(
            layout[2].chord_stem_shared, None,
            "main tones keep their own stems"
        );
        assert_eq!(layout[3].chord_stem_shared, None);
        assert_eq!(layout[1].stem_x, layout[0].stem_x);
        assert_eq!(layout[1].stem_tip_y, layout[0].stem_tip_y);

        // Unbeamed grace chord: still one shared stem, no beam.
        let mut lone_low = render_test_note(64, 0.0, 0.5);
        lone_low.grace = true;
        let mut lone_high = render_test_note(67, 0.0, 0.5);
        lone_high.grace = true;
        let (pair_layout, pair_groups) =
            notation_layout_notes(&[lone_low, lone_high], &[0.0, 4.0], &[]);
        assert!(
            pair_groups.is_empty(),
            "unbeamed grace chord: {pair_groups:?}"
        );
        assert_eq!(
            pair_layout[0].chord_stem_shared, None,
            "E4 grace owns the unbeamed stem"
        );
        assert_eq!(
            pair_layout[1].chord_stem_shared,
            Some(0),
            "G4 grace shares it"
        );
        assert!(!pair_layout[0].beamed && !pair_layout[1].beamed);
    }

    #[test]
    fn interior_rests_fill_per_voice_gaps_only() {
        // Treble voice 1: notes at [0,1) and [2,3) with a grace
        // note occupying [1.25,1.5) between them. A voice-2 note
        // inside the gap does not fill the voice-1 rests (and its
        // own line has no gap); a bass note at beat 1 never fills a
        // treble rest either.
        let mut grace = render_test_note(69, 1.25, 0.25);
        grace.grace = true;
        let mut voice2 = render_test_note(65, 1.0, 1.0);
        voice2.voice = 1;
        let notes = vec![
            render_test_note(64, 0.0, 1.0),
            grace,
            render_test_note(67, 2.0, 1.0),
            voice2,
            render_test_note(48, 1.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 4.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64, bool)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats, rest.on_treble))
            .collect();
        // Batch 463: every line runs barline-to-barline. Voice 2
        // (treble) and the bass line each lead with (0,1) and trail
        // with (2,2); voice 1 treble rests around the grace span
        // and trails (3,1). Sorted by (start, treble first).
        assert_eq!(
            spans,
            vec![
                (0.0, 1.0, true),
                (0.0, 1.0, false),
                (1.0, 0.25, true),
                (1.5, 0.5, true),
                (2.0, 2.0, true),
                (2.0, 2.0, false),
                (3.0, 1.0, true),
            ],
            "per-line leading/interior/trailing rests: {rests:?}"
        );
        // Classes/dots ride the shared duration machinery.
        assert_eq!(
            notation_duration_class(0.25),
            NotationDurationClass::Sixteenth
        );
        assert_eq!(notation_duration_class(0.5), NotationDurationClass::Eighth);
        // A chord + abutting run filling its bar mints only the
        // leading rest before the bar's first onset; ending
        // exactly on the barline mints no trailing rest.
        let filled = vec![
            render_test_note(64, 2.0, 1.0),
            render_test_note(67, 2.0, 1.0),
            render_test_note(69, 3.0, 1.0),
        ];
        let filled_rests = notation_rests(&filled, &[0.0, 4.0], &[(0.0, 4, 4)]);
        assert_eq!(
            filled_rests
                .iter()
                .map(|rest| (rest.start_beat, rest.length_beats))
                .collect::<Vec<_>>(),
            vec![(0.0, 2.0)],
            "only the leading half rest: {filled_rests:?}"
        );
    }

    #[test]
    fn rests_split_at_barlines_and_decompose_greedily() {
        // Gap (1,7) across the barline at 4: [1,4) is a dotted
        // half (3.0 in one piece), [4,7) likewise — no glyph
        // crosses the barline.
        let notes = vec![
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 7.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 4.0, 8.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats))
            .collect();
        assert_eq!(
            spans,
            vec![(1.0, 3.0), (4.0, 3.0)],
            "barline split: {rests:?}"
        );

        // Odd in-bar gap 2.5 decomposes 2.0 + 0.5; a 5-beat gap in
        // one long bar decomposes 4.0 + 1.0.
        let notes = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 3.0, 1.0),
            render_test_note(69, 9.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 16.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats))
            .collect();
        assert_eq!(
            spans,
            vec![(0.5, 0.5), (1.0, 2.0), (4.0, 4.0), (8.0, 1.0), (10.0, 4.0), (14.0, 2.0)],
            "greedy decomposition (off-beat span caps at the beat) + trailing close at bar 16: {rests:?}"
        );
        // Batch 468 alignment, directly: off-beat pieces stop at
        // the next integer beat; on-beat dotted values keep the
        // plain greedy pick.
        assert_eq!(
            notation_rest_span_pieces(1.5, 1.0, 0.0, 1.0),
            vec![(1.5, 0.5), (2.0, 0.5)]
        );
        assert_eq!(
            notation_rest_span_pieces(0.5, 2.5, 0.0, 1.0),
            vec![(0.5, 0.5), (1.0, 2.0)]
        );
        assert_eq!(
            notation_rest_span_pieces(0.0, 3.0, 0.0, 1.0),
            vec![(0.0, 3.0)]
        );
        // Batch 485 compound meter: in 6/8 the beat is 1.5 beats,
        // so an off-beat span caps at the DOTTED boundary (1.5),
        // not the integer beat (1.0): [0.5,3.0) reads quarter +
        // dotted quarter aligned to the compound grid.
        assert_eq!(
            notation_rest_span_pieces(0.5, 2.5, 0.0, 1.5),
            vec![(0.5, 1.0), (1.5, 1.5)]
        );
        let notes68 = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 3.0, 1.0),
        ];
        let rests68 = notation_rests(&notes68, &[0.0, 3.0], &[(0.0, 6, 8)]);
        assert_eq!(
            rests68
                .iter()
                .map(|rest| (rest.start_beat, rest.length_beats))
                .collect::<Vec<_>>(),
            vec![(0.5, 1.0), (1.5, 1.5)],
            "6/8 alignment splits at dotted beats: {rests68:?}"
        );
        // The pieces sum back to the gaps and paint at the
        // expected classes (3.0 = dotted half, 4.0 = whole).
        assert_eq!(notation_duration_class(3.0), NotationDurationClass::Half);
        assert_eq!(notation_augmentation_dots(3.0), 1);
        assert_eq!(notation_duration_class(4.0), NotationDurationClass::Whole);
    }

    #[test]
    fn dynamic_levels_and_layout_runs_follow_velocity_changes() {
        // Midpoint thresholds between the core's exact-velocity
        // dynamic table (musicxml.rs).
        for (velocity, expected) in [
            (1u8, "pppp"),
            (13, "pppp"),
            (14, "ppp"),
            (36, "pp"),
            (52, "p"),
            (68, "mp"),
            (84, "mf"),
            (90, "mf"),
            (100, "f"),
            (114, "ff"),
            (124, "fff"),
            (127, "ffff"),
        ] {
            assert_eq!(
                notation_dynamic_for_velocity(velocity),
                expected,
                "velocity {velocity}"
            );
        }

        // Layout marks only level changes per staff; grace notes
        // neither mark nor move the running level.
        let mut at = |pitch: u8, start: f64, velocity: u8| {
            let mut note = render_test_note(pitch, start, 0.5);
            note.velocity = velocity;
            note
        };
        let mut grace = at(69, 2.0, 120);
        grace.grace = true;
        let notes = vec![
            at(64, 0.0, 90),  // mf: marks
            at(67, 0.5, 85),  // mf: same level, silent
            grace,            // grace ff: skipped entirely
            at(71, 2.5, 100), // f: marks (grace did not move the level)
            at(72, 3.0, 102), // f: silent
            at(48, 0.0, 50),  // bass p: marks on its own staff line
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        let dynamics: Vec<Option<&str>> = layout.iter().map(|note| note.dynamic).collect();
        assert_eq!(
            dynamics,
            vec![Some("mf"), None, None, Some("f"), None, Some("p")],
            "one marking per per-staff level run: {dynamics:?}"
        );
    }

    #[test]
    fn grace_notes_never_tie_in_either_direction() {
        // Grace (0) abuts a same-pitch main (1): no tie grace->main.
        // Plain pair (2,3) abutting same pitch: ties as before.
        // Main (3) abuts grace (4) same pitch: no tie main->grace.
        let mut grace_in = render_test_note(64, 0.0, 0.5);
        grace_in.grace = true;
        let mut grace_out = render_test_note(67, 3.0, 0.5);
        grace_out.grace = true;
        let notes = vec![
            grace_in,
            render_test_note(64, 0.5, 1.0),
            render_test_note(67, 1.5, 1.0),
            render_test_note(67, 2.5, 0.5),
            grace_out,
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let ties = notation_ties(&layout);
        assert_eq!(
            ties.iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(2, 3)],
            "only the plain abutting pair ties: {ties:?}"
        );
    }

    #[test]
    fn stem_override_wins_unbeamed_chord_owner_and_beam_first_member() {
        // High treble note: middle-line rule stems DOWN; an
        // explicit override flips it UP. Voice 2 forces down by
        // rule; the override still wins for a single note.
        let mut high = render_test_note(79, 0.0, 1.0);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&high), &[0.0, 4.0], &[]);
        assert!(!layout[0].stem_up, "baseline: high note stems down");
        high.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&high), &[0.0, 4.0], &[]);
        assert!(layout[0].stem_up, "override flips the unbeamed stem up");

        let mut voice2 = render_test_note(79, 0.0, 1.0);
        voice2.voice = 1;
        voice2.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&voice2), &[0.0, 4.0], &[]);
        assert!(layout[0].stem_up, "override beats the voice-2 force-down");

        // Batch 507: a beamed pair takes the FIRST member's
        // override for the whole beam (group rule would stem
        // both down here); stems stay unified either way.
        let mut first = render_test_note(79, 0.0, 0.5);
        first.stem_up = Some(true);
        let second = render_test_note(77, 0.5, 0.5);
        let (layout, groups) =
            notation_layout_notes(&[first.clone(), second.clone()], &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1]]);
        assert!(
            layout[0].stem_up && layout[1].stem_up,
            "first-member override flips the whole beam up: {:?}",
            layout.iter().map(|n| n.stem_up).collect::<Vec<_>>()
        );
        // An override on a LATER member does not flip the beam.
        let first = render_test_note(79, 0.0, 0.5);
        let mut second = render_test_note(77, 0.5, 0.5);
        second.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(&[first, second], &[0.0, 4.0], &[]);
        assert!(
            !layout[0].stem_up && !layout[1].stem_up,
            "later-member override leaves the group rule in charge"
        );
        // The first-member override also beats the voice force
        // inside a beam (voice 2 would force down).
        let mut vfirst = render_test_note(79, 0.0, 0.5);
        vfirst.voice = 1;
        vfirst.stem_up = Some(true);
        let mut vsecond = render_test_note(77, 0.5, 0.5);
        vsecond.voice = 1;
        let (layout, _) = notation_layout_notes(&[vfirst, vsecond], &[0.0, 4.0], &[]);
        assert!(
            layout[0].stem_up && layout[1].stem_up,
            "first-member override beats the voice-2 force in a beam"
        );

        // Batch 489: an unbeamed chord's OWNER override flips the
        // whole chord stem (the owner speaks for the chord).
        let mut low = render_test_note(72, 0.0, 1.0);
        let mut top = render_test_note(79, 0.0, 1.0);
        let (layout, _) = notation_layout_notes(&[low.clone(), top.clone()], &[0.0, 4.0], &[]);
        assert!(
            !layout[1].stem_up,
            "baseline: farthest tone above the middle stems the chord down"
        );
        top.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(&[low, top], &[0.0, 4.0], &[]);
        assert!(
            layout[1].stem_up && layout[0].stem_up,
            "owner override flips the chord up"
        );
        assert_eq!(layout[0].chord_stem_shared, Some(1));
        assert_eq!(layout[1].chord_stem_shared, None);
    }

    #[test]
    fn accidentals_carry_within_the_bar_only() {
        // F#4 (66) under C major spells with `#` on the F row:
        // the first prints, the repeat in the same bar is
        // suppressed, the next bar prints again. A natural on the
        // same row re-seats the prevailing alteration.
        let mut natural = render_test_note(65, 3.0, 1.0);
        natural.accidental = Some("\u{266e}");
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(66, 1.0, 1.0),
            natural,
            render_test_note(66, 4.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0, 8.0], &[]);
        let accidentals: Vec<Option<&str>> = layout.iter().map(|note| note.accidental).collect();
        assert_eq!(
            accidentals,
            vec![Some("#"), None, Some("\u{266e}"), Some("#")],
            "carry within the bar, reprint after the barline: {accidentals:?}"
        );
    }

    #[test]
    fn articulation_glyph_table_matches_standard_names_only() {
        // Batch 510: standard names map (trimmed, case-folded);
        // free-form names stay text.
        assert_eq!(notation_articulation_glyph("staccato"), Some("\u{2022}"));
        assert_eq!(
            notation_articulation_glyph("Staccatissimo"),
            Some("\u{00b7}")
        );
        assert_eq!(notation_articulation_glyph(" accent "), Some(">"));
        assert_eq!(notation_articulation_glyph("MARCATO"), Some("^"));
        assert_eq!(notation_articulation_glyph("Tenuto"), Some("-"));
        assert_eq!(notation_articulation_glyph("legato"), None);
        assert_eq!(notation_articulation_glyph("portato"), None);
        assert_eq!(notation_articulation_glyph(""), None);
        assert_eq!(notation_articulation_glyph("staccato-ish"), None);
        // Batch 527: bowing/hand glyphs.
        assert_eq!(notation_articulation_glyph("Down-Bow"), Some("\u{2293}"));
        assert_eq!(notation_articulation_glyph("downbow"), Some("\u{2293}"));
        assert_eq!(notation_articulation_glyph("up-bow"), Some("\u{2294}"));
        assert_eq!(notation_articulation_glyph("OPEN"), Some("\u{25cb}"));
        assert_eq!(notation_articulation_glyph("closed"), Some("+"));
        assert_eq!(notation_articulation_glyph("stopped"), Some("+"));
    }

    #[test]
    fn articulation_mark_resolves_names_and_carries_to_layout() {
        // Batch 482 resolution: id 0 and unknown ids never mark;
        // blank names never mark; found names trim and carry.
        let entry =
            |id: u8, name: &str| hirari_core_bridge::project_contracts::ExpressionMapEntry {
                articulation_id: id,
                name: name.to_owned(),
                keyswitch_pitch: None,
                channel: 0,
                group: 0,
                outputs: Vec::new(),
                off_outputs: Vec::new(),
                transition_off_outputs: Vec::new(),
            };
        let entries = vec![entry(1, " legato "), entry(2, "  "), entry(3, "staccato")];
        assert_eq!(notation_articulation_mark(&entries, 0), None);
        assert_eq!(notation_articulation_mark(&entries, 9), None);
        assert_eq!(notation_articulation_mark(&entries, 2), None);
        assert_eq!(
            notation_articulation_mark(&entries, 1).as_deref(),
            Some("legato")
        );

        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.articulation_mark = notation_articulation_mark(&entries, 3);
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].articulation_mark.as_deref(), Some("staccato"));
        assert_eq!(layout[1].articulation_mark, None);
    }

    #[test]
    fn courtesy_accidental_prints_when_key_alteration_returns() {
        // Batch 487: F# in bar 0 (printed, then carried), F
        // natural back in key in bar 1 prints a courtesy natural;
        // its repeat later in bar 1 does not.
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(66, 1.0, 1.0),
            render_test_note(65, 4.0, 1.0),
            render_test_note(65, 5.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0, 8.0], &[]);
        let accidentals: Vec<Option<&str>> = layout.iter().map(|note| note.accidental).collect();
        assert_eq!(
            accidentals,
            vec![Some("#"), None, Some("\u{266e}"), None],
            "courtesy natural only on the first in-key return: {accidentals:?}"
        );
        // Batch 530: only the courtesy glyph parenthesizes.
        let parenthesized: Vec<bool> = layout
            .iter()
            .map(|note| note.accidental_parenthesized)
            .collect();
        assert_eq!(parenthesized, vec![false, false, true, false]);
        // No previous-bar alteration -> no courtesy glyph.
        let plain = vec![render_test_note(65, 4.0, 1.0)];
        let (layout, _) = notation_layout_notes(&plain, &[0.0, 4.0, 8.0], &[]);
        assert_eq!(layout[0].accidental, None);
    }

    #[test]
    fn fermata_geometry_sits_opposite_the_stem() {
        // Batch 495: stem-up notes carry the fermata below the
        // head (arc bulging down, dot inside); stem-down above.
        let (start, control, end, dot) = notation_fermata_geometry(100.0, 50.0, true);
        assert_eq!(start, (94.5, 64.0));
        assert_eq!(control, (100.0, 71.0));
        assert_eq!(end, (105.5, 64.0));
        assert_eq!(dot, (100.0, 66.5));
        let (start, control, end, dot) = notation_fermata_geometry(100.0, 50.0, false);
        assert_eq!(start, (94.5, 36.0));
        assert_eq!(control, (100.0, 29.0));
        assert_eq!(end, (105.5, 36.0));
        assert_eq!(dot, (100.0, 33.5));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.fermata = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].fermata && !layout[1].fermata);
    }

    #[test]
    fn slurs_pair_fifo_per_line_and_drop_unclosed() {
        // Pair (0->2) over three notes; note 3 is a one-note slur;
        // note 4 opens a slur nobody closes (dropped).
        let mut start = render_test_note(64, 0.0, 1.0);
        start.slur_start = true;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut end = render_test_note(69, 2.0, 1.0);
        end.slur_end = true;
        let mut single = render_test_note(72, 3.0, 1.0);
        single.slur_start = true;
        single.slur_end = true;
        let mut dangling = render_test_note(74, 4.0, 1.0);
        dangling.slur_start = true;
        let notes = vec![start, middle, end, single, dangling];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let slurs = notation_slurs(&layout);
        assert_eq!(
            slurs
                .iter()
                .map(|slur| (slur.from, slur.to))
                .collect::<Vec<_>>(),
            vec![(0, 2), (3, 3)],
            "FIFO pairing per line, unclosed dropped: {slurs:?}"
        );
        // Span arcs bow away from the stem side of the start note.
        let span = &slurs[0];
        assert!(span.control.1 > span.start.1 || span.control.1 < span.start.1);
        assert!(span.end.0 > span.start.0);
    }

    #[test]
    fn hairpins_pair_fifo_per_direction_and_drop_unmatched() {
        // Crescendo 0->2, decrescendo 3->4; note 5 opens a
        // crescendo nobody closes; note 6's end matches nothing.
        let mut cresc_start = render_test_note(64, 0.0, 1.0);
        cresc_start.hairpin = 1;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut cresc_end = render_test_note(69, 2.0, 1.0);
        cresc_end.hairpin = 2;
        let mut decresc_start = render_test_note(71, 3.0, 1.0);
        decresc_start.hairpin = 3;
        let mut decresc_end = render_test_note(72, 4.0, 1.0);
        decresc_end.hairpin = 4;
        let mut dangling = render_test_note(74, 5.0, 1.0);
        dangling.hairpin = 1;
        let mut unmatched = render_test_note(76, 6.0, 1.0);
        unmatched.hairpin = 4;
        let notes = vec![
            cresc_start,
            middle,
            cresc_end,
            decresc_start,
            decresc_end,
            dangling,
            unmatched,
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let geometry = test_geometry();
        let hairpins = notation_hairpins(&layout, &geometry);
        assert_eq!(
            hairpins
                .iter()
                .map(|hp| (hp.from, hp.to, hp.crescendo))
                .collect::<Vec<_>>(),
            vec![(0, 2, true), (3, 4, false)],
            "FIFO pairing per direction, unmatched dropped: {hairpins:?}"
        );
        // Geometry: crescendo opens to the right, decrescendo to
        // the left; both sit on the treble dynamics row.
        let cresc = notation_hairpin_endpoints(&hairpins[0]);
        assert_eq!(cresc.0, cresc.1, "cresc start is a point");
        assert!(cresc.2 .1 < hairpins[0].center_y && cresc.3 .1 > hairpins[0].center_y);
        assert_eq!(cresc.2 .0, hairpins[0].x1);
        let decresc = notation_hairpin_endpoints(&hairpins[1]);
        assert_eq!(decresc.2, decresc.3, "decresc end is a point");
        assert!(decresc.0 .1 < hairpins[1].center_y && decresc.1 .1 > hairpins[1].center_y);
        assert_eq!(decresc.0 .0, hairpins[1].x0);
        assert_eq!(
            hairpins[0].center_y,
            geometry.treble_bottom() + NOTATION_HAIRPIN_OFFSET_BELOW_STAFF
        );
        assert!(hairpins[0].x1 > hairpins[0].x0);
    }
