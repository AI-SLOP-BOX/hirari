

    #[test]
    fn lyric_rides_layout_and_export_png() {
        // Batch 449: lyric text flows Render -> Layout unchanged,
        // and a note carrying one exports a real raster (the empty
        // staff-paper byte floor alone cannot prove the glyphs drew;
        // compare against the same note without a lyric).
        let mut with_lyric = render_test_note(64, 4.0, 1.0);
        with_lyric.lyric = Some("hello".to_owned());
        let plain = render_test_note(64, 4.0, 1.0);
        let (layout, _) = notation_layout_notes(&[with_lyric, plain], &[], &[]);
        assert_eq!(layout[0].lyric.as_deref(), Some("hello"));
        assert_eq!(layout[1].lyric, None);

        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (lyric, beat) in [("hello", 4.0f64), ("", 6.0f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 1.0);
            core.set_midi_note(track, 64, 100, start, end - start);
            if !lyric.is_empty() {
                assert!(
                    core.set_midi_note_lyric(track, 64, 100, start, end - start, lyric),
                    "lyric must land on the authoring contract"
                );
            }
        }
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        // The exported score must differ from the same score with no
        // lyrics (proves the glyphs actually drew, not just bytes).
        let dir = std::env::temp_dir().join(format!(
            "hirari-lyric-png-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let with_path = dir.join("with.png");
        match app.export_score_png(&with_path) {
            Ok(()) => {
                let with_bytes = std::fs::read(&with_path).unwrap();
                assert!(with_bytes.len() > 5_000, "score raster must be substantive");
                let s4 = core.beats_to_samples(4.0);
                let e4 = core.beats_to_samples(5.0);
                assert!(core.set_midi_note_lyric(track, 64, 100, s4, e4 - s4, ""));
                app.refresh_arrange_state(&core);
                let without_path = dir.join("without.png");
                app.export_score_png(&without_path).unwrap();
                let without_bytes = std::fs::read(&without_path).unwrap();
                assert_ne!(
                    with_bytes, without_bytes,
                    "lyric glyphs must change the exported raster"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("lyric PNG proof skipped: {error}");
            }
            Err(error) => panic!("score PNG export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn beam_layout_slants_tips_and_emits_secondary_quads() {
        // Up-stem sixteenths E4-G4-B4 ascending: tips follow the
        // head-height slope (batch 444) — the farthest (last, highest)
        // head keeps the full nominal stem, earlier tips ride the
        // slanted line. E4 is the first note here, so tip[0] is
        // REcomputed: the anchor is the minimum tip over the group.
        let notes = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(67, 0.25, 0.25),
            render_test_note(71, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && note.stem_up));
        let tip = layout[0].stem_tip_y;
        // Ascending heads -> tips descend toward the heads' end:
        // last tip strictly above (smaller y than) first tip.
        assert!(
            layout[2].stem_tip_y < tip,
            "ascending run must slant: first {} last {}",
            tip,
            layout[2].stem_tip_y
        );
        assert!(
            layout.iter().all(|note| note.stem_x > note.x),
            "up-stems ride the head's right edge"
        );
        // Farthest head (minimum tip y for up-stems; here the last
        // note) sits exactly one nominal stem from its head.
        let min_tip = layout
            .iter()
            .map(|n| n.stem_tip_y)
            .fold(f64::INFINITY, f64::min);
        let farthest_head_y = notes
            .iter()
            .map(|note| note.y)
            .fold(f64::INFINITY, f64::min);
        assert_eq!(min_tip, farthest_head_y - NOTATION_STEM_LENGTH);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2, "primary + one secondary across the run");
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        // Slanted (batch 444): the far edge follows the LAST tip, not
        // the first — each end keeps thickness toward the heads.
        assert_eq!(
            quads[0].points[2].1,
            layout[2].stem_tip_y + NOTATION_BEAM_THICKNESS
        );
        assert_eq!(quads[1].points[0].1, tip + NOTATION_BEAM_SECONDARY_OFFSET);
        assert_eq!(
            quads[1].points[1].1,
            layout[2].stem_tip_y + NOTATION_BEAM_SECONDARY_OFFSET,
            "secondary runs parallel to the slanted primary"
        );

        // Down-stem group above the middle line: tips below the heads.
        let high = vec![
            render_test_note(72, 0.0, 0.25),
            render_test_note(76, 0.25, 0.25),
            render_test_note(79, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&high, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && !note.stem_up));
        assert!(layout.iter().all(|note| note.stem_x < note.x));
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2);
        assert_eq!(
            quads[0].points[0].1, layout[0].stem_tip_y,
            "down-stem primary tip edge sits at the (slanted) first tip"
        );

        // Mixed eighth-sixteenth-eighth: the isolated sixteenth leaves
        // a secondary stub toward the next stem.
        let mixed = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.25),
            render_test_note(69, 0.75, 0.5),
        ];
        let (layout, groups) = notation_layout_notes(&mixed, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2, "primary + stub");
        let stub = quads[1];
        assert_eq!(stub.points[0].0, layout[1].stem_x);
        assert!(
            (stub.points[1].0 - stub.points[0].0 - NOTATION_BEAM_STUB_WIDTH).abs() < 1.0e-9,
            "stub reaches toward the next stem"
        );
    }

    #[test]
    fn ties_join_only_abutting_same_pitch_notes() {
        let notes = vec![
            render_test_note(60, 0.0, 2.0),  // 0 C4 half
            render_test_note(60, 2.0, 2.0),  // 1 C4 half: ties from 0
            render_test_note(62, 4.0, 1.0),  // 2 D4 quarter
            render_test_note(64, 5.0, 1.0),  // 3 E4: abuts 2, different pitch
            render_test_note(67, 6.0, 1.0),  // 4 G4 quarter
            render_test_note(67, 8.0, 1.0),  // 5 G4 after a gap: no tie
            render_test_note(69, 9.0, 2.0),  // 6 A4 half
            render_test_note(69, 10.0, 1.0), // 7 A4 inside 6's span: overlap
            render_test_note(72, 12.0, 1.0), // 8 C5 quarter (down-stem)
            render_test_note(72, 13.0, 1.0), // 9 C5: ties from 8
        ];
        let (layout, _) = notation_layout_notes(&notes, &[], &[]);
        let ties = notation_ties(&layout);
        assert_eq!(
            ties.iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(0, 1), (8, 9)]
        );
        // Stem-up C4 ties bow below the heads; down-stem C5 above.
        assert!(ties[0].control.1 > layout[0].y, "up-stem tie bows down");
        assert!(ties[1].control.1 < layout[8].y, "down-stem tie bows up");
        assert!(ties[0].end.0 > ties[0].start.0);
        assert_eq!(ties[0].start.0, layout[0].x + NOTATION_HEAD_RADIUS + 1.0);
        assert_eq!(ties[0].end.0, layout[1].x - NOTATION_HEAD_RADIUS - 1.0);
    }

    #[test]
    fn beam_slope_clamps_and_clip_interpolates_edges() {
        // Batch 444: a steep ascending run clamps its beam slope to
        // NOTATION_BEAM_MAX_SLOPE (tips still anchor the farthest
        // head at one nominal stem), and paint clipping a slanted
        // quad interpolates y at the clip edges.
        let steep = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(76, 0.25, 0.25),
            render_test_note(88, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&steep, &[], &[]);
        assert_eq!(groups.len(), 1);
        let rise = layout[2].stem_tip_y - layout[0].stem_tip_y;
        let run = layout[2].stem_x - layout[0].stem_x;
        assert!(run > 0.0);
        assert!(
            (rise / run).abs() <= NOTATION_BEAM_MAX_SLOPE + 1.0e-9,
            "beam slope {} must clamp to {}",
            rise / run,
            NOTATION_BEAM_MAX_SLOPE
        );
        // The farthest head keeps the nominal stem. This run stems
        // DOWN (measured ups=[false,false,false]: the notes sit above
        // the middle line), so the anchor is the MAXIMUM tip ==
        // lowest head + stem length.
        let max_tip = layout
            .iter()
            .map(|n| n.stem_tip_y)
            .fold(f64::NEG_INFINITY, f64::max);
        let lowest_head_y = steep.iter().map(|n| n.y).fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(max_tip, lowest_head_y + NOTATION_STEM_LENGTH);
        // Clip a slanted primary mid-span: edges interpolate.
        let quads = notation_beam_quads(&layout, &groups);
        let quad = quads[0];
        let mid_x = (quad.points[0].0 + quad.points[1].0) / 2.0;
        let clipped = notation_clip_beam_quad_to_x_range(&quad, mid_x, quad.points[1].0 + 10.0)
            .expect("clip keeps right half");
        let expected_top = (quad.points[0].1 + quad.points[1].1) / 2.0;
        assert!(
            (clipped.points[0].1 - expected_top).abs() < 1.0e-9,
            "clip top edge must interpolate: got {} want {}",
            clipped.points[0].1,
            expected_top
        );
        assert_eq!(clipped.points[1], quad.points[1]);
    }

    #[test]
    fn tertiary_beams_complete_32nd_runs_and_stub_isolated_32nds() {
        // A pure 32nd run of four reads as three beams: primary at the
        // tips, secondary a further offset toward the heads, tertiary a
        // further NOTATION_BEAM_TERTIARY_OFFSET (4px) below secondary.
        let notes = vec![
            render_test_note(64, 0.0, 0.125),
            render_test_note(67, 0.125, 0.125),
            render_test_note(69, 0.25, 0.125),
            render_test_note(71, 0.375, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3]]);
        assert!(layout.iter().all(|note| note.beamed && note.stem_up));
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "32nd run of 4 -> primary+secondary+tertiary"
        );
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        assert_eq!(quads[0].points[1].0, layout[3].stem_x);
        assert_eq!(
            quads[0].points[1].1, layout[3].stem_tip_y,
            "slanted primary reaches the last tip at the far end"
        );
        assert_eq!(
            quads[1].points[0].1,
            tip + NOTATION_BEAM_SECONDARY_OFFSET,
            "secondary sits toward the heads from the primary"
        );
        assert_eq!(quads[1].points[0].0, layout[0].stem_x);
        assert_eq!(quads[1].points[1].0, layout[3].stem_x);
        assert_eq!(
            quads[2].points[0].1,
            tip + NOTATION_BEAM_SECONDARY_OFFSET + NOTATION_BEAM_TERTIARY_OFFSET,
            "tertiary sits 4px below (toward the heads from) secondary"
        );
        // Tertiary far edge: last tip + tertiary offset + thickness
        // (points[2] is the head-side corner at the FAR end).
        assert_eq!(
            quads[2].points[2].1,
            layout[3].stem_tip_y
                + NOTATION_BEAM_SECONDARY_OFFSET
                + NOTATION_BEAM_TERTIARY_OFFSET
                + NOTATION_BEAM_THICKNESS
        );

        // Down-stem runs mirror the tertiary offset upward.
        let high = vec![
            render_test_note(72, 0.0, 0.125),
            render_test_note(74, 0.125, 0.125),
            render_test_note(76, 0.25, 0.125),
            render_test_note(77, 0.375, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&high, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && !note.stem_up));
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3);
        // Down-stem far edge: last tip - tertiary offsets - thickness.
        assert_eq!(
            quads[2].points[2].1,
            layout[3].stem_tip_y
                - NOTATION_BEAM_SECONDARY_OFFSET
                - NOTATION_BEAM_TERTIARY_OFFSET
                - NOTATION_BEAM_THICKNESS,
            "down-stem tertiary mirrors toward the heads"
        );

        // Mixed 16ths then 32nds: secondary spans all four, tertiary
        // spans only the 32nd sub-run.
        let mixed_len = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(65, 0.25, 0.25),
            render_test_note(67, 0.5, 0.125),
            render_test_note(69, 0.625, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&mixed_len, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "primary + secondary(full) + tertiary(32nds)"
        );
        assert_eq!(quads[1].points[1].0, layout[3].stem_x);
        assert_eq!(quads[2].points[0].0, layout[2].stem_x);
        assert_eq!(quads[2].points[1].0, layout[3].stem_x);

        // Isolated 32nd between eighths: secondary stub and tertiary
        // stub at the same x span, toward the next stem.
        let isolated = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.125),
            render_test_note(69, 0.625, 0.5),
        ];
        let (layout, groups) = notation_layout_notes(&isolated, &[], &[]);
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3, "primary + secondary stub + tertiary stub");
        for (level, quad) in quads[1..].iter().enumerate() {
            assert_eq!(quad.points[0].0, layout[1].stem_x, "stub level {level}");
            assert!(
                (quad.points[1].0 - quad.points[0].0 - NOTATION_BEAM_STUB_WIDTH).abs() < 1.0e-9,
                "stub level {level} reaches toward the next stem"
            );
        }
        // Slanted (batch 444): the stub's left edge interpolates the
        // level line at the STEM x, not the flat tip+offset.
        let first_stem_x = layout[groups[0][0]].stem_x;
        let last_stem_x = layout[*groups[0].last().unwrap()].stem_x;
        let stub_y = |offset: f64| {
            notation_beam_tip_y_at(
                layout[1].stem_x,
                first_stem_x,
                layout[0].stem_tip_y + offset,
                layout[2].stem_tip_y + offset,
                last_stem_x,
            )
        };
        assert_eq!(quads[1].points[0].1, stub_y(NOTATION_BEAM_SECONDARY_OFFSET));
        assert_eq!(
            quads[2].points[0].1,
            stub_y(NOTATION_BEAM_SECONDARY_OFFSET + NOTATION_BEAM_TERTIARY_OFFSET)
        );

        // Run-final isolated 32nd: both stubs reach back toward the
        // previous stem.
        let run_final = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.5),
            render_test_note(69, 1.0, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&run_final, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3);
        assert_eq!(quads[1].points[1].0, layout[2].stem_x);
        assert_eq!(quads[2].points[1].0, layout[2].stem_x);
        assert_eq!(
            quads[2].points[0].0,
            layout[2].stem_x - NOTATION_BEAM_STUB_WIDTH
        );
    }

    #[test]
    fn window_crossing_grouping_uses_the_full_list_and_clips_paint_only() {
        // Window [2, 4) at 10px/beat on a 640px canvas at the origin:
        // beat 2 -> x 0, beat 4 -> x 20. A treble eighth run crosses
        // both edges; its pre-window low notes decide the group
        // direction/tips, so a truncated in-window layout would stem it
        // down while the full-list layout stems it up.
        let geometry = test_geometry().with_window_start(2.0);
        let at = |pitch: u8, start_beat: f64, length_beats: f64| {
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
        };
        let notes = vec![
            at(64, 0.0, 0.5), // 0 E4 pre-window
            at(64, 0.5, 0.5), // 1 E4 pre-window
            at(67, 1.0, 0.5), // 2 G4 pre-window
            at(67, 1.5, 0.5), // 3 G4 pre-window (ends exactly at 2)
            at(72, 2.0, 0.5), // 4 C5 in-window
            at(74, 2.5, 0.5), // 5 D5 in-window
            at(76, 3.0, 0.5), // 6 E5 in-window
            at(77, 3.5, 0.5), // 7 F5 in-window (ends exactly at 4)
            at(64, 4.0, 0.5), // 8 E4 at the right edge: subdivision singleton (batch 538)
            at(48, 0.0, 0.5), // 9 C3: tie pair entirely left of the window
            at(48, 0.5, 0.5), // 10 C3
            at(60, 1.5, 0.5), // 11 C4: ties into the window
            at(60, 2.0, 1.0), // 12 C4 in-window
            at(60, 3.0, 1.0), // 13 C4 in-window
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        // Batch 538: the run subdivides at the half-bar boundary
        // (beat 2) even though it crosses both window edges.
        assert!(
            groups.contains(&vec![0, 1, 2, 3]) && groups.contains(&vec![4, 5, 6, 7]),
            "the crossing run groups per subdivision over the full list: {groups:?}"
        );
        assert!(
            layout[0].beamed && layout[7].beamed && !layout[8].beamed,
            "pre-window members group; the right-edge singleton does not"
        );
        assert!(
            layout[0..=3].iter().all(|note| note.beamed && note.stem_up),
            "low pre-window cell stems up"
        );
        assert!(
            layout[4..=7]
                .iter()
                .all(|note| note.beamed && !note.stem_up),
            "high in-window cell stems down on its own"
        );
        assert!(
            layout[0].x < geometry.x0,
            "pre-window heads sit offscreen-left by the window geometry"
        );

        // The truncated in-window subset stems its cell the same
        // way (batch 538 subdivision aligns the two contexts).
        let (truncated, _) = notation_layout_notes(&notes[4..=8], &[], &[]);
        assert!(
            truncated[..4].iter().all(|note| !note.stem_up),
            "in-window cell stems down either way"
        );
        assert_eq!(layout[4].stem_tip_y, truncated[0].stem_tip_y);

        // Paint clipping: each subdivision cell's primary beam,
        // cut flush to the window's canvas x-range on both edges.
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "two treble subdivision cells + bass pair: primary only each"
        );
        let tip = layout[0].stem_tip_y;
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        assert!(quads[0].points[0].0 < geometry.x0);
        assert_eq!(quads[1].points[0], (layout[4].stem_x, layout[4].stem_tip_y));
        let clipped = notation_clip_beam_quads_to_x_range(
            &quads,
            geometry.x_for_beat(2.0),
            geometry.x_for_beat(4.0),
        );
        assert_eq!(clipped.len(), 1);
        // The cell quad starts left of the clip edge, so its
        // first point is the edge-clamped interpolation.
        assert_eq!(clipped[0].points[0].0, geometry.x_for_beat(2.0));
        assert_eq!(clipped[0].points[1].0, layout[7].stem_x);
        assert_eq!(
            clipped[0].points[2].1,
            layout[7].stem_tip_y - NOTATION_BEAM_THICKNESS
        );
        assert!(
            notation_clip_beam_quads_to_x_range(&quads, 1_000.0, 1_100.0).is_empty(),
            "a beam entirely outside the range clips away"
        );

        // Ties: computed over the full list, painted when the curve
        // intersects the window x-range.
        let ties = notation_ties(&layout);
        assert!(
            ties.iter().any(|tie| (tie.from, tie.to) == (9, 10)),
            "the left-edge tie pair exists in the full-list computation"
        );
        let visible_ties =
            notation_ties_in_x_range(&ties, geometry.x_for_beat(2.0), geometry.x_for_beat(4.0));
        assert_eq!(
            visible_ties
                .iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(11, 12), (12, 13)],
            "only ties intersecting the window paint"
        );

        // Declared head semantics: half-open interval intersection,
        // degenerate lengths keep the legacy start-in-window test.
        let (ws, we) = (2.0, 4.0);
        assert!(
            notation_note_intersects_window(1.5, 1.0, ws, we),
            "sounds into window"
        );
        assert!(
            !notation_note_intersects_window(1.0, 0.5, ws, we),
            "ends before"
        );
        assert!(
            !notation_note_intersects_window(1.5, 0.5, ws, we),
            "ends exactly at start"
        );
        assert!(
            notation_note_intersects_window(2.0, 0.5, ws, we),
            "starts at left edge"
        );
        assert!(
            notation_note_intersects_window(3.5, 0.5, ws, we),
            "starts inside"
        );
        assert!(
            !notation_note_intersects_window(4.0, 0.5, ws, we),
            "starts at right edge"
        );
        assert!(
            notation_note_intersects_window(2.0, 0.0, ws, we),
            "zero length, inside"
        );
        assert!(
            !notation_note_intersects_window(1.5, 0.0, ws, we),
            "zero length, before"
        );
        assert!(
            !notation_note_intersects_window(4.0, 0.0, ws, we),
            "zero length, at end"
        );
        assert!(
            notation_note_intersects_window(2.5, f64::NAN, ws, we),
            "NaN length keeps the legacy start-in-window paint"
        );
    }

    #[test]
    fn dense_12k_layout_and_ties_complete_with_expected_structure() {
        // Perf-structure pin (no wall-clock assertion — the test runner's
        // timeout is the bound, and the bucket indexes make this
        // O(N log N) instead of the old O(N^2) scans): 12,000 abutting
        // 32nds in same-pitch pairs. Batch 538 subdivides per beat:
        // 1500 groups of 8 (three beam levels each), one tie per pair.
        let mut notes = Vec::with_capacity(12_000);
        for index in 0..12_000u32 {
            let pitch = [64u8, 65, 67, 69][((index / 2) % 4) as usize];
            notes.push(render_test_note(pitch, f64::from(index) * 0.125, 0.125));
        }
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(layout.len(), 12_000);
        assert_eq!(groups.len(), 1_500, "one group per beat (8 32nds)");
        assert_eq!(groups[0].len(), 8);
        assert!(layout.iter().all(|note| note.beamed));
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            4_500,
            "primary + secondary + tertiary per subdivided group"
        );
        let ties = notation_ties(&layout);
        assert_eq!(ties.len(), 6_000, "one tie per same-pitch pair");
        assert_eq!((ties[0].from, ties[0].to), (0, 1));
        assert_eq!((ties[5_999].from, ties[5_999].to), (11_998, 11_999));
    }

    #[test]
    fn flag_outlines_mirror_by_stem_direction_and_stack_along_stem() {
        let up = notation_flag_outline(100.0, 200.0, true, 0);
        assert_eq!(up.len(), 9);
        assert_eq!(up[0], (100.0, 200.0), "flag anchors at the stem tip");
        assert_eq!(*up.last().expect("outline"), (100.0, 206.0));
        assert!(
            up.iter().all(|&(_, y)| y >= 200.0),
            "up flag hangs below tip"
        );
        assert!(
            up.iter().map(|&(x, _)| x).fold(f64::MIN, f64::max) > 106.0,
            "flag bulges right of the stem"
        );

        let down = notation_flag_outline(100.0, 200.0, false, 0);
        assert_eq!(down[0], (100.0, 200.0));
        assert_eq!(*down.last().expect("outline"), (100.0, 194.0));
        assert!(
            down.iter().all(|&(_, y)| y <= 200.0),
            "down flag rises above tip"
        );

        let second = notation_flag_outline(100.0, 200.0, true, 1);
        assert_eq!(second[0], (100.0, 200.0 + NOTATION_FLAG_SPACING));
        let second_down = notation_flag_outline(100.0, 200.0, false, 1);
        assert_eq!(second_down[0], (100.0, 200.0 - NOTATION_FLAG_SPACING));
    }
