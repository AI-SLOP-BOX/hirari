

    #[test]
    fn split_detailed_reports_split_indexes_and_other_track_skips() {
        // Index 0: selected on track 1, spans. Index 1: selected on
        // track 2 (skipped). Index 2: on track 1, spans, unselected.
        // Index 3: selected on track 3 (also skipped).
        let span = |track_id, pitch| {
            let mut note = piano_note(track_id, pitch);
            note.start_beat = 0.0;
            note.length_beats = 2.0;
            note
        };
        let notes = vec![span(1, 60), span(2, 64), span(1, 67), span(3, 69)];
        // Stale index 99 and the duplicate 1 name no extra skips.
        let selected = [3usize, 0, 1, 99, 1];
        assert_eq!(
            selected_other_track_indexes(&notes, 1, &selected),
            vec![1, 3]
        );
        assert!(selected_other_track_indexes(&notes, 1, &[0, 2]).is_empty());
        assert!(selected_other_track_indexes(&notes, 1, &[99]).is_empty());

        let outcome = split_notes_at_beat_detailed(&notes, 1, &selected, 1.0)
            .expect("the on-track spanning note must split");
        assert_eq!(outcome.split_indexes, vec![0]);
        assert_eq!(outcome.notes.len(), notes.len() + 1);
        // Skipped and unselected notes pass through untouched.
        assert_eq!(outcome.notes[2], notes[1]);
        assert_eq!(outcome.notes[3], notes[2]);
        assert_eq!(outcome.notes[4], notes[3]);
        // Both minted halves are reported for retention exclusion.
        assert_eq!(
            outcome.split_produced_notes,
            vec![outcome.notes[0].clone(), outcome.notes[1].clone()]
        );
        // The plain helper is the detailed result without indexes.
        assert_eq!(
            split_notes_at_beat(&notes, 1, &selected, 1.0).expect("plain split"),
            outcome.notes
        );
        // Only other-track selections: detailed refuses like plain.
        assert_eq!(split_notes_at_beat_detailed(&notes, 1, &[1, 3], 1.0), None);
    }

    #[test]
    fn locate_notes_by_value_finds_retained_notes_in_republished_order() {
        // Republished order is track/start/pitch sorted: the split
        // second half (track 1, beat 1) lands after the retained
        // on-track note at beat 0.5, so pre-split indexes shift.
        let mut retained_track1 = piano_note(1, 62);
        retained_track1.start_beat = 0.5;
        retained_track1.length_beats = 2.0;
        let first_half = piano_note(1, 60);
        let mut second_half = piano_note(1, 60);
        second_half.start_beat = 1.0;
        let mut foreign = piano_note(2, 64);
        foreign.start_beat = 0.0;
        foreign.length_beats = 2.0;
        let republished = vec![
            first_half,
            retained_track1.clone(),
            second_half,
            foreign.clone(),
            foreign.clone(),
        ];
        // Retained notes are found at their new positions, inside
        // the 0.01 beat tolerance the engine round-trip quantizes to.
        let mut retained_again = retained_track1.clone();
        retained_again.start_beat = 0.505;
        assert_eq!(
            locate_notes_by_value(&republished, &[foreign.clone(), retained_track1.clone()]),
            vec![Some(3), Some(1)]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[retained_again]),
            vec![Some(1)]
        );
        // Duplicate expected notes claim distinct matches; claims do
        // not leak across calls.
        assert_eq!(
            locate_notes_by_value(&republished, &[foreign.clone(), foreign.clone()]),
            vec![Some(3), Some(4)]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[piano_note(1, 60), piano_note(1, 60)]),
            vec![Some(0), None]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[piano_note(9, 60)]),
            vec![None]
        );
        assert!(locate_notes_by_value(&republished, &[]).is_empty());
    }

    #[test]
    fn locate_after_split_never_claims_a_produced_half_for_a_retained_twin() {
        // The split source spans the beat-1 cut. A retained note
        // starts exactly at the cut with the source's pitch/velocity
        // and the second half's length; another retained note
        // coincides with the first half. Both match a half by the
        // locator identity (only the lyric differs), so plain
        // scan-order locating lands on whichever half comes first.
        let mut split_source = piano_note(1, 60);
        split_source.start_beat = 0.0;
        split_source.length_beats = 2.0;
        split_source.velocity = 77;
        split_source.lyric = "split".to_owned();
        let mut retained_at_cut = piano_note(1, 60);
        retained_at_cut.start_beat = 1.0;
        retained_at_cut.length_beats = 1.0;
        retained_at_cut.velocity = 77;
        retained_at_cut.lyric = "retained".to_owned();
        let mut retained_at_start = piano_note(1, 60);
        retained_at_start.start_beat = 0.0;
        retained_at_start.length_beats = 1.0;
        retained_at_start.velocity = 77;
        retained_at_start.lyric = "first retained".to_owned();
        let notes = vec![
            split_source,
            retained_at_cut.clone(),
            retained_at_start.clone(),
        ];

        let outcome =
            split_notes_at_beat_detailed(&notes, 1, &[0, 1, 2], 1.0).expect("source splits");
        assert_eq!(outcome.split_indexes, vec![0]);
        let first_half = outcome.split_produced_notes[0].clone();
        let second_half = outcome.split_produced_notes[1].clone();
        assert_eq!((first_half.start_beat, first_half.length_beats), (0.0, 1.0));
        assert_eq!(
            (second_half.start_beat, second_half.length_beats),
            (1.0, 1.0)
        );

        // Adversarial republished order: each produced half scans
        // before the retained twin it impersonates.
        let republished = vec![
            second_half.clone(),
            retained_at_cut.clone(),
            first_half.clone(),
            retained_at_start.clone(),
        ];
        let retained = [retained_at_cut.clone(), retained_at_start.clone()];
        // The bug being fixed: plain locating claims both halves.
        assert_eq!(
            locate_notes_by_value(&republished, &retained),
            vec![Some(0), Some(2)]
        );
        // With the produced halves reserved, each retained note
        // claims its own occurrence.
        assert_eq!(
            locate_notes_by_value_excluding_split_produced(
                &republished,
                &retained,
                &outcome.split_produced_notes,
            ),
            vec![Some(1), Some(3)]
        );

        // Reservation is a per-half count, not a blanket ban on the
        // identity: a retained note value-identical in *every* field
        // to a half still claims the other identical occurrence.
        let identical = vec![second_half.clone(), second_half.clone()];
        assert_eq!(
            locate_notes_by_value_excluding_split_produced(
                &identical,
                &[second_half.clone()],
                &[second_half],
            ),
            vec![Some(1)]
        );
    }

    /// Reset the session piano view thread-local (and the shared
    /// geometry window offset) so a follow test cannot leak manual
    /// state into a later test reusing this pool thread.
    fn reset_piano_view() {
        PIANO_VIEW.with(|cell| *cell.borrow_mut() = PianoViewState::default());
        crate::ui_shared::arrange_model::set_piano_roll_window_start(0.0);
    }

    fn piano_four_four_starts(end: f64) -> Vec<MeasureStart> {
        (0..)
            .map(|bar| MeasureStart {
                beat: (bar as f64 * 4.0) as f32,
                number: bar + 1,
            })
            .take_while(|measure| f64::from(measure.beat) <= end)
            .collect()
    }

    fn piano_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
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

    #[test]
    fn piano_view_default_is_windowed_and_static() {
        reset_piano_view();
        let view = PianoViewState::default();
        assert!(!view.follow, "piano defaults to follow off");
        assert_eq!(view.manual_start, Some(0.0));
        assert_eq!(view.window_beats, PIANO_WINDOW_BEATS);
        assert_eq!(PIANO_WINDOW_BEATS, 16.0);
        // Follow off = static: the default four-bar window stays put
        // wherever the playhead sits, including past the window or back
        // at the start.
        let starts = piano_four_four_starts(256.0);
        for playhead in [0.0, 10.0, 15.9, 16.0, 70.0, 200.0, 255.9] {
            assert_eq!(
                resolve_piano_window(playhead, &starts, 256.0, view),
                (0.0, 16.0),
                "default window must not page at playhead {playhead}"
            );
        }
        // Short timelines fit entirely inside the default window.
        assert_eq!(
            resolve_piano_window(10.0, &starts, 8.0, view),
            (0.0, 8.0)
        );
        reset_piano_view();
    }

    #[test]
    fn piano_follow_hysteresis_pages_only_when_playhead_exits() {
        let starts = piano_four_four_starts(256.0);
        let following = |last_start: f64| PianoViewState {
            follow: true,
            manual_start: None,
            window_beats: 64.0,
            last_start,
        };
        // Inside [start, start + span): unchanged, edges included —
        // no jitter or re-snap under playback.
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(0.0)),
            (0.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(63.9, &starts, 256.0, following(0.0)),
            (0.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(64.0, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(127.9, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(6.0)),
            (6.0, 64.0)
        );
        // Exiting right at the span end pages to the playhead's bar.
        assert_eq!(
            resolve_piano_window(64.0, &starts, 256.0, following(0.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(70.0, &starts, 256.0, following(0.0)),
            (68.0, 64.0)
        );
        // Seeking back before the window snaps back the same way.
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(64.0)),
            (8.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(0.0, &starts, 256.0, following(64.0)),
            (0.0, 64.0)
        );
        // A non-finite playhead keeps the current window.
        assert_eq!(
            resolve_piano_window(f64::NAN, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        // Past the last supplied bar the snap extrapolates by bar length.
        assert_eq!(
            resolve_piano_window(300.0, &starts, 1024.0, following(0.0)),
            (300.0, 64.0)
        );
    }

    #[test]
    fn piano_follow_short_timeline_always_fits() {
        let starts = piano_four_four_starts(64.0);
        // Timeline at/under the selected span: effective span is the
        // timeline itself, start 0, even at the exact end beat.
        let following = PianoViewState {
            follow: true,
            manual_start: None,
            window_beats: 64.0,
            last_start: 0.0,
        };
        for playhead in [0.0, 16.0, 31.9, 32.0] {
            assert_eq!(
                resolve_piano_window(playhead, &starts, 32.0, following),
                (0.0, 32.0),
                "short timeline must fit at playhead {playhead}"
            );
        }
    }

    #[test]
    fn piano_manual_override_wins_and_follow_reengages() {
        let starts = piano_four_four_starts(256.0);
        // Pure resolution: manual wins wherever the playhead sits, a
        // stashed override is ignored while follow is on, and a
        // non-finite override falls back to the last painted start.
        let manual = PianoViewState {
            follow: false,
            manual_start: Some(128.0),
            window_beats: 64.0,
            last_start: 0.0,
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(200.0, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(f64::NAN, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        let following = PianoViewState {
            follow: true,
            last_start: 128.0,
            ..manual
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following),
            (8.0, 64.0),
            "follow ignores the stale override and snaps to the playhead bar"
        );
        let bogus = PianoViewState {
            manual_start: Some(f64::NAN),
            ..manual
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, bogus),
            (0.0, 64.0)
        );

        // Thread-local ops (exactly what the header closures call): a
        // manual scroll breaks follow at the scrolled start, FOLLOW
        // re-engages and clears the override, and breaking follow
        // freezes the last painted window.
        reset_piano_view();
        PIANO_VIEW.with(|cell| {
            let mut view = cell.borrow_mut();
            view.manual_start = None;
            view.last_start = 64.0;
        });
        assert_eq!(piano_view_scroll_by(16.0), 80.0);
        let view = piano_view_snapshot();
        assert!(!view.follow, "a manual scroll breaks follow");
        assert_eq!(view.manual_start, Some(80.0));
        assert_eq!(piano_resolved_window_start(), 80.0);
        assert!(piano_view_toggle_follow(), "FOLLOW re-engages");
        let view = piano_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None, "follow clears the override");
        assert!(!piano_view_toggle_follow(), "toggling off breaks follow");
        assert_eq!(
            piano_view_snapshot().manual_start,
            Some(64.0),
            "breaking follow freezes the last painted window"
        );
        reset_piano_view();
    }

    #[test]
    fn piano_scroll_clamps_at_zero_and_tolerates_non_finite_deltas() {
        reset_piano_view();
        PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = 8.0);
        assert_eq!(piano_view_scroll_by(-16.0), 0.0, "scroll clamps at beat 0");
        assert_eq!(
            piano_view_scroll_by(f64::NAN),
            0.0,
            "a non-finite delta keeps the current start"
        );
        assert_eq!(piano_view_scroll_by(16.0), 16.0);
        reset_piano_view();
    }

    #[test]
    fn piano_zoom_spans_sanitize_and_cycle() {
        for span in PIANO_WINDOW_SPANS {
            assert_eq!(sanitize_piano_window_beats(span), span);
        }
        assert_eq!(sanitize_piano_window_beats(f64::NAN), 16.0);
        assert_eq!(sanitize_piano_window_beats(0.0), 4.0);
        assert_eq!(sanitize_piano_window_beats(999.0), 128.0);
        assert_eq!(
            sanitize_piano_window_beats(48.0),
            32.0,
            "ties keep the smaller span"
        );
        assert_eq!(cycle_piano_window_beats(32.0), 64.0);
        assert_eq!(cycle_piano_window_beats(64.0), 128.0);
        assert_eq!(
            cycle_piano_window_beats(128.0),
            4.0,
            "zoom wraps to the closest span"
        );
        assert_eq!(cycle_piano_window_beats(f64::NAN), 32.0);

        // The thread-local cycler lands on selectable spans and keeps
        // follow/manual windowing active.
        reset_piano_view();
        assert_eq!(piano_view_cycle_zoom(), 32.0);
        assert_eq!(piano_view_cycle_zoom(), 64.0);
        let view = piano_view_snapshot();
        assert!(!view.follow);
        assert_eq!(view.manual_start, Some(0.0));
        // Step zoom clamps at both ends instead of wrapping.
        reset_piano_view();
        assert_eq!(piano_view_step_zoom(true), 8.0);
        assert_eq!(piano_view_step_zoom(true), 4.0);
        assert_eq!(piano_view_step_zoom(true), 4.0);
        assert_eq!(piano_view_step_zoom(false), 8.0);
        reset_piano_view();
        for _ in 0..8 {
            piano_view_step_zoom(false);
        }
        assert_eq!(piano_view_snapshot().window_beats, 128.0);
        reset_piano_view();
    }

    #[test]
    fn piano_fit_range_picks_smallest_span_and_centers() {
        reset_piano_view();
        // A short range fits the smallest span (4 beats) and clamps at
        // beat 0.
        assert_eq!(piano_view_fit_range(0.0, 1.5), Some((0.0, 4.0)));
        assert_eq!(piano_view_snapshot().window_beats, 4.0);
        assert!(!piano_view_snapshot().follow);
        // A later range keeps 10% padding and centers inside the window.
        let (start, span) = piano_view_fit_range(48.0, 64.0).expect("range fits");
        assert_eq!(span, 32.0, "16 beats + padding needs the 32-beat span");
        assert_eq!(start, 40.0, "range centered: 56 - 16");
        assert_eq!(piano_view_snapshot().manual_start, Some(40.0));
        // Refusals leave the view untouched.
        assert_eq!(piano_view_fit_range(4.0, 4.0), None);
        assert_eq!(piano_view_fit_range(f64::NAN, 8.0), None);
        assert_eq!(piano_view_snapshot().window_beats, 32.0);
        reset_piano_view();
    }

    #[test]
    fn piano_window_offset_drives_geometry_and_pointer_add() {
        reset_piano_view();
        // 640px over a 32-beat window = 20px/beat. Construction resets
        // the shared window offset to the historical fit mapping.
        let notes = piano_notes_at(&[(67u8, 84.0)]);
        let geometry = piano_roll_geometry(640.0, 160.0, 32.0, &notes);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(84.0), 1680.0);
        // Window [80, 112): beat 84 paints 80px in and hits back at 84.
        crate::ui_shared::arrange_model::set_piano_roll_window_start(80.0);
        assert_eq!(geometry.x_for_beat(80.0), 0.0);
        assert_eq!(geometry.x_for_beat(84.0), 80.0);
        assert_eq!(geometry.beat_at_x(80.0), 84.0);
        assert_eq!(geometry.beat_at_x(160.0), 88.0);
        // A fresh construction resets the offset again.
        let refit = piano_roll_geometry(640.0, 160.0, 32.0, &notes);
        assert_eq!(refit.x_for_beat(84.0), 1680.0);

        // End to end through the real pointer handler: with the
        // manual window stashed exactly as the paint leaves it, an
        // empty click at the windowed position for beat 88 adds there,
        // not at the fit-to-timeline beat.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start84 = core.beats_to_samples(84.0);
        core.set_midi_note(track, 67, 100, start84, core.beats_to_samples(1.0));
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);
        std::mem::forget(context);

        let geometry = piano_roll_geometry(640.0, 160.0, 32.0, &app.piano_notes.get());
        crate::ui_shared::arrange_model::set_piano_roll_window_start(80.0);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        let click_x = f64::from(geometry.x_for_beat(88.0));
        let click_y = f64::from(geometry.y_for_pitch(67)) + 2.0;
        assert!(app.on_piano_pointer(piano_pointer(CanvasPointerPhase::Down, click_x, click_y)));
        assert!(app.on_piano_pointer(piano_pointer(CanvasPointerPhase::Up, click_x, click_y)));
        let added = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track && note.pitch == 67)
        .find(|note| (note.start_beat - 88.0).abs() < 0.001)
        .expect("windowed click must add the note at beat 88");
        assert!(
            (added.start_beat - 88.0).abs() < 0.001,
            "added note: {added:?}"
        );
        reset_piano_view();
    }

    fn piano_notes_at(specs: &[(u8, f32)]) -> Vec<PianoNote> {
        specs
            .iter()
            .map(|&(pitch, start_beat)| {
                let mut note = piano_note(1, pitch);
                note.start_beat = start_beat;
                note
            })
            .collect()
    }

    #[test]
    fn piano_scene_revision_folds_the_view_state() {
        reset_piano_view();
        PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = 64.0);
        let followed = piano_scene_revision(7);
        // Same base revision, zoomed: the revision must move so a
        // paused canvas repaints.
        assert_eq!(piano_view_cycle_zoom(), 32.0);
        assert_ne!(piano_scene_revision(7), followed);
        // Manual scroll on top: moves again.
        piano_view_scroll_by(16.0);
        let manual = piano_scene_revision(7);
        assert_ne!(manual, followed);
        // Re-engaging follow moves it once more (follow bit).
        piano_view_toggle_follow();
        assert_ne!(piano_scene_revision(7), manual);
        reset_piano_view();
    }
