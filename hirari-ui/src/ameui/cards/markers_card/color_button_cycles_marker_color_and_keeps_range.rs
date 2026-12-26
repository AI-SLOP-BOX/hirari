

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_button_cycles_marker_color_and_keeps_range() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                assert!(core.upsert_marker_with_end_beat(1, "Chorus", 8.0, "#646496", Some(12.0)));
                app.markers.set(parse_markers(&core.markers_json()));
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let color = harness
                    .find_button("COL")
                    .expect("marker row must paint its COL button");
                let _ = harness.click_button(color);
                let marker = harness
                    .app()
                    .markers
                    .get()
                    .into_iter()
                    .find(|marker| marker.id == 1)
                    .expect("marker must remain");
                assert_eq!(marker.color, [0xe0, 0x5a, 0x6d]);
                assert_eq!(marker.end_beat, Some(12.0));
                assert_eq!(harness.app().status.get(), "MARKER COLOR #e05a6d · Chorus");
                let stored: Vec<hirari_core_bridge::project_contracts::MarkerContract> =
                    serde_json::from_str(&core.markers_json()).unwrap_or_default();
                let stored = stored
                    .iter()
                    .find(|marker| marker.id == 1)
                    .expect("core marker must remain");
                assert_eq!(stored.color, "#e05a6d");
                assert_eq!(stored.end_beat, Some(12.0));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn clear_all_button_removes_every_marker_and_undo_restores_them() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                assert!(core.upsert_marker(1, "Verse", 4.0, "#646496"));
                assert!(core.upsert_marker(2, "Chorus", 8.0, "#646496"));
                app.markers.set(parse_markers(&core.markers_json()));
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let clear = harness
                    .find_button("CLEAR ALL")
                    .expect("marker card must paint its CLEAR ALL button");
                let _ = harness.click_button(clear);
                assert!(harness.app().markers.get().is_empty());
                assert!(parse_markers(&core.markers_json()).is_empty());
                assert_eq!(harness.app().status.get(), "MARKERS CLEARED · 2");
                core.undo();
                harness
                    .app_mut()
                    .markers
                    .set(parse_markers(&core.markers_json()));
                assert_eq!(harness.app().markers.get().len(), 2);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_marker_refusals_leave_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                // Preset before harness creation: a negative playhead
                // makes ADD MARKER refuse, and a zero cycle range counts
                // as unset for ADD RANGE.
                app.playhead_beats.set(-1.0);
                app.cycle_start_beats.set(0.0);
                app.cycle_end_beats.set(0.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    !core.upsert_marker(999_999, "probe", -1.0, "#646496"),
                    "probe: negative beat must refuse"
                );
                let before = harness.app().markers.get().len();
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                assert!(harness.click_button(add_point).unwrap());
                assert_eq!(
                    harness.app().markers.get().len(),
                    before,
                    "refused ADD must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Add marker FAILED")
                );

                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                assert!(harness.click_button(add_range).unwrap());
                assert_eq!(
                    harness.app().markers.get().len(),
                    before,
                    "unset cycle range must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Add marker range FAILED")
                );
                assert!(
                    harness.find_button("CYCLE").is_none(),
                    "no ranged marker, so no CYCLE button"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_range_creates_ranged_marker_with_cycle_button() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                // Preset before harness creation: the cycle range the
                // ranged marker must span.
                let start_sample = core.beats_to_samples(4.0);
                let end_sample = core.beats_to_samples(12.0);
                assert!(core.set_cycle_range(start_sample, end_sample, true));
                app.cycle_start_beats.set(4.0);
                app.cycle_end_beats.set(12.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                // The click dispatches (the closure runs) and the harness
                // then errors rebuilding the retained layout with the new
                // marker row inserted; assert the engine-side result
                // instead (same pattern as the add-track footer tests).
                let _ = harness.click_button(add_range);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let mirrored = harness.app().markers.get();
                assert!(
                    mirrored
                        .iter()
                        .any(|marker| marker.beat == 4.0 && marker.end_beat == Some(12.0)),
                    "mirror must carry the ranged marker, got {mirrored:?}"
                );
                let stored = parse_markers(&core.markers_json());
                assert!(
                    stored
                        .iter()
                        .any(|marker| marker.beat == 4.0 && marker.end_beat == Some(12.0)),
                    "core must carry the ranged marker, got {stored:?}"
                );
                let _ = harness.refresh();
                assert!(
                    harness.find_button("CYCLE").is_some(),
                    "ranged marker row must gain the CYCLE button"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_marker_point_creation_is_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.playhead_beats.set(2.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                // Dispatch runs the closure; the harness rebuild then
                // errors on the retained layout with the new row inserted
                // (see the ranged-marker test), so assert the result.
                let _ = harness.click_button(add_point);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let mirrored = harness.app().markers.get();
                assert!(
                    mirrored
                        .iter()
                        .any(|marker| marker.beat == 2.0 && marker.end_beat.is_none()),
                    "point marker must be created at the playhead, got {mirrored:?}"
                );
                let stored = parse_markers(&core.markers_json());
                assert!(
                    stored
                        .iter()
                        .any(|marker| marker.beat == 2.0 && marker.end_beat.is_none()),
                    "core must carry the point marker, got {stored:?}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn refused_delete_leaves_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Doomed", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "poll must mirror the seeded marker"
                );
                // Remove it directly in the core so the row's delete has
                // nothing to delete; the mirror must keep the row.
                assert!(core.delete_marker(777));
                let delete = harness
                    .find_button_by_action("markers.delete.777")
                    .expect("delete button must paint on the seeded row");
                assert!(harness.click_button(delete).unwrap());
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "refused delete must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Delete marker FAILED")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn locked_arrange_refuses_marker_add_range_and_delete() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Seed", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                // A valid cycle range and playhead, so only the lock
                // can refuse the adds below.
                let start_sample = core.beats_to_samples(4.0);
                let end_sample = core.beats_to_samples(12.0);
                assert!(core.set_cycle_range(start_sample, end_sample, true));
                app.cycle_start_beats.set(4.0);
                app.cycle_end_beats.set(12.0);
                app.playhead_beats.set(2.0);
                app.arrange_locked.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let before = core.markers_json();
                let mirror_before = harness.app().markers.get().len();
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "poll must mirror the seeded marker"
                );

                harness.app().transport_feedback.set(None);
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                assert!(harness.click_button(add_point).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);

                harness.app().transport_feedback.set(None);
                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                assert!(harness.click_button(add_range).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);

                harness.app().transport_feedback.set(None);
                let delete = harness
                    .find_button_by_action("markers.delete.777")
                    .expect("delete button must paint on the seeded row");
                assert!(harness.click_button(delete).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rename_helper_refuses_invalid_and_commits_valid_labels() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.upsert_marker_with_end_beat(777, "Original", 8.0, "#123456", Some(16.0)));
        assert!(core.upsert_marker(778, "Neighbour", 20.0, "#abcdef"));
        app.markers.set(parse_markers(&core.markers_json()));
        let before = core.markers_json();
        let mirror_label = |id: u32| {
            app.markers
                .get()
                .iter()
                .find(|marker| marker.id == id)
                .map(|marker| marker.label.clone())
                .expect("seeded marker in mirror")
        };

        // Whitespace-only: refused with feedback, core and mirror
        // both keep the committed label.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "   ",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label is empty")
        );
        assert_eq!(core.markers_json(), before);
        assert_eq!(mirror_label(777), "Original");

        // Overlong and NUL-bearing labels refuse the same way
        // (mirroring `MarkerContract::validate`).
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            &"x".repeat(129),
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label exceeds 128 bytes")
        );
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "Bad\0Name",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label contains invalid characters")
        );
        assert_eq!(core.markers_json(), before);

        // Unknown id and missing core refuse through the checked path.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            999,
            "Valid",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Rename marker FAILED")
        );
        let no_core: Option<std::rc::Rc<HirariCore>> = None;
        assert!(!commit_marker_rename(
            &no_core,
            &app.markers,
            &app.transport_feedback,
            777,
            "Valid",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Rename marker FAILED")
        );
        assert_eq!(core.markers_json(), before);

        // Locked arrange refuses a valid label the same way, before
        // any validation or core call.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "LockedOut",
            true,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(core.markers_json(), before);
        assert_eq!(mirror_label(777), "Original");

        // Valid label: trimmed, committed to the stored row with
        // beat/end/color preserved, and mirrored.
        assert!(commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "  Chorus  ",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MARKER RENAMED: Chorus")
        );
        assert_eq!(mirror_label(777), "Chorus");
        assert!(
            core.markers_json().contains("\"#123456\""),
            "stored color must survive the rename: {}",
            core.markers_json()
        );
        let stored = parse_markers(&core.markers_json())
            .into_iter()
            .find(|marker| marker.id == 777)
            .expect("renamed marker in core");
        assert_eq!(stored.label, "Chorus");
        assert_eq!(stored.beat, 8.0);
        assert_eq!(stored.end_beat, Some(16.0));
        assert_eq!(stored.color, [0x12, 0x34, 0x56]);

        // Duplicate labels are allowed: validation has no uniqueness
        // rule (the template starter seeds two "Chorus" markers).
        assert!(commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            778,
            "Chorus",
            false,
        ));
        assert_eq!(mirror_label(777), "Chorus");
        assert_eq!(mirror_label(778), "Chorus");
    }

    #[test]
    fn marker_label_field_paints_and_enter_renames() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker_with_end_beat(
                    777,
                    "Original",
                    8.0,
                    "#123456",
                    Some(16.0)
                ));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_text_field("marker 777 label (Enter to apply)")
                        .is_some(),
                    "marker label field must paint on the seeded row"
                );
                assert!(harness
                    .type_text_in_field("marker 777 label (Enter to apply)", "X")
                    .unwrap());
                harness.press_enter().unwrap();
                let renamed = harness
                    .app()
                    .markers
                    .get()
                    .iter()
                    .find(|marker| marker.id == 777)
                    .map(|marker| marker.label.clone())
                    .expect("seeded marker still in mirror");
                assert_ne!(renamed, "Original");
                assert!(
                    renamed.contains('X'),
                    "typed text reached the field: {renamed}"
                );
                let stored = parse_markers(&core.markers_json())
                    .into_iter()
                    .find(|marker| marker.id == 777)
                    .expect("renamed marker in core");
                assert_eq!(stored.label, renamed);
                assert_eq!(stored.beat, 8.0);
                assert_eq!(stored.end_beat, Some(16.0));
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some(format!("MARKER RENAMED: {renamed}").as_str())
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn marker_set_button_applies_label_field_text() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Original", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(harness
                    .type_text_in_field("marker 777 label (Enter to apply)", "Q")
                    .unwrap());
                let set_button = harness
                    .find_button_by_action("markers.rename.777")
                    .expect("SET button must paint on the seeded row");
                assert!(harness.click_button(set_button).unwrap());
                let renamed = harness
                    .app()
                    .markers
                    .get()
                    .iter()
                    .find(|marker| marker.id == 777)
                    .map(|marker| marker.label.clone())
                    .expect("seeded marker still in mirror");
                assert_ne!(renamed, "Original");
                assert!(
                    renamed.contains('Q'),
                    "typed text reached the field: {renamed}"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some(format!("MARKER RENAMED: {renamed}").as_str())
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
