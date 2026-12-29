#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_then_restore_applies_the_remaining_snapshot() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                // The spectrum panel defaults on and would push the
                // snapshots card below the test viewport fold.
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);

                let fader_of = |app: &HirariAmeApp| {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.volume)
                        .expect("track must be mirrored")
                };
                let capture_at = |harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                  volume: f32| {
                    core.set_track_fader(track, volume);
                    harness.app().refresh_arrange_state(&core);
                    assert!(
                        (fader_of(harness.app()) - volume).abs() < 0.01,
                        "mirror must carry fader {volume}"
                    );
                    let _ = harness.refresh();
                    let capture = harness
                        .find_button_by_action("mixer.snapshot.capture")
                        .expect("capture button must paint");
                    // The click may error rebuilding the retained layout
                    // with the new row inserted (same pattern as the
                    // markers card tests); assert the result instead.
                    let _ = harness.click_button(capture);
                    let _ = harness.refresh();
                };

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                // Capture A (fader 0.3), then B (fader 0.75).
                capture_at(&mut harness, 0.3);
                capture_at(&mut harness, 0.75);
                let names: Vec<String> = harness
                    .app()
                    .mixer_snapshots
                    .get()
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                assert_eq!(
                    names.len(),
                    2,
                    "two captures must mirror two rows: {names:?}"
                );

                // Delete A (row 0) through its button.
                let delete = harness
                    .find_button_by_action("mixer.snapshot.delete.0")
                    .expect("delete button must paint on row A");
                let _ = harness.click_button(delete);
                let _ = harness.refresh();
                let remaining: Vec<String> = harness
                    .app()
                    .mixer_snapshots
                    .get()
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                assert_eq!(remaining, vec![names[1].clone()], "only B's row may remain");
                let catalog = core.mix_snapshot_catalog_json();
                assert!(
                    catalog.contains(&names[1]) && !catalog.contains(&names[0]),
                    "the engine store must drop A as well: {catalog}"
                );

                // Move the desk away, then restore the remaining row.
                // It must apply B (0.75); applying A's 0.3 would mean
                // the local delete desynced the list from the engine.
                core.set_track_fader(track, 0.1);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let restore = harness
                    .find_button_by_action("mixer.snapshot.restore.0")
                    .expect("restore button must paint on the remaining row");
                let _ = harness.click_button(restore);
                let _ = harness.refresh();
                let applied = fader_of(harness.app());
                assert!(
                    (applied - 0.75).abs() < 0.01,
                    "restore after delete must apply B's fader 0.75, got {applied}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snapshot_recall_name_parses_only_ok_named_envelopes() {
        assert_eq!(
            mix_snapshot_name_from_recall(r#"{"ok":true,"index":0,"name":"SNAP 01"}"#).as_deref(),
            Some("SNAP 01")
        );
        // Refusals and malformed envelopes end the store-order probe.
        assert_eq!(
            mix_snapshot_name_from_recall(r#"{"ok":false,"code":"snapshot_not_found"}"#),
            None
        );
        assert_eq!(mix_snapshot_name_from_recall(r#"{"ok":true}"#), None);
        assert_eq!(mix_snapshot_name_from_recall("not json"), None);
        assert_eq!(mix_snapshot_name_from_recall(""), None);
    }

    #[test]
    fn next_snapshot_name_never_reuses_a_live_name() {
        assert_eq!(next_mix_snapshot_name(&[]), "SNAP 01");
        assert_eq!(
            next_mix_snapshot_name(&["SNAP 01".to_owned(), "SNAP 02".to_owned()]),
            "SNAP 03"
        );
        // Delete-then-capture: the count alone would reuse SNAP 02 and
        // overwrite the surviving snapshot in place.
        assert_eq!(next_mix_snapshot_name(&["SNAP 02".to_owned()]), "SNAP 03");
        // The engine dedups case-insensitively, so the check must too.
        assert_eq!(next_mix_snapshot_name(&["snap 01".to_owned()]), "SNAP 02");
    }

    #[test]
    fn engine_only_snapshot_paints_and_restores_after_mirror_loss() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                // The spectrum panel defaults on and would push the
                // snapshots card below the test viewport fold.
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);

                let fader_of = |app: &HirariAmeApp| {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.volume)
                        .expect("track must be mirrored")
                };

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                // Capture SNAP 01 at fader 0.3 through the card button.
                core.set_track_fader(track, 0.3);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must paint");
                // The click may error rebuilding the retained layout
                // with the new row inserted (same pattern as the
                // delete/restore test above); assert the result instead.
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                assert_eq!(
                    mix_snapshot_store_order_names(&core),
                    vec!["SNAP 01".to_owned()]
                );

                // Simulate a UI restart/reload: the session mirror is
                // gone, but the engine store still holds the snapshot.
                harness.app().mixer_snapshots.set(Vec::new());
                core.set_track_fader(track, 0.9);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let restore = harness
                    .find_button_by_action("mixer.snapshot.restore.0")
                    .expect("engine-only snapshot must paint a restore row");
                let _ = harness.click_button(restore);
                let _ = harness.refresh();
                let applied = fader_of(harness.app());
                assert!(
                    (applied - 0.3).abs() < 0.01,
                    "restore must apply the engine-only snapshot's fader 0.3, got {applied}"
                );

                // Capturing again must not reuse SNAP 01 (which would
                // overwrite it in place): the engine name derives from
                // the store, not the empty mirror.
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must still paint");
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                assert_eq!(
                    mix_snapshot_store_order_names(&core),
                    vec!["SNAP 01".to_owned(), "SNAP 02".to_owned()]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
    #[test]
    fn snapshot_diff_button_compares_the_snapshot_against_the_live_desk() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                core.set_track_fader(track, 0.3);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must paint");
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                let diff = harness
                    .find_button_by_action("mixer.snapshot.diff.0")
                    .expect("diff button must paint");
                let _ = harness.click_button(diff);
                let _ = harness.refresh();
                assert_eq!(
                    harness.app().status.get(),
                    format!("MIXER SNAPSHOT 0 MATCHES LIVE DESK"),
                    "unchanged desk must compare clean"
                );
                core.set_track_fader(track, 0.9);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let diff = harness
                    .find_button_by_action("mixer.snapshot.diff.0")
                    .expect("diff button must still paint");
                let _ = harness.click_button(diff);
                let _ = harness.refresh();
                assert_eq!(
                    harness.app().status.get(),
                    format!("MIXER SNAPSHOT 0 DIFF: 1 CHANGED · T{track} VOL")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
    #[test]
    fn snapshot_clear_all_and_diff_prev_compare_stored_snapshots() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                for volume in [0.3f32, 0.75] {
                    core.set_track_fader(track, volume);
                    harness.app().refresh_arrange_state(&core);
                    let _ = harness.refresh();
                    let capture = harness
                        .find_button_by_action("mixer.snapshot.capture")
                        .expect("capture button must paint");
                    let _ = harness.click_button(capture);
                    let _ = harness.refresh();
                }
                let diff_prev = harness
                    .find_button_by_action("mixer.snapshot.diff_prev.1")
                    .expect("diff prev button must paint on the second row");
                let _ = harness.click_button(diff_prev);
                let _ = harness.refresh();
                assert_eq!(
                    harness.app().status.get(),
                    format!("MIXER SNAPSHOT 0→1 DIFF: 1 CHANGED · T{track} VOL")
                );
                let clear = harness
                    .find_button_by_action("mixer.snapshot.clear_all")
                    .expect("clear all button must paint");
                let _ = harness.click_button(clear);
                let _ = harness.refresh();
                assert_eq!(harness.app().status.get(), "MIXER SNAPSHOTS CLEARED");
                assert!(mix_snapshot_store_order_names(&core).is_empty());
                assert!(harness.app().mixer_snapshots.get().is_empty());
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
