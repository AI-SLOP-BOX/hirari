//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

impl HirariAmeApp {
    /// Refresh the persisted track-stack view once per tune; the engine
    /// owns the truth, so any local toggles are re-read from JSON.
    pub(in crate::ameui) fn poll_track_stacks(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        let persisted = core.track_stacks_json();
        let stacks = parse_track_stacks(&persisted);
        let selected = self.stack_selected_id.get();
        match stacks.iter().find(|stack| stack.id == selected) {
            Some(stack) => {
                self.stack_gain.set(stack.master_gain.clamp(0.0, 2.0));
                self.stack_collapsed.set(stack.collapsed);
                self.stack_muted.set(stack.muted);
                self.stack_solo.set(stack.solo);
                self.stack_name.set(stack.name.clone());
            }
            None => {
                if selected != 0 {
                    self.stack_selected_id.set(0);
                    self.stack_gain.set(1.0);
                    self.stack_collapsed.set(false);
                    self.stack_muted.set(false);
                    self.stack_solo.set(false);
                    self.stack_name.set(String::new());
                }
            }
        }
    }

    /// MIDI LEARN poll. Runs while the MIDI LEARN panel is open: starts
    /// CoreMIDI on entry, drains input packets, pushes Note On/Off events
    /// into the 30-second retrospective buffer, binds an armed macro to the
    /// next CC message seen, and mirrors the last event into the status.
    pub(in crate::ameui) fn poll_midi_learn(&mut self, core: &HirariCore) {
        if !self.midi_input_started {
            if !core.start_midi_input() {
                self.midi_status.set("MIDI INPUT UNAVAILABLE".to_owned());
                return;
            }
            self.midi_input_started = true;
            self.midi_status
                .set("MIDI INPUT READY · ARM A MACRO THEN MOVE A CC".to_owned());
        }
        // A retrospective insert was requested by the card; perform it here so
        // this borrows `self` freely.
        if let Some(track_id) = self.midi_insert_pending.borrow_mut().take() {
            // Like the MIDI/MusicXML/OpenUTAU import drains in
            // `poll_project_dialogs`, a locked arrange refuses the queued
            // insert at drain time: the request is consumed (already taken)
            // and reported on the card status the INSERT button answers to
            // plus the shared transport feedback, instead of writing notes
            // while locked. The retrospective buffer is kept, so an unlock
            // followed by a fresh INSERT press inside the 30 s window can
            // still land the same notes.
            if self.arrange_locked.get() {
                self.midi_status.set("Arrange is locked".to_owned());
                self.set_transport_feedback("Arrange is locked".to_owned());
            } else {
                let is_midi = self.tracks.get().iter().any(|track| {
                    track.id == track_id
                        && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
                });
                match midi_learn::insert_retrospective_notes(
                    track_id,
                    &self.midi_retrospective,
                    core,
                    is_midi,
                ) {
                    Ok(count) => {
                        self.midi_retrospective.borrow_mut().clear();
                        self.midi_status
                            .set(format!("INSERTED {count} NOTES · UNDO AVAILABLE"));
                        self.refresh_arrange_state(core);
                    }
                    Err(message) => {
                        self.midi_status.set(message);
                        if is_midi {
                            self.midi_retrospective.borrow_mut().clear();
                        }
                    }
                }
            }
        }
        for packet in
            serde_json::from_str::<Vec<midi_learn::InputPacket>>(&core.poll_midi_input_json())
                .unwrap_or_default()
        {
            let device_id = format!("coremidi:{}:input", packet.source_unique_id);
            let running_status = self
                .midi_running_status
                .entry(packet.source_unique_id)
                .or_default();
            for message in midi_learn::decode_midi_messages(&packet.data_hex, running_status) {
                let event_host_time = if packet.host_time == 0 {
                    core.midi_host_time_now()
                } else {
                    packet.host_time
                };
                if matches!(
                    message,
                    midi_learn::MidiMessage::NoteOn { .. }
                        | midi_learn::MidiMessage::NoteOff { .. }
                ) {
                    let sample_rate = core.get_sample_rate().max(1.0);
                    let mut buffer = self.midi_retrospective.borrow_mut();
                    buffer.push_back(midi_learn::BufferedMidiEvent {
                        source_id: packet.source_unique_id,
                        host_time: event_host_time,
                        message,
                    });
                    while buffer.len() > midi_learn::MAX_RETROSPECTIVE_MIDI_EVENTS {
                        buffer.pop_front();
                    }
                    while buffer.front().is_some_and(|event| {
                        core.midi_host_time_delta_samples(
                            event.host_time,
                            event_host_time,
                            sample_rate,
                        ) > sample_rate as u64 * midi_learn::RETROSPECTIVE_MIDI_SECONDS
                    }) {
                        buffer.pop_front();
                    }
                }
                let midi_learn::MidiMessage::ControlChange {
                    channel,
                    controller,
                    value,
                } = message
                else {
                    continue;
                };
                let armed = self.midi_armed_macro.get();
                let learned = if armed > 0 {
                    let macro_index = armed - 1;
                    let mapping = MidiLearnMappingContract {
                        mapping_id: format!(
                            "midi:{}:{}:{}:macro:{}",
                            packet.source_unique_id, channel, controller, macro_index
                        ),
                        device_id: device_id.clone(),
                        channel,
                        controller: controller as u16,
                        target_instance_id: format!("macro:{macro_index}"),
                        target_parameter_id: "value".to_owned(),
                        min: 0.0,
                        max: 1.0,
                        curve: 0.0,
                        pickup: false,
                        macro_group: None,
                    };
                    match core.add_midi_learn_mapping(mapping) {
                        Ok(()) => {
                            self.midi_armed_macro.set(0);
                            Some(macro_index)
                        }
                        Err(error) => {
                            self.midi_status.set(format!("MIDI LEARN FAILED: {error}"));
                            None
                        }
                    }
                } else {
                    None
                };
                if learned.is_some() {
                    self.refresh_arrange_state(core);
                }
                core.handle_midi_cc_from_device(&device_id, channel, controller, value);
                self.midi_status.set(match learned {
                    Some(macro_index) => format!(
                        "LEARNED CH {} · CC {} → MACRO {}",
                        channel + 1,
                        controller,
                        macro_index + 1
                    ),
                    None => format!("MIDI CH {} · CC {} = {}", channel + 1, controller, value),
                });
            }
        }
    }

    pub(in crate::ameui) fn stop_midi_learn(&mut self, core: &HirariCore) {
        if self.midi_input_started {
            core.stop_midi_input();
            self.midi_input_started = false;
        }
        self.midi_armed_macro.set(0);
        self.midi_retrospective.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Retrospective-insert drain parity with the import drains: while
    /// the arrange is locked the queued INSERT RECENT MIDI request is
    /// consumed and refused with feedback instead of writing notes,
    /// and the buffered events survive for an unlocked retry.
    #[test]
    fn retrospective_insert_refuses_while_arrange_is_locked() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        // Skip the CoreMIDI start at the poll head: headless has no
        // device, and this test drives the insert drain directly.
        app.midi_input_started = true;

        // One complete note at the current host time: both events sit
        // inside the 30 s retrospective window whenever the drain runs.
        let now = core.midi_host_time_now();
        app.midi_retrospective.borrow_mut().extend([
            crate::ameui::midi_learn::BufferedMidiEvent {
                source_id: 999,
                host_time: now,
                message: crate::ameui::midi_learn::MidiMessage::NoteOn {
                    channel: 0,
                    pitch: 60,
                    velocity: 100,
                },
            },
            crate::ameui::midi_learn::BufferedMidiEvent {
                source_id: 999,
                host_time: now,
                message: crate::ameui::midi_learn::MidiMessage::NoteOff {
                    channel: 0,
                    pitch: 60,
                },
            },
        ]);
        let notes_before = core.midi_notes_json();
        let note_count = |json: &str| {
            serde_json::from_str::<serde_json::Value>(json)
                .expect("notes JSON must parse")
                .as_array()
                .expect("notes must be a list")
                .len()
        };
        let queue_insert = |app: &HirariAmeApp| {
            *app.midi_insert_pending.borrow_mut() = Some(track);
        };

        app.arrange_locked.set(true);
        queue_insert(&app);
        app.poll_midi_learn(&core);
        assert_eq!(app.midi_status.get(), "Arrange is locked");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert!(
            app.midi_insert_pending.borrow().is_none(),
            "the queued insert is consumed on the refused drain"
        );
        assert_eq!(
            core.midi_notes_json(),
            notes_before,
            "a locked insert must not write notes"
        );
        assert_eq!(
            app.midi_retrospective.borrow().len(),
            2,
            "the refused drain keeps the buffered events for a retry"
        );

        // Unlocked, the same buffered note inserts as before.
        app.arrange_locked.set(false);
        queue_insert(&app);
        app.poll_midi_learn(&core);
        assert_eq!(
            app.midi_status.get(),
            "INSERTED 1 NOTES · UNDO AVAILABLE",
            "unlocked insert must land the buffered note"
        );
        assert_eq!(
            note_count(&core.midi_notes_json()),
            note_count(&notes_before) + 1,
            "the unlocked insert must add exactly the buffered note"
        );
    }
}
