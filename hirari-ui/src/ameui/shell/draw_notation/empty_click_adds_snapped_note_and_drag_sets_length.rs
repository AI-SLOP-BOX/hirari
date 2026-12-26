

    #[test]
    fn empty_click_adds_snapped_note_and_drag_sets_length() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();

        // Click at beat 8.1 on the G4 row: the commit snaps the start
        // to the division (16th -> 8.0) and the click's default length
        // is one snap step (0.25), the piano roll's Add default.
        let (ax, ay) = head_at(&geometry, 67, 8.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        assert_eq!(
            notes.len(),
            2,
            "the added note must reach the core: {notes:?}"
        );
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 added");
        assert!(
            (added.start_beat - 8.0).abs() < 0.001,
            "start snaps to the division"
        );
        assert!(
            (added.length_beats - 0.25).abs() < 0.001,
            "click length is one snap step"
        );
        assert_eq!(added.velocity, 100);
        core.undo();
        assert_eq!(
            core_notes(&core, track).len(),
            1,
            "the add is one undo step"
        );
        // Resync the mirrored note list the undo bypassed, so the next
        // press hit-tests against the undone state.
        app.refresh_arrange_state(&core);

        // Press-and-drag right extends the added note's length.
        let (bx, by) = head_at(&geometry, 67, 8.0);
        let (cx, _cy) = head_at(&geometry, 67, 9.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, bx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, cx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, cx, by)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 drag-added");
        assert!((added.start_beat - 8.0).abs() < 0.001);
        assert!(
            (added.length_beats - 1.0).abs() < 0.001,
            "dragging right sets the length"
        );
    }

    #[test]
    fn notation_input_voice_stamps_added_notes() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();

        // With the input selector on V3, a score click-add lands in
        // voice 3 (stored 2).
        app.notation_input_voice.set(2);
        let (ax, ay) = head_at(&geometry, 67, 8.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 added");
        assert_eq!(added.voice, 2, "score adds take the input voice: {added:?}");

        // Back on V1 the next add is a plain voice-1 note.
        app.notation_input_voice.set(0);
        let (bx, by) = head_at(&geometry, 69, 9.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, bx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, bx, by)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 69)
            .expect("A4 added");
        assert_eq!(added.voice, 0, "V1 adds stay voice 1: {added:?}");
    }

    #[test]
    fn locked_arrange_refuses_move_and_add_but_allows_selection() {
        let (mut app, core, track) = app_with_one_note();
        app.arrange_locked.set(true);
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // Pressing the note selects it but arms no edit.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert!(
            app.selected_note.get().is_some(),
            "locked press still selects"
        );
        assert!(app.piano_edit.is_none(), "locked press arms no move");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, hx, hy)));

        // Pressing empty space adds nothing.
        let (ax, ay) = head_at(&geometry, 67, 8.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.piano_edit.is_none(), "locked empty press arms no add");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));

        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].pitch, 64);
        assert!((notes[0].start_beat - 4.0).abs() < 0.001);
    }

    fn measure_starts_at(beats: &[f64]) -> Vec<MeasureStart> {
        beats
            .iter()
            .enumerate()
            .map(|(index, beat)| MeasureStart {
                beat: *beat as f32,
                number: index as i32 + 1,
            })
            .collect()
    }

    fn four_four_starts(end: f64) -> Vec<MeasureStart> {
        let beats: Vec<f64> = (0..)
            .map(|bar| bar as f64 * 4.0)
            .take_while(|beat| *beat <= end)
            .collect();
        measure_starts_at(&beats)
    }

    #[test]
    fn notation_window_keeps_current_start_while_playhead_inside() {
        let starts = four_four_starts(128.0);
        // Inside the window: unchanged, including the left edge and a
        // non-bar-aligned start (hysteresis — no jitter/re-snap).
        assert_eq!(notation_window_start(10.0, &starts, 0.0), 0.0);
        assert_eq!(notation_window_start(63.9, &starts, 0.0), 0.0);
        assert_eq!(notation_window_start(64.0, &starts, 64.0), 64.0);
        assert_eq!(notation_window_start(127.9, &starts, 64.0), 64.0);
        assert_eq!(notation_window_start(10.0, &starts, 6.0), 6.0);
        // A non-finite playhead keeps the (sanitized) current start.
        assert_eq!(notation_window_start(f64::NAN, &starts, 64.0), 64.0);
    }

    #[test]
    fn notation_window_snaps_to_playhead_bar_when_outside() {
        let starts = four_four_starts(128.0);
        // Before the window: snap back to the bar at-or-before it.
        assert_eq!(notation_window_start(10.0, &starts, 64.0), 8.0);
        assert_eq!(notation_window_start(0.0, &starts, 64.0), 0.0);
        // Past the end (the end itself is outside): snap forward to
        // the playhead's bar.
        assert_eq!(notation_window_start(64.0, &starts, 0.0), 64.0);
        assert_eq!(notation_window_start(70.0, &starts, 0.0), 68.0);
        assert_eq!(notation_window_start(128.0, &starts, 64.0), 128.0);
    }

    #[test]
    fn notation_window_follows_meter_changes_and_falls_back() {
        // 4/4 to beat 8, then 3/4 bars (8, 11, 14, ...).
        let mut beats: Vec<f64> = vec![0.0, 4.0, 8.0];
        let mut beat = 11.0;
        while beat <= 80.0 {
            beats.push(beat);
            beat += 3.0;
        }
        let meter_starts = measure_starts_at(&beats);
        // Past the end of a beat-0 window: the 3/4 bar at-or-before 70
        // is 68, not a 4/4-aligned 68-by-coincidence — 69 also lands in
        // it, and 71 is the next bar.
        assert_eq!(notation_window_start(70.0, &meter_starts, 0.0), 68.0);
        assert_eq!(notation_window_start(69.0, &meter_starts, 0.0), 68.0);
        assert_eq!(notation_window_start(71.0, &meter_starts, 0.0), 71.0);
        // Hysteresis across the meter change: still inside [8, 72).
        assert_eq!(notation_window_start(70.0, &meter_starts, 8.0), 8.0);

        // Playhead beyond the supplied starts: the last bar length is
        // extrapolated (4/4 here: last start 16, so 70 -> 68).
        let short_starts = four_four_starts(16.0);
        assert_eq!(notation_window_start(70.0, &short_starts, 0.0), 68.0);
        // No meter map at all: the 4/4 fallback snaps the same way.
        assert_eq!(notation_window_start(70.0, &[], 0.0), 68.0);
        assert_eq!(notation_window_start(10.0, &[], 64.0), 8.0);
        // The -1 no-playhead sentinel snaps back to beat 0.
        assert_eq!(notation_window_start(-1.0, &meter_starts, 64.0), 0.0);
    }

    #[test]
    fn tempo_marks_filter_to_the_window_and_label_ramps() {
        // [beat, bpm, ramp] triples; the trailing partial chunk is
        // ignored like the tempo card's parse.
        let flat = vec![
            0.0, 120.0, 0.0, //
            4.0, 128.0, 1.0, //
            63.0, 90.0, 0.0, //
            64.0, 80.0, 0.0, //
            200.0, 60.0, 0.0, //
            32.0,
        ];
        let marks = notation_tempo_marks(&flat, 0.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str(), mark.ramp))
                .collect::<Vec<_>>(),
            vec![
                (0.0, "120", false),
                (4.0, "128 RAMP", true),
                (63.0, "90", false),
            ],
            "step events are the plain BPM number, ramps add RAMP"
        );
        // In the next window the beat-0/4 events drop out and the
        // beat-64 event (the left edge) is in.
        let marks = notation_tempo_marks(&flat, 64.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(64.0, "80")]
        );
        // The window end is exclusive, like notes and barlines.
        let flat = vec![127.0, 100.0, 1.0, 128.0, 110.0, 0.0];
        let marks = notation_tempo_marks(&flat, 64.0);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].label, "100 RAMP");
    }

    #[test]
    fn tempo_marks_skip_non_finite_and_non_positive_events() {
        let flat = vec![
            0.0,
            f64::NAN,
            0.0,
            4.0,
            -5.0,
            0.0,
            f64::INFINITY,
            120.0,
            0.0,
            8.0,
            120.0,
            0.0,
        ];
        let marks = notation_tempo_marks(&flat, 0.0);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].beat, 8.0);
        assert!(notation_tempo_marks(&[], 0.0).is_empty());
        assert!(notation_tempo_marks(&[0.0, 120.0], 0.0).is_empty());
    }

    #[test]
    fn window_offset_hit_test_and_beat_inverse_follow_the_window() {
        // 640px / 64 beats = 10px per beat; the window starts at 64,
        // so absolute beat 68 paints 40px from the left edge.
        let geometry = test_geometry().with_window_start(64.0);
        assert_eq!(geometry.x_for_beat(64.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(0.0), 64.0);
        assert_eq!(geometry.beat_at_local_x(40.0), 68.0);

        let visible = vec![(7usize, test_note(64, 68.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 68.0);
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
            Some(7)
        );
        // A click at the window's left edge is beat 64, not beat 0:
        // the beat-68 note does not hit there.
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
            None
        );
    }

    #[test]
    fn window_offset_empty_click_adds_at_the_windowed_beat() {
        let (mut app, core, track) = app_with_one_note();
        // The last paint followed the playhead to beat 64; the handler
        // resolves clicks through that same stashed window.
        let geometry = test_geometry().with_window_start(64.0);
        store_notation_geometry(geometry.clone());

        let (ax, ay) = head_at(&geometry, 67, 68.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("windowed click must add the G4");
        assert!(
            (added.start_beat - 68.0).abs() < 0.001,
            "the add lands at the windowed beat, not beat 4: {added:?}"
        );
    }

    #[test]
    fn score_pdf_writer_embeds_predictor_rgb_image_with_valid_xref() {
        use std::io::Read as _;

        // Batch 540: the writer embeds RGB rows (alpha dropped)
        // behind predictor 15, with a byte-exact xref table.
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, // red, green, blue
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 40, // black, white, custom
        ];
        let pdf = score_pdf_bytes(3, 2, &rgba).expect("PDF bytes");
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.windows(5).any(|window| window == b"%%EOF"));
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(
            contains(b"/MediaBox [0 0 842 595]"),
            "pinned A4 landscape page"
        );
        assert!(contains(b"/Subtype /Image"), "image XObject present");
        // Batch 543 placement: 3x2 raster fitted to the 770pt
        // content width, centered on the A4 landscape page.
        assert!(
            contains(b"770.00 0 0 513.33 36.00 40.83 cm"),
            "A4 fit placement pinned"
        );

        // Xref offsets point at each object header.
        let xref_label = pdf
            .windows(9)
            .rposition(|window| window == b"startxref")
            .expect("startxref") as usize
            + 9;
        let after_label = &pdf[xref_label..];
        let digit_start = after_label
            .iter()
            .position(|byte| byte.is_ascii_digit())
            .expect("xref offset digits");
        let number_end = after_label[digit_start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .expect("xref offset end")
            + digit_start;
        let xref_pos: usize = std::str::from_utf8(&after_label[digit_start..number_end])
            .unwrap()
            .parse()
            .unwrap();
        let mut lines = pdf[xref_pos..].split(|byte| *byte == b'\n');
        assert_eq!(lines.next(), Some(b"xref".as_slice()));
        assert_eq!(lines.next(), Some(b"0 7".as_slice()));
        assert!(lines.next().expect("free entry").ends_with(b"f "));
        for object in 1..=6usize {
            let line = lines.next().expect("xref entry");
            let offset: usize = std::str::from_utf8(&line[..10])
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let header = format!("{object} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(header.as_bytes()),
                "xref entry {object} must point at its object header"
            );
        }

        // The first stream is the image (object 4 precedes the
        // contents object); inflate and pin predictor rows.
        let length_pos = pdf
            .windows(8)
            .position(|window| window == b"/Length ")
            .expect("image length") as usize
            + 8;
        let length_end = pdf[length_pos..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .expect("image length digits");
        let stream_len: usize = std::str::from_utf8(&pdf[length_pos..length_pos + length_end])
            .unwrap()
            .parse()
            .unwrap();
        let stream_pos = pdf
            .windows(7)
            .position(|window| window == b"stream\n")
            .expect("image stream") as usize
            + 7;
        let mut decoded = Vec::new();
        flate2::read::ZlibDecoder::new(&pdf[stream_pos..stream_pos + stream_len])
            .read_to_end(&mut decoded)
            .expect("image stream inflates");
        assert_eq!(
            decoded,
            vec![
                0, 255, 0, 0, 0, 255, 0, 0, 0, 255, // filter 0 + row 0 RGB
                0, 0, 0, 0, 255, 255, 255, 10, 20, 30, // filter 0 + row 1 RGB
            ]
        );
        assert!(score_pdf_bytes(0, 1, &[]).is_err(), "zero width rejected");
        assert!(
            score_pdf_bytes(2, 1, &[0; 4]).is_err(),
            "short RGBA buffer rejected"
        );
    }

    #[test]
    fn score_png_export_renders_pinned_geometry_offscreen() {
        // Batch 429: the AmeUI #124 gap closed upstream, so the export
        // renders for real at the pinned geometry (1280x520 logical
        // at 2x = 2560x1040 px, 20px per beat over the 64-beat
        // window) — staff paper exports even for an empty score.
        // Skips only when the box has no wgpu adapter at all.
        let geometry = NotationGeometry::new(0.0, 0.0, 1280.0, 520.0).with_window_start(64.0);
        assert_eq!(NOTATION_WINDOW_BEATS, 64.0);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(64.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(1280.0), 128.0);
        assert!(geometry.treble_bottom() > geometry.treble_top);
        assert!(geometry.bass_top + 4.0 * geometry.line_w > geometry.bass_top);

        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-png-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score.png");
        match app.export_score_png(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PNG exists");
                assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
                let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
                let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
                assert_eq!(
                    (width, height),
                    (NOTATION_EXPORT_WIDTH * 2, NOTATION_EXPORT_HEIGHT * 2),
                    "exported PNG must carry the pinned 2x geometry"
                );
                assert!(
                    bytes.len() > 5_000,
                    "staff paper must compress to a real raster, got {} bytes",
                    bytes.len()
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PNG export skipped: {error}");
            }
            Err(error) => panic!("score PNG export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_export_renders_pinned_page_offscreen() {
        // Batch 540: the PDF path renders the same painter at 3x
        // (3840x1560) onto the pinned A4 landscape page. Skips only
        // when the box has no wgpu adapter at all.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score.pdf");
        match app.export_score_pdf(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF signature");
                assert!(bytes.windows(5).any(|window| window == b"%%EOF"));
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/MediaBox [0 0 842 595]"), "pinned page");
                assert!(contains(b"/Width 3840"), "3x image width");
                assert!(contains(b"/Height 1560"), "3x image height");
                assert!(
                    bytes.len() > 10_000,
                    "staff paper must compress to a real raster, got {} bytes",
                    bytes.len()
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF export skipped: {error}");
            }
            Err(error) => panic!("score PDF export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
