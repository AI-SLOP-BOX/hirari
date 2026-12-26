

    #[test]
    fn set_stem_override_and_cycle_table() {
        assert_eq!(next_stem_override(None), Some(true));
        assert_eq!(next_stem_override(Some(true)), Some(false));
        assert_eq!(next_stem_override(Some(false)), None);

        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.stem_up = Some(true);
        let notes = vec![first, foreign, unselected, already];

        let outcome = set_stem_override_on_selection(&notes, 1, &[0, 1, 3], Some(true))
            .expect("one selected note gains the override");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].stem_up, Some(true));
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        let cleared = set_stem_override_on_selection(&notes, 1, &[3], None)
            .expect("the override clears to auto");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert_eq!(cleared.notes[3].stem_up, None);

        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[3], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[1], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 0, &[0], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[9], Some(true)),
            None
        );
    }

    #[test]
    fn set_fermata_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.fermata = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_fermata_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].fermata);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_fermata_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].fermata);

        assert_eq!(set_fermata_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn toggle_slur_pairs_selection_edges_and_clears() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // Mark: first on-track selected (onset order) starts, the
        // last ends; the foreign selection is untouched.
        let marked = toggle_slur_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert!(marked.notes[0].slur_start && !marked.notes[0].slur_end);
        assert!(!marked.notes[1].slur_start && !marked.notes[1].slur_end);
        assert!(!marked.notes[2].slur_start && marked.notes[2].slur_end);
        assert_eq!(marked.notes[3], notes[3]);

        // Retoggle over the same notes clears both flags.
        let cleared = toggle_slur_on_selection(&marked.notes, 1, &[0, 1, 2]).expect("pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert!(!cleared.notes[0].slur_start && !cleared.notes[2].slur_end);

        // Edge already carrying its flag: only the other edge
        // changes, and `marked` still reports the new pair state.
        let mut half = notes.clone();
        half[0].slur_start = true;
        let completed = toggle_slur_on_selection(&half, 1, &[0, 1, 2]).expect("pair completes");
        assert_eq!(completed.changed_indexes, vec![2]);
        assert!(completed.marked);

        // Single note carries both flags (one-note slur).
        let single = toggle_slur_on_selection(&notes, 1, &[1]).expect("single marks");
        assert_eq!(single.changed_indexes, vec![1]);
        assert!(single.notes[1].slur_start && single.notes[1].slur_end);

        assert_eq!(toggle_slur_on_selection(&notes, 1, &[3]), None);
        assert_eq!(toggle_slur_on_selection(&notes, 1, &[]), None);
        assert_eq!(toggle_slur_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn toggle_hairpin_marks_clears_and_needs_two_notes() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // Crescendo: first on-track selected starts (1), last
        // ends (2); foreign selection untouched.
        let marked =
            toggle_hairpin_on_selection(&notes, 1, &[0, 1, 2, 3], true).expect("cresc pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert_eq!(marked.notes[0].hairpin, 1);
        assert_eq!(marked.notes[1].hairpin, 0);
        assert_eq!(marked.notes[2].hairpin, 2);
        assert_eq!(marked.notes[3], notes[3]);

        // Retoggle clears both roles.
        let cleared = toggle_hairpin_on_selection(&marked.notes, 1, &[0, 1, 2], true)
            .expect("cresc pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert_eq!(cleared.notes[0].hairpin, 0);
        assert_eq!(cleared.notes[2].hairpin, 0);

        // Decrescendo overwrites a crescendo pair's roles.
        let decresc = toggle_hairpin_on_selection(&marked.notes, 1, &[0, 2], false)
            .expect("decresc pair sets");
        assert!(decresc.marked);
        assert_eq!(decresc.notes[0].hairpin, 3);
        assert_eq!(decresc.notes[2].hairpin, 4);

        // Edge already carrying its role: only the other changes.
        let mut half = notes.clone();
        half[0].hairpin = 1;
        let completed =
            toggle_hairpin_on_selection(&half, 1, &[0, 2], true).expect("cresc pair completes");
        assert_eq!(completed.changed_indexes, vec![2]);
        assert!(completed.marked);

        // Fewer than two on-track notes cannot span a hairpin.
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 0, &[0, 2], true), None);
    }

    #[test]
    fn set_breath_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.breath = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_breath_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].breath);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_breath_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].breath);

        assert_eq!(set_breath_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_breath_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn clear_velocity_on_track_resets_only_that_track_to_the_default() {
        let mut first = piano_note(1, 60);
        first.velocity = 64;
        let mut already = piano_note(1, 64);
        already.velocity = PIANO_DEFAULT_VELOCITY;
        let mut foreign = piano_note(2, 67);
        foreign.velocity = 32;
        let notes = vec![first, already, foreign];

        let cleared = clear_velocity_on_track(&notes, 1).expect("one note resets");
        assert_eq!(cleared.changed_indexes, vec![0]);
        assert_eq!(cleared.notes[0].velocity, PIANO_DEFAULT_VELOCITY);
        assert_eq!(cleared.notes[1], notes[1]);
        assert_eq!(cleared.notes[2], notes[2]);

        // Already-default track, unknown track, and the zero
        // track change nothing (no empty undo entry downstream).
        assert_eq!(clear_velocity_on_track(&cleared.notes, 1), None);
        assert_eq!(clear_velocity_on_track(&notes, 9), None);
        assert_eq!(clear_velocity_on_track(&notes, 0), None);
        assert_eq!(clear_velocity_on_track(&[], 1), None);
    }

    #[test]
    fn toggle_ottava_marks_clears_and_needs_two_notes() {
        let first = piano_note(1, 72);
        let mut middle = piano_note(1, 76);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 79);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 81);
        let notes = vec![first, middle, last, foreign];

        let marked =
            toggle_ottava_on_selection(&notes, 1, &[0, 1, 2, 3], true).expect("8va pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert_eq!(marked.notes[0].ottava, 1);
        assert_eq!(marked.notes[1].ottava, 0);
        assert_eq!(marked.notes[2].ottava, 2);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = toggle_ottava_on_selection(&marked.notes, 1, &[0, 1, 2], true)
            .expect("8va pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert_eq!(cleared.notes[0].ottava, 0);
        assert_eq!(cleared.notes[2].ottava, 0);

        let below =
            toggle_ottava_on_selection(&marked.notes, 1, &[0, 2], false).expect("8vb pair sets");
        assert!(below.marked);
        assert_eq!(below.notes[0].ottava, 3);
        assert_eq!(below.notes[2].ottava, 4);

        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 0, &[0, 2], true), None);
    }

    #[test]
    fn cycle_ornament_walks_the_mark_table_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // None -> trill on every on-track selected note.
        let trill =
            cycle_ornament_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets trill");
        assert_eq!(trill.target, 1);
        assert_eq!(trill.changed_indexes, vec![0, 1, 2]);
        assert_eq!(trill.notes[0].ornament, 1);
        assert_eq!(trill.notes[3], notes[3]);

        // Trill -> turn (first note already at target stays out
        // of changed_indexes only when it already matches).
        let turn =
            cycle_ornament_on_selection(&trill.notes, 1, &[0, 1, 2]).expect("cycle sets turn");
        assert_eq!(turn.target, 2);
        assert_eq!(turn.changed_indexes, vec![0, 1, 2]);

        // Mixed selection: the FIRST note's value drives the
        // cycle; notes already at target are untouched.
        // 5 (inverted mordent) -> 6 (shake) — no longer wraps.
        let mut mixed = notes.clone();
        mixed[0].ornament = 5;
        mixed[1].ornament = 6;
        mixed[2].ornament = 3;
        let shake =
            cycle_ornament_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle advances to shake");
        assert_eq!(shake.target, 6);
        assert_eq!(shake.changed_indexes, vec![0, 2]);
        assert_eq!(shake.notes[0].ornament, 6);
        assert_eq!(shake.notes[1].ornament, 6);
        assert_eq!(shake.notes[2].ornament, 6);
        assert_eq!(shake.notes[3], mixed[3]);

        // 6 (shake) -> 7 (schleifer).
        let schleifer = cycle_ornament_on_selection(&shake.notes, 1, &[0, 1, 2])
            .expect("cycle advances to schleifer");
        assert_eq!(schleifer.target, 7);
        assert_eq!(schleifer.changed_indexes, vec![0, 1, 2]);
        assert_eq!(schleifer.notes[0].ornament, 7);
        assert_eq!(schleifer.notes[1].ornament, 7);
        assert_eq!(schleifer.notes[2].ornament, 7);

        // 7 (schleifer) -> 0 (none): the new wrap point.
        let cleared = cycle_ornament_on_selection(&schleifer.notes, 1, &[0, 1, 2])
            .expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 1, 2]);
        assert_eq!(cleared.notes[0].ornament, 0);
        assert_eq!(cleared.notes[1].ornament, 0);
        assert_eq!(cleared.notes[2].ornament, 0);
        assert_eq!(cleared.notes[3], mixed[3]);

        // Name resolution for the full 0..=7 table (codes 6/7
        // included; none / out-of-range resolve to "").
        assert_eq!(ornament_display_name(0), "");
        assert_eq!(ornament_display_name(1), "TRILL");
        assert_eq!(ornament_display_name(2), "TURN");
        assert_eq!(ornament_display_name(3), "INVERTED TURN");
        assert_eq!(ornament_display_name(4), "MORDENT");
        assert_eq!(ornament_display_name(5), "INVERTED MORDENT");
        assert_eq!(ornament_display_name(6), "SHAKE");
        assert_eq!(ornament_display_name(7), "SCHLEIFER");
        assert_eq!(ornament_display_name(8), "");

        assert_eq!(cycle_ornament_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_ornament_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_ornament_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_arpeggio_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.arpeggio = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_arpeggio_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].arpeggio);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_arpeggio_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].arpeggio);

        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_tremolo_walks_slash_counts_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one =
            cycle_tremolo_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets one slash");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[3], notes[3]);

        let two =
            cycle_tremolo_on_selection(&one.notes, 1, &[0, 1, 2]).expect("cycle sets two slashes");
        assert_eq!(two.target, 2);
        assert_eq!(two.changed_indexes, vec![0, 1, 2]);

        // Mixed: first note at 3 wraps the whole selection to 0;
        // a note already at target stays out of changed_indexes.
        let mut mixed = notes.clone();
        mixed[0].tremolo = 3;
        mixed[1].tremolo = 0;
        mixed[2].tremolo = 2;
        let cleared =
            cycle_tremolo_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_tremolo_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_tremolo_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_tremolo_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn toggle_gliss_pairs_selection_edges_and_clears() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let marked = toggle_gliss_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert!(marked.notes[0].gliss_start && !marked.notes[0].gliss_end);
        assert!(!marked.notes[2].gliss_start && marked.notes[2].gliss_end);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = toggle_gliss_on_selection(&marked.notes, 1, &[0, 1, 2]).expect("pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert!(!cleared.notes[0].gliss_start && !cleared.notes[2].gliss_end);

        let single = toggle_gliss_on_selection(&notes, 1, &[1]).expect("single marks");
        assert_eq!(single.changed_indexes, vec![1]);
        assert!(single.notes[1].gliss_start && single.notes[1].gliss_end);

        assert_eq!(toggle_gliss_on_selection(&notes, 1, &[3]), None);
        assert_eq!(toggle_gliss_on_selection(&notes, 1, &[]), None);
        assert_eq!(toggle_gliss_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_cue_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.cue = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_cue_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].cue);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_cue_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].cue);

        assert_eq!(set_cue_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_cue_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_harmonic_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.harmonic = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_harmonic_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].harmonic);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_harmonic_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].harmonic);

        assert_eq!(set_harmonic_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_fingering_walks_digits_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one =
            cycle_fingering_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets digit one");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[1].fingering, 1);
        assert_eq!(one.notes[3], notes[3]);

        // Mixed: first note at 5 wraps the selection to none;
        // a note already at target is untouched.
        let mut mixed = notes.clone();
        mixed[0].fingering = 5;
        mixed[1].fingering = 0;
        mixed[2].fingering = 3;
        let cleared =
            cycle_fingering_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_fingering_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_fingering_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_fingering_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_let_ring_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.let_ring = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_let_ring_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].let_ring);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_let_ring_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].let_ring);

        assert_eq!(set_let_ring_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_slash_head_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.slash_head = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_slash_head_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].slash_head);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_slash_head_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].slash_head);

        assert_eq!(set_slash_head_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_string_number_walks_digits_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one = cycle_string_number_on_selection(&notes, 1, &[0, 1, 2, 3])
            .expect("cycle sets string one");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[2].string_number, 1);
        assert_eq!(one.notes[3], notes[3]);

        // First note at 6 wraps the selection to none; a note
        // already at target stays out of changed_indexes.
        let mut mixed = notes.clone();
        mixed[0].string_number = 6;
        mixed[1].string_number = 0;
        mixed[2].string_number = 3;
        let cleared =
            cycle_string_number_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_string_number_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_string_number_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_string_number_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_parenthesized_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.parenthesized = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_parenthesized_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].parenthesized);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared =
            set_parenthesized_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].parenthesized);

        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn split_notes_at_beat_halves_selected_spanning_notes_only() {
        // Index 0: selected, spans the cut. Index 1: selected but on
        // another track. Index 2: on track, spans the cut, unselected.
        let mut first = piano_note(1, 60);
        first.start_beat = 0.0;
        first.length_beats = 2.0;
        first.velocity = 77;
        first.lyric = "la".to_owned();
        let mut foreign = piano_note(2, 64);
        foreign.start_beat = 0.0;
        foreign.length_beats = 2.0;
        let mut unselected = piano_note(1, 67);
        unselected.start_beat = 0.0;
        unselected.length_beats = 2.0;
        let notes = vec![first, foreign, unselected];

        let split = split_notes_at_beat(&notes, 1, &[0, 1], 1.0)
            .expect("the selected spanning note must split");
        assert_eq!(split.len(), 4);
        // First half keeps the start; second half starts at the cut.
        assert_eq!(
            (split[0].start_beat, split[0].length_beats),
            (0.0, 1.0),
            "first half: {split:?}"
        );
        assert_eq!((split[1].start_beat, split[1].length_beats), (1.0, 1.0));
        // Both halves inherit pitch/velocity/lyric like a copy clone.
        for half in &split[..2] {
            assert_eq!((half.track_id, half.pitch, half.velocity), (1, 60, 77));
            assert_eq!(half.lyric, "la");
        }
        // Foreign-track and unselected notes pass through unsplit.
        assert_eq!(split[2], notes[1]);
        assert_eq!(split[3], notes[2]);
    }

    #[test]
    fn split_notes_at_beat_refuses_cuts_outside_or_too_close_to_an_edge() {
        let mut note = piano_note(1, 60);
        note.start_beat = 1.0;
        note.length_beats = 2.0;
        let notes = vec![note.clone()];
        // Before, at the start, at the end, and after the note: no cut.
        for beat in [0.5, 1.0, 3.0, 3.5] {
            assert_eq!(
                split_notes_at_beat(&notes, 1, &[0], beat),
                None,
                "beat {beat} must not split"
            );
        }
        // Within the contract floor of either edge: no cut (the remnant
        // would be stretched by `notes_to_contracts` on commit).
        assert_eq!(
            split_notes_at_beat(&notes, 1, &[0], 1.0 + PIANO_SPLIT_MIN_BEATS / 2.0),
            None
        );
        assert_eq!(
            split_notes_at_beat(&notes, 1, &[0], 3.0 - PIANO_SPLIT_MIN_BEATS / 2.0),
            None
        );
        // Exactly at the floor from an edge still cuts.
        let at_left_floor =
            split_notes_at_beat(&notes, 1, &[0], 1.0 + PIANO_SPLIT_MIN_BEATS).expect("floor cut");
        assert_eq!(at_left_floor.len(), 2);
        // Degenerate guards: empty selection, track 0, non-finite cut,
        // and a stale selected index that matches nothing.
        assert_eq!(split_notes_at_beat(&notes, 1, &[], 2.0), None);
        assert_eq!(split_notes_at_beat(&notes, 0, &[0], 2.0), None);
        assert_eq!(split_notes_at_beat(&notes, 1, &[0], f32::NAN), None);
        assert_eq!(split_notes_at_beat(&notes, 1, &[9], 2.0), None);
        // A multi-selection cut splits every spanning note at once.
        let mut chord_top = piano_note(1, 64);
        chord_top.start_beat = 1.0;
        chord_top.length_beats = 2.0;
        let chord = vec![note, chord_top];
        let split = split_notes_at_beat(&chord, 1, &[0, 1], 2.0).expect("both halves split");
        assert_eq!(split.len(), 4);
        assert_eq!(
            split
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.length_beats))
                .collect::<Vec<_>>(),
            vec![
                (60, 1.0, 1.0),
                (60, 2.0, 1.0),
                (64, 1.0, 1.0),
                (64, 2.0, 1.0)
            ]
        );
    }
