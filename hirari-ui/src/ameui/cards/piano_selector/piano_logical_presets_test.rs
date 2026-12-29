use super::*;

#[test]
fn logical_presets_transform_the_track_notes_report_counts_and_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let limit = harness
                .find_button_by_action("piano.logical.vel_limit_80")
                .expect("VEL LIMIT 80 preset must paint");
            assert!(harness.click_button(limit).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL VEL LIMIT 80: 3 MATCHED · 3 CHANGED"
            );
            let raised = harness.app().piano_notes.get();
            let track_vels: Vec<u8> = raised
                .iter()
                .filter(|note| note.track_id == track)
                .map(|note| note.velocity)
                .collect();
            assert_eq!(track_vels, vec![80, 80, 80]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = harness.app().piano_notes.get();
            assert!(restored
                .iter()
                .filter(|note| note.track_id == track)
                .all(|note| note.velocity == 100));

            let half = harness
                .find_button_by_action("piano.logical.half_length")
                .expect("HALF LEN preset must paint");
            assert!(harness.click_button(half).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL HALF LEN: 3 MATCHED · 3 CHANGED"
            );
            let mut lengths: Vec<f32> = harness
                .app()
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .map(|note| note.length_beats)
                .collect();
            lengths.sort_by(|a, b| a.total_cmp(b));
            assert!((lengths[0] - 0.125).abs() < 1.0e-3, "short notes halve: {lengths:?}");
            assert!((lengths[1] - 0.125).abs() < 1.0e-3, "short notes halve: {lengths:?}");
            assert!((lengths[2] - 0.25).abs() < 1.0e-3, "half-beat note halves: {lengths:?}");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = harness.app().piano_notes.get();
            assert!(restored
                .iter()
                .filter(|note| note.track_id == track)
                .any(|note| (note.length_beats - 0.25).abs() < 1.0e-3));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn logical_velocity_compress_preset_scales_around_64_and_reports() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let compress = harness
                .find_button_by_action("piano.logical.velocity_compress")
                .expect("VEL COMPRESS preset must paint");
            assert!(harness.click_button(compress).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL VEL COMPRESS: 3 MATCHED · 3 CHANGED"
            );
            let vels: Vec<u8> = harness
                .app()
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .map(|note| note.velocity)
                .collect();
            assert_eq!(vels, vec![89, 89, 89]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .all(|note| note.velocity == 100));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn logical_delete_high_preset_removes_high_notes_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let start = core.beats_to_samples(3.0);
            let end = core.beats_to_samples(3.5);
            core.set_midi_note(track, 72, 100, start, end - start);
            app.refresh_arrange_state(&core);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let delete_high = harness
                .find_button_by_action("piano.logical.delete_high")
                .expect("DEL HIGH preset must paint");
            assert!(harness.click_button(delete_high).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL DEL HIGH: 1 MATCHED · 1 CHANGED"
            );
            let rows = note_rows(harness.app(), track);
            assert!(rows.iter().all(|row| row.0 != 72));
            assert_eq!(rows.len(), 3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 4);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn logical_delete_muted_preset_removes_muted_notes_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            assert_eq!(core.set_selected_notes_muted(track, &[0], true), 1);
            app.refresh_arrange_state(&core);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let delete_muted = harness
                .find_button_by_action("piano.logical.delete_muted")
                .expect("DEL MUTED preset must paint");
            assert!(harness.click_button(delete_muted).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL DEL MUTED: 1 MATCHED · 1 CHANGED"
            );
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|row| row.0 != 60));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn logical_channel_10_preset_sets_note_channels_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let ch10 = harness
                .find_button_by_action("piano.logical.channel_10")
                .expect("CH 10 preset must paint");
            assert!(harness.click_button(ch10).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL CH 10: 3 MATCHED · 3 CHANGED"
            );
            let notes: serde_json::Value =
                serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
            let channels: Vec<u64> = notes
                .as_array()
                .expect("notes array")
                .iter()
                .filter(|note| note["track_id"].as_u64() == Some(u64::from(track)))
                .map(|note| note["midi_channel"].as_u64().unwrap_or(0))
                .collect();
            assert_eq!(channels, vec![9, 9, 9]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let notes: serde_json::Value =
                serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
            assert!(notes
                .as_array()
                .expect("notes array")
                .iter()
                .filter(|note| note["track_id"].as_u64() == Some(u64::from(track)))
                .all(|note| note["midi_channel"].as_u64().unwrap_or(0) == 0));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn logical_mirror_60_preset_mirrors_pitches_around_c4_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let mirror = harness
                .find_button_by_action("piano.logical.mirror_60")
                .expect("MIRROR 60 preset must paint");
            assert!(harness.click_button(mirror).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "LOGICAL MIRROR 60: 3 MATCHED · 2 CHANGED"
            );
            let mut pitches: Vec<u8> = note_rows(harness.app(), track)
                .into_iter()
                .map(|row| row.0)
                .collect();
            pitches.sort_unstable();
            assert_eq!(pitches, vec![56, 58, 60]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let mut pitches: Vec<u8> = note_rows(harness.app(), track)
                .into_iter()
                .map(|row| row.0)
                .collect();
            pitches.sort_unstable();
            assert_eq!(pitches, vec![60, 62, 64]);
        })
        .unwrap()
        .join()
        .unwrap();
}

