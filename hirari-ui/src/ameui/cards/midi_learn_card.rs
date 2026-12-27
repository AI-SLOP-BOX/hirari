//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Parse the engine's persisted MIDI-learn bindings. The card has no
/// mirrored app state for this list (the app struct is outside this
/// file), so the view re-reads the engine JSON on every paint — the
/// same live-from-core read the VCA rack's add button uses — which
/// also makes the list refresh on poll/open for free.
fn midi_learn_bindings(json: &str) -> Vec<MidiLearnMappingContract> {
    serde_json::from_str(json).unwrap_or_default()
}

const MIDI_MONITOR_VISIBLE_ROWS: usize = 8;
const MIDI_MONITOR_SCAN_ROWS: usize = 64;

fn midi_monitor_filter_label(filter: u32) -> &'static str {
    match filter {
        1 => "NOTES",
        2 => "CC",
        3 => "OTHER",
        _ => "ALL",
    }
}

fn midi_monitor_row_matches_filter(status: u8, filter: u32) -> bool {
    match filter {
        1 => matches!(status & 0xf0, 0x80 | 0x90 | 0xa0),
        2 => status & 0xf0 == 0xb0,
        3 => matches!(status & 0xf0, 0xc0 | 0xd0 | 0xe0),
        _ => true,
    }
}

fn midi_monitor_rows(json: &str) -> Vec<(u64, u8, u8, u8)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(rows) = value.get("events").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            Some((
                row.get("timestamp")?.as_u64()?,
                row.get("status")?.as_u64()? as u8,
                row.get("data1")?.as_u64()? as u8,
                row.get("data2")?.as_u64()? as u8,
            ))
        })
        .collect()
}

fn midi_monitor_event_label(timestamp: u64, status: u8, data1: u8, data2: u8) -> String {
    let channel = (status & 0x0f) + 1;
    let message = match status & 0xf0 {
        0x80 => format!("CH{channel} NOTE OFF {data1} VEL {data2}"),
        0x90 if data2 == 0 => format!("CH{channel} NOTE OFF {data1}"),
        0x90 => format!("CH{channel} NOTE ON {data1} VEL {data2}"),
        0xa0 => format!("CH{channel} POLY PRESSURE {data1} {data2}"),
        0xb0 => format!("CH{channel} CC {data1} {data2}"),
        0xc0 => format!("CH{channel} PROGRAM {data1}"),
        0xd0 => format!("CH{channel} PRESSURE {data1}"),
        0xe0 => format!("CH{channel} PITCH BEND {data1} {data2}"),
        _ => format!("0x{status:02X} {data1} {data2}"),
    };
    format!("{timestamp} · {message}")
}

fn midi_learn_binding_label(mapping: &MidiLearnMappingContract) -> String {
    format!(
        "CH {} · CC {} → {} · {}",
        u16::from(mapping.channel) + 1,
        mapping.controller,
        mapping.target_instance_id,
        mapping.target_parameter_id,
    )
}

impl HirariAmeApp {
    pub(crate) fn midi_learn_card_view(&self) -> View {
        // MIDI LEARN card (MIDI Learn page): ARM MACRO 1-8 to bind the next
        // CoreMIDI CC to the engine macro, and INSERT RECENT MIDI to drop the
        // last 30 s of buffered Note On/Off onto the selected MIDI/Instrument
        // track. The poll feeds the retrospective buffer; INSERT runs in the
        // poll so undo/refresh happen in one place.
        let armed = self.midi_armed_macro.get();
        let mut midi_arm_buttons: Vec<View> = Vec::new();
        for macro_index in 1..=8u32 {
            let armed_state = self.midi_armed_macro.clone();
            let label = if armed == macro_index {
                format!("M{macro_index} ARMED")
            } else {
                format!("MACRO {macro_index}")
            };
            let arm_core = self.core.clone();
            let arm_status = self.midi_status.clone();
            let arm_button = ButtonView::new(label)
                .action_id(format!("midi.arm.{macro_index}"))
                .secondary()
                .on_press(move |_| {
                    // Missing engine (init-failed run): the poll that
                    // learns the binding never runs without a core, so
                    // report like a refusal instead of painting ARMED
                    // over a dead path; the local arm does not move.
                    if arm_core.is_none() {
                        arm_status.set("MIDI LEARN ARM FAILED".to_owned());
                        return;
                    }
                    let next = if armed_state.get() == macro_index {
                        0
                    } else {
                        macro_index
                    };
                    armed_state.set(next);
                });
            midi_arm_buttons.push(arm_button.into());
        }
        let piano_track_id = self.piano_track.get();
        let piano_track_kind = self
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == piano_track_id)
            .map(|track| track.kind)
            .unwrap_or_default();
        let is_midi_target = matches!(piano_track_kind.as_str(), "Midi" | "MIDI" | "Instrument");
        let insert_pending = self.midi_insert_pending.clone();
        let insert_status = self.midi_status.clone();
        let insert_core = self.core.clone();
        let insert_button = ButtonView::new("INSERT RECENT MIDI")
            .action_id("midi.insert_recent")
            .secondary()
            .on_press(move |_| {
                // Missing engine: the poll that drains the insert
                // never runs without a core, so report instead of
                // queueing a request nobody will ever consume.
                if insert_core.is_none() {
                    insert_status.set("INSERT RECENT MIDI FAILED".to_owned());
                    return;
                }
                if is_midi_target {
                    *insert_pending.borrow_mut() = Some(piano_track_id);
                } else {
                    insert_status
                        .set("RECENT MIDI NEEDS A MIDI OR INSTRUMENT TRACK SELECTED".to_owned());
                }
            });
        // Existing bindings (arm→bind creates them in the poll; this
        // list is the only place they can be seen or removed). Each
        // row re-reads the engine JSON at paint time, and UNBIND goes
        // through engine_checked: a refused removal reports and
        // leaves the engine (and therefore the next paint) unchanged.
        let bindings = self
            .core
            .as_ref()
            .map(|core| midi_learn_bindings(&core.midi_learn_mappings_json()))
            .unwrap_or_default();
        let mut binding_rows: Vec<View> = Vec::new();
        if bindings.is_empty() {
            binding_rows.push(View::Caption(
                "No MIDI learn bindings — arm a macro and move a CC to create one.".to_owned(),
            ));
        } else {
            for mapping in &bindings {
                let label = midi_learn_binding_label(mapping);
                let unbind_core = self.core.clone();
                let unbind_feedback = self.transport_feedback.clone();
                let unbind_status = self.midi_status.clone();
                let unbind_label = label.clone();
                let unbind_mapping_id = mapping.mapping_id.clone();
                let unbind_button = ButtonView::new("UNBIND")
                    .action_id(format!("midi.unbind.{unbind_mapping_id}"))
                    .secondary()
                    .on_press(move |_| {
                        let Some(core) = &unbind_core else { return };
                        let report = unbind_feedback.clone();
                        if engine_checked(
                            core.remove_midi_learn_mapping(&unbind_mapping_id),
                            "Unbind MIDI mapping",
                            move |msg| report.set(Some(msg)),
                        ) {
                            unbind_status.set(format!("UNBOUND {unbind_label}"));
                        }
                    });
                binding_rows.push(View::HStack(vec![
                    View::Caption(label),
                    View::Spacer,
                    unbind_button.into(),
                ]));
            }
        }
        let mut midi_learn_views: Vec<View> = vec![
            icon("midi"),
            View::Text("MIDI LEARN".to_owned()),
            View::HStack(midi_arm_buttons),
            View::HStack(vec![insert_button.into()]),
        ];
        midi_learn_views.extend(binding_rows);
        midi_learn_views.push(View::Caption(self.midi_status.get()));
        midi_learn_views.push(View::Caption(
            "Arm a macro then move any CC control. INSERT RECENT MIDI drops the last 30 s of held Note On/Off onto the selected track (also inside LOOP ranges)."
                .to_owned(),
        ));
        // MIDI MONITOR (Cubase-style input monitor): reads the core's
        // bounded event log live at paint time, so polled host input
        // recorded by `poll_midi_input_json` shows up without card
        // state of its own. FILTER cycles ALL/NOTES/CC/OTHER over the
        // recent scan window; CLEAR empties the core log.
        let filter = self.midi_monitor_filter.get();
        let captured = self
            .core
            .as_ref()
            .map(|core| midi_monitor_rows(&core.midi_monitor_json(MIDI_MONITOR_SCAN_ROWS)))
            .unwrap_or_default();
        let captured_total = captured.len();
        let mut filtered: Vec<(u64, u8, u8, u8)> = captured
            .into_iter()
            .filter(|row| midi_monitor_row_matches_filter(row.1, filter))
            .collect();
        if filtered.len() > MIDI_MONITOR_VISIBLE_ROWS {
            filtered.drain(..filtered.len() - MIDI_MONITOR_VISIBLE_ROWS);
        }
        let monitor_filter_state = self.midi_monitor_filter.clone();
        let monitor_filter_status = self.midi_status.clone();
        let monitor_filter_button = ButtonView::new(format!(
            "FILTER: {}",
            midi_monitor_filter_label(filter)
        ))
            .action_id("midi.monitor_filter")
            .secondary()
            .tooltip("Cycle MIDI monitor filter: all, notes, CC, other")
            .on_press(move |_| {
                let next = (monitor_filter_state.get() + 1) % 4;
                monitor_filter_state.set(next);
                monitor_filter_status
                    .set(format!("MIDI MONITOR FILTER: {}", midi_monitor_filter_label(next)));
            });
        let monitor_capturing = self
            .core
            .as_ref()
            .map(|core| core.midi_monitor_capture_enabled())
            .unwrap_or(false);
        let monitor_capture_core = self.core.clone();
        let monitor_capture_status = self.midi_status.clone();
        let monitor_capture_button = ButtonView::new(format!(
            "CAPTURE: {}",
            if monitor_capturing { "ON" } else { "OFF" }
        ))
        .action_id("midi.monitor_capture")
        .secondary()
        .tooltip("Pause or resume recording new MIDI monitor events")
        .on_press(move |_| {
            let Some(core) = &monitor_capture_core else {
                monitor_capture_status.set("MIDI MONITOR CAPTURE FAILED".to_owned());
                return;
            };
            let next = !core.midi_monitor_capture_enabled();
            core.set_midi_monitor_capture(next);
            monitor_capture_status.set(format!(
                "MIDI MONITOR CAPTURE {}",
                if next { "ON" } else { "OFF" }
            ));
        });
        let monitor_export_core = self.core.clone();
        let monitor_export_pending = self.pending_midi_monitor_export.clone();
        let monitor_export_dialog_open = self.save_dialog_open.clone();
        let monitor_export_status = self.midi_status.clone();
        let monitor_export_button = ButtonView::new("EXPORT CSV")
            .action_id("midi.monitor_export_csv")
            .secondary()
            .tooltip("Export the captured MIDI monitor events to a CSV file")
            .on_press(move |_| {
                if monitor_export_core.is_none() {
                    monitor_export_status.set("MIDI MONITOR EXPORT FAILED".to_owned());
                    return;
                }
                if monitor_export_dialog_open.get() || dialog_slot_pending(&monitor_export_pending) {
                    monitor_export_status
                        .set("MIDI MONITOR EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("midi-monitor.csv")
                    .add_filter("CSV", &["csv"]);
                store_dialog_handle(&monitor_export_pending, dialog.save_file_handle());
            });
        let monitor_core = self.core.clone();
        let monitor_status = self.midi_status.clone();
        let monitor_clear = ButtonView::new("CLEAR MONITOR")
            .action_id("midi.monitor_clear")
            .secondary()
            .tooltip("Clear the captured MIDI monitor events")
            .on_press(move |_| {
                let Some(core) = &monitor_core else {
                    monitor_status.set("MIDI MONITOR CLEAR FAILED".to_owned());
                    return;
                };
                core.clear_midi_monitor();
                monitor_status.set("MIDI MONITOR CLEARED".to_owned());
            });
        let mut monitor_views: Vec<View> = vec![View::HStack(vec![
            View::Text("MIDI MONITOR".to_owned()),
            View::Spacer,
            monitor_filter_button.into(),
            monitor_capture_button.into(),
            monitor_export_button.into(),
            monitor_clear.into(),
        ])];
        if filtered.is_empty() {
            if captured_total == 0 {
                monitor_views.push(View::Caption("No MIDI events captured yet.".to_owned()));
            } else {
                monitor_views.push(View::Caption(format!(
                    "No {} events in the last {} captured.",
                    midi_monitor_filter_label(filter),
                    captured_total
                )));
            }
        } else {
            for (timestamp, status, data1, data2) in filtered {
                monitor_views.push(View::Caption(midi_monitor_event_label(
                    timestamp, status, data1, data2,
                )));
            }
        }
        midi_learn_views.extend(monitor_views);
        let midi_learn_card = View::Card(midi_learn_views);

        midi_learn_card
    }
}

#[cfg(test)]
mod tests {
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

                let capture = harness
                    .find_button_by_action("midi.monitor_capture")
                    .expect("CAPTURE button must paint without a core");
                let _ = harness.click_button(capture);
                assert_eq!(
                    harness.app().midi_status.get(),
                    "MIDI MONITOR CAPTURE FAILED",
                    "toggling capture without a core must report on the card status"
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
                let _ = std::fs::remove_dir_all(&dir);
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
}
