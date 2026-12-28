

    #[test]
    fn clip_level_drags_commit_once_and_cancel_without_editing_the_engine() {
        use crate::ui_shared::arrange_model::clip_body_rect;

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let read_clip = || {
            HirariAmeApp::read_arrange_tracks(&core)
                .into_iter()
                .find(|lane| lane.id == track)
                .unwrap()
                .clips
                .remove(0)
        };
        let before = read_clip();
        app.selected_clip.set(Some((track, before.id)));
        let geometry = arrange_canvas_geometry(1100.0, 200.0, 128.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        let (top, lane_height) = geometry.clip_lane(0, false, false);
        let (left, top, width, height) = clip_body_rect(&geometry, top, lane_height, &before);

        for (fade, x, y, dx, dy) in [
            (
                true,
                f64::from(left + 2.0),
                f64::from(top + 2.0),
                f64::from(width * 0.25),
                0.0,
            ),
            (
                false,
                f64::from(left + width / 2.0),
                f64::from(top + height / 2.0),
                0.0,
                -10.0,
            ),
        ] {
            let original = read_clip();
            let depth = core.undo_depth();
            let drag = |app: &mut HirariAmeApp, finish| {
                assert!(
                    app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y))
                );
                for fraction in [0.5, 1.0] {
                    assert!(app.on_canvas_pointer_event(
                        "arrange",
                        pointer(
                            CanvasPointerPhase::Moved,
                            x + dx * fraction,
                            y + dy * fraction
                        ),
                    ));
                }
                assert_eq!(read_clip(), original);
                assert_eq!(core.undo_depth(), depth);
                if fade {
                    assert!(app.clip_fade_preview.unwrap().2 > original.fade_in);
                } else {
                    assert!(app.clip_gain_preview.unwrap().2 > original.gain);
                }
                assert!(app.on_canvas_pointer_event("arrange", pointer(finish, x + dx, y + dy)));
                assert!(app.clip_fade_preview.is_none() && app.clip_gain_preview.is_none());
            };
            drag(&mut app, CanvasPointerPhase::Cancelled);
            assert_eq!(read_clip(), original);
            assert_eq!(core.undo_depth(), depth);
            drag(&mut app, CanvasPointerPhase::Up);
            let committed = read_clip();
            assert_ne!(committed, original);
            assert_eq!(core.undo_depth(), depth + 1);
            core.undo();
            assert_eq!(read_clip(), original);
            core.redo();
            assert_eq!(read_clip(), committed);
            app.refresh_arrange_state(&core);
        }
    }

    #[test]
    fn clicking_the_painted_track_control_mutes_that_track_at_both_widths() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let id = core.add_audio_track();
        assert_ne!(id, 0);
        for width in [560.0, 1_100.0] {
            core.set_mute(id, false);
            app.refresh_arrange_state(&core);
            app.arrange_geometry = arrange_canvas_geometry(width, 400.0, 128.0, 1, 1.0, 0.0);
            let (left, top, size) = app.arrange_geometry.track_control_rect(0);
            let y = f64::from(app.arrange_geometry.y_for_lane(0)) + top + size / 2.0;
            assert!(app.on_canvas_pointer_event(
                "arrange",
                pointer(CanvasPointerPhase::Down, left + size / 2.0, y)
            ));
            assert!(
                app.tracks
                    .get()
                    .iter()
                    .find(|track| track.id == id)
                    .unwrap()
                    .muted
            );
        }
    }

    #[test]
    fn fade_wedge_curve_matches_core_shape_table() {
        // Same expected values as the core's `fade_curve_table_and_codes`.
        for (shape, expected) in [
            (0u8, [0.25f32, 0.5, 0.75]),
            (1, [0.15625, 0.5, 0.84375]),
            (2, [0.0625, 0.25, 0.5625]),
            (3, [0.382_683_43, 0.707_106_77, 0.923_879_5]),
        ] {
            for (t, want) in [0.25f32, 0.5, 0.75].into_iter().zip(expected) {
                let got = fade_curve_shape(t, shape);
                assert!(
                    (got - want).abs() <= 1.0e-6,
                    "shape {shape} at {t}: got {got}, want {want}"
                );
            }
            assert_eq!(fade_curve_shape(0.0, shape), 0.0);
            assert_eq!(fade_curve_shape(1.0, shape), 1.0);
        }
        // Unknown codes render Linear, and out-of-range t clamps.
        assert_eq!(fade_curve_shape(0.25, 4), 0.25);
        assert_eq!(fade_curve_shape(-1.0, 3), 0.0);
        assert_eq!(fade_curve_shape(2.0, 3), 1.0);
        // Fade-out mirrors the curve: gain at zone progress t is shape(1-t).
        assert!((fade_curve_shape(1.0 - 0.25, 3) - 0.923_879_5).abs() <= 1.0e-6);
        assert!((fade_curve_shape(1.0 - 0.75, 2) - 0.0625).abs() <= 1.0e-6);
    }

    // --- Comp-lane drag-to-swipe (canvas path) ---------------------------
    //
    // The card's SWIPE buttons shipped the core range API; these tests
    // drive the same commit through the arrange canvas gesture
    // (press a take row, drag, release) on a two-take fixture.

    fn comp_lane_write_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn comp_lane_fixture_dir(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "hirari-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    fn comp_lane_region_ids(core: &HirariCore, track_id: u32) -> Vec<u32> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .map(|regions| {
                regions
                    .iter()
                    .filter_map(|region| region["id"].as_u64().map(|id| id as u32))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn comp_lane_audio_sample(core: &HirariCore, track_id: u32, region_id: u32, frame: u64) -> f32 {
        let response = core.ara2_read_region_audio_json(track_id, region_id, frame, 1, 1);
        let value: serde_json::Value = serde_json::from_str(&response).expect("ara2 read response");
        value["samples"][0].as_f64().unwrap_or(f64::NAN) as f32
    }

    /// Seeds two 96000-sample takes (constant +0.25 / -0.25) over one
    /// track with the comp entirely on take 1, so a canvas swipe's range
    /// is observable in segments and flattened audio. Returns the track.
    fn comp_lane_seed(core: &HirariCore, directory: &std::path::Path) -> u32 {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut region_ids = Vec::new();
        for (index, sample) in [(1u32, 8192i16), (2u32, -8192i16)] {
            let wav = directory.join(format!("comp-lane-take-{index}.wav"));
            comp_lane_write_wav(&wav, 96_000, sample);
            assert!(core.add_region(track, wav.to_str().expect("wav path"), 0.0));
            let known: std::collections::HashSet<u64> =
                region_ids.iter().map(|id| u64::from(*id)).collect();
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            let region_id = layout
                .as_array()
                .expect("layout is an array")
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
                .and_then(|entry| entry["regions"].as_array())
                .expect("track regions")
                .iter()
                .filter_map(|region| region["id"].as_u64())
                .find(|id| !known.contains(id))
                .expect("imported region must appear in layout");
            region_ids.push(region_id as u32);
        }
        assert!(core.register_comp_take_with_regions(
            1,
            "Lane Take 1",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[0],
            }],
        ));
        assert!(core.register_comp_take_with_regions(
            2,
            "Lane Take 2",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[1],
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 48_000, 0), (1, 48_000, 48_000, 0)]));
        // Separate the swipe's comping-history entry from the seeding
        // entries (same grouping caveat as the card test).
        assert!(core.set_track_name(track, "Comp Lane Fixture"));
        track
    }

    fn comp_lane_segments(core: &HirariCore) -> Vec<crate::ui_shared::arrange_model::CompSegment> {
        crate::ui_shared::arrange_model::parse_comping_segments(&core.comping_snapshot_json())
    }

    /// Canvas point for a beat on take row 2 of the fixture clip.
    fn comp_lane_point(app: &HirariAmeApp, track_id: u32, beat: f64) -> (f64, f64) {
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == track_id)
            .unwrap();
        let clip = tracks[lane]
            .clips
            .iter()
            .find(|clip| !clip.comp_takes.is_empty())
            .expect("fixture clip must carry comp takes after refresh");
        assert_eq!(clip.comp_takes.len(), 2);
        let geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        let (lane_top, lane_height) =
            geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), clip.midi);
        let rows = geometry.comp_take_rows(lane_top, lane_height, clip.comp_takes.len());
        assert!(
            rows[1].1 >= 8.0,
            "fixture rows must be hit-testable: {rows:?}"
        );
        (
            f64::from(geometry.x_for_beat(beat as f32)),
            f64::from(rows[1].0 + rows[1].1 / 2.0),
        )
    }

    fn comp_lane_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        std::path::PathBuf,
        u32,
    ) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = comp_lane_fixture_dir("comp-lane");
        let track = comp_lane_seed(&core, &directory);
        app.refresh_arrange_state(&core);
        app.arrange_geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            visible_arrange_tracks(app.tracks.get()).len(),
            1.0,
            0.0,
        );
        (app, core, directory, track)
    }

    #[test]
    fn comp_lane_drag_swipe_commits_one_range_through_the_canvas() {
        let (mut app, core, directory, track) = comp_lane_app();
        let seed_region_ids = comp_lane_region_ids(&core, track);

        // Press take 2's row at beat 1 (sample 24000), drag to beat 3
        // (sample 72000), release: one swipe of 24000..72000 to take 2.
        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        let drag = app
            .comp_lane_drag()
            .expect("comp row press must arm the swipe drag");
        assert_eq!(drag.take_id, 2);
        assert_eq!(drag.take_index, 1);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        let drag = app.comp_lane_drag().expect("drag must stay live on move");
        assert!(
            (drag.current_beat - 3.0).abs() < 0.01,
            "drag beat: {}",
            drag.current_beat
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        assert!(app.comp_lane_drag().is_none());
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 24000..72000"
        );
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 24_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 2,
                    start: 24_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 72_000,
                    len: 24_000,
                    crossfade_samples: 0
                },
            ],
            "only the swiped range retakes; the rest stays on take 1"
        );

        // Flattened audio follows the swipe: take 1 outside, take 2 inside.
        assert_eq!(core.flatten_comp_to_region(0, None), Some(96_000));
        let flattened_id = comp_lane_region_ids(&core, track)
            .into_iter()
            .find(|id| !seed_region_ids.contains(id))
            .expect("flattened region must be present");
        for (frame, expected) in [(0u64, 0.25f32), (30_000, -0.25), (90_000, 0.25)] {
            let sample = comp_lane_audio_sample(&core, track, flattened_id, frame);
            assert!(
                (sample - expected).abs() < 0.01,
                "frame {frame} must render {expected}, got {sample}"
            );
        }

        // One undo removes the flatten, the next restores pre-swipe segments.
        core.undo();
        assert_eq!(comp_lane_region_ids(&core, track).len(), 2);
        core.undo();
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn midi_comp_lane_swipe_segments_and_filters_playback_through_canvas() {
        // Batch 422 step 3: lane takes attach to the synthesized MIDI
        // span clip, the canvas swipe gesture segments them exactly
        // like audio lanes, and the publish-layer filter (batch 421)
        // then schedules only the selected pass.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let note = |pitch: u8, velocity: u8, start_sample: u64, take_id: u32| {
            hirari_core_bridge::project_contracts::MidiNoteContract {
                track_id: track,
                region_id: 0,
                pitch,
                midi_channel: 0,
                articulation: 0,
                velocity,
                start_sample,
                length_samples: 24_000,
                lyric: String::new(),
                phoneme: String::new(),
                pitch_curve_cents: Vec::new(),
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id,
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
        };
        assert!(core.replace_midi_note_contracts(
            vec![
                note(60, 90, 0, 1),
                note(61, 91, 36_000, 1),
                note(62, 70, 24_000, 2),
                note(60, 100, 48_000, 2),
            ],
            false,
        ));
        let snapshot = serde_json::json!({
            "takes": [
                {"id": 1, "name": "MIDI Pass 1", "start_sample": 24000,
                 "end_sample": 48000, "lane": true,
                 "regions": [{"track_id": track, "region_id": 0}]},
                {"id": 2, "name": "MIDI Pass 2", "start_sample": 24000,
                 "end_sample": 72000, "lane": true,
                 "regions": [{"track_id": track, "region_id": 0}]}
            ],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        app.refresh_arrange_state(&core);
        app.arrange_geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            visible_arrange_tracks(app.tracks.get()).len(),
            1.0,
            0.0,
        );
        assert_eq!(
            core.midi_notes_snapshot().len() / 9,
            4,
            "no lane segments yet: every pass schedules"
        );

        // Press take 2's row at beat 1.25 (sample 30000), drag to
        // beat 2.25 (sample 54000), release: one swipe segment
        // 30000..54000 covering the pass-0 note at 36000.
        let (x1, y) = comp_lane_point(&app, track, 1.25);
        let (x2, _) = comp_lane_point(&app, track, 2.25);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(
            app.comp_lane_drag().is_some(),
            "MIDI span clip rows must arm the swipe drag"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 30000..54000"
        );
        assert_eq!(
            comp_lane_segments(&core),
            vec![crate::ui_shared::arrange_model::CompSegment {
                take_id: 2,
                start: 30_000,
                len: 24_000,
                crossfade_samples: 0,
            }],
            "canvas swipe must segment the lane take in the core registry"
        );
        // The swipe republished notes: the pass-0 note inside the
        // segment (36_000) is now muted; the pass-0 note before it
        // and both pass-1 notes still schedule.
        assert_eq!(
            core.midi_notes_snapshot().len() / 9,
            3,
            "only the covered pass-0 note is filtered after the swipe"
        );
    }

    #[test]
    fn comp_lane_click_assigns_from_press_to_next_boundary() {
        let (mut app, core, directory, track) = comp_lane_app();

        // Press-release (no drag) on take 2's row at beat 2.5 (sample
        // 60000): assigns 60000..96000, from the press to the next
        // segment boundary. (Beat 3.5 would sit inside the right trim
        // edge zone, which deliberately outranks the lane gesture.)
        let (x, y) = comp_lane_point(&app, track, 2.5);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, y)));
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 60000..96000"
        );
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 12_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 2,
                    start: 60_000,
                    len: 36_000,
                    crossfade_samples: 0
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn comp_lane_gesture_while_locked_never_commits() {
        let (mut app, core, directory, track) = comp_lane_app();
        app.arrange_locked.set(true);

        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert_eq!(app.status.get().as_str(), "COMP SWIPE: ARRANGE LOCKED");
        assert!(
            app.comp_lane_drag().is_none(),
            "locked press must not arm a drag"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ],
            "locked lane gesture must not rewrite any segment"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn comp_lane_cancelled_drag_commits_nothing() {
        let (mut app, core, directory, track) = comp_lane_app();

        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.comp_lane_drag().is_some());
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Cancelled, x2, y))
        );
        assert!(app.comp_lane_drag().is_none());
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ],
            "a cancelled swipe must not rewrite any segment"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
