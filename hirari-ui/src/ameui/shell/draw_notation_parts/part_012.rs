

    #[test]
    fn breath_geometry_sits_above_staff_top_and_layout_carries_flag() {
        // Batch 499: the comma dot sits right of the head column,
        // above the staff top, tail sweeping down-left.
        let (dot, tail_from, tail_to) = notation_breath_geometry(100.0, 50.0);
        assert_eq!(dot, (110.0, 37.0));
        assert_eq!(tail_from, (109.5, 39.0));
        assert_eq!(tail_to, (106.5, 43.0));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.breath = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].breath && !layout[1].breath);
    }

    #[test]
    fn ottava_analysis_pairs_spans_and_shifts_whole_line() {
        // Batch 502: an 8va span shifts every note in its line
        // between start and end (onset order) by -7 steps; an
        // 8vb span in the bass shifts +7; unmatched ends and
        // unclosed starts mint nothing.
        let input = |steps: i32, beat: f64, ottava: u8| NotationOttavaInput {
            steps,
            start_beat: beat,
            voice: 0,
            ottava,
        };
        let inputs = vec![
            input(10, 0.0, 1),
            input(12, 1.0, 0),
            input(14, 2.0, 0),
            input(16, 3.0, 2),
            input(12, 4.0, 0),
            input(-4, 0.0, 3),
            input(-2, 1.0, 4),
            input(-6, 2.0, 2),
            input(8, 5.0, 1),
        ];
        let (spans, shifts) = notation_ottava_analysis(&inputs);
        assert_eq!(
            spans
                .iter()
                .map(|s| (s.from, s.to, s.above, s.on_treble))
                .collect::<Vec<_>>(),
            vec![(0, 3, true, true), (5, 6, false, false)],
            "FIFO pairing per staff/direction: {spans:?}"
        );
        assert_eq!(shifts, vec![-7, -7, -7, -7, 0, 7, 7, 0, 0]);
        // Line rows: 8va above its staff, 8vb below it.
        let geometry = test_geometry();
        assert_eq!(
            notation_ottava_line_y(true, true, &geometry),
            geometry.treble_top - 16.0
        );
        assert_eq!(
            notation_ottava_line_y(false, false, &geometry),
            geometry.bass_top + 4.0 * geometry.line_w + 16.0
        );
    }

    #[test]
    fn ottava_15ma_shifts_two_octaves_with_octaves_tagged() {
        // Batch 600: codes 5/6 (15ma) shift -14 steps and tag
        // the span with octaves=2 for the label.
        let input = |steps: i32, start_beat: f64, ottava: u8| NotationOttavaInput {
            steps,
            start_beat,
            voice: 0,
            ottava,
        };
        let inputs = vec![
            input(16, 0.0, 5),
            input(18, 1.0, 0),
            input(20, 2.0, 6),
            input(18, 3.0, 0),
        ];
        let (spans, shifts) = notation_ottava_analysis(&inputs);
        assert_eq!(shifts, vec![-14, -14, -14, 0]);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].octaves, 2);
        assert!(spans[0].above);
    }

    #[test]
    fn ottava_shifts_displace_heads_and_hit_test_follows_displayed_row() {
        let geometry = test_geometry();
        let mut notes: Vec<NotationRenderNote> = [76u8, 79, 81, 84]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64, 1.0))
            .collect();
        notes[0].ottava = 1;
        notes[3].ottava = 2;
        let sounding_steps: Vec<i32> = notes.iter().map(|n| n.steps).collect();
        let spans = apply_ottava_shifts(&mut notes, &geometry);
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].from, spans[0].to, spans[0].above), (0, 3, true));
        for (note, sounding) in notes.iter().zip(&sounding_steps) {
            assert_eq!(note.steps, sounding - 7, "8va heads sit an octave lower");
            assert_eq!(note.y, geometry.y_for_steps(note.steps));
        }
        // Layout keeps the displaced steps.
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].steps, sounding_steps[0] - 7);

        // Hit-test resolves the displaced head only with shifts.
        let visible = vec![(3usize, test_note(76, 4.0, 1.0))];
        let displayed = notation_note_spelling(76, KeySignatureContract::default()).steps - 7;
        let (hx, hy) = (
            geometry.x_for_beat(4.0) - geometry.x0,
            geometry.y_for_steps(displayed) - geometry.y0,
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[(3, -7)]
            ),
            Some(3)
        );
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
            None,
            "without the shift the displayed row is empty staff space"
        );
    }

    #[test]
    fn chord_symbols_parse_window_sort_and_trim() {
        // Batch 504: ticks are 960 PPQN; symbols inside the
        // painted window paint at their beat, sorted.
        let json = r#"[
            {"tick":7680,"root":67,"intervals":[0,4,10],"name":"G7"},
            {"tick":0,"root":60,"intervals":[0,4,7],"name":" C "},
            {"tick":3840,"root":69,"intervals":[0,3,7],"name":"Am"},
            {"tick":3840,"root":65,"intervals":[0,4,7],"name":""},
            {"tick":61440,"root":62,"intervals":[0,3,7],"name":"Dm"}
        ]"#;
        let symbols = notation_chord_symbols(json, 0.0, 32.0);
        assert_eq!(
            symbols
                .iter()
                .map(|s| (s.beat, s.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(0.0, "C"), (4.0, "Am"), (8.0, "G7")],
            "windowed (32 beats), trimmed, beat-sorted: {symbols:?}"
        );
        // The zoom span widens the window like the other marks.
        let wide = notation_chord_symbols(json, 0.0, 128.0);
        assert_eq!(wide.len(), 4);
        assert_eq!(wide.last().unwrap().label, "Dm");
        // A later window drops earlier symbols (Dm at beat 64
        // is inside [64,128) but outside [80,144)).
        assert_eq!(notation_chord_symbols(json, 64.0, 64.0).len(), 1);
        assert!(notation_chord_symbols(json, 80.0, 64.0).is_empty());
        // Malformed JSON reads as an empty lane.
        assert!(notation_chord_symbols("not json", 0.0, 64.0).is_empty());
        assert!(notation_chord_symbols("[]", 0.0, 64.0).is_empty());
    }

    #[test]
    fn ornament_geometry_sits_opposite_stem_and_shapes_differ() {
        // Batch 511: center opposite the stem; turn mirrors,
        // mordent adds its stroke, inverted mordent omits it.
        assert_eq!(notation_ornament_center(100.0, 50.0, true), (100.0, 67.0));
        assert_eq!(notation_ornament_center(100.0, 50.0, false), (100.0, 33.0));
        let (turn, turn_stroke) = notation_ornament_points(2, 100.0, 50.0);
        assert_eq!(turn_stroke, None);
        assert_eq!(turn[1], (97.0, 46.0));
        assert_eq!(turn[3], (103.0, 54.0));
        let (inv_turn, _) = notation_ornament_points(3, 100.0, 50.0);
        assert_eq!(inv_turn[1], (97.0, 54.0), "inverted turn mirrors");
        let (mordent, stroke) = notation_ornament_points(4, 100.0, 50.0);
        assert_eq!(stroke, Some(((100.0, 46.0), (100.0, 53.0))));
        let (inv_mordent, inv_stroke) = notation_ornament_points(5, 100.0, 50.0);
        assert_eq!(inv_mordent, mordent);
        assert_eq!(inv_stroke, None);
        // Shake (6) / schleifer (7): both paint (no stroke), and
        // their shapes differ from each other.
        let (shake, shake_stroke) = notation_ornament_points(6, 100.0, 50.0);
        let (schleifer, schleifer_stroke) = notation_ornament_points(7, 100.0, 50.0);
        assert!(!shake.is_empty(), "shake paints points");
        assert!(!schleifer.is_empty(), "schleifer paints points");
        assert_ne!(shake, schleifer, "shake and schleifer differ");
        assert_eq!(shake_stroke, None);
        assert_eq!(schleifer_stroke, None);
        assert_eq!(schleifer, vec![(94.0, 54.0), (106.0, 46.0)]);
        // Shake spans cx±6 at ±3px amplitude in 1.5px x steps.
        assert_eq!(shake.first().unwrap().0, 94.0);
        assert_eq!(shake.last().unwrap().0, 106.0);
        assert!(shake.iter().all(|&(_, y)| (y - 50.0).abs() == 3.0));
        assert!(shake
            .windows(2)
            .all(|pair| (pair[1].0 - pair[0].0 - 1.5).abs() < 1.0e-9));
        // Shake oscillates far more than the turn family: sign
        // changes of the y offset from the center (zero offsets
        // skipped, as the turn S passes through the center).
        let sign_changes = |points: &[(f64, f64)]| -> usize {
            let mut prev: Option<i32> = None;
            let mut changes = 0usize;
            for &(_, y) in points {
                let dy = y - 50.0;
                if dy == 0.0 {
                    continue;
                }
                let sign = if dy > 0.0 { 1 } else { -1 };
                if let Some(prev_sign) = prev {
                    if sign != prev_sign {
                        changes += 1;
                    }
                }
                prev = Some(sign);
            }
            changes
        };
        assert!(
            sign_changes(&shake) > sign_changes(&turn),
            "shake oscillates more than turn"
        );
        assert!(
            sign_changes(&shake) > sign_changes(&inv_turn),
            "shake beats inverted turn"
        );
        assert_eq!(notation_ornament_points(1, 100.0, 50.0), (Vec::new(), None));
        assert_eq!(notation_ornament_points(9, 100.0, 50.0), (Vec::new(), None));
        // Layout carries the mark through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.ornament = 4;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].ornament, 4);
        assert_eq!(layout[1].ornament, 0);
    }

    #[test]
    fn arpeggio_spans_group_flagged_chords_and_wiggle_alternates() {
        // Batch 514: any flagged member marks the whole onset
        // group; a lone flagged note pads to a minimal span.
        let mut low = render_test_note(64, 0.0, 1.0);
        let mut mid = render_test_note(67, 0.0, 1.0);
        mid.arpeggio = true;
        let high = render_test_note(71, 0.0, 1.0);
        let mut lone = render_test_note(64, 2.0, 1.0);
        lone.arpeggio = true;
        let plain = render_test_note(64, 4.0, 1.0);
        let (layout, _) = notation_layout_notes(&[low, mid, high, lone, plain], &[0.0, 8.0], &[]);
        let spans = notation_arpeggio_spans(&layout);
        assert_eq!(spans.len(), 2, "flagged chord + lone note: {spans:?}");
        let chord = &spans[0];
        assert_eq!(chord.x, layout[0].x - 11.0);
        assert_eq!(chord.top, layout[2].y, "top head is the highest tone");
        assert_eq!(chord.bottom, layout[0].y);
        let lone_span = &spans[1];
        assert_eq!(
            lone_span.bottom - lone_span.top,
            12.0,
            "lone note pads to a minimal span"
        );
        assert_eq!((lone_span.top + lone_span.bottom) / 2.0, layout[3].y);
        // Wiggle points alternate sides every 4px, end centred.
        let points = notation_arpeggio_points(chord);
        assert!(points.len() >= 3);
        assert_eq!(points[0].0, chord.x - 3.0);
        assert_eq!(points[1].0, chord.x + 3.0);
        assert_eq!(points[0].1, chord.top);
        assert_eq!(points.last().unwrap(), &(chord.x, chord.bottom));
    }

    #[test]
    fn tremolo_slashes_center_on_stem_midpoint() {
        // Batch 516: counts center symmetrically on the stem
        // midpoint; over-range counts clamp to three.
        let one = notation_tremolo_slashes(100.0, 50.0, 20.0, 1);
        assert_eq!(one, vec![((96.0, 38.0), (104.0, 32.0))]);
        let two = notation_tremolo_slashes(100.0, 50.0, 20.0, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].0 .1, 35.5);
        assert_eq!(two[1].0 .1, 40.5);
        let three = notation_tremolo_slashes(100.0, 50.0, 20.0, 3);
        assert_eq!(three.len(), 3);
        assert_eq!(three[0].0 .1, 33.0);
        assert_eq!(three[2].0 .1, 43.0);
        assert_eq!(notation_tremolo_slashes(100.0, 50.0, 20.0, 9).len(), 3);
        assert!(notation_tremolo_slashes(100.0, 50.0, 20.0, 0).is_empty());
        // Layout carries the count through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.tremolo = 2;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].tremolo, 2);
        assert_eq!(layout[1].tremolo, 0);
    }

    #[test]
    fn glissandos_pair_fifo_and_drop_same_note_and_unmatched() {
        // Pair (0->2); note 3 carries both flags (consumed, no
        // line); note 4 opens a glissando nobody closes.
        let mut start = render_test_note(64, 0.0, 1.0);
        start.gliss_start = true;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut end = render_test_note(71, 2.0, 1.0);
        end.gliss_end = true;
        let mut single = render_test_note(72, 3.0, 1.0);
        single.gliss_start = true;
        single.gliss_end = true;
        let mut dangling = render_test_note(74, 4.0, 1.0);
        dangling.gliss_start = true;
        let notes = vec![start, middle, end, single, dangling];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let gliss = notation_glissandos(&layout);
        assert_eq!(
            gliss.iter().map(|g| (g.from, g.to)).collect::<Vec<_>>(),
            vec![(0, 2)],
            "FIFO pairing, same-note consumed, unclosed dropped: {gliss:?}"
        );
        // Straight head-to-head line following the pitch rise.
        assert_eq!(gliss[0].start, (layout[0].x + 5.5, layout[0].y));
        assert_eq!(gliss[0].end, (layout[2].x - 5.5, layout[2].y));
        assert!(gliss[0].end.0 > gliss[0].start.0);
        assert!(
            gliss[0].end.1 < gliss[0].start.1,
            "line rises with the pitch"
        );
    }

    #[test]
    fn cue_head_scale_shrinks_heads_and_grace_wins() {
        // Batch 518: cue heads scale to 0.78, grace to 0.66
        // and wins when both marks are set (declared).
        assert_eq!(notation_head_scale(false, false), 1.0);
        assert_eq!(notation_head_scale(true, false), NOTATION_GRACE_HEAD_SCALE);
        assert_eq!(notation_head_scale(false, true), NOTATION_CUE_HEAD_SCALE);
        assert_eq!(notation_head_scale(true, true), NOTATION_GRACE_HEAD_SCALE);
        assert!(
            NOTATION_CUE_HEAD_SCALE < 1.0 && NOTATION_CUE_HEAD_SCALE > NOTATION_GRACE_HEAD_SCALE
        );
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.cue = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].cue && !layout[1].cue);
    }

    #[test]
    fn harmonic_head_points_form_scaled_rhombus_and_layout_carries_flag() {
        // Batch 519: diamond points at the head scale, taller
        // than wide like the ellipse; cue scale shrinks it too.
        let points = notation_harmonic_head_points(100.0, 50.0, 1.0);
        assert_eq!(points[0], (100.0, 50.0 - NOTATION_HEAD_RADIUS * 1.18));
        assert_eq!(points[1], (100.0 + NOTATION_HEAD_RADIUS * 0.72, 50.0));
        assert_eq!(points[2], (100.0, 50.0 + NOTATION_HEAD_RADIUS * 1.18));
        assert_eq!(points[3], (100.0 - NOTATION_HEAD_RADIUS * 0.72, 50.0));
        let cued = notation_harmonic_head_points(100.0, 50.0, NOTATION_CUE_HEAD_SCALE);
        assert!(
            cued[0].1 > points[0].1,
            "cue scale shrinks the diamond vertically"
        );
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.harmonic = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].harmonic && !layout[1].harmonic);
    }

    #[test]
    fn fingering_position_sits_beyond_ornament_row_and_layout_carries_digit() {
        // Batch 522: digits sit farther opposite the stem than
        // ornaments (±26 vs ±17) so both marks coexist.
        assert_eq!(
            notation_fingering_position(100.0, 50.0, true),
            (100.0, 76.0)
        );
        assert_eq!(
            notation_fingering_position(100.0, 50.0, false),
            (100.0, 24.0)
        );
        assert_eq!(notation_ornament_center(100.0, 50.0, true), (100.0, 67.0));
        // Layout carries the digit through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.fingering = 3;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].fingering, 3);
        assert_eq!(layout[1].fingering, 0);
    }

    #[test]
    fn trill_lines_pair_with_next_onset_and_wiggle_between_heads() {
        // Batch 523: a trill continues to the next onset in its
        // line; a trailing trill paints its mark only.
        let mut trill = render_test_note(64, 0.0, 1.0);
        trill.ornament = 1;
        let next = render_test_note(67, 1.0, 1.0);
        let mut trailing = render_test_note(69, 2.0, 1.0);
        trailing.ornament = 1;
        let other_voice = {
            let mut n = render_test_note(71, 3.0, 1.0);
            n.voice = 1;
            n
        };
        let (layout, _) =
            notation_layout_notes(&[trill, next, trailing, other_voice], &[0.0, 8.0], &[]);
        let lines = notation_trill_lines(&layout);
        assert_eq!(
            lines.iter().map(|l| (l.from, l.to)).collect::<Vec<_>>(),
            vec![(0, 1)],
            "only the followed trill continues: {lines:?}"
        );
        // Row follows the trill note's ornament center.
        assert_eq!(
            lines[0].y,
            notation_ornament_center(layout[0].x, layout[0].y, layout[0].stem_up).1
        );
        // Wiggle alternates ±2px and lands on the next head edge.
        let points = notation_trill_line_points(10.0, 40.0, 50.0);
        assert_eq!(points[0], (10.0, 48.0));
        assert_eq!(points[1], (16.0, 52.0));
        assert_eq!(points.last().unwrap(), &(40.0, 50.0));
        assert!(notation_trill_line_points(40.0, 40.0, 50.0).len() >= 1);
    }

    #[test]
    fn pedal_spans_pair_down_releases_and_clamp_to_window() {
        // Batch 524 state machine: down opens, release closes,
        // repeats merge, stray releases ignored, window clamps.
        let events = [
            (0.0, true),
            (2.0, true),
            (4.0, false),
            (6.0, false),
            (8.0, true),
            (10.0, false),
            (12.0, true),
        ];
        assert_eq!(
            notation_pedal_spans(&events, 0.0, 16.0),
            vec![(0.0, 4.0), (8.0, 10.0), (12.0, 16.0)]
        );
        // Down before the window continues from its edge; a
        // release after the window end runs to the edge.
        assert_eq!(
            notation_pedal_spans(&events, 2.0, 9.0),
            vec![(2.0, 4.0), (8.0, 9.0)]
        );
        assert!(notation_pedal_spans(&[], 0.0, 16.0).is_empty());
        assert!(notation_pedal_spans(&[(1.0, false)], 0.0, 16.0).is_empty());
        assert!(notation_pedal_spans(&[(20.0, true)], 0.0, 16.0).is_empty());
    }

    #[test]
    fn tuplet_bracket_spans_members_on_digit_side() {
        // Batch 525: the bracket rides the first member, spans
        // first-to-last stem x, and sits 10px beyond the tips
        // on the digit side (below for stem-down groups).
        let notes: Vec<NotationRenderNote> = [79u8, 77, 76]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 / 3.0, 1.0 / 3.0))
            .collect();
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].tuplet_label, Some(3));
        let (x0, x1, y) = layout[0]
            .tuplet_bracket
            .expect("bracket rides first member");
        assert_eq!(x0, layout[0].stem_x);
        assert_eq!(x1, layout[2].stem_x);
        assert!(!layout[0].stem_up, "high triplet stems down");
        assert_eq!(
            y,
            layout
                .iter()
                .map(|n| n.stem_tip_y)
                .fold(f64::NEG_INFINITY, f64::max)
                + 10.0
        );
        assert!(layout[1].tuplet_bracket.is_none() && layout[2].tuplet_bracket.is_none());

        // Stem-up triplet: bracket above the tips.
        let notes: Vec<NotationRenderNote> = [64u8, 65, 67]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 / 3.0, 1.0 / 3.0))
            .collect();
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        let (_, _, y) = layout[0].tuplet_bracket.expect("stem-up bracket");
        assert!(layout[0].stem_up, "low triplet stems up");
        assert_eq!(
            y,
            layout
                .iter()
                .map(|n| n.stem_tip_y)
                .fold(f64::INFINITY, f64::min)
                - 10.0
        );
    }

    #[test]
    fn let_ring_geometry_sits_opposite_stem_and_layout_carries_flag() {
        // Batch 526: arc opposite the stem, closer than the
        // fermata (±11/±17 vs ±14/±21) and without its dot.
        let (start, control, end) = notation_let_ring_geometry(100.0, 50.0, true);
        assert_eq!(start, (94.5, 61.0));
        assert_eq!(control, (100.0, 67.0));
        assert_eq!(end, (105.5, 61.0));
        let (start, control, end) = notation_let_ring_geometry(100.0, 50.0, false);
        assert_eq!(start, (94.5, 39.0));
        assert_eq!(control, (100.0, 33.0));
        assert_eq!(end, (105.5, 39.0));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.let_ring = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].let_ring && !layout[1].let_ring);
    }

    #[test]
    fn time_signatures_resolve_prevailing_and_window_changes() {
        // Batch 528: prevailing meter at window start (default
        // 4/4 before any event), changes inside the window,
        // consecutive duplicates collapsed.
        let meters: Vec<(f64, u8, u8)> = vec![
            (0.0, 3, 4),
            (4.0, 3, 4),
            (8.0, 6, 8),
            (16.0, 2, 2),
            (40.0, 5, 4),
        ];
        assert_eq!(
            notation_time_signatures(&meters, 0.0, 64.0),
            vec![
                (0.0, 3, 4, true),
                (8.0, 6, 8, false),
                (16.0, 2, 2, false),
                (40.0, 5, 4, false),
            ]
        );
        // Window starting mid-meter: prevailing carries in.
        assert_eq!(
            notation_time_signatures(&meters, 6.0, 64.0),
            vec![
                (6.0, 3, 4, true),
                (8.0, 6, 8, false),
                (16.0, 2, 2, false),
                (40.0, 5, 4, false),
            ]
        );
        // No events: the 4/4 default paints at the window start.
        assert_eq!(
            notation_time_signatures(&[], 4.0, 64.0),
            vec![(4.0, 4, 4, true)]
        );
        // Changes at/after the (sanitized) window end are out:
        // span 32 ends at 32, so the beat-40 change is excluded.
        assert_eq!(
            notation_time_signatures(&meters, 0.0, 32.0),
            vec![(0.0, 3, 4, true), (8.0, 6, 8, false), (16.0, 2, 2, false),]
        );
    }

    #[test]
    fn measure_numbers_filter_to_window_and_keep_project_numbers() {
        // Batch 529: numbers are the project's own measure
        // numbers, painting from the window-start bar inside.
        let measures: Vec<MeasureStart> = [0.0f32, 4.0, 8.0, 12.0, 1024.0]
            .into_iter()
            .enumerate()
            .map(|(i, beat)| MeasureStart {
                beat,
                number: i as i32 + 1,
            })
            .collect();
        assert_eq!(
            notation_measure_numbers(&measures, 0.0, 64.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert_eq!(
            notation_measure_numbers(&measures, 4.0, 32.0),
            vec![(4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert!(notation_measure_numbers(&measures, 32.0, 32.0).is_empty());
        assert!(notation_measure_numbers(&[], 0.0, 64.0).is_empty());
    }

    #[test]
    fn slash_head_flag_carries_through_layout() {
        // Batch 531: the flag rides render -> layout untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.slash_head = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].slash_head && !layout[1].slash_head);
    }

    #[test]
    fn string_position_sits_beyond_fingering_row_and_layout_carries_digit() {
        // Batch 532: strings sit at ±35px, beyond fingering
        // (±26) and ornament (±17) rows on the same stem side.
        assert_eq!(notation_string_position(100.0, 50.0, true), (100.0, 85.0));
        assert_eq!(notation_string_position(100.0, 50.0, false), (100.0, 15.0));
        assert_eq!(
            notation_fingering_position(100.0, 50.0, true),
            (100.0, 76.0)
        );
        // Layout carries the digit through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.string_number = 4;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].string_number, 4);
        assert_eq!(layout[1].string_number, 0);
    }

    #[test]
    fn parenthesized_flag_carries_through_layout() {
        // Batch 533: the flag rides render -> layout untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.parenthesized = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].parenthesized && !layout[1].parenthesized);
    }

    #[test]
    fn repeat_barlines_follow_the_active_cycle_window() {
        // Batch 566: both endpoints inside the window paint;
        // inactive/inverted ranges and out-of-window ends do not.
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 0.0, 64.0),
            vec![4.0, 12.0]
        );
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 8.0, 64.0),
            vec![12.0],
            "start scrolled out"
        );
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 0.0, 12.0),
            vec![4.0],
            "end at window edge excluded"
        );
        assert!(
            notation_repeat_barlines(0.0, 0.0, 0.0, 64.0).is_empty(),
            "inactive"
        );
        assert!(
            notation_repeat_barlines(12.0, 4.0, 0.0, 64.0).is_empty(),
            "inverted"
        );
        assert!(
            notation_repeat_barlines(f64::NAN, 12.0, 0.0, 64.0).is_empty(),
            "NaN"
        );
        assert_eq!(
            notation_repeat_barlines(0.0, 8.0, 0.0, 64.0),
            vec![0.0, 8.0],
            "start at beat 0 paints"
        );
        // Batch 572: authored sections join the cycle spans,
        // deduplicated by (beat, direction); inverted rows drop.
        assert_eq!(
            notation_repeat_barline_spans(
                4.0,
                12.0,
                &[(4.0, 12.0), (20.0, 28.0), (30.0, 30.0)],
                0.0,
                64.0
            ),
            vec![(4.0, true), (12.0, false), (20.0, true), (28.0, false)],
            "cycle twin dedupes, authored section paints"
        );
        assert_eq!(
            notation_repeat_barline_spans(0.0, 0.0, &[(8.0, 16.0)], 0.0, 64.0),
            vec![(8.0, true), (16.0, false)],
            "authored-only paints with an inactive cycle"
        );
        assert!(
            notation_repeat_barline_spans(0.0, 0.0, &[(8.0, 16.0)], 16.0, 64.0)
                .iter()
                .all(|(beat, _)| *beat >= 16.0),
            "window filter applies to authored spans too"
        );
    }

    #[test]
    fn volta_brackets_span_to_next_ending_or_measure_end() {
        // Batch 566: bracket spans end at the next volta start,
        // the cycle end, or the start note's measure end —
        // whichever comes first; chord tones dedupe.
        let measure = |beat: f32, number: i32| MeasureStart { beat, number };
        let measures = vec![
            measure(0.0, 1),
            measure(4.0, 2),
            measure(8.0, 3),
            measure(12.0, 4),
        ];
        let mut first = render_test_note(64, 4.0, 4.0);
        first.volta = 1;
        let mut chord_mate = render_test_note(67, 4.0, 4.0);
        chord_mate.volta = 1;
        let mut second = render_test_note(64, 8.0, 4.0);
        second.volta = 2;
        let plain = render_test_note(60, 0.0, 4.0);
        let (layout, _) = notation_layout_notes(
            &[plain, first, chord_mate, second],
            &[0.0, 4.0, 8.0, 12.0],
            &[],
        );
        assert_eq!(
            notation_volta_brackets(&layout, &measures, 0.0),
            vec![(4.0, 8.0, 1), (8.0, 12.0, 2)]
        );
        assert_eq!(
            notation_volta_brackets(&layout, &measures, 10.0),
            vec![(4.0, 8.0, 1), (8.0, 10.0, 2)],
            "cycle end caps the span"
        );
    }
