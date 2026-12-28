/// Cubase-style MIDI Logical Editor execution over a track's note
/// contracts. Uses the pure `midi_logical_editor` preset primitives and
/// publishes through the canonical single-undo note contract path.
impl HirariCore {
    /// Execute a `LogicalEditorPresetPro` JSON preset against every note
    /// of `track_id`, in one undo step. Note events map to
    /// pitch (`main_value`), velocity (`secondary_value`), start
    /// (`position`), length (`length`), channel and mute; all other note
    /// metadata is preserved for surviving notes. Returns a JSON report
    /// `{ok, matched, changed}` or `{ok:false, code, message?}`; a failed
    /// preset validation or apply records no undo.
    pub fn execute_midi_logical_editor_json(&self, track_id: u32, preset_json: &str) -> String {
        if track_id == 0 || self.track_midi_modifier_values(track_id).is_none() {
            return serde_json::json!({
                "ok": false,
                "code": "no_track",
                "track_id": track_id,
            })
            .to_string();
        }
        let preset: crate::midi_logical_editor::LogicalEditorPresetPro =
            match serde_json::from_str(preset_json) {
                Ok(preset) => preset,
                Err(_) => {
                    return serde_json::json!({"ok": false, "code": "invalid_preset"}).to_string()
                }
            };
        if let Err(message) = preset.validate() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_preset",
                "message": message,
            })
            .to_string();
        }
        let report = std::cell::RefCell::new(None::<(usize, usize)>);
        let failure = std::cell::RefCell::new(None::<String>);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let originals: Vec<crate::project_contracts::MidiNoteContract> = notes
                .iter()
                .filter(|note| note.track_id == track_id)
                .cloned()
                .collect();
            let mut events: Vec<crate::midi_logical_editor::LogicalMidiEvent> = originals
                .iter()
                .enumerate()
                .map(|(index, note)| crate::midi_logical_editor::LogicalMidiEvent {
                    id: index as u64 + 1,
                    kind: crate::midi_logical_editor::LogicalEventKind::Note,
                    channel: note.midi_channel.min(15),
                    position: note.start_sample,
                    length: note.length_samples,
                    main_value: i32::from(note.pitch),
                    secondary_value: i32::from(note.velocity),
                    selected: false,
                    muted: note.muted,
                    note_expression: Vec::new(),
                })
                .collect();
            let outcome = match preset.apply(&mut events) {
                Ok(report) => report,
                Err(message) => {
                    *failure.borrow_mut() = Some(message);
                    return false;
                }
            };
            let mut rebuilt: Vec<crate::project_contracts::MidiNoteContract> =
                Vec::with_capacity(events.len());
            for event in &events {
                let in_range = event.id >= 1 && event.id <= originals.len() as u64;
                let mut note = if in_range {
                    originals[(event.id - 1) as usize].clone()
                } else {
                    match serde_json::from_value::<crate::project_contracts::MidiNoteContract>(
                        serde_json::json!({
                            "track_id": track_id,
                            "pitch": event.main_value,
                            "velocity": event.secondary_value,
                            "start_sample": event.position,
                            "length_samples": event.length,
                            "midi_channel": event.channel,
                        }),
                    ) {
                        Ok(note) => note,
                        Err(_) => return false,
                    }
                };
                note.pitch = event.main_value.clamp(0, 127) as u8;
                note.velocity = event.secondary_value.clamp(1, 127) as u8;
                note.start_sample = event.position;
                note.length_samples = event.length.max(1);
                note.midi_channel = event.channel;
                note.muted = event.muted;
                rebuilt.push(note);
            }
            notes.retain(|note| note.track_id != track_id);
            notes.extend(rebuilt);
            *report.borrow_mut() = Some((outcome.matched, outcome.changed));
            true
        });
        if !applied {
            let message = failure
                .borrow()
                .clone()
                .unwrap_or_else(|| "logical editor could not publish".to_owned());
            return serde_json::json!({
                "ok": false,
                "code": "logical_apply_failed",
                "message": message,
            })
            .to_string();
        }
        let (matched, changed) = report.borrow().unwrap_or((0, 0));
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "matched": matched,
            "changed": changed,
        })
        .to_string()
    }
}
