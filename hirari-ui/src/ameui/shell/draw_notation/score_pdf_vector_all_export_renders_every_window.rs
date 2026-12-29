

    #[test]
    fn score_pdf_vector_all_export_renders_every_window() {
        // Batch 545: a note past the first window makes the
        // vector all-pages export produce a 2-page PDF.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-vecall-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-vector-all.pdf");
        let Some(core) = app.core.clone() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let track = core.add_midi_track();
        // Batch 569/DP: beat 330 lands in the fifth system
        // (four 80-beat systems, then the short final).
        let s = core.beats_to_samples(330.0);
        core.set_midi_note(track, 64, 90, s, core.beats_to_samples(331.0) - s);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        match app.export_score_pdf_vector_all(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/Count 3"), "note at beat 330 needs page 3");
                assert!(contains(b" rg\n"), "vector fills present");
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF vector all export skipped: {error}");
            }
            Err(error) => panic!("score PDF vector all export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_paper_selection_reaches_both_writers() {
        // Batch 547: the selected paper reaches the raster and
        // vector writers (Letter landscape / A4 portrait boxes).
        let rgba = vec![255u8, 0, 0, 255];
        let raster = score_pdf_bytes_multi_paper(&[(1, 1, &rgba)], notation_pdf_paper(2))
            .expect("letter raster PDF");
        assert!(
            raster.windows(23).any(|w| w == b"/MediaBox [0 0 792 612]"),
            "letter landscape box"
        );
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let vector = score_pdf_vector_bytes_paper(&scene, 1280.0, 520.0, notation_pdf_paper(1))
            .expect("portrait vector PDF");
        assert!(
            vector.windows(23).any(|w| w == b"/MediaBox [0 0 595 842]"),
            "vector portrait box"
        );
    }

    #[test]
    fn score_pdf_export_honours_selected_paper() {
        // Batch 547: with A4 portrait selected in the view
        // state, the raster export lands on the portrait box.
        // Skips only without a wgpu adapter; restores the view.
        let saved = notation_view_snapshot();
        NOTATION_VIEW.with(|cell| cell.borrow_mut().pdf_paper = 1);
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-paper-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-portrait.pdf");
        match app.export_score_pdf(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(
                    bytes.windows(23).any(|w| w == b"/MediaBox [0 0 595 842]"),
                    "portrait MediaBox"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF paper export skipped: {error}");
            }
            Err(error) => panic!("score PDF paper export failed: {error}"),
        }
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_vector_systems_stack_on_one_page() {
        // Batch 548: two decoded systems assemble onto ONE page
        // (Count 1) with both colors present; slot geometry
        // splits the landscape content box in two.
        let aspect = 1280.0 / 520.0;
        let (x0, y0, w0, h0) = notation_pdf_system_slot((842, 595), aspect, 0);
        let (x1, y1, w1, h1) = notation_pdf_system_slot((842, 595), aspect, 1);
        assert!((h0 - 255.5).abs() < 1.0e-9 && (w0 - 255.5 * aspect).abs() < 1.0e-9);
        assert!((x0 - x1).abs() < 1.0e-9 && (w0 - w1).abs() < 1.0e-9);
        // Batch 552: slots left-align at the 36pt margin, and
        // system canvases size proportionally to their span
        // (constant 20 logical px per beat, clamped [200, 4096]).
        assert_eq!(x0, 36.0);
        assert_eq!(notation_pdf_system_canvas_width(32.0), 640);
        assert_eq!(notation_pdf_system_canvas_width(24.0), 480);
        assert_eq!(notation_pdf_system_canvas_width(128.0), 2560);
        assert_eq!(notation_pdf_system_canvas_width(4.0), 200);
        assert_eq!(
            notation_pdf_system_canvas_width(f64::NAN),
            NOTATION_EXPORT_WIDTH
        );
        assert!(y0 > y1 + h0 - 1.0e-9, "slot 1 sits below slot 0 with a gap");
        assert_eq!(notation_pdf_systems_per_page((842, 595)), 2);
        assert_eq!(notation_pdf_systems_per_page((595, 842)), 3);
        assert_eq!(notation_pdf_systems_per_page((792, 612)), 2);

        let rect = |slot: usize| notation_pdf_system_slot((842, 595), aspect, slot);
        let mut top = vello::Scene::new();
        top.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let mut bottom = vello::Scene::new();
        bottom.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let page_top =
            decode_vector_page_rect(&top, 1280.0, 520.0, rect(0), 595.0).expect("decode top");
        let page_bottom =
            decode_vector_page_rect(&bottom, 1280.0, 520.0, rect(1), 595.0).expect("decode bottom");
        let pdf = assemble_vector_pdf_pages(&[vec![page_top, page_bottom]], (842, 595));
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/Count 1"), "both systems on one page");
        assert!(contains(b"/Kids [3 0 R]"), "single kid pinned");
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "top system fill");
        assert!(contains(b"0.0000 0.0000 1.0000 rg"), "bottom system fill");
    }

    #[test]
    #[ignore = "large-project PDF soak: run explicitly with --ignored"]
    fn score_pdf_large_project_soak() {
        // Batch 549: a 64-track project whose edited track
        // spans 500+ beats exports both all-pages PDFs
        // (raster + vector) inside the 32-page cap, with the
        // expected system/page arithmetic. Structural asserts
        // only (no wall-clock); sizes printed for the record.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let Some(core) = app.core.clone() else {
            return;
        };
        let mut edited = 0u32;
        for track_index in 0..64u32 {
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            if track_index == 0 {
                edited = track;
            }
        }
        for beat in 0..500 {
            let start = core.beats_to_samples(f64::from(beat));
            core.set_midi_note(
                edited,
                60 + (beat % 8) as u8,
                90,
                start,
                core.beats_to_samples(f64::from(beat) + 0.9) - start,
            );
        }
        app.piano_track.set(edited);
        app.refresh_arrange_state(&core);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-soak-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // 500 beats in 4/4 (batch 569 paper-filled breaks, DP
        // tiling): six 80-beat systems then the short final at
        // 480 = 7 systems -> 4 pages at 2 per landscape page.
        for (label, raster) in [("raster", true), ("vector", false)] {
            let path = dir.join(format!("soak-{label}.pdf"));
            let result = if raster {
                app.export_score_pdf_all(&path)
            } else {
                app.export_score_pdf_vector_all(&path)
            };
            match result {
                Ok(()) => {
                    let bytes = std::fs::read(&path).expect("soak PDF exists");
                    assert!(
                        bytes.windows(8).any(|w| w == b"/Count 4"),
                        "{label} soak must paginate to 4 pages"
                    );
                    eprintln!(
                        "pdf-soak {label}: {} bytes, 7 systems, 4 pages",
                        bytes.len()
                    );
                }
                Err(error) if error.contains("no wgpu adapter") => {
                    eprintln!("pdf soak {label} skipped: {error}");
                }
                Err(error) => panic!("pdf soak {label} failed: {error}"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alpha_mask_tracing_finds_holes_and_separates_diagonals() {
        // Batch 550: a 5x5 ring traces outer + hole loops;
        // diagonally-touching pixels stay separate loops.
        let mut ring = vec![false; 25];
        for y in 0..5 {
            for x in 0..5 {
                ring[y * 5 + x] = x == 0 || x == 4 || y == 0 || y == 4;
            }
        }
        let loops = trace_alpha_mask(&ring, 5, 5);
        assert_eq!(loops.len(), 2, "outer + hole: {loops:?}");
        let areas: Vec<i32> = loops
            .iter()
            .map(|lp| {
                lp.iter()
                    .zip(lp.iter().cycle().skip(1))
                    .map(|((x0, y0), (x1, y1))| (x0 * y1 - x1 * y0) as i32)
                    .sum::<i32>()
                    / 2
            })
            .collect();
        assert!(
            areas.iter().any(|a| a.abs() == 25) && areas.iter().any(|a| a.abs() == 9),
            "loop areas 25 (outer) and 9 (hole): {areas:?}"
        );

        let mut diagonal = vec![false; 4];
        diagonal[0] = true;
        diagonal[3] = true;
        let loops = trace_alpha_mask(&diagonal, 2, 2);
        assert_eq!(loops.len(), 2, "diagonal touches stay separate: {loops:?}");
    }

    #[test]
    fn signature_glyphs_count_and_steps_follow_the_fifths() {
        use hirari_core_bridge::project_contracts::KeySignatureMode;
        // Every signature: glyph count equals |fifths| on both staves,
        // symbols follow the key direction, and every glyph sits
        // inside its staff's step range.
        for fifths in -7..=7i8 {
            let signature = KeySignatureContract::from_fifths(fifths, KeySignatureMode::Major)
                .expect("fifths in range");
            for treble in [true, false] {
                let glyphs = notation_signature_glyphs(signature, treble);
                assert_eq!(
                    glyphs.len(),
                    fifths.unsigned_abs() as usize,
                    "fifths {fifths} treble {treble}"
                );
                let expected_symbol = if fifths >= 0 { "#" } else { "b" };
                for glyph in &glyphs {
                    assert_eq!(glyph.symbol, expected_symbol, "fifths {fifths}");
                    if treble {
                        assert!(
                            (2..=10).contains(&glyph.steps),
                            "treble glyph step {} for fifths {fifths}",
                            glyph.steps
                        );
                    } else {
                        assert!(
                            (-10..=-2).contains(&glyph.steps),
                            "bass glyph step {} for fifths {fifths}",
                            glyph.steps
                        );
                    }
                }
            }
        }
        // Spot placements: Eb major flats and D major sharps.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        assert_eq!(
            notation_signature_glyphs(eb, true)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![6, 9, 5]
        );
        assert_eq!(
            notation_signature_glyphs(eb, false)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![-8, -5, -2]
        );
        let d = KeySignatureContract::from_fifths(2, KeySignatureMode::Major).unwrap();
        assert_eq!(
            notation_signature_glyphs(d, true)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![10, 7]
        );
        assert!(notation_signature_glyphs(KeySignatureContract::default(), true).is_empty());
    }

    #[test]
    fn key_timeline_resolves_spelling_per_onset_in_hit_test() {
        // Batch 478: the same pitch 63 spells D# (D row) under the
        // C-major fallback before the event, Eb (E row) after it;
        // hit testing follows the per-onset spelling exactly as
        // painted.
        let geometry = test_geometry();
        let visible = vec![
            (0usize, test_note(63, 4.0, 1.0)),
            (1, test_note(63, 0.0, 1.0)),
        ];
        let events = [
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat: 4.0,
                fifths: -3,
                minor: false,
            },
        ];
        let fallback = KeySignatureContract::default();
        let (ex, ey) = head_at(&geometry, 64, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, ex, ey, &[]),
            Some(0),
            "beat-4 note hits on the E row under the Eb event"
        );
        let (dx, dy) = head_at(&geometry, 62, 0.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, dx, dy, &[]),
            Some(1),
            "beat-0 note still hits on the D row under the fallback"
        );
        let (dx4, dy4) = head_at(&geometry, 62, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, dx4, dy4, &[]),
            None,
            "the beat-4 note no longer lives on the D row"
        );
    }

    #[test]
    fn signature_reprints_skip_crowded_and_reprint_offbar() {
        // Batches 488/508/509 placement policy: events inside the
        // window reprint (bar-aligned or mid-bar with prev-sig
        // naturals) only when their glyph run fits before the
        // next note onset; crowded and window-start events never
        // reprint. A head exactly on the event beat shifts the
        // run right (508).
        let ev = |beat: f64, fifths: i8| {
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat,
                fifths,
                minor: false,
            }
        };
        let sig = |fifths: i8| {
            KeySignatureContract::from_fifths(
                fifths,
                hirari_core_bridge::project_contracts::KeySignatureMode::Major,
            )
            .unwrap()
        };
        let events = vec![ev(0.0, 1), ev(4.0, -3), ev(5.0, 2), ev(8.0, -3)];
        let note_starts = [4.5f64, 12.0];
        let reprints = notation_signature_reprints(
            &events,
            &note_starts,
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        // Beat 4 crowds out (1 natural + 3 flats = 32px run from
        // 186 > next onset 190). Off-bar beat 5 reprints with
        // the Eb-major naturals first (206 + 40px <= 340).
        assert_eq!(
            reprints,
            vec![(5.0, sig(2), sig(-3), 206.0), (8.0, sig(-3), sig(2), 266.0)],
            "crowded bar change skips, off-bar change reprints: {reprints:?}"
        );
        // Batch 508: a head exactly on the event beat shifts the
        // run past it (bar 4 x=180 -> run at 192) instead of
        // skipping; a following eighth still crowds it out.
        let shifted = notation_signature_reprints(
            &events,
            &[4.0, 12.0],
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        assert_eq!(
            shifted
                .iter()
                .map(|(beat, _, _, x)| (*beat, *x))
                .collect::<Vec<_>>(),
            vec![(4.0, 192.0), (5.0, 206.0), (8.0, 266.0)],
            "event-head run shifts right: {shifted:?}"
        );
        let crowded = notation_signature_reprints(
            &events,
            &[4.0, 4.5, 12.0],
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        assert_eq!(
            crowded
                .iter()
                .map(|(beat, _, _, _)| *beat)
                .collect::<Vec<_>>(),
            vec![5.0, 8.0],
            "shifted run that still collides skips: {crowded:?}"
        );
        // Degenerate guards.
        assert!(notation_signature_reprints(
            &events,
            &note_starts,
            0.0,
            64.0,
            100.0,
            0.0,
            KeySignatureContract::default()
        )
        .is_empty());
        assert!(notation_signature_reprints(
            &[],
            &note_starts,
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default()
        )
        .is_empty());
    }

    #[test]
    fn flat_key_notes_spell_on_their_flat_letter_row() {
        use hirari_core_bridge::project_contracts::KeySignatureMode;
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();

        // Eb4 (63) is diatonic in Eb major: E row, no accidental —
        // under the old black-key rule it painted on the D row with `#`.
        let spelled = notation_note_spelling(63, eb);
        assert_eq!(spelled.steps, diatonic_steps(64));
        assert_eq!(spelled.accidental, None);
        // Db4 (61) is a flat on the D row; Gb4 (66) a flat on G.
        let db = notation_note_spelling(61, eb);
        assert_eq!(db.steps, diatonic_steps(62));
        assert_eq!(db.accidental, Some("b"));
        let gb = notation_note_spelling(66, eb);
        assert_eq!(gb.steps, diatonic_steps(67));
        assert_eq!(gb.accidental, Some("b"));
        // E natural (64) cancels the signature's Eb on the E row.
        let e_natural = notation_note_spelling(64, eb);
        assert_eq!(e_natural.steps, diatonic_steps(64));
        assert_eq!(
            e_natural.accidental,
            Some(NotationAccidental::Natural.symbol())
        );

        // The hit test follows the spelled row: an Eb4 note is hit on
        // the E row and missed on the D row it used to share with D#.
        let geometry = test_geometry();
        let visible = vec![(3usize, test_note(63, 4.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &[], eb, &visible, hx, hy, &[]),
            Some(3)
        );
        let (dx, dy) = head_at(&geometry, 62, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &[], eb, &visible, dx, dy, &[]),
            None
        );

        // Sharp-key contrast (G major): F# is in key on the F row with
        // no glyph; F natural cancels with a natural sign.
        let g = KeySignatureContract::from_fifths(1, KeySignatureMode::Major).unwrap();
        let f_sharp = notation_note_spelling(66, g);
        assert_eq!(f_sharp.steps, diatonic_steps(65));
        assert_eq!(f_sharp.accidental, None);
        assert_eq!(
            notation_note_spelling(65, g).accidental,
            Some(NotationAccidental::Natural.symbol())
        );
        // C major keeps the shipped sharp spelling.
        let c_sharp = notation_note_spelling(61, KeySignatureContract::default());
        assert_eq!(c_sharp.steps, diatonic_steps(60));
        assert_eq!(c_sharp.accidental, Some("#"));
    }

    /// Reset the session view thread-local (and, via callers, the
    /// geometry stash) so a scroll/zoom test cannot leak manual state
    /// into a later test reusing this pool thread.
    fn reset_notation_view() {
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = NotationViewState::default());
    }

    #[test]
    fn notation_view_default_is_the_old_follow_behavior() {
        reset_notation_view();
        let view = NotationViewState::default();
        assert!(view.follow);
        assert_eq!(view.manual_start, None);
        assert_eq!(view.window_beats, NOTATION_WINDOW_BEATS);
        // Default resolution is byte-identical to the pre-feature
        // follow math at 64 beats, inside and outside the window.
        let starts = four_four_starts(128.0);
        for (playhead, current) in [
            (10.0, 0.0),
            (63.9, 0.0),
            (64.0, 0.0),
            (70.0, 0.0),
            (10.0, 64.0),
        ] {
            assert_eq!(
                resolve_notation_window_start(playhead, &starts, current, view),
                notation_window_start(playhead, &starts, current),
                "default follow must not change outcomes at playhead {playhead} from {current}"
            );
        }
        reset_notation_view();
    }

    #[test]
    fn manual_override_wins_over_follow_and_follow_reengages() {
        let starts = four_four_starts(256.0);
        // Pure resolution: manual wins wherever the playhead sits, and
        // a stashed override is ignored while follow is on.
        let manual = NotationViewState {
            follow: false,
            manual_start: Some(128.0),
            window_beats: 64.0,
            pdf_paper: 0,
            pdf_systems_per_page: 0,
            pdf_justify_last: false,
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 0.0, manual),
            128.0
        );
        assert_eq!(
            resolve_notation_window_start(200.0, &starts, 0.0, manual),
            128.0
        );
        assert_eq!(
            resolve_notation_window_start(f64::NAN, &starts, 0.0, manual),
            128.0
        );
        let following = NotationViewState {
            follow: true,
            ..manual
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 128.0, following),
            8.0,
            "follow ignores the stale override and snaps to the playhead bar"
        );
        // Sanitizers: a non-finite override falls back to the current
        // start instead of poisoning the canvas origin.
        let bogus = NotationViewState {
            manual_start: Some(f64::NAN),
            ..manual
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 64.0, bogus),
            64.0
        );

        // Thread-local ops: scroll from a followed window breaks
        // follow at the scrolled start; FOLLOW resumes following and
        // clears the override.
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(64.0));
        assert_eq!(notation_view_scroll_by(16.0), 80.0);
        let view = notation_view_snapshot();
        assert!(!view.follow, "a manual scroll breaks follow");
        assert_eq!(view.manual_start, Some(80.0));
        assert_eq!(notation_resolved_window_start(), 80.0);
        assert!(notation_view_toggle_follow(), "FOLLOW re-engages");
        let view = notation_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None, "follow clears the override");
        assert!(!notation_view_toggle_follow(), "toggling off breaks follow");
        assert_eq!(
            notation_view_snapshot().manual_start,
            Some(64.0),
            "breaking follow freezes the last painted window (geometry stash)"
        );
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    #[test]
    fn scroll_clamps_at_zero_and_tolerates_non_finite_deltas() {
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(8.0));
        assert_eq!(
            notation_view_scroll_by(-16.0),
            0.0,
            "scroll clamps at beat 0"
        );
        assert_eq!(
            notation_view_scroll_by(f64::NAN),
            0.0,
            "a non-finite delta keeps the current start"
        );
        assert_eq!(notation_view_scroll_by(16.0), 16.0);
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    #[test]
    fn zoom_spans_sanitize_and_cycle() {
        for span in NOTATION_WINDOW_SPANS {
            assert_eq!(sanitize_notation_window_beats(span), span);
        }
        assert_eq!(sanitize_notation_window_beats(f64::NAN), 64.0);
        assert_eq!(sanitize_notation_window_beats(0.0), 32.0);
        assert_eq!(sanitize_notation_window_beats(999.0), 128.0);
        // Batch 551: off-menu positive spans pass through
        // (PDF system windows); the cycler pins above are
        // unaffected because it only ever yields 32/64/128.
        assert_eq!(sanitize_notation_window_beats(48.0), 48.0);
        assert_eq!(sanitize_notation_window_beats(96.0), 96.0);
        assert_eq!(sanitize_notation_window_beats(24.0), 24.0);
        assert_eq!(sanitize_notation_window_beats(1.0), 4.0);
        assert_eq!(cycle_notation_window_beats(32.0), 64.0);
        assert_eq!(cycle_notation_window_beats(64.0), 128.0);
        assert_eq!(
            cycle_notation_window_beats(128.0),
            32.0,
            "zoom wraps to the closest span"
        );
        assert_eq!(cycle_notation_window_beats(f64::NAN), 128.0);

        // The thread-local cycler only ever lands on a selectable span
        // and leaves follow/manual alone.
        reset_notation_view();
        assert_eq!(notation_view_cycle_zoom(), 128.0);
        assert_eq!(notation_view_cycle_zoom(), 32.0);
        let view = notation_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None);
        reset_notation_view();
    }

    #[test]
    fn zoom_and_manual_offset_drive_geometry_hit_test_and_add() {
        // Manual window [80, 112) at the closest span: 640px / 32 =
        // 20px per beat, so beat 84 paints 80px from the left edge —
        // and hit-tests / adds there, not at its beat-0 position.
        let geometry = test_geometry()
            .with_window_start(80.0)
            .with_window_beats(32.0);
        assert_eq!(geometry.window_beats, 32.0);
        assert_eq!(geometry.window_end(), 112.0);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(80.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(80.0), 84.0);

        let visible = vec![(7usize, test_note(64, 84.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 84.0);
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[]
            ),
            Some(7),
            "the head hits at its zoomed, manually offset position"
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                0.0,
                hy,
                &[]
            ),
            None,
            "the window left edge is beat 80, not the note's beat 84"
        );

        // Widest span: 640px / 128 = 5px per beat; the inverse still
        // round-trips at the manual start.
        let wide = test_geometry()
            .with_window_start(80.0)
            .with_window_beats(128.0);
        assert_eq!(wide.px_per_beat, 5.0);
        assert_eq!(wide.beat_at_local_x(640.0), 208.0);

        // End to end through the pointer handler: with the zoomed
        // manual geometry stashed (what the header buttons leave
        // behind), an empty click adds at the windowed beat.
        let (mut app, core, track) = app_with_one_note();
        store_notation_geometry(geometry.clone());
        let (ax, ay) = head_at(&geometry, 67, 84.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("zoomed manual-window click must add the G4");
        assert!(
            (added.start_beat - 84.0).abs() < 0.001,
            "the add lands at the zoomed manual beat, not beat 4: {added:?}"
        );
        store_notation_geometry(test_geometry());
    }
