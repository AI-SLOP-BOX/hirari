

#[cfg(test)]
mod scene_revision_tests {
    use super::{scene_revision_bumps, xor_fold_clips, SceneSnapshot};

    fn snapshot() -> SceneSnapshot {
        SceneSnapshot {
            playhead: 1.0,
            zoom: 2.0,
            scroll: 0.5,
            selected: Some((1, 2)),
            piano: (3, 7),
            layout: 9,
            drum_mode: false,
            // (primary, len, XOR fold): 4 ^ 6 = 2.
            note_selection: (Some(4), 2, 4 ^ 6),
            cycle: (0.0, 8.0),
            // (len, XOR fold): the single clip (1, 2) folds to
            // 2 ^ (1 << 16) = 65538.
            selected_clips: (1, xor_fold_clips(&[(1, 2)])),
            move_drag: (None, 0, None, false),
            slip_drag: (None, 0),
            piano_track: 3,
            playing: false,
            trim: (None, 0),
            marquee: None,
            auto_edit: (0, 0, None, 0, 0),
            arranger_drag: (0, 0, 0),
            warp: (None, false),
            mixer_peaks: (0, 0),
        }
    }

    #[test]
    fn unchanged_snapshot_bumps_neither_revision() {
        assert_eq!(
            scene_revision_bumps(&snapshot(), &snapshot()),
            (false, false)
        );
    }

    #[test]
    fn playhead_and_layout_changes_bump_both_revisions() {
        let mut moved = snapshot();
        moved.playhead = 2.0;
        assert_eq!(scene_revision_bumps(&snapshot(), &moved), (true, true));

        let mut relaid = snapshot();
        relaid.layout = 10;
        assert_eq!(scene_revision_bumps(&snapshot(), &relaid), (true, true));
    }

    #[test]
    fn arrange_only_inputs_do_not_bump_piano() {
        let mut zoomed = snapshot();
        zoomed.zoom = 3.0;
        assert_eq!(scene_revision_bumps(&snapshot(), &zoomed), (true, false));

        let mut selected = snapshot();
        selected.selected = None;
        assert_eq!(scene_revision_bumps(&snapshot(), &selected), (true, false));
    }

    #[test]
    fn piano_counter_bumps_piano_only_but_track_change_bumps_both() {
        // Round 10 revision: the piano *counter* still leaves arrange
        // alone, but the piano *track* is now an arrange dim too (the
        // arrange painter reads it), so a track switch bumps both.
        let mut edited = snapshot();
        edited.piano = (3, 8);
        assert_eq!(scene_revision_bumps(&snapshot(), &edited), (false, true));

        let mut retracked = snapshot();
        retracked.piano = (9, 7);
        retracked.piano_track = 9;
        assert_eq!(scene_revision_bumps(&snapshot(), &retracked), (true, true));
    }

    #[test]
    fn drum_mode_changes_bump_piano_only() {
        let mut changed = snapshot();
        changed.drum_mode = true;
        assert_eq!(scene_revision_bumps(&snapshot(), &changed), (false, true));
    }

    #[test]
    fn note_selection_changes_bump_piano_only() {
        // Primary index moves.
        let mut primary = snapshot();
        primary.note_selection = (Some(6), 2, 4 ^ 6);
        assert_eq!(scene_revision_bumps(&snapshot(), &primary), (false, true));

        // Extras grow (len + fold move).
        let mut grown = snapshot();
        grown.note_selection = (Some(4), 3, 4 ^ 6 ^ 8);
        assert_eq!(scene_revision_bumps(&snapshot(), &grown), (false, true));

        // Same len, different membership (fold moves).
        let mut shifted = snapshot();
        shifted.note_selection = (Some(5), 2, 5 ^ 7);
        assert_eq!(scene_revision_bumps(&snapshot(), &shifted), (false, true));

        // Middle swap (R11): same primary/len/endpoints, different
        // middle member — only the XOR fold sees it.
        let mut middle_a = snapshot();
        middle_a.note_selection = (Some(4), 3, 4 ^ 6 ^ 8);
        let mut middle_b = snapshot();
        middle_b.note_selection = (Some(4), 3, 4 ^ 5 ^ 8);
        assert_eq!(scene_revision_bumps(&middle_a, &middle_b), (false, true));

        // Selection clears entirely.
        let mut cleared = snapshot();
        cleared.note_selection = (None, 0, 0);
        assert_eq!(scene_revision_bumps(&snapshot(), &cleared), (false, true));
    }

    #[test]
    fn cycle_change_bumps_arrange_only() {
        let mut changed = snapshot();
        changed.cycle = (0.0, 12.0);
        assert_eq!(scene_revision_bumps(&snapshot(), &changed), (true, false));
    }

    #[test]
    fn selected_clips_change_bumps_arrange_only() {
        // Multi-selection grows.
        let mut grown = snapshot();
        grown.selected_clips = (2, xor_fold_clips(&[(1, 2), (1, 5)]));
        assert_eq!(scene_revision_bumps(&snapshot(), &grown), (true, false));

        // Same size, different clip.
        let mut shifted = snapshot();
        shifted.selected_clips = (1, xor_fold_clips(&[(1, 9)]));
        assert_eq!(scene_revision_bumps(&snapshot(), &shifted), (true, false));

        // Middle swap (R11): same len/endpoints, different middle
        // member — only the XOR fold sees it.
        let mut middle_a = snapshot();
        middle_a.selected_clips = (3, xor_fold_clips(&[(1, 2), (1, 5), (1, 8)]));
        let mut middle_b = snapshot();
        middle_b.selected_clips = (3, xor_fold_clips(&[(1, 2), (1, 6), (1, 8)]));
        assert_eq!(scene_revision_bumps(&middle_a, &middle_b), (true, false));
    }

    #[test]
    fn drag_preview_changes_bump_arrange_only() {
        // Move drag starts, then its delta moves at 1e-3 resolution.
        let mut dragging = snapshot();
        dragging.move_drag = (Some((1, 2)), 250, None, false);
        assert_eq!(scene_revision_bumps(&snapshot(), &dragging), (true, false));

        let mut moved_further = dragging.clone();
        moved_further.move_drag = (Some((1, 2)), 251, None, false);
        assert_eq!(
            scene_revision_bumps(&dragging, &moved_further),
            (true, false)
        );

        // Round 10: the destination track and copy flag folded into
        // the move dim bump on their own (same clip, same delta).
        let mut retargeted = dragging.clone();
        retargeted.move_drag = (Some((1, 2)), 250, Some(4), false);
        assert_eq!(scene_revision_bumps(&dragging, &retargeted), (true, false));

        let mut copying = dragging.clone();
        copying.move_drag = (Some((1, 2)), 250, None, true);
        assert_eq!(scene_revision_bumps(&dragging, &copying), (true, false));

        // Slip drag previews the same way.
        let mut slipping = snapshot();
        slipping.slip_drag = (Some((3, 4)), -500);
        assert_eq!(scene_revision_bumps(&snapshot(), &slipping), (true, false));
    }

    #[test]
    fn trim_marquee_auto_edit_changes_bump_arrange_only() {
        // Trim drag starts, then its delta moves at 1e-3 resolution.
        let mut trimming = snapshot();
        trimming.trim = (Some((1, 2)), 125);
        assert_eq!(scene_revision_bumps(&snapshot(), &trimming), (true, false));

        let mut trimmed_further = trimming.clone();
        trimmed_further.trim = (Some((1, 2)), 126);
        assert_eq!(
            scene_revision_bumps(&trimming, &trimmed_further),
            (true, false)
        );

        // Marquee rect appears and grows.
        let mut marquee = snapshot();
        marquee.marquee = Some((10_000, 20_000, 110_000, 220_000));
        assert_eq!(scene_revision_bumps(&snapshot(), &marquee), (true, false));

        let mut marquee_grown = marquee.clone();
        marquee_grown.marquee = Some((10_000, 20_000, 210_000, 220_000));
        assert_eq!(
            scene_revision_bumps(&marquee, &marquee_grown),
            (true, false)
        );

        // Automation edit on a point: activate, then move its value.
        let mut editing = snapshot();
        editing.auto_edit = (7, 1, Some(3), 250, -125);
        assert_eq!(scene_revision_bumps(&snapshot(), &editing), (true, false));

        let mut edited_further = editing.clone();
        edited_further.auto_edit = (7, 1, Some(3), 250, -124);
        assert_eq!(
            scene_revision_bumps(&editing, &edited_further),
            (true, false)
        );
    }

    #[test]
    fn arranger_warp_peaks_and_playing_changes_bump_arrange_only() {
        // Arranger-lane drag: edge resize moves the start milli.
        let mut dragging = snapshot();
        dragging.arranger_drag = (1, 2_000, 8_000);
        assert_eq!(scene_revision_bumps(&snapshot(), &dragging), (true, false));

        let mut resized = dragging.clone();
        resized.arranger_drag = (1, 2_500, 8_000);
        assert_eq!(scene_revision_bumps(&dragging, &resized), (true, false));

        // Warp presence, then the hitpoint-mode flip on the same clip.
        let mut warping = snapshot();
        warping.warp = (Some((2, 5)), false);
        assert_eq!(scene_revision_bumps(&snapshot(), &warping), (true, false));

        let mut hitpointing = warping.clone();
        hitpointing.warp = (Some((2, 5)), true);
        assert_eq!(scene_revision_bumps(&warping, &hitpointing), (true, false));

        // Mixer peaks: decay after stop keeps the sum moving until
        // it settles at zero.
        let mut sounding = snapshot();
        sounding.mixer_peaks = (850, 4);
        assert_eq!(scene_revision_bumps(&snapshot(), &sounding), (true, false));

        let mut decaying = sounding.clone();
        decaying.mixer_peaks = (700, 4);
        assert_eq!(scene_revision_bumps(&sounding, &decaying), (true, false));

        // Playing edges bump arrange even before the playhead moves.
        let mut playing = snapshot();
        playing.playing = true;
        assert_eq!(scene_revision_bumps(&snapshot(), &playing), (true, false));
    }
}

#[cfg(test)]
mod comping_poll_cadence_tests {
    /// Round-17 P1-3: the comping mirror (card take list + crossfade
    /// seed) must refresh on the 10-tick cadence beside the gated
    /// arrange refresh, not on every tick — and must still refresh
    /// there with the engine's crossfade.
    #[test]
    fn comping_mirror_refreshes_on_ten_tick_cadence() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(
            core.add_region(track, media.to_str().expect("wav path"), 0.0),
            "take region import must succeed"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region_id = layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            .and_then(|entry| entry["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("imported region must appear in layout") as u32;

        // Establish the tick phase with one poll (the empty comp
        // mirrors as no takes), then seed a take whose first segment
        // carries a 2048-sample crossfade (normalized 0.5).
        app.poll_engine();
        assert!(app.comping_takes.get().is_empty());
        assert!(core.register_comp_take_with_regions(
            1,
            "Cadence Take",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id,
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 48_000, 2_048)]));

        // The mirror must not refresh on the very next tick (the old
        // every-tick behavior would surface the take immediately);
        // it flips exactly on a `tick % 10 == 1` poll.
        let mut refreshed_at_tick = None;
        for _ in 0..25 {
            app.poll_engine();
            if !app.comping_takes.get().is_empty() {
                refreshed_at_tick = Some(app.tick);
                break;
            }
        }
        let tick =
            refreshed_at_tick.expect("comping mirror must refresh within one cadence window");
        assert_eq!(
            tick % 10,
            1,
            "comping mirror refreshed off-cadence at tick {tick}"
        );
        assert_eq!(app.comping_takes.get().len(), 1);
        assert!(
            (app.comp_crossfade.get() - 0.5).abs() < 1e-6,
            "crossfade must seed from the first segment: {}",
            app.comp_crossfade.get()
        );
    }

    #[cfg(test)]
    mod marker_export_poll_tests {
        #[test]
        fn marker_export_folder_pick_renders_ranges_and_reports_failure() {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            assert!(core.apply_audio_config(48_000, 512));
            let track = core.add_audio_track();
            let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/demo_audio/drums_short.wav");
            assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
            assert!(core.upsert_marker_with_end_beat(1, "Chorus", 0.5, "#646496", Some(1.5)));
            let dir = std::env::temp_dir().join(format!(
                "hirari-marker-poll-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            app.marker_export_dialog_open.set(true);
            crate::ameui::push_dialog_outcome(
                &app.pending_marker_export,
                ame_ui::platform::DialogOutcome::Picked(dir.clone()),
            );
            app.poll_engine();
            assert!(!app.marker_export_dialog_open.get());
            assert_eq!(app.status.get(), "EXPORTED 1 MARKER RANGE(S)");
            assert!(app
                .transport_feedback
                .get()
                .unwrap_or_default()
                .starts_with("Exported 1 ranged marker(s)"));
            assert!(dir.join("Chorus.wav").is_file());
            // Empty ranged set reports failure and clears the dialog flag.
            core.clear_markers();
            assert!(core.cycle_marker_export_ranges().is_empty());
            app.marker_export_dialog_open.set(true);
            crate::ameui::push_dialog_outcome(
                &app.pending_marker_export,
                ame_ui::platform::DialogOutcome::Picked(dir.clone()),
            );
            app.poll_engine();
            assert!(!app.marker_export_dialog_open.get());
            assert_eq!(app.status.get(), "MARKER EXPORT FAILED");
            assert_eq!(
                app.transport_feedback.get().as_deref(),
                Some("No ranged markers to export")
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
