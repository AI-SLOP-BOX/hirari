
    use super::*;

    fn piano_note(track_id: u32, pitch: u8) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 1,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat: 0.0,
            length_beats: 1.0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 0,
            portamento_samples: 0,
            probability: 0,
            repeat_count: 0,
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
    fn ghost_visibility_follows_track_window_and_drum_filter() {
        // Other track inside the fitted window: ghost.
        assert!(ghost_note_visible(&piano_note(2, 60), 4, false, 48, 72));
        // Active track's own notes are never ghosts.
        assert!(!ghost_note_visible(&piano_note(4, 60), 4, false, 48, 72));
        // Outside the fitted pitch window: not painted (would be off-grid).
        assert!(!ghost_note_visible(&piano_note(2, 47), 4, false, 48, 72));
        assert!(!ghost_note_visible(&piano_note(2, 73), 4, false, 48, 72));
        // Drum mode keeps the 35..=81 lane filter for ghosts too.
        assert!(ghost_note_visible(&piano_note(2, 36), 4, true, 35, 81));
        assert!(!ghost_note_visible(&piano_note(2, 90), 4, true, 35, 81));
    }

    #[test]
    fn ghost_toggle_flips_and_restores() {
        let before = ghost_notes_enabled();
        let toggled = toggle_ghost_notes();
        assert_eq!(toggled, !before);
        assert_eq!(ghost_notes_enabled(), toggled);
        // Restore so parallel tests on this thread see the default.
        assert_eq!(toggle_ghost_notes(), before);
    }

    fn geometry(top_pitch: u8, bottom_pitch: u8, px_per_pitch: f32) -> PianoRollGeometry {
        PianoRollGeometry {
            px_per_beat: 5.0,
            px_per_pitch,
            top_pitch,
            bottom_pitch,
        }
    }

    #[test]
    fn midi_pitch_labels_cover_every_c_in_the_window() {
        // Every C row in the window is labelled with its octave, and no
        // other pitch is.
        let labels = piano_pitch_labels(&geometry(72, 48, 15.0), false, &[]);
        assert_eq!(
            labels,
            vec![
                (48, "C3".to_owned()),
                (60, "C4".to_owned()),
                (72, "C5".to_owned()),
            ]
        );
        // A window with no C row labels nothing.
        assert!(piano_pitch_labels(&geometry(70, 62, 15.0), false, &[]).is_empty());
        assert_eq!(
            piano_pitch_label_spacing_pitches(&geometry(72, 48, 15.0), false),
            12
        );
    }

    #[test]
    fn drum_pitch_labels_thin_to_every_fourth_row_when_rows_are_short() {
        // Tall rows (>= 12px) label every drum lane.
        let tall = geometry(38, 36, 15.0);
        assert_eq!(piano_pitch_label_spacing_pitches(&tall, true), 1);
        assert_eq!(
            piano_pitch_labels(&tall, true, &[]),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (37, "Side Stick".to_owned()),
                (38, "Acoustic Snare".to_owned()),
            ]
        );
        // Short rows label only every 4th row from the window bottom, so
        // 9px labels at 7.5px rows cannot overlap.
        let short = geometry(45, 36, 7.5);
        assert_eq!(piano_pitch_label_spacing_pitches(&short, true), 4);
        assert_eq!(
            piano_pitch_labels(&short, true, &[]),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (40, "Electric Snare".to_owned()),
                (44, "Pedal Hi-Hat".to_owned()),
            ]
        );
    }

    #[test]
    fn bar_labels_follow_signature_and_window() {
        // 4/4 through beat 16: bars at 0, 4, 8, 12 numbered from 1; a bar
        // starting exactly at the window end is past the timeline.
        let bars = arrangement_measure_starts(&[], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert_eq!(
            piano_bar_labels(&bars, 12.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3)]
        );
        // A meter change to 3/4 at beat 8 moves the later bar lines and
        // numbering continues across the change.
        let bars = arrangement_measure_starts(&[0.0, 4.0, 4.0, 8.0, 3.0, 4.0], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (11.0, 4), (14.0, 5)]
        );
    }

    #[test]
    fn bar_labels_thin_when_bars_would_touch() {
        let bars = arrangement_measure_starts(&[], 16.0);
        // 2px/beat puts 4-beat bars 8px apart (< the 16px minimum), so
        // every second bar is kept: 8 beats of spacing is exactly 16px.
        assert_eq!(piano_bar_labels(&bars, 16.0, 2.0), vec![(0.0, 1), (8.0, 3)]);
        // A degenerate scale keeps only the first bar.
        assert_eq!(piano_bar_labels(&bars, 16.0, 0.0), vec![(0.0, 1)]);
    }

    #[test]
    fn pitch_bend_lane_mapping_is_center_zero_and_round_trips() {
        // Canvas 200px: lane top span is y=164 (200 - 40 + 4 pad) with
        // 32px of travel, so center zero sits at y=180.
        assert_eq!(lane_y_for_pitch_bend(200.0, 0), 180.0);
        assert_eq!(pitch_bend_at_lane_y(200.0, 180.0), 0);
        assert_eq!(pitch_bend_at_lane_y(200.0, 164.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(200.0, 196.0), -8192);
        for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
            let y = lane_y_for_pitch_bend(200.0, value);
            assert_eq!(
                pitch_bend_at_lane_y(200.0, y),
                value,
                "bend {value} must round-trip through y={y}"
            );
        }
        // Out-of-range values clamp to the bend extremes.
        assert_eq!(
            lane_y_for_pitch_bend(200.0, 99_999),
            lane_y_for_pitch_bend(200.0, 8191)
        );
        assert_eq!(pitch_bend_at_lane_y(200.0, -50.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(200.0, 500.0), -8192);
    }

    #[test]
    fn cc_lane_mapping_matches_velocity_lane_mapping() {
        for value in [0u8, 1, 64, 126, 127] {
            assert_eq!(
                lane_y_for_cc(200.0, i32::from(value)),
                lane_y_for_velocity(200.0, value),
                "CC {value} must share the velocity geometry"
            );
            // The inverse must round-trip: a bar painted at `value`
            // reads back as `value` at its cap y (the pitch-bend
            // mapping above pins the same property), for both the
            // velocity and the CC readers.
            let y = lane_y_for_velocity(200.0, value);
            assert_eq!(
                velocity_at_lane_y(200.0, y),
                value,
                "velocity {value} must round-trip through y={y}"
            );
            assert_eq!(cc_at_lane_y(200.0, y), i32::from(value));
        }
        // Lane endpoints and out-of-range clamps.
        assert_eq!(velocity_at_lane_y(200.0, 164.0), 127);
        assert_eq!(velocity_at_lane_y(200.0, 196.0), 0);
        assert_eq!(velocity_at_lane_y(200.0, -50.0), 127);
        assert_eq!(velocity_at_lane_y(200.0, 500.0), 0);
        for y in [164.0f32, 180.0, 196.0, 170.5] {
            assert_eq!(
                cc_at_lane_y(200.0, y),
                i32::from(velocity_at_lane_y(200.0, y))
            );
            assert_eq!(
                controller_value_at_lane_y(200.0, PianoControllerLane::Mod, y),
                cc_at_lane_y(200.0, y)
            );
            assert_eq!(
                controller_value_at_lane_y(200.0, PianoControllerLane::PitchBend, y),
                pitch_bend_at_lane_y(200.0, y)
            );
        }
        // Baselines: bend center, CC zero at the lane floor.
        assert_eq!(
            controller_lane_y(200.0, PianoControllerLane::PitchBend, 0),
            180.0
        );
        assert_eq!(controller_lane_y(200.0, PianoControllerLane::Mod, 0), 196.0);
        assert_eq!(
            controller_lane_baseline_value(PianoControllerLane::PitchBend),
            0
        );
        assert_eq!(
            controller_lane_baseline_value(PianoControllerLane::Expression),
            0
        );
    }

    #[test]
    fn lane_rect_scales_below_100px_and_preserves_full_lane_at_or_above_it() {
        // (canvas height, lane height, divider top, span top, travel,
        // span bottom). At and above 100px the lane is the historical
        // 40px strip (span H-36 ..= H-4, 32px of travel); below it the
        // lane scales to 40% of the canvas so the span stays inside the
        // painted strip instead of reaching above the divider.
        let table = [
            (60.0f32, 24.0f32, 36.0f32, 40.0f32, 16.0f32, 56.0f32),
            (80.0, 32.0, 48.0, 52.0, 24.0, 76.0),
            (100.0, 40.0, 60.0, 64.0, 32.0, 96.0),
            (200.0, 40.0, 160.0, 164.0, 32.0, 196.0),
        ];
        for (height, lane_height, top, span_top, travel, span_bottom) in table {
            let rect = piano_lane_rect(height);
            assert_eq!(
                rect,
                PianoLaneRect {
                    lane_height,
                    top,
                    bottom: height,
                    span_top,
                    span_bottom,
                    travel,
                },
                "lane rect at canvas height {height}"
            );
            // The span stays inside the lane strip, and the maximum
            // value's cap sits strictly below the divider: a press at
            // the cap passes the Down gate (`y > lane_top`) at every
            // height, so velocity 127 stays reachable on press.
            assert!(rect.span_top > rect.top, "cap below divider at H={height}");
            assert!(
                rect.span_bottom <= rect.bottom,
                "span inside canvas at H={height}"
            );
            assert_eq!(lane_y_for_velocity(height, 127), rect.span_top);
            assert_eq!(velocity_at_lane_y(height, rect.span_top), 127);
            // Full inverse round-trip, endpoints included, for the
            // velocity/CC mapping (Mod and Expression share it).
            for value in 0u8..=127 {
                let y = lane_y_for_velocity(height, value);
                assert!(
                    y >= rect.top,
                    "velocity {value} paints above divider at H={height}"
                );
                assert_eq!(
                    velocity_at_lane_y(height, y),
                    value,
                    "velocity {value} must round-trip at H={height}"
                );
                assert_eq!(cc_at_lane_y(height, y), i32::from(value));
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::Mod, y),
                    i32::from(value)
                );
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::Expression, y),
                    i32::from(value)
                );
            }
            assert_eq!(lane_y_for_velocity(height, 0), rect.span_bottom);
            // Pitch bend keeps its center-zero value mapping on the same
            // rect: extremes paint at the span ends (the +8191 cap a
            // hair below `span_top`), center zero at the exact middle,
            // and every sampled value round-trips.
            assert_eq!(lane_y_for_pitch_bend(height, -8192), rect.span_bottom);
            assert_eq!(
                lane_y_for_pitch_bend(height, 0),
                rect.span_top + rect.travel / 2.0
            );
            let bend_top = lane_y_for_pitch_bend(height, 8191);
            assert!(
                bend_top > rect.top && bend_top <= rect.span_top + 1.0,
                "bend max must paint inside the lane at H={height}: y={bend_top}"
            );
            for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
                let y = lane_y_for_pitch_bend(height, value);
                assert_eq!(
                    pitch_bend_at_lane_y(height, y),
                    value,
                    "bend {value} must round-trip at H={height}"
                );
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::PitchBend, y),
                    value
                );
            }
        }
    }

    #[test]
    fn lane_rect_degenerate_heights_keep_span_inside_canvas_and_reachable() {
        // Below H≈12.5 a fixed 4px pad with a 1px minimum travel
        // pushed span_top (H<10) and span_bottom (H<12.5) off-canvas.
        // The shrinking pad keeps the whole span inside, strictly
        // below the divider, at H=8/10/12.
        let table = [
            (8.0f32, 5.6f32, 7.2f32),
            (10.0, 7.0, 9.0),
            (12.0, 8.4, 10.8),
        ];
        for (height, span_top, span_bottom) in table {
            let rect = piano_lane_rect(height);
            assert_eq!(rect.bottom, height, "canvas bottom at H={height}");
            assert!(
                (rect.lane_height - height * 0.4).abs() < 1e-4,
                "lane still scales to 40% at H={height}: {rect:?}"
            );
            assert!(
                (rect.span_top - span_top).abs() < 1e-4,
                "span_top at H={height}: {rect:?}"
            );
            assert!(
                (rect.span_bottom - span_bottom).abs() < 1e-4,
                "span_bottom at H={height}: {rect:?}"
            );
            assert!(rect.span_top > rect.top, "cap below divider at H={height}");
            assert!(
                rect.span_bottom <= rect.bottom,
                "span inside canvas at H={height}"
            );
            assert!(rect.travel > 0.0, "positive travel at H={height}");
            // Symmetric shrinking padding at both ends of the lane.
            assert!(
                ((rect.bottom - rect.span_bottom) - (rect.span_top - rect.top)).abs() < 1e-4,
                "symmetric pad at H={height}: {rect:?}"
            );
            // Velocity 127 paints on-canvas at span_top and a press
            // there (past the `y > lane_top` Down gate) reads 127.
            assert_eq!(lane_y_for_velocity(height, 127), rect.span_top);
            assert_eq!(velocity_at_lane_y(height, rect.span_top), 127);
            assert_eq!(lane_y_for_velocity(height, 0), rect.span_bottom);
            assert_eq!(velocity_at_lane_y(height, rect.span_bottom), 0);
            for value in 0u8..=127 {
                let y = lane_y_for_velocity(height, value);
                assert!(
                    y > rect.top && y <= rect.bottom,
                    "velocity {value} paints inside canvas at H={height}: y={y}"
                );
                assert_eq!(
                    velocity_at_lane_y(height, y),
                    value,
                    "velocity {value} must round-trip at H={height}"
                );
            }
            // Pitch-bend centre zero paints mid-span, on-canvas.
            let centre = lane_y_for_pitch_bend(height, 0);
            assert!(
                (centre - (rect.span_top + rect.travel / 2.0)).abs() < 1e-4,
                "bend centre at H={height}: y={centre}"
            );
            assert!(
                centre > rect.top && centre < rect.bottom,
                "bend centre inside canvas at H={height}: y={centre}"
            );
            for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
                let y = lane_y_for_pitch_bend(height, value);
                assert_eq!(
                    pitch_bend_at_lane_y(height, y),
                    value,
                    "bend {value} must round-trip at H={height}"
                );
            }
        }
        // Collapsed lane: zero travel, span a point at the canvas
        // bottom, and the inverses saturate instead of dividing by
        // zero. Negative and non-finite heights collapse the same way.
        let collapsed = piano_lane_rect(0.0);
        assert_eq!(
            collapsed,
            PianoLaneRect {
                lane_height: 0.0,
                top: 0.0,
                bottom: 0.0,
                span_top: 0.0,
                span_bottom: 0.0,
                travel: 0.0,
            }
        );
        assert_eq!(piano_lane_rect(-5.0), collapsed);
        assert_eq!(piano_lane_rect(f32::NAN), collapsed);
        assert_eq!(lane_y_for_velocity(0.0, 127), 0.0);
        assert_eq!(lane_y_for_velocity(0.0, 0), 0.0);
        assert_eq!(velocity_at_lane_y(0.0, 0.0), 127);
        assert_eq!(velocity_at_lane_y(0.0, 1.0), 0);
        assert_eq!(pitch_bend_at_lane_y(0.0, 0.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(0.0, 1.0), -8192);
    }

    #[test]
    fn controller_lane_kinds_and_selector_cycle_cover_all_lanes() {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        assert_eq!(PianoControllerLane::Velocity.kind(), None);
        assert_eq!(
            PianoControllerLane::PitchBend.kind(),
            Some(ClipControllerKind::PitchBend)
        );
        assert_eq!(
            PianoControllerLane::Mod.kind(),
            Some(ClipControllerKind::Cc { number: 1 })
        );
        assert_eq!(
            PianoControllerLane::Expression.kind(),
            Some(ClipControllerKind::Cc { number: 11 })
        );
        assert_eq!(
            PianoControllerLane::Sustain.kind(),
            Some(ClipControllerKind::Cc { number: 64 })
        );
        assert_eq!(
            PianoControllerLane::Volume.kind(),
            Some(ClipControllerKind::Cc { number: 7 })
        );
        assert_eq!(
            PianoControllerLane::Pan.kind(),
            Some(ClipControllerKind::Cc { number: 10 })
        );
        assert_eq!(PianoControllerLane::Sustain.label(), "SUSTAIN");
        assert_eq!(PianoControllerLane::Volume.label(), "VOLUME");
        assert_eq!(PianoControllerLane::Pan.label(), "PAN");
        assert_eq!(PianoControllerLane::Sustain.commit_label(), "SUSTAIN CC64");
        assert_eq!(PianoControllerLane::Volume.commit_label(), "VOLUME CC7");
        assert_eq!(PianoControllerLane::Pan.commit_label(), "PAN CC10");
        assert_eq!(PianoControllerLane::Velocity.label(), "VELOCITY");
        assert_eq!(PianoControllerLane::PitchBend.label(), "PITCHBEND");
        assert_eq!(PianoControllerLane::Mod.label(), "MOD");
        assert_eq!(PianoControllerLane::Expression.label(), "EXPRESSION");
        assert_eq!(PianoControllerLane::NoteExpression.kind(), None);
        assert_eq!(PianoControllerLane::NoteExpression.label(), "NOTE EXPR");
        assert_eq!(
            PianoControllerLane::NoteExpression.commit_label(),
            "NOTE EXPRESSION"
        );
        assert_eq!(
            PianoControllerLane::NoteExpression.selector_action(),
            "piano.controller_lane.note_expression"
        );
        assert_eq!(PianoControllerLane::Mod.commit_label(), "MOD CC1");
        assert_eq!(
            PianoControllerLane::Expression.commit_label(),
            "EXPRESSION CC11"
        );
        // The cycle walks every lane once and wraps to velocity.
        let mut lane = PianoControllerLane::Velocity;
        for expected in [
            PianoControllerLane::PitchBend,
            PianoControllerLane::Mod,
            PianoControllerLane::Expression,
            PianoControllerLane::Sustain,
            PianoControllerLane::Volume,
            PianoControllerLane::Pan,
            PianoControllerLane::NoteExpression,
            PianoControllerLane::Velocity,
        ] {
            lane = lane.next();
            assert_eq!(lane, expected);
        }
    }

    #[test]
    fn note_expression_lane_mapping_and_parameter_cycle() {
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let rect = piano_lane_rect(200.0);
        assert_eq!(lane_y_for_note_expression(200.0, 1.0), rect.span_top);
        assert_eq!(lane_y_for_note_expression(200.0, -1.0), rect.span_bottom);
        assert!((note_expression_at_lane_y(200.0, rect.span_top) - 1.0).abs() < 1.0e-6);
        assert!((note_expression_at_lane_y(200.0, rect.span_bottom) + 1.0).abs() < 1.0e-6);
        let quarter = lane_y_for_note_expression(200.0, 0.25);
        assert!((note_expression_at_lane_y(200.0, quarter) - 0.25).abs() < 1.0e-5);
        assert_eq!(note_expression_at_lane_y(0.0, 0.0), 1.0);
        assert_eq!(note_expression_at_lane_y(0.0, 1.0), -1.0);
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Pitch),
            "PITCH"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Pressure),
            "PRESSURE"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Timbre),
            "TIMBRE"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Controller(74)),
            "CC74"
        );
        let before = piano_note_expression_parameter();
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Pressure
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Timbre
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Controller(74)
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Pitch
        );
        assert!(piano_note_expression_drag_snapshot().is_none());
        set_piano_note_expression_parameter(before);
    }

    #[test]
    fn controller_lane_selection_set_and_cycle_restore() {
        let before = piano_controller_lane();
        assert_eq!(
            set_piano_controller_lane(PianoControllerLane::PitchBend),
            PianoControllerLane::PitchBend
        );
        assert_eq!(piano_controller_lane(), PianoControllerLane::PitchBend);
        assert_eq!(
            set_piano_controller_lane(piano_controller_lane().next()),
            PianoControllerLane::Mod,
            "cycling advances to the next lane"
        );
        assert_eq!(piano_controller_lane(), PianoControllerLane::Mod);
        set_piano_controller_lane(before);
        assert_eq!(piano_controller_lane(), before);
    }

    #[test]
    fn controller_lane_region_is_track_scoped_like_the_roll_notes() {
        // One clip-looking region, several regions, legacy zero: the
        // roll edits the track across all of them, so the lane is
        // always the track lane (region 0).
        let mut single = piano_note(4, 60);
        single.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[single], 4), 0);
        let mut other = piano_note(4, 62);
        other.region_id = 12;
        let mut scoped = piano_note(4, 64);
        scoped.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[scoped, other], 4), 0);
        assert_eq!(piano_controller_lane_region(&[piano_note(4, 60)], 4), 0);
        assert_eq!(piano_controller_lane_region(&[], 4), 0);
        // Other tracks' notes do not change the scoping either.
        let mut foreign = piano_note(7, 60);
        foreign.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[foreign], 4), 0);
    }

    #[test]
    fn apply_controller_stroke_overwrites_touched_columns_only() {
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let event = |sample: u64, value: i32| ClipControllerEventContract {
            track_id: 1,
            region_id: 0,
            kind: ClipControllerKind::Cc { number: 1 },
            sample,
            value,
        };
        // Existing points at columns 0, 1, 2 (sample/1000). The stroke
        // touches columns 1 and 3: column 1 is overwritten, 0 and 2
        // survive, 3 is added.
        let merged = apply_controller_stroke(
            vec![event(0, 10), event(1_000, 20), event(2_000, 30)],
            vec![event(1_000, 99), event(3_000, 40)],
            &[1, 3],
            |existing| (existing.sample / 1_000) as i32,
        );
        assert_eq!(
            merged
                .iter()
                .map(|event| (event.sample, event.value))
                .collect::<Vec<_>>(),
            vec![(0, 10), (1_000, 99), (2_000, 30), (3_000, 40)]
        );
        // An empty stroke leaves the lane untouched (sorted deduped).
        let untouched = apply_controller_stroke(
            vec![event(2_000, 30), event(0, 10), event(0, 11)],
            Vec::new(),
            &[],
            |_| 999,
        );
        assert_eq!(
            untouched
                .iter()
                .map(|event| (event.sample, event.value))
                .collect::<Vec<_>>(),
            vec![(0, 11), (2_000, 30)]
        );
    }

    #[test]
    fn assign_voice_to_selection_sets_only_selected_on_track() {
        // Index 0: selected on track, voice 1. Index 1: selected but
        // on another track. Index 2: on track, unselected. Index 3:
        // selected on track but already in the target voice.
        let mut first = piano_note(1, 60);
        first.voice = 0;
        let mut foreign = piano_note(2, 64);
        foreign.voice = 0;
        let mut unselected = piano_note(1, 67);
        unselected.voice = 0;
        let mut already = piano_note(1, 69);
        already.voice = 2;
        let notes = vec![first, foreign, unselected, already];

        let outcome = assign_voice_to_selection(&notes, 1, &[0, 1, 3], 2)
            .expect("one selected note changes voice");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].voice, 2);
        // Foreign-track, unselected and already-target notes pass
        // through untouched (every other field carried over).
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        // Voice clamps to the 0..=3 contract range.
        let clamped = assign_voice_to_selection(&notes, 1, &[0], 9).expect("clamp assigns");
        assert_eq!(clamped.notes[0].voice, 3);
        // Nothing to change refuses: already-target selection,
        // foreign-only selection, empty selection, track 0, stale
        // index — so the caller mints no undo entry.
        assert_eq!(assign_voice_to_selection(&notes, 1, &[3], 2), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[1], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 0, &[0], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[9], 1), None);
        // Back to voice 1 (stored 0) round-trips through the setter.
        let back = assign_voice_to_selection(&notes, 1, &[3], 0).expect("voice 1 assign");
        assert_eq!(back.notes[3].voice, 0);
        assert_eq!(back.changed_indexes, vec![3]);
    }

    #[test]
    fn set_grace_on_selection_sets_only_selected_on_track() {
        // Index 0: selected on track, plain. Index 1: selected but
        // on another track. Index 2: on track, unselected. Index 3:
        // selected on track, already grace.
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.grace = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_grace_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the flag");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].grace);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared =
            set_grace_on_selection(&notes, 1, &[0, 3], false).expect("the grace note clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].grace);

        // Nothing to change refuses: already-target selection,
        // foreign-only selection, empty selection, track 0, stale
        // index — so the caller mints no undo entry.
        assert_eq!(set_grace_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_grace_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_repeat_on_selection_and_cycle_table() {
        assert_eq!(next_repeat_count(1), 2);
        assert_eq!(next_repeat_count(2), 3);
        assert_eq!(next_repeat_count(3), 4);
        assert_eq!(next_repeat_count(4), 8);
        assert_eq!(next_repeat_count(8), 16);
        assert_eq!(next_repeat_count(16), 1);
        assert_eq!(next_repeat_count(0), 1);
        assert_eq!(next_repeat_count(5), 8);

        // Index 0: selected on track, repeat 1. Index 1: selected
        // but on another track. Index 2: on track, unselected.
        // Index 3: selected on track, already at the target.
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.repeat_count = 4;
        let notes = vec![first, foreign, unselected, already];

        let outcome = set_repeat_on_selection(&notes, 1, &[0, 1, 3], 4)
            .expect("one selected note changes repeat");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].repeat_count, 4);
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        // Clamps to the 1..=16 UI range; refusals mint nothing.
        let clamped = set_repeat_on_selection(&notes, 1, &[0], 99).expect("clamp assigns");
        assert_eq!(clamped.notes[0].repeat_count, 16);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[3], 4), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[1], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 0, &[0], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[9], 2), None);
    }
