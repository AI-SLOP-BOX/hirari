
    use super::*;

    fn test_geometry() -> NotationGeometry {
        // 640px over the 64-beat window = 10px per beat, at the origin.
        NotationGeometry::new(0.0, 0.0, 640.0, 260.0)
    }

    #[test]
    fn spacing_knots_give_dense_spans_more_room_and_round_trip() {
        // Batch 597: spans whose shortest note is a sixteenth
        // get relatively more width per beat than whole-note
        // spans (sqrt weights), and the geometry inverse
        // round-trips through the knots.
        let notes = [(0.0f64, 1.0f64), (1.0, 0.25), (2.0, 0.25), (3.0, 1.0)];
        let knots =
            notation_spacing_knots(&notes, &[], 0.0, 4.0, 300.0).expect("spacing knots must build");
        assert_eq!(knots.len(), 5, "edges plus one knot per onset: {knots:?}");
        assert_eq!(knots[0], (0.0, 0.0));
        assert_eq!(knots[4], (4.0, 300.0));
        // weights 1, .5, .5, 1 (total 3): knots at 0/100/150/200/300
        assert!(
            (knots[1].1 - 100.0).abs() < 1.0e-9,
            "whole-note span: {knots:?}"
        );
        assert!((knots[2].1 - 150.0).abs() < 1.0e-9, "dense span: {knots:?}");
        assert!((knots[3].1 - 200.0).abs() < 1.0e-9, "dense span: {knots:?}");
        for beat in [0.0, 0.5, 1.0, 1.5, 2.25, 3.0, 3.9, 4.0] {
            let offset = spacing_offset_at(&knots, beat);
            let back = spacing_beat_at(&knots, offset);
            assert!(
                (back - beat).abs() < 1.0e-9,
                "round trip {beat} -> {offset} -> {back}"
            );
        }
        // No notes in window: linear fallback (None).
        assert!(notation_spacing_knots(&[(100.0, 1.0)], &[], 0.0, 4.0, 300.0).is_none());

        // Geometry integration: spaced x positions differ from
        // linear, and the inverse maps back through the stash.
        let spaced = test_geometry()
            .with_window_beats(4.0)
            .with_spacing_notes(&notes, &[]);
        assert_eq!(spaced.x_for_beat(0.0), 0.0);
        assert_eq!(spaced.x_for_beat(4.0), 640.0);
        assert!(
            spaced.x_for_beat(1.0) > 160.0,
            "whole-note span is wider than linear"
        );
        assert!((f64::from(spaced.beat_at_local_x(spaced.x_for_beat(1.5))) - 1.5).abs() < 1.0e-6);
    }

    #[test]
    fn second_adjacent_chord_tones_displace_the_lower_head() {
        // Batch 598: within a same-onset, same-stem group, the
        // lower note of each adjacent-steps pair displaces.
        let chord = [
            render_test_note(60, 0.0, 1.0),
            render_test_note(62, 0.0, 1.0),
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 0.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&chord, &[0.0, 4.0], &[]);
        let displaced: Vec<bool> = layout.iter().map(|note| note.head_displaced).collect();
        assert_eq!(
            displaced,
            vec![true, true, false, false],
            "C and D displace (each is the lower of a seconds pair); E and G do not: {displaced:?}"
        );
        // A lone note and a thirds-only chord displace nothing.
        let thirds = [
            render_test_note(60, 0.0, 1.0),
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 4.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&thirds, &[0.0, 4.0], &[]);
        assert!(layout.iter().all(|note| !note.head_displaced));
    }

    fn test_note(pitch: u8, start_beat: f32, length_beats: f32) -> PianoNote {
        PianoNote {
            track_id: 1,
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
    fn pitch_rows_round_trip_at_staff_positions() {
        // Non-zero origin proves the local/absolute conversion.
        let geometry = NotationGeometry::new(100.0, 50.0, 640.0, 260.0);
        // Every natural pitch in both staves (bass G2..B3, the C4/D4
        // ledger space above it, treble E4..F5) round-trips through its
        // painted row back to itself.
        for pitch in [
            43u8, 45, 47, 48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 77,
        ] {
            let local_y = geometry.y_for_pitch(pitch) - geometry.y0;
            assert_eq!(
                geometry.pitch_at_local_y(local_y),
                pitch,
                "natural pitch {pitch} must round-trip through its staff row"
            );
        }
        // The painted rows the round-trip stands on (treble_top = 50 +
        // 260*0.4 - 24 = 130): E4 bottom line, F5 top line, A3 bass top
        // line, G2 bass bottom line.
        assert_eq!(geometry.y_for_pitch(64), 130.0 + 24.0);
        assert_eq!(geometry.y_for_pitch(77), 130.0);
        assert_eq!(geometry.y_for_pitch(57), 50.0 + 260.0 * 0.9 - 24.0);
        assert_eq!(geometry.y_for_pitch(43), 50.0 + 260.0 * 0.9);
    }

    #[test]
    fn black_keys_share_the_natural_row_below() {
        let geometry = test_geometry();
        // Stored pitch is chromatic, the row is diatonic: C#4 paints on
        // C4's row (the `#` glyph is the only difference), and an empty
        // click on that row therefore adds the natural C4.
        assert_eq!(geometry.y_for_pitch(61), geometry.y_for_pitch(60));
        assert_eq!(geometry.y_for_pitch(63), geometry.y_for_pitch(62));
        assert_eq!(
            geometry.pitch_at_local_y(geometry.y_for_pitch(61) - geometry.y0),
            60
        );
        for pitch in [60u8, 72, 48] {
            assert_eq!(natural_pitch_for_steps(diatonic_steps(pitch)), pitch);
        }
    }

    #[test]
    fn beat_and_pitch_inverses_clamp_at_the_window_edges() {
        let geometry = test_geometry();
        for beat in [0.0f64, 1.5, 32.0, 63.0] {
            let local_x = geometry.x_for_beat(beat) - geometry.x0;
            assert!(
                (f64::from(geometry.beat_at_local_x(local_x)) - beat).abs() < 1.0e-9,
                "beat {beat} must round-trip"
            );
        }
        assert_eq!(geometry.pitch_at_local_y(-1000.0), 127);
        assert_eq!(geometry.pitch_at_local_y(1000.0), 0);
    }

    #[test]
    fn hit_test_finds_heads_and_bodies_but_not_neighboring_rows() {
        let geometry = test_geometry();
        let visible = vec![(7usize, test_note(64, 4.0, 1.0))];
        let head = (
            geometry.x_for_beat(4.0) - geometry.x0,
            geometry.y_for_pitch(64) - geometry.y0,
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // Just left of the head still grabs it (painted-head tolerance).
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 - 5.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // Inside the body's span on the same row.
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 + 5.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // The next staff step up at the same beat is empty staff space
        // (a chord tone can be added there), not this note.
        let f_row = geometry.y_for_pitch(65) - geometry.y0;
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0,
                f_row,
                &[]
            ),
            None
        );
        // Same row, well past the note and its head: empty.
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 + 100.0,
                head.1,
                &[]
            ),
            None
        );
    }

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    /// App on the MIDI screen with one instrument track holding a single
    /// E4 (pitch 64) quarter note at beat 4, and the notation geometry
    /// stashed as a 640x260 paint at the origin would leave it.
    fn app_with_one_note() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        let end = core.beats_to_samples(5.0);
        core.set_midi_note(track, 64, 100, start, end - start);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);
        // Leak the context so the app's states outlive this helper (the
        // keyboard-shortcut tests' precedent).
        std::mem::forget(context);
        store_notation_geometry(test_geometry());
        (app, core, track)
    }

    fn head_at(geometry: &NotationGeometry, pitch: u8, beat: f64) -> (f64, f64) {
        (
            geometry.x_for_beat(beat) - geometry.x0,
            geometry.y_for_pitch(pitch) - geometry.y0,
        )
    }

    /// Like [`app_with_one_note`] but with two notes the marquee
    /// tests share: E4 at beat 4 and G4 at beat 6 (both quarters).
    fn app_with_two_notes() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(64u8, 4.0f64), (67u8, 6.0f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 1.0);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 2);
        std::mem::forget(context);
        store_notation_geometry(test_geometry());
        (app, core, track)
    }

    fn core_notes(core: &HirariCore, track: u32) -> Vec<PianoNote> {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .collect()
    }

    #[test]
    fn click_selects_note_and_delete_key_removes_it() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // A secondary press never engages the notation gestures.
        let mut secondary = pointer(CanvasPointerPhase::Down, hx, hy);
        secondary.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(!app.on_canvas_pointer_event("notation", secondary));
        assert!(app.piano_edit.is_none());

        // Plain click: press selects, release keeps the selection (no
        // commit on a no-delta press) and leaves the core untouched.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert_eq!(
            app.selected_note.get(),
            app.piano_notes
                .get()
                .iter()
                .position(|note| note.pitch == 64)
        );
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, hx, hy)));
        assert!(app.piano_edit.is_none());
        let selected = app.selected_note.get();
        assert!(selected.is_some(), "click must leave the note selected");
        assert_eq!(core_notes(&core, track).len(), 1, "a click commits nothing");

        // The MIDI screen's Delete shortcut (the piano roll's keyboard
        // path, shared via the selection mirrors) removes it.
        assert!(<HirariAmeApp as ame_ui::app::App>::on_shortcut(
            &mut app,
            "Named(Delete)",
            KeyModifiers::default()
        ));
        assert!(
            core_notes(&core, track).is_empty(),
            "Delete must remove the notation-selected note from the core"
        );
        assert_eq!(app.selected_note.get(), None);
        assert!(app.status.get().contains("DELETED"));
    }

    #[test]
    fn notation_hover_highlights_notehead_under_idle_pointer() {
        let (mut app, _core, _track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let hover = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.button = None;
            event
        };
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy)));
        assert_eq!(app.notation_hover_note.get(), Some(0));
        assert!(app
            .on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy + 60.0)));
        assert_eq!(app.notation_hover_note.get(), None);
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy)));
        assert_eq!(app.notation_hover_note.get(), Some(0));
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.notation_hover_note.get(), None);
    }

    #[test]
    fn resize_hit_only_at_end_edge_on_note_row() {
        // Batch 447: the resize handle is the note's end edge on its
        // own row — head presses and other rows never resize.
        let geometry = test_geometry();
        let key = KeySignatureContract::default();
        let note = PianoNote {
            track_id: 1,
            region_id: 0,
            pitch: 64,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat: 4.0,
            length_beats: 1.0,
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
        
            muted: false,};
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        assert!(notation_resize_hit(
            &geometry,
            &[],
            key,
            &note,
            0,
            end_x,
            hy,
            8.0
        ));
        assert!(notation_resize_hit(
            &geometry,
            &[],
            key,
            &note,
            0,
            end_x + 5.0,
            hy,
            8.0
        ));
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, hx, hy, 8.0),
            "head is a Move handle"
        );
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, end_x + 30.0, hy, 8.0),
            "far past the end"
        );
        let other_row_y = geometry.y_for_pitch(65) - geometry.y0;
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, end_x, other_row_y, 8.0),
            "wrong row"
        );
    }

    #[test]
    fn end_edge_drag_resizes_note_in_one_undo_step() {
        // Batch 447: press on the end edge + horizontal drag changes
        // length_beats only (start/pitch untouched), one undo entry.
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        let depth_before = core.undo_depth();
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, end_x, hy))
        );
        assert!(
            matches!(
                app.piano_edit.as_ref().map(|e| &e.kind),
                Some(PianoEditKind::Resize)
            ),
            "end-edge press must arm Resize"
        );
        // Drag right by 2 beats (snap division 16th = 0.25 beat).
        let drag_x = end_x + 2.0 * geometry.px_per_beat;
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, drag_x, hy))
        );
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, drag_x, hy))
        );
        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 1);
        assert!(
            (f64::from(notes[0].start_beat) - 4.0).abs() < 1.0e-6,
            "resize must not move the start: {}",
            notes[0].start_beat
        );
        assert_eq!(notes[0].pitch, 64, "resize must not change pitch");
        assert!(
            (f64::from(notes[0].length_beats) - 3.0).abs() < 1.0e-6,
            "length must grow 1->3 beats, got {}",
            notes[0].length_beats
        );
        assert_eq!(core.undo_depth(), depth_before + 1, "exactly one undo step");
        core.undo();
        let restored = core_notes(&core, track);
        assert!(
            (f64::from(restored[0].length_beats) - 1.0).abs() < 1.0e-6,
            "undo must restore the length, got {}",
            restored[0].length_beats
        );
        let _ = hx;
    }

    #[test]
    fn end_edge_press_past_exclusive_end_wins_over_add() {
        // Batch 447: the end beat itself is outside the half-open body
        // span, so this press misses `notation_note_at` — it must
        // still arm Resize (not Add a new note at the end beat).
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (_, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, end_x, hy))
        );
        assert!(
            matches!(
                app.piano_edit.as_ref().map(|e| &e.kind),
                Some(PianoEditKind::Resize)
            ),
            "exclusive-end press must arm Resize, not Add"
        );
        // A no-delta release is a click-select: no commit, no new note.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, end_x, hy)));
        assert!(app.piano_edit.is_none());
        assert_eq!(
            core_notes(&core, track).len(),
            1,
            "no note may be added at the end beat"
        );
    }

    #[test]
    fn marquee_hit_uses_spelled_rows_and_body_spans() {
        // Batch 448 pure-function pin: row = spelled step (key-aware),
        // x = sounding span overlap; reversed corners normalize.
        let geometry = test_geometry();
        let key = KeySignatureContract::default();
        let visible = vec![
            (3usize, test_note(64, 4.0, 1.0)),
            (5usize, test_note(67, 6.0, 1.0)),
            (9usize, test_note(60, 4.0, 1.0)),
        ];
        let (x64, y64) = head_at(&geometry, 64, 4.0);
        let (x67, y67) = head_at(&geometry, 67, 6.0);
        let (x60, y60) = head_at(&geometry, 60, 4.0);
        // Rect over E4+G4 only (rows 64..67 in pitch space, x 3..8 beats).
        let (x_lo, _) = head_at(&geometry, 64, 3.0);
        let (x_hi, _) = head_at(&geometry, 64, 8.0);
        let hits = notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            x_lo,
            y67 - 2.0,
            x_hi,
            y64 + 2.0,
            &[],
        );
        assert_eq!(hits, vec![3, 5], "E4+G4 inside, C4 below the rect");
        // Reversed corners give the same set.
        let hits_rev =
            notation_notes_in_marquee(&geometry, &[], key, &visible, x_hi, y64, x_lo, y67, &[]);
        assert_eq!(hits_rev, vec![3, 5]);
        // A rect on C4's row only.
        let hits_c = notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            x_lo,
            y60 - 1.0,
            x_hi,
            y60 + 1.0,
            &[],
        );
        assert_eq!(hits_c, vec![9]);
        // Non-finite corners never hit.
        assert!(notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            f64::NAN,
            y64,
            x_hi,
            y67,
            &[]
        )
        .is_empty());
        let _ = (x64, x67, x60);
    }

    #[test]
    fn shift_marquee_selects_notes_and_preserves_existing() {
        // Batch 448 end-to-end: Shift-drag over empty staff space
        // selects both notes (adds to prior selection), a plain
        // Shift-click toggle still works, and no note is added.
        let (mut app, core, track) = app_with_two_notes();
        let geometry = test_geometry();
        let shift_pointer = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.modifiers.shift = true;
            event
        };
        let notes = app.piano_notes.get();
        let g64 = notes.iter().position(|n| n.pitch == 64).unwrap();
        let g67 = notes.iter().position(|n| n.pitch == 67).unwrap();
        let (x_lo, _) = head_at(&geometry, 64, 3.0);
        let (x_hi, y64) = head_at(&geometry, 64, 8.0);
        let (_, y67) = head_at(&geometry, 67, 6.0);
        // Pre-select nothing; marquee from above-right to below-left
        // (reversed corners) over both notes.
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Down, x_hi, y67 - 4.0)
        ));
        assert!(
            app.notation_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(app.piano_edit.is_none(), "marquee must not arm an edit");
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Moved, x_lo, y64 + 4.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Up, x_lo, y64 + 4.0)
        ));
        assert!(app.notation_marquee.is_none());
        let selected = app.selected_notes.get();
        assert!(
            selected.contains(&g64) && selected.contains(&g67),
            "both notes selected: {selected:?}"
        );
        assert_eq!(app.selected_note.get(), Some(g64), "first hit is primary");
        assert_eq!(core_notes(&core, track).len(), 2, "marquee adds no note");
        // Shift-click on G4 toggles it back out.
        let (gx, gy) = head_at(&geometry, 67, 6.0);
        assert!(app
            .on_canvas_pointer_event("notation", shift_pointer(CanvasPointerPhase::Down, gx, gy)));
        assert!(
            app.on_canvas_pointer_event("notation", shift_pointer(CanvasPointerPhase::Up, gx, gy))
        );
        assert_eq!(app.selected_notes.get(), vec![g64]);
        // Empty marquee preserves the selection.
        let (ex, ey) = head_at(&geometry, 64, 20.0);
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Down, ex, ey - 30.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Moved, ex + 10.0, ey - 10.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Up, ex + 10.0, ey - 10.0)
        ));
        assert_eq!(
            app.selected_notes.get(),
            vec![g64],
            "empty marquee preserves selection"
        );
    }

    #[test]
    fn drag_moves_pitch_and_time_in_one_undo_step() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let (tx, ty) = head_at(&geometry, 65, 6.0);

        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, tx, ty)));
        let before = core_notes(&core, track);
        assert_eq!(before.len(), 1);
        assert_eq!(
            before[0].pitch, 64,
            "the drag previews; the core moves on release only"
        );
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, tx, ty)));

        let after = core_notes(&core, track);
        assert_eq!(after.len(), 1);
        assert_eq!(
            after[0].pitch, 65,
            "dragging E4 up one staff step lands on F4"
        );
        assert!((after[0].start_beat - 6.0).abs() < 0.001);
        assert!(
            (after[0].length_beats - 1.0).abs() < 0.001,
            "a move keeps the length"
        );

        core.undo();
        let undone = core_notes(&core, track);
        assert_eq!(undone.len(), 1);
        assert_eq!(undone[0].pitch, 64, "one undo restores the pre-drag note");
        assert!((undone[0].start_beat - 4.0).abs() < 0.001);
    }
