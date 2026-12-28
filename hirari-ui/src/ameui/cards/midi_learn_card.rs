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

const MIDI_MONITOR_SCAN_ROWS_PER_VISIBLE: usize = 8;
const MIDI_MONITOR_SCAN_ROWS_MAX: usize = 256;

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
            .content(ame_kit::button_glyph(View::HStack(vec![
                icons::sized_icon("import", 14),
                View::Text("INSERT RECENT MIDI".to_owned()).font_size(11),
            ])))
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
            binding_rows.push(readable_caption(
                "No MIDI learn bindings — arm a macro and move a CC to create one.",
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
        let unbind_all_core = self.core.clone();
        let unbind_all_status = self.midi_status.clone();
        let unbind_all_button = ButtonView::new("UNBIND ALL")
            .action_id("midi.unbind_all")
            .secondary()
            .tooltip("Remove every MIDI learn binding")
            .on_press(move |_| {
                let Some(core) = &unbind_all_core else {
                    unbind_all_status.set("UNBIND ALL FAILED".to_owned());
                    return;
                };
                let removed = core.clear_midi_learn_mappings();
                if removed == 0 {
                    unbind_all_status.set("NO MIDI BINDINGS TO UNBIND".to_owned());
                } else {
                    unbind_all_status.set(format!("UNBOUND {removed} MAPPINGS"));
                }
            });
        let mut midi_learn_views: Vec<View> = vec![
            View::HStack(vec![
                icon("midi"),
                View::Text("MIDI LEARN".to_owned())
                    .font_size(13)
                    .weight(ame_ui::view::TextWeight::Bold),
                View::Spacer,
                View::Caption("ARM A MACRO · MOVE A CC".to_owned()),
            ]),
            View::Wrap {
                item_spacing: 6,
                line_spacing: 6,
                children: midi_arm_buttons,
            },
            View::HStack(vec![
                insert_button.into(),
                unbind_all_button.into(),
                View::Spacer,
            ]),
        ];
        midi_learn_views.extend(binding_rows);
        midi_learn_views.push(View::Caption(self.midi_status.get()));
        midi_learn_views.push(readable_caption(
            "Arm a macro then move any CC control. INSERT RECENT MIDI drops the last 30 s of held Note On/Off onto the selected track (inside LOOP ranges too).",
        ));
        // MIDI MONITOR (Cubase-style input monitor): reads the core's
        // bounded event log live at paint time, so polled host input
        // recorded by `poll_midi_input_json` shows up without card
        // state of its own. FILTER cycles ALL/NOTES/CC/OTHER over the
        // recent scan window; CLEAR empties the core log.
        let filter = self.midi_monitor_filter.get();
        let visible_rows = match self.midi_monitor_rows.get() {
            16 => 16usize,
            32 => 32usize,
            _ => 8usize,
        };
        let scan_rows = (visible_rows * MIDI_MONITOR_SCAN_ROWS_PER_VISIBLE)
            .min(MIDI_MONITOR_SCAN_ROWS_MAX);
        let captured = self
            .core
            .as_ref()
            .map(|core| midi_monitor_rows(&core.midi_monitor_json(scan_rows)))
            .unwrap_or_default();
        let captured_total = captured.len();
        let mut filtered: Vec<(u64, u8, u8, u8)> = captured
            .into_iter()
            .filter(|row| midi_monitor_row_matches_filter(row.1, filter))
            .collect();
        if filtered.len() > visible_rows {
            filtered.drain(..filtered.len() - visible_rows);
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
            .content(
                View::HStack(vec![
                    icons::sized_icon("export", 14),
                    View::Text("CSV".to_owned()),
                ])
                .padding(7),
            )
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
        let monitor_export_json_core = self.core.clone();
        let monitor_export_json_pending = self.pending_midi_monitor_export.clone();
        let monitor_export_json_dialog_open = self.save_dialog_open.clone();
        let monitor_export_json_status = self.midi_status.clone();
        let monitor_export_json_button = ButtonView::new("EXPORT JSON")
            .action_id("midi.monitor_export_json")
            .secondary()
            .content(
                View::HStack(vec![
                    icons::sized_icon("export", 14),
                    View::Text("JSON".to_owned()),
                ])
                .padding(7),
            )
            .tooltip("Export the captured MIDI monitor events to a JSON file")
            .on_press(move |_| {
                if monitor_export_json_core.is_none() {
                    monitor_export_json_status.set("MIDI MONITOR EXPORT FAILED".to_owned());
                    return;
                }
                if monitor_export_json_dialog_open.get()
                    || dialog_slot_pending(&monitor_export_json_pending)
                {
                    monitor_export_json_status
                        .set("MIDI MONITOR EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("midi-monitor.json")
                    .add_filter("JSON", &["json"]);
                store_dialog_handle(
                    &monitor_export_json_pending,
                    dialog.save_file_handle(),
                );
            });
        let monitor_rows_state = self.midi_monitor_rows.clone();
        let monitor_rows_status = self.midi_status.clone();
        let monitor_rows_button = ButtonView::new(format!("ROWS: {visible_rows}"))
            .action_id("midi.monitor_rows")
            .secondary()
            .tooltip("Cycle how many MIDI monitor rows are shown: 8, 16 or 32")
            .on_press(move |_| {
                let next = match monitor_rows_state.get() {
                    8 => 16u32,
                    16 => 32u32,
                    _ => 8u32,
                };
                monitor_rows_state.set(next);
                monitor_rows_status.set(format!("MIDI MONITOR ROWS: {next}"));
            });
        let monitor_core = self.core.clone();
        let monitor_status = self.midi_status.clone();
        let monitor_clear = ButtonView::new("CLEAR MONITOR")
            .action_id("midi.monitor_clear")
            .secondary()
            .content(
                View::HStack(vec![
                    icons::sized_icon("delete", 14),
                    View::Text("CLEAR".to_owned()),
                ])
                .padding(7),
            )
            .tooltip("Clear the captured MIDI monitor events")
            .on_press(move |_| {
                let Some(core) = &monitor_core else {
                    monitor_status.set("MIDI MONITOR CLEAR FAILED".to_owned());
                    return;
                };
                core.clear_midi_monitor();
                monitor_status.set("MIDI MONITOR CLEARED".to_owned());
            });
        let monitor_header = View::HStack(vec![
            icon("oscilloscope"),
            View::Text("MIDI MONITOR".to_owned())
                .font_size(13)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            monitor_filter_button.into(),
            monitor_capture_button.into(),
            monitor_rows_button.into(),
            monitor_export_button.into(),
            monitor_export_json_button.into(),
            monitor_clear.into(),
        ]);
        let mut monitor_lines: Vec<View> = Vec::new();
        if filtered.is_empty() {
            if captured_total == 0 {
                monitor_lines.push(View::Caption("No MIDI events captured yet.".to_owned()));
            } else {
                monitor_lines.push(View::Caption(format!(
                    "No {} events in the last {} captured.",
                    midi_monitor_filter_label(filter),
                    captured_total
                )));
            }
        } else {
            for (timestamp, status, data1, data2) in filtered {
                monitor_lines.push(View::Caption(midi_monitor_event_label(
                    timestamp, status, data1, data2,
                )));
            }
        }
        let monitor_display = View::CardStyled {
            children: monitor_lines,
            padding: Some(10),
            spacing: Some(4),
            hover_color: Some("#0D1017".to_owned()),
            hover_border_color: Some("#FFFFFF1A".to_owned()),
            hover_duration_ms: Some(150),
            hover_easing: None,
            hover_elevation: Some(0.0),
            hover_strength: Some(0.0),
            hover_scale: None,
            background_color: Some("#0D1017".to_owned()),
            border_color: Some("#FFFFFF1A".to_owned()),
            radius: Some(10.0),
            border: Some(true),
            border_width: Some(1.0),
            corner_smoothing: Some(0.35),
            shadows: None,
        };
        midi_learn_views.push(ame_ui::view::Divider());
        midi_learn_views.push(monitor_header);
        midi_learn_views.push(monitor_display);
        let midi_learn_card = View::Card(midi_learn_views);

        midi_learn_card
    }
}

#[cfg(test)]
mod tests {
    include!("midi_learn_card/tests.rs");
}
