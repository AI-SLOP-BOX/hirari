    use super::*;

    fn seed_mapping(mapping_id: &str) -> MidiLearnMappingContract {
        // Same shape polling_learn builds when an armed macro learns:
        // device-scoped CC targeting macro:N / value.
        MidiLearnMappingContract {
            mapping_id: mapping_id.to_owned(),
            device_id: "coremidi:999:input".to_owned(),
            channel: 0,
            controller: 74,
            target_instance_id: "macro:0".to_owned(),
            target_parameter_id: "value".to_owned(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            pickup: false,
            macro_group: None,
        }
    }

    #[test]
    fn unbind_removes_seeded_binding_from_core_and_card() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let mapping = seed_mapping("midi:999:0:74:macro:0");
                core.add_midi_learn_mapping(mapping.clone())
                    .expect("seeded binding must be accepted");
                let seeded = midi_learn_bindings(&core.midi_learn_mappings_json());
                assert_eq!(seeded.len(), 1);
                assert_eq!(
                    midi_learn_binding_label(&seeded[0]),
                    "CH 1 · CC 74 → macro:0 · value"
                );

                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // Tall enough that the binding row (below the
                        // piano card) paints inside the viewport;
                        // at 1000 its bounds start at y≈1028 and the
                        // harness click misses entirely.
                        height: 1600,
                    },
                )
                .unwrap();
                let unbind = harness
                    .find_button_by_action("midi.unbind.midi:999:0:74:macro:0")
                    .expect("UNBIND button must paint on the seeded binding row");
                // Removing the row rebuilds the retained layout; the
                // dispatch itself is what matters (see markers tests).
                let bounds = harness.button_bounds(unbind);
                let clicked = harness.click_button(unbind);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let remaining = midi_learn_bindings(&core.midi_learn_mappings_json());
                assert!(
                    remaining.is_empty(),
                    "click={clicked:?} bounds={bounds:?} feedback={:?} status={:?} \
                     core mappings JSON must no longer contain the binding, got {remaining:?}",
                    harness.app().transport_feedback.get(),
                    harness.app().midi_status.get(),
                );
                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("midi.unbind.midi:999:0:74:macro:0")
                        .is_none(),
                    "UNBIND row must disappear after a successful unbind"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn refused_unbind_reports_and_leaves_core_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                core.add_midi_learn_mapping(seed_mapping("midi:999:0:74:macro:0"))
                    .expect("seeded binding must be accepted");
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                let unbind = harness
                    .find_button_by_action("midi.unbind.midi:999:0:74:macro:0")
                    .expect("UNBIND button must paint on the seeded binding row");
                // Remove directly in the core so the row's UNBIND has
                // nothing to remove; the checked path must report and
                // the (already empty) core list must stay empty. The
                // refusal repaints without the row, which the harness
                // may surface as a rebuild error after dispatch.
                assert!(core.remove_midi_learn_mapping("midi:999:0:74:macro:0"));
                let _ = harness.click_button(unbind);
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Unbind MIDI mapping FAILED")
                );
                assert!(midi_learn_bindings(&core.midi_learn_mappings_json()).is_empty());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn unbind_all_clears_every_mapping_and_reports_count() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                core.add_midi_learn_mapping(seed_mapping("midi:a"))
                    .expect("first mapping");
                core.add_midi_learn_mapping(seed_mapping("midi:b"))
                    .expect("second mapping");
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                let unbind = harness
                    .find_button_by_action("midi.unbind_all")
                    .expect("UNBIND ALL button must paint");
                assert!(harness.click_button(unbind).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().midi_status.get(), "UNBOUND 2 MAPPINGS");
                assert!(midi_learn_bindings(&core.midi_learn_mappings_json()).is_empty());
                let unbind = harness
                    .find_button_by_action("midi.unbind_all")
                    .expect("UNBIND ALL button must repaint");
                assert!(harness.click_button(unbind).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().midi_status.get(),
                    "NO MIDI BINDINGS TO UNBIND"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_learn_controls_report_missing_engine_and_hold_local_state() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                // Engine-init-failed run mode: the MIDI LEARN card
                // still paints (ARM and INSERT included), so a
                // missing core must report on the card status like a
                // refusal instead of arming a macro that can never
                // learn or queueing an insert no poll will drain.
                app.core = None;
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                harness.app().midi_status.set(String::new());

                let arm = harness
                    .find_button_by_action("midi.arm.1")
                    .expect("ARM button must paint without a core");
                let _ = harness.click_button(arm);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI LEARN ARM FAILED",
                    "arming without a core must report on the card status"
                );
                assert_eq!(
                    harness.app().midi_armed_macro.get(),
                    0,
                    "arming without a core must not arm the macro"
                );

                let insert = harness
                    .find_button_by_action("midi.insert_recent")
                    .expect("INSERT RECENT MIDI button must paint without a core");
                let _ = harness.click_button(insert);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "INSERT RECENT MIDI FAILED",
                    "inserting without a core must report on the card status"
                );
                assert!(
                    harness.app().midi_insert_pending.borrow().is_none(),
                    "inserting without a core must not queue a request"
                );

                let export_csv = harness
                    .find_button_by_action("midi.monitor_export_csv")
                    .expect("EXPORT CSV button must paint without a core");
                let _ = harness.click_button(export_csv);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR EXPORT FAILED",
                    "exporting the monitor without a core must report on the card status"
                );

                let export_json = harness
                    .find_button_by_action("midi.monitor_export_json")
                    .expect("EXPORT JSON button must paint without a core");
                let _ = harness.click_button(export_json);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR EXPORT FAILED",
                    "exporting monitor JSON without a core must report on the card status"
                );

                let capture = harness
                    .find_button_by_action("midi.monitor_capture")
                    .expect("CAPTURE button must paint without a core");
                let _ = harness.click_button(capture);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR CAPTURE FAILED",
                    "toggling capture without a core must report on the card status"
                );

                let unbind_all = harness
                    .find_button_by_action("midi.unbind_all")
                    .expect("UNBIND ALL button must paint without a core");
                let _ = harness.click_button(unbind_all);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "UNBIND ALL FAILED",
                    "unbinding all without a core must report on the card status"
                );

                let clear = harness
                    .find_button_by_action("midi.monitor_clear")
                    .expect("CLEAR MONITOR button must paint without a core");
                let _ = harness.click_button(clear);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR CLEAR FAILED",
                    "clearing the monitor without a core must report on the card status"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_monitor_rows_label_channel_messages_and_ignore_malformed_json() {
        let json = r#"{"ok":true,"events":[{"timestamp":10,"status":144,"data1":60,"data2":100},{"timestamp":11,"status":128,"data1":60,"data2":64},{"timestamp":12,"status":176,"data1":1,"data2":127},{"timestamp":13,"status":144,"data1":62,"data2":0},{"timestamp":14,"status":192,"data1":5,"data2":0}]}"#;
        let rows = midi_monitor_rows(json);
        assert_eq!(rows.len(), 5);
        assert_eq!(
            midi_monitor_event_label(rows[0].0, rows[0].1, rows[0].2, rows[0].3),
            "10 · CH1 NOTE ON 60 VEL 100"
        );
        assert_eq!(
            midi_monitor_event_label(rows[1].0, rows[1].1, rows[1].2, rows[1].3),
            "11 · CH1 NOTE OFF 60 VEL 64"
        );
        assert_eq!(
            midi_monitor_event_label(rows[2].0, rows[2].1, rows[2].2, rows[2].3),
            "12 · CH1 CC 1 127"
        );
        assert_eq!(
            midi_monitor_event_label(rows[3].0, rows[3].1, rows[3].2, rows[3].3),
            "13 · CH1 NOTE OFF 62"
        );
        assert_eq!(
            midi_monitor_event_label(rows[4].0, rows[4].1, rows[4].2, rows[4].3),
            "14 · CH1 PROGRAM 5"
        );
        assert!(midi_monitor_rows("not json").is_empty());
        assert!(midi_monitor_rows("{}").is_empty());
    }

    #[test]
    fn midi_monitor_clear_button_empties_core_monitor() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.push_midi_monitor_event(1_000, 0x90, 60, 100));
                assert!(core.push_midi_monitor_event(1_250, 0x80, 60, 0));
                assert_eq!(midi_monitor_rows(&core.midi_monitor_json(8)).len(), 2);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let clear = harness
                    .find_button_by_action("midi.monitor_clear")
                    .expect("CLEAR MONITOR button must paint");
                assert!(harness.click_button(clear).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().midi_status.get(), "MIDI MONITOR CLEARED");
                assert!(midi_monitor_rows(&core.midi_monitor_json(8)).is_empty());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_monitor_export_csv_writes_the_captured_log() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.push_midi_monitor_event(100, 0x90, 60, 100));
                assert!(core.push_midi_monitor_event(200, 0xb0, 1, 127));
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let export = harness
                    .find_button_by_action("midi.monitor_export_csv")
                    .expect("EXPORT CSV button must paint");
                assert!(harness.click_button(export).unwrap());
                assert_eq!(harness.app().pending_midi_monitor_export.borrow().len(), 1);
                let export = harness
                    .find_button_by_action("midi.monitor_export_csv")
                    .expect("EXPORT CSV button must repaint");
                assert!(harness.click_button(export).unwrap());
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR EXPORT: ANOTHER FILE DIALOG IS OPEN"
                );
                let dir = std::env::temp_dir().join(format!(
                    "hirari-monitor-csv-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                ));
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join("monitor.csv");
                crate::ameui::push_dialog_outcome(
                    &harness.app().pending_midi_monitor_export,
                    ame_ui::platform::DialogOutcome::Picked(path.clone()),
                );
                harness.app_mut().poll_engine();
                assert_eq!(harness.app().midi_status.get(), "MIDI MONITOR CSV SAVED");
                let csv = std::fs::read_to_string(&path).expect("CSV must be written");
                assert!(csv.contains("timestamp,status,data1,data2"));
                assert!(csv.contains("100,144,60,100"));
                assert!(csv.contains("200,176,1,127"));

                let export_json = harness
                    .find_button_by_action("midi.monitor_export_json")
                    .expect("EXPORT JSON button must paint");
                assert!(harness.click_button(export_json).unwrap());
                assert_eq!(harness.app().pending_midi_monitor_export.borrow().len(), 1);
                let json_path = dir.join("monitor.json");
                crate::ameui::push_dialog_outcome(
                    &harness.app().pending_midi_monitor_export,
                    ame_ui::platform::DialogOutcome::Picked(json_path.clone()),
                );
                harness.app_mut().poll_engine();
                assert_eq!(harness.app().midi_status.get(), "MIDI MONITOR JSON SAVED");
                let events: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(&json_path).expect("JSON must be written"),
                )
                .expect("exported JSON");
                assert_eq!(events.as_array().expect("events").len(), 2);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_monitor_rows_button_cycles_visibility_and_reports() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                assert_eq!(harness.app().midi_monitor_rows.get(), 8);
                for (expected, label) in [(16u32, 16), (32, 32), (8, 8)] {
                    let button = harness
                        .find_button_by_action("midi.monitor_rows")
                        .expect("ROWS button must paint");
                    assert!(harness.click_button(button).unwrap());
                    harness.refresh().unwrap();
                    assert_eq!(harness.app().midi_monitor_rows.get(), expected);
                    assert_eq!(
                        harness.app().midi_status.get(),
                        format!("MIDI MONITOR ROWS: {label}")
                    );
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_monitor_capture_button_pauses_and_resumes_core_recording() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.midi_monitor_capture_enabled());
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let capture = harness
                    .find_button_by_action("midi.monitor_capture")
                    .expect("CAPTURE button must paint");
                assert!(harness.click_button(capture).unwrap());
                harness.refresh().unwrap();
                assert!(!core.midi_monitor_capture_enabled());
                assert_eq!(harness.app().midi_status.get(), "MIDI MONITOR CAPTURE OFF");
                assert!(!core.push_midi_monitor_event(100, 0x90, 60, 100));
                let capture = harness
                    .find_button_by_action("midi.monitor_capture")
                    .expect("CAPTURE button must repaint");
                assert!(harness.click_button(capture).unwrap());
                harness.refresh().unwrap();
                assert!(core.midi_monitor_capture_enabled());
                assert_eq!(harness.app().midi_status.get(), "MIDI MONITOR CAPTURE ON");
                assert!(core.push_midi_monitor_event(200, 0x90, 60, 100));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_monitor_filter_partitions_notes_cc_and_other() {
        assert_eq!(midi_monitor_filter_label(0), "ALL");
        assert_eq!(midi_monitor_filter_label(1), "NOTES");
        assert_eq!(midi_monitor_filter_label(2), "CC");
        assert_eq!(midi_monitor_filter_label(3), "OTHER");
        for (status, expected) in [
            (0x90u8, [true, true, false, false]),
            (0x80, [true, true, false, false]),
            (0xa0, [true, true, false, false]),
            (0xb0, [true, false, true, false]),
            (0xc0, [true, false, false, true]),
            (0xd0, [true, false, false, true]),
            (0xe0, [true, false, false, true]),
        ] {
            for (filter, want) in expected.into_iter().enumerate() {
                assert_eq!(
                    midi_monitor_row_matches_filter(status, filter as u32),
                    want,
                    "status {status:#x} filter {filter}"
                );
            }
        }
    }

    #[test]
    fn midi_monitor_filter_button_cycles_and_reports() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.push_midi_monitor_event(100, 0x90, 60, 100));
                assert!(core.push_midi_monitor_event(200, 0xb0, 1, 127));
                assert!(core.push_midi_monitor_event(300, 0xc0, 5, 0));
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                assert_eq!(harness.app().midi_monitor_filter.get(), 0);
                for (expected, label) in [(1u32, "NOTES"), (2, "CC"), (3, "OTHER"), (0, "ALL")] {
                    let button = harness
                        .find_button_by_action("midi.monitor_filter")
                        .expect("filter button must paint");
                    assert!(harness.click_button(button).unwrap());
                    harness.refresh().unwrap();
                    assert_eq!(harness.app().midi_monitor_filter.get(), expected);
                    assert_eq!(
                        harness.app().midi_status.get(),
                        format!("MIDI MONITOR FILTER: {label}")
                    );
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
