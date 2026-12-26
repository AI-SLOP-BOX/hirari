

    #[test]
    fn score_pdf_all_pages_slices_windows_and_counts_pages() {
        // Batch 542: page starts are span multiples strictly
        // below the end (capped), and the multi writer emits one
        // Page object per image with a matching /Count.
        assert_eq!(notation_pdf_page_starts(0.0, 64.0, &[]), vec![0.0]);
        assert_eq!(notation_pdf_page_starts(64.0, 64.0, &[]), vec![0.0]);
        assert_eq!(notation_pdf_page_starts(65.0, 64.0, &[]), vec![0.0, 64.0]);
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &[]),
            vec![0.0, 64.0, 128.0]
        );
        assert_eq!(
            notation_pdf_page_starts(100_000.0, 64.0, &[]).len(),
            NOTATION_PDF_MAX_PAGES
        );
        assert_eq!(
            notation_pdf_page_starts(65.0, f64::NAN, &[]),
            vec![0.0, 64.0]
        );

        // Batch 546: with a measure map each start snaps back to
        // the bar at-or-before the nominal offset (3/4 here:
        // 64 -> 63, then 127 -> 126), never starting mid-bar.
        let measures_3_4: Vec<MeasureStart> = (0..60)
            .map(|i| MeasureStart {
                beat: (i * 3) as f32,
                number: i + 1,
            })
            .collect();
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &measures_3_4),
            vec![0.0, 63.0, 126.0]
        );
        // 4/4-aligned nominal offsets stay put.
        let measures_4_4: Vec<MeasureStart> = (0..40)
            .map(|i| MeasureStart {
                beat: (i * 4) as f32,
                number: i + 1,
            })
            .collect();
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &measures_4_4),
            vec![0.0, 64.0, 128.0]
        );
        // A bar longer than the span cannot stall paging: the
        // nominal offset stands in for that step.
        let long_bar = vec![
            MeasureStart {
                beat: 0.0,
                number: 1,
            },
            MeasureStart {
                beat: 100.0,
                number: 2,
            },
        ];
        assert_eq!(
            notation_pdf_page_starts(200.0, 32.0, &long_bar)[..5],
            [0.0, 32.0, 64.0, 96.0, 100.0]
        );

        // Batch 551: engraved system windows tile whole bars
        // with no overlap or gaps. Batch 569: breaks fill the
        // paper slot at constant spacing — A4 landscape targets
        // ~78.4 beats (20 bars of 4/4 = 80), portrait ~54.7
        // (14 bars of 4/4 = 56); the final system stays short.
        // DP optimisation: squared-deviation costs pick the
        // boundary nearest the target (3/4: 78 beats, not the
        // greedy overshoot to 81) and the final system ends at
        // the first bar boundary at-or-after the end beat
        // instead of being padded out to the target.
        let a4l = notation_pdf_paper(0);
        let a4p = notation_pdf_paper(1);
        let target_l = notation_pdf_system_target_beats(a4l);
        assert!((76.0..=80.0).contains(&target_l), "A4L target {target_l}");
        let target_p = notation_pdf_system_target_beats(a4p);
        assert!((53.0..=57.0).contains(&target_p), "A4P target {target_p}");
        let windows_3_4 = notation_pdf_system_windows(100.0, &measures_3_4, 64.0, a4l, &[]);
        assert_eq!(
            windows_3_4,
            vec![(0.0, 78.0), (78.0, 24.0)],
            "3/4 DP picks the 78-beat boundary nearest target: {windows_3_4:?}"
        );
        let windows_4_4 = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4l, &[]);
        assert_eq!(windows_4_4, vec![(0.0, 80.0), (80.0, 52.0)]);
        let windows_4_4p = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4p, &[]);
        assert_eq!(
            windows_4_4p,
            vec![(0.0, 56.0), (56.0, 56.0), (112.0, 20.0)],
            "portrait takes fewer bars per system: {windows_4_4p:?}"
        );
        // A bar longer than the 128 clamp takes a 1-bar system.
        assert_eq!(
            notation_pdf_system_windows(200.0, &long_bar, 64.0, a4l, &[])[0],
            (0.0, 100.0)
        );

        // Batch 565: a 200-beat bar windows into 128-beat
        // continuations instead of losing its tail past the
        // clamp; chunks starting at/after the end are dropped.
        let huge_bar = vec![
            MeasureStart {
                beat: 0.0,
                number: 1,
            },
            MeasureStart {
                beat: 200.0,
                number: 2,
            },
        ];
        assert_eq!(
            notation_pdf_system_windows(250.0, &huge_bar, 64.0, a4l, &[]),
            vec![(0.0, 128.0), (128.0, 72.0), (200.0, 128.0)]
        );

        // DP vs greedy (synthetic mixed meters): bars repeat
        // 8+8+4+6 = 26 beats, so bar boundaries hit exact
        // multiples of 78 every third repeat (78 vs the ~78.36
        // A4L target). The greedy fill-to-target took the
        // first boundary at-or-after the target (86, 86, 82,
        // 84); the DP keeps every non-final system at the
        // uniform 78 beats.
        let mut mixed_starts: Vec<MeasureStart> = Vec::new();
        let mut mixed_beat = 0.0f64;
        for bar in 0usize..52 {
            mixed_starts.push(MeasureStart {
                beat: mixed_beat as f32,
                number: (bar + 1) as i32,
            });
            mixed_beat += [8.0, 8.0, 4.0, 6.0][bar % 4];
        }
        mixed_starts.push(MeasureStart {
            beat: mixed_beat as f32,
            number: 53,
        });
        let mixed = notation_pdf_system_windows(mixed_beat, &mixed_starts, 64.0, a4l, &[]);
        assert_eq!(
            mixed,
            vec![
                (0.0, 78.0),
                (78.0, 78.0),
                (156.0, 78.0),
                (234.0, 78.0),
                (312.0, 26.0)
            ],
            "DP uniform 78-beat systems: {mixed:?}"
        );
        // Invariant: continuous tiling (no overlap or gaps),
        // coverage reaching the end beat.
        assert_eq!(mixed[0].0, 0.0);
        for pair in mixed.windows(2) {
            assert_eq!(pair[1].0, pair[0].0 + pair[0].1, "systems tile: {mixed:?}");
        }
        let (mixed_last_start, mixed_last_span) = *mixed.last().unwrap();
        assert!(mixed_last_start + mixed_last_span >= mixed_beat);

        // Batch 570 phrase breaks as a DP discount: marks every
        // 32 beats still break systems at 64-beat spans on A4L
        // (the (target/2)^2 discount outweighs the deviation),
        // while without marks the same span tiles at the 80s.
        // The final system now ends at the end beat (200)
        // instead of padding to the target.
        let phrase_marks = [32.0, 64.0, 96.0, 128.0, 160.0, 192.0];
        let phrased = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &phrase_marks);
        assert_eq!(
            phrased,
            vec![(0.0, 64.0), (64.0, 64.0), (128.0, 64.0), (192.0, 8.0)],
            "phrase breaks precede each later mark: {phrased:?}"
        );
        let unphrased = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &[]);
        assert_eq!(unphrased, vec![(0.0, 80.0), (80.0, 80.0), (160.0, 40.0)]);
        // A mark inside a bar never breaks (declared v1); a
        // mark at beat 0 is the first system start anyway.
        let mid_bar = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4l, &[0.0, 66.0]);
        assert_eq!(
            mid_bar,
            vec![(0.0, 80.0), (80.0, 52.0)],
            "mid-bar mark: {mid_bar:?}"
        );
        // Batch 579: meter/key change beats join the same break
        // set (composed through the painter's change helper):
        // the discount breaks the system at the beat-64 meter
        // change; the beat-32 key change's discount cannot
        // outweigh its deviation, so it is passed through.
        let meters = [(0.0, 4u8, 4u8), (64.0, 3, 4)];
        let key_events = [
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat: 32.0,
                fifths: 1,
                minor: false,
            },
        ];
        let change_beats = notation_change_barline_beats(&meters, &key_events);
        assert_eq!(change_beats, vec![32.0, 64.0]);
        let changed = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &change_beats);
        assert_eq!(
            changed,
            vec![(0.0, 64.0), (64.0, 80.0), (144.0, 56.0)],
            "meter change at 64 starts a new system: {changed:?}"
        );

        // Batch 570 justification: non-final systems render at
        // the slot-filling width, bounded to 0.8x..=1.5x of
        // natural; the final system keeps its natural width.
        assert_eq!(
            notation_pdf_system_canvas_width_justified(80.0, a4l, true),
            1600,
            "snaps to the 80px grid (natural)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(80.0, a4l, false),
            1600
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(64.0, a4l, true),
            1536,
            "snaps to the 64px grid near the 1567 target"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(4.0, a4l, true),
            300,
            "short systems cap the stretch at 1.5x natural (200)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(128.0, a4l, true),
            2048,
            "long systems floor the compression at 0.8x natural (2560)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(56.0, a4p, true),
            1120,
            "snaps to the 56px grid (natural)"
        );

        let red = vec![255u8, 0, 0, 255];
        let blue = vec![0u8, 0, 255, 255];
        let pdf = score_pdf_bytes_multi(&[(1, 1, &red), (1, 1, &blue)]).expect("2-page PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/Count 2"), "two pages counted");
        assert!(
            contains(b"/Kids [3 0 R 6 0 R]"),
            "page kids pinned: {pdf:?}"
        );
        assert!(
            score_pdf_bytes_multi(&[]).is_err(),
            "empty page list rejected"
        );

        // Batch 547: paper table + portrait fit placement.
        assert_eq!(notation_pdf_paper(0), (842, 595));
        assert_eq!(notation_pdf_paper(1), (595, 842));
        assert_eq!(notation_pdf_paper(2), (792, 612));
        assert_eq!(notation_pdf_paper(99), (842, 595));
        assert_eq!(notation_pdf_paper_label(1), "A4-P");
        let rgba_3x2: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, //
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255,
        ];
        let portrait = score_pdf_bytes_multi_paper(&[(3, 2, &rgba_3x2)], notation_pdf_paper(1))
            .expect("portrait PDF");
        let pcontains = |needle: &[u8]| portrait.windows(needle.len()).any(|w| w == needle);
        assert!(pcontains(b"/MediaBox [0 0 595 842]"), "A4 portrait box");
        assert!(
            pcontains(b"523.00 0 0 348.67 36.00 246.67 cm"),
            "portrait fit placement pinned"
        );
    }

    #[test]
    fn score_pdf_all_export_renders_every_window() {
        // Batch 542 + 548: a note in the third window makes the
        // multi-system all-pages export produce 2 pages
        // (2 systems per landscape page). Skips only when the
        // box has no wgpu adapter at all.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-all-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-all.pdf");
        let Some(core) = app.core.clone() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let track = core.add_midi_track();
        // Batch 569/DP: A4L systems span 80 beats, so a beat-330
        // note lands in the fifth system (3 pages at 2/page).
        let s = core.beats_to_samples(330.0);
        core.set_midi_note(track, 64, 90, s, core.beats_to_samples(331.0) - s);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        match app.export_score_pdf_all(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF signature");
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/Count 3"), "note at beat 330 needs page 3");
                assert!(
                    contains(b"/Width 4800"),
                    "3x of the 1600px justified system width snapped to the span grid (batch 570)"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF all export skipped: {error}");
            }
            Err(error) => panic!("score PDF all export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_vector_decodes_paths_strokes_and_images() {
        // Batch 544: a hand-built scene (red fill rect, blue
        // stroke line, one RGBA image strip) decodes into PDF
        // operators with a valid xref.
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        scene.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Line::new((0.0, 0.0), (30.0, 40.0)),
        );
        let image = vello::peniko::ImageData {
            data: vello::peniko::Blob::new(std::sync::Arc::new(
                vec![255u8, 255, 255, 255, 255, 255, 255, 128].into_boxed_slice(),
            )),
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        };
        scene.draw_image(
            &vello::peniko::ImageBrush::new(image),
            Affine::translate((50.0, 60.0)),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("vector PDF");
        assert!(pdf.starts_with(b"%PDF-1.4\n"), "PDF signature");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/MediaBox [0 0 842 595]"), "A4 landscape");
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "red fill: {pdf:?}");
        assert!(contains(b"0.0000 0.0000 1.0000 RG"), "blue stroke");
        assert!(contains(b"1.20 w"), "stroke width scaled by fit");
        // Batch 550: the strip is traced to outline paths — no
        // image XObject or SMask in the vector output.
        assert!(!contains(b"/Im1 Do"), "no raster image operator");
        assert!(!contains(b"/SMask"), "no SMask after tracing");
        assert!(contains(b"1.0000 1.0000 1.0000 rg"), "traced strip color");
        assert!(contains(b"f*"), "traced outline fills even-odd");
        assert!(contains(b"\nf\n"), "fill operator paints");
        assert!(contains(b"\nS\n"), "stroke operator paints");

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
        let count_line = lines.next().expect("xref count");
        let count: usize = std::str::from_utf8(count_line)
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(lines.next().expect("free entry").ends_with(b"f "), true);
        for object in 1..count {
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
    }

    #[test]
    fn vector_gradient_fills_decode_to_shadings() {
        // Batch 586: linear + radial gradient brushes decode
        // to inline Type-2 Patterns; sweep gradients still fail
        // loudly (declared).
        let mut scene = vello::Scene::new();
        let linear = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0)).with_stops([
            (0.0, Color::from_rgba8(255, 0, 0, 255)),
            (1.0, Color::from_rgba8(0, 0, 255, 255)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &linear,
            None,
            &Rect::new(0.0, 0.0, 100.0, 20.0),
        );
        let radial = vello::peniko::Gradient::new_radial((50.0, 50.0), 40.0).with_stops([
            (0.0, Color::from_rgba8(0, 255, 0, 255)),
            (1.0, Color::from_rgba8(0, 0, 0, 255)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &radial,
            None,
            &Rect::new(0.0, 30.0, 100.0, 100.0),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("gradient PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/PatternType 2"), "pattern shading: {pdf:?}");
        assert!(contains(b"/ShadingType 2"), "linear shading");
        assert!(contains(b"/ShadingType 3"), "radial shading");
        assert!(contains(b"/GP1 scn"), "first gradient paints");
        assert!(contains(b"/GP2 scn"), "second gradient paints");
        assert!(contains(b"/C0 [1.0000 0.0000 0.0000]"), "red stop");
        assert!(contains(b"/C1 [0.0000 0.0000 1.0000]"), "blue stop");

        // Batch 591: sweep gradients decode as wedge slices
        // (solid mid-angle colors); Repeat/Reflect remainders
        // cycle/mirror the ramp (asserted below).
        let mut sweep_scene = vello::Scene::new();
        let sweep =
            vello::peniko::Gradient::new_sweep((50.0, 50.0), 0.0, 6.283_185_5).with_stops([
                (0.0, Color::from_rgba8(255, 0, 0, 255)),
                (1.0, Color::from_rgba8(0, 0, 255, 255)),
            ]);
        sweep_scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &sweep,
            None,
            &Rect::new(0.0, 0.0, 100.0, 100.0),
        );
        let sweep_pdf = score_pdf_vector_bytes(&sweep_scene, 1280.0, 520.0)
            .expect("sweep gradients decode as wedges");
        let sweep_contains = |needle: &[u8]| {
            sweep_pdf
                .windows(needle.len())
                .any(|window| window == needle)
        };
        assert!(sweep_contains(b" rg\n"), "wedge fills paint");
        let sweep_text = String::from_utf8_lossy(&sweep_pdf);
        let wedge_colors: Vec<[f64; 3]> = sweep_text
            .lines()
            .filter_map(|line| {
                let numbers = line.strip_suffix(" rg")?;
                let parts: Vec<f64> = numbers
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                (parts.len() == 3).then_some([parts[0], parts[1], parts[2]])
            })
            .collect();
        assert!(
            wedge_colors
                .first()
                .is_some_and(|c| c[0] > 0.98 && c[2] < 0.02),
            "first wedge samples near the red stop: {wedge_colors:?}"
        );
        assert!(
            wedge_colors
                .last()
                .is_some_and(|c| c[2] > 0.98 && c[0] < 0.02),
            "last wedge samples near the blue stop: {wedge_colors:?}"
        );
        assert!(
            sweep_pdf.windows(3).filter(|w| *w == b"rg\n").count() >= 8,
            "many wedges: {}",
            sweep_pdf.windows(3).filter(|w| *w == b"rg\n").count()
        );

        // Repeat/Reflect sweeps decode too: with a half-turn
        // span (π radians) the remainder is the other half of
        // the turn, painted at the main wedges' angular step
        // (36 main + 36 remainder wedges). Repeat restarts the
        // ramp past the sweep end; Reflect mirrors it back.
        let parse_wedge_colors = |pdf: &[u8]| -> Vec<[f64; 3]> {
            let text = String::from_utf8_lossy(pdf);
            text.lines()
                .filter_map(|line| {
                    let numbers = line.strip_suffix(" rg")?;
                    let parts: Vec<f64> = numbers
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect();
                    (parts.len() == 3).then_some([parts[0], parts[1], parts[2]])
                })
                .collect()
        };
        for extend in [
            vello::peniko::Extend::Repeat,
            vello::peniko::Extend::Reflect,
        ] {
            let mut grad = vello::peniko::Gradient::new_sweep((50.0, 50.0), 0.0, 3.1415927)
                .with_stops([
                    (0.0, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0, Color::from_rgba8(0, 0, 255, 255)),
                ]);
            grad.extend = extend;
            let mut scene = vello::Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                &grad,
                None,
                &Rect::new(0.0, 0.0, 100.0, 100.0),
            );
            let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0)
                .expect("repeat/reflect sweeps decode as wedges");
            let colors = parse_wedge_colors(&pdf);
            assert_eq!(
                colors.len(),
                72,
                "{extend:?} sweep paints 36 main + 36 remainder wedges: {}",
                colors.len()
            );
            // Last main wedge samples near the blue stop.
            assert!(
                colors[35][2] > 0.98 && colors[35][0] < 0.02,
                "{extend:?} last main wedge near blue: {:?}",
                colors[35]
            );
            // Mid-remainder wedge samples mid-ramp in both modes.
            assert!(
                colors[53][0] > 0.44
                    && colors[53][0] < 0.56
                    && colors[53][2] > 0.44
                    && colors[53][2] < 0.56,
                "{extend:?} remainder mid samples mid-ramp: {:?}",
                colors[53]
            );
            if extend == vello::peniko::Extend::Repeat {
                // Remainder restarts near red and runs to blue.
                assert!(
                    colors[36][0] > 0.98 && colors[36][2] < 0.02,
                    "repeat remainder restarts near red: {:?}",
                    colors[36]
                );
                assert!(
                    colors[53][0] > colors[53][2],
                    "repeat remainder mid runs red->blue: {:?}",
                    colors[53]
                );
                assert!(
                    colors[71][2] > 0.98 && colors[71][0] < 0.02,
                    "repeat remainder ends near blue: {:?}",
                    colors[71]
                );
            } else {
                // Remainder continues from blue and mirrors
                // back to red.
                assert!(
                    colors[36][2] > 0.98 && colors[36][0] < 0.02,
                    "reflect remainder continues from blue: {:?}",
                    colors[36]
                );
                assert!(
                    colors[53][2] > colors[53][0],
                    "reflect remainder mid runs blue->red: {:?}",
                    colors[53]
                );
                assert!(
                    colors[71][0] > 0.98 && colors[71][2] < 0.02,
                    "reflect remainder ends near red: {:?}",
                    colors[71]
                );
            }
        }
    }
