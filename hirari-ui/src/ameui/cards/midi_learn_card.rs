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
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
