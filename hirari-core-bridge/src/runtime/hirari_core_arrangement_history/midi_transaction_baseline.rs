pub(crate) type MidiTransactionBaseline = (
    u32,
    Vec<MidiNoteContract>,
    HashMap<(u32, u32, u8, u64), u16>,
);

/// Captures authoring state lazily for any native transaction that contains a
/// MIDI mutation. Operation-name allowlists cannot cover future or plugin-driven
/// transaction names, and the baseline must predate the first native publish.
pub(crate) fn ensure_midi_transaction_baseline(
    engine: &crate::AudioEngine,
    pending: &mut Option<MidiTransactionBaseline>,
    notes: &[MidiNoteContract],
    rates: &HashMap<(u32, u32, u8, u64), u16>,
) {
    if pending.is_none() && engine.is_undo_transaction_active() {
        *pending = Some((engine.get_undo_count(), notes.to_vec(), rates.clone()));
    }
}include!("apply_native_history_with_midi_authoring.rs");
include!("reset_midi_authoring_transaction.rs");
include!("redo_diagnostic_json.rs");
include!("execute_auto_mixing_diagnostic_json.rs");


#[cfg(test)]
mod abort_poison_tests {
    use crate::engine_edit_ext::TrackEditExt;

    /// Abort must roll the native transaction back even when the scheduled
    /// notes mutex is poisoned: the gate-held native abort runs before any
    /// authoring lock, and the restore recovers the poisoned guard.
    #[test]
    fn abort_with_poisoned_scheduled_notes_still_aborts_and_restores() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.replace_midi_note_contracts(
            vec![crate::project_contracts::MidiNoteContract {
                track_id: 1,
                region_id: 0,
                pitch: 60,
                midi_channel: 0,
                articulation: 0,
                velocity: 100,
                start_sample: 0,
                length_samples: 480,
                lyric: "base".to_owned(),
                phoneme: String::new(),
                pitch_curve_cents: Vec::new(),
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id: 0,
                voice: 0,
                grace: false,
                stem_up: None,
                fermata: false,
                volta: 0,
                slur_start: false,
                slur_end: false,
                hairpin: 0,
                breath: false,
                ottava: 0,
                ornament: 0,
                arpeggio: false,
                tremolo: 0,
                gliss_start: false,
                gliss_end: false,
                cue: false,
                harmonic: false,
                fingering: 0,
                let_ring: false,
                slash_head: false,
                string_number: 0,
                parenthesized: false,
                note_expression: Vec::new(),
            
                muted: false,}],
            false
        ));
        core.begin_undo_transaction("Edit MIDI Notes");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());
        assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));

        // Poison the scheduled-notes mutex by panicking while holding it.
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core.scheduled_midi_notes.lock().expect("notes lock");
            panic!("poison scheduled_midi_notes for abort test");
        }));
        assert!(poisoned.is_err());

        assert!(core.abort_undo_transaction());
        assert!(!core.engine_opt().unwrap().is_undo_transaction_active());
        // The authoring baseline was restored through the recovered guard
        // and taken, even though the mutex remains poisoned (std poison is
        // sticky: into_inner recovers the data, not the flag).
        let restored = core
            .scheduled_midi_notes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].lyric, "base");
        drop(restored);
        assert!(
            core.midi_note_transaction_before
                .lock()
                .expect("pending lock")
                .is_none()
        );

        // The next transaction begins and ends normally. (A MIDI-metadata
        // transaction would still refuse its Ok-pattern scheduled lock
        // while the sticky poison flag stands, so this cycle uses a plain
        // transaction name that goes straight to the native manager.)
        core.begin_undo_transaction("Trim Selected Clips");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());
        assert!(core.end_undo_transaction());
    }
}

#[cfg(test)]
mod undo_history_tests {
    /// One named transaction wrapping a tempo change: the transaction
    /// name becomes the history entry's name and the tempo is the
    /// observable marker a jump lands on.
    fn seed_named_tempo(core: &crate::HirariCore, name: &str, bpm: f32) {
        core.begin_undo_transaction(name);
        assert!(core.set_tempo(bpm), "seed tempo change for {name} must apply");
        assert!(
            core.end_undo_transaction(),
            "seed transaction {name} must commit one entry"
        );
    }

    fn history_json(core: &crate::HirariCore) -> serde_json::Value {
        serde_json::from_str(&core.undo_history_json()).expect("history JSON must parse")
    }

    fn entry_names(history: &serde_json::Value) -> Vec<String> {
        history["entries"]
            .as_array()
            .expect("entries array")
            .iter()
            .map(|entry| {
                entry["name"]
                    .as_str()
                    .expect("entry name")
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn history_json_lists_named_transactions_in_order_and_tracks_the_cursor() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let baseline = history_json(&core);
        assert_eq!(baseline["ok"], serde_json::json!(true));
        let baseline_entries = entry_names(&baseline);
        let baseline_undo = baseline["undo_depth"].as_u64().expect("baseline undo depth");

        seed_named_tempo(&core, "History Step Alpha", 91.0);
        seed_named_tempo(&core, "History Step Beta", 101.0);
        seed_named_tempo(&core, "History Step Gamma", 111.0);
        assert_eq!(core.get_tempo(), 111.0);

        let history = history_json(&core);
        let names = entry_names(&history);
        // The three seeded transactions land in order after whatever the
        // fresh core already held, with sequential indices.
        assert_eq!(
            &names[baseline_entries.len()..],
            ["History Step Alpha", "History Step Beta", "History Step Gamma"]
        );
        for (position, entry) in history["entries"].as_array().expect("entries").iter().enumerate() {
            assert_eq!(
                entry["index"].as_u64().expect("entry index"),
                position as u64,
                "indices must be sequential in listing order"
            );
        }
        assert_eq!(
            history["undo_depth"].as_u64().expect("undo depth"),
            baseline_undo + 3
        );
        assert_eq!(history["redo_depth"].as_u64().expect("redo depth"), 0);
        assert_eq!(
            history["current_index"].as_i64().expect("current index"),
            history["undo_depth"].as_i64().expect("undo depth") - 1
        );
        assert_eq!(history["transaction_active"], serde_json::json!(false));
        // Transaction entries store no timestamp of their own: the field
        // is absent, never borrowed from a member action.
        for entry in &history["entries"].as_array().expect("entries")[baseline_entries.len()..] {
            assert!(entry.get("timestamp_ms").is_none(), "transaction entry {entry}");
        }
        assert_eq!(core.undo_top_name(), "History Step Gamma");
        assert_eq!(core.redo_top_name(), "");

        // The listing is a pure read: repeating it changes nothing.
        assert_eq!(history_json(&core), history);
        assert_eq!(core.undo_depth() as u64, history["undo_depth"].as_u64().unwrap());
        assert_eq!(core.get_tempo(), 111.0);

        // One undo moves the cursor back one step; Gamma becomes the
        // redoable future entry listed right after the cursor.
        core.undo();
        assert_eq!(core.get_tempo(), 101.0);
        assert_eq!(core.undo_top_name(), "History Step Beta");
        assert_eq!(core.redo_top_name(), "History Step Gamma");
        let history = history_json(&core);
        assert_eq!(
            history["current_index"].as_i64().expect("current index"),
            history["undo_depth"].as_i64().expect("undo depth") - 1
        );
        assert_eq!(history["redo_depth"].as_u64().expect("redo depth"), 1);
        let current = history["current_index"].as_u64().expect("current index") as usize;
        let entries = history["entries"].as_array().expect("entries");
        assert_eq!(entries[current + 1]["name"], "History Step Gamma");
        assert_eq!(entry_names(&history), names, "undo must not rewrite the listing");

        core.redo();
        assert_eq!(core.get_tempo(), 111.0);
        assert_eq!(core.undo_top_name(), "History Step Gamma");
        assert_eq!(core.redo_top_name(), "");
    }

    #[test]
    fn history_json_reports_timestamp_only_for_standalone_actions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        // A bare tempo change is one standalone action ("Set Tempo")
        // recorded outside any transaction, so its entry carries the
        // timestamp the stack actually stored.
        assert!(core.set_tempo(97.0));
        let history = history_json(&core);
        let last = history["entries"]
            .as_array()
            .expect("entries")
            .last()
            .expect("the standalone action must list");
        assert_eq!(last["name"], "Set Tempo");
        assert!(
            last["timestamp_ms"].as_u64().is_some(),
            "standalone action must carry its stored timestamp_ms, got {last}"
        );
        assert_eq!(core.undo_top_name(), "Set Tempo");
    }
}
