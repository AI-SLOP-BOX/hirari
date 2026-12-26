

// Round-34 P2-2 residual: the legacy-load and ARUA backup-restore
// success tails clear the marker/chord histories (mirroring the v2
// finalize tail), so an entry recorded against the previous
// project's tables cannot pop at native depth 0 and install the
// stale table into the loaded project. Failed loads/restores
// preserve the outgoing histories and tables: the tails never touch
// them and the clears run only on the success path (a poisoned
// clear refuses into the same rollback tail). The tables themselves
// are NOT restored on legacy success — the ARUA container carries
// no Rust marker/chord table (see
// `clear_marker_chord_comping_histories`), so they keep their pre-load
// contents; that residual gap is pinned here deliberately rather
// than papered over with invented document fields.
#[cfg(test)]
mod legacy_backup_marker_chord_history_tests {
    use super::ProjectLoadFailure;

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn no_cancel() -> std::sync::atomic::AtomicBool {
        std::sync::atomic::AtomicBool::new(false)
    }

    #[allow(clippy::type_complexity)]
    fn history_lens(
        core: &crate::HirariCore,
    ) -> (usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize)
    {
        (
            core.marker_history.lock().unwrap().len(),
            core.marker_redo_history.lock().unwrap().len(),
            core.chord_history.lock().unwrap().len(),
            core.chord_redo_history.lock().unwrap().len(),
            core.comping_history.lock().unwrap().len(),
            core.comping_redo_history.lock().unwrap().len(),
            core.key_event_history.lock().unwrap().len(),
            core.key_event_redo_history.lock().unwrap().len(),
            core.repeat_section_history.lock().unwrap().len(),
            core.repeat_section_redo_history.lock().unwrap().len(),
            core.drum_lane_history.lock().unwrap().len(),
            core.drum_lane_redo_history.lock().unwrap().len(),
        )
    }

    fn assert_histories_seeded(core: &crate::HirariCore) {
        let (
            markers,
            marker_redos,
            chords,
            chord_redos,
            compings,
            comping_redos,
            keys,
            key_redos,
            repeats,
            repeat_redos,
            drums,
            drum_redos,
        ) = history_lens(core);
        assert!(
            markers > 0
                && marker_redos > 0
                && chords > 0
                && chord_redos > 0
                && compings > 0
                && comping_redos > 0
                && keys > 0
                && key_redos > 0
                && repeats > 0
                && repeat_redos > 0
                && drums > 0
                && drum_redos > 0,
            "seed must leave every marker/chord/comping/key/repeat/drum history and \
             redo stack non-empty: markers={markers} marker_redos={marker_redos} \
             chords={chords} chord_redos={chord_redos} compings={compings} \
             comping_redos={comping_redos} keys={keys} key_redos={key_redos} \
             repeats={repeats} repeat_redos={repeat_redos} drums={drums} \
             drum_redos={drum_redos}"
        );
    }

    fn assert_histories_cleared(core: &crate::HirariCore) {
        assert_eq!(
            history_lens(core),
            (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0),
            "a successful legacy load/restore must clear marker+chord+comping+key+repeat+drum history and redo stacks"
        );
    }

    /// Records marker and chord history entries (and redo clones) —
    /// the project-A side of the audit trigger: drag a marker/chord,
    /// switch project, press Undo at native depth 0.
    fn seed_marker_and_chord_histories(core: &crate::HirariCore) {
        assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
        assert!(core.move_marker(7, 8.0, None));
        assert!(core.move_marker(7, 12.0, None));
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        assert!(core.move_chord_event(0, 480));
        assert!(core.move_chord_event(480, 960));
        let marker_entry = core
            .marker_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.marker_redo_history
            .lock()
            .unwrap()
            .push(marker_entry);
        let chord_entry = core.chord_history.lock().unwrap().last().unwrap().clone();
        core.chord_redo_history.lock().unwrap().push(chord_entry);
        assert!(core.set_key_signature_event(4.0, 2, false));
        assert!(core.upsert_repeat_section(1, 0.0, 8.0));
        assert!(core.set_drum_lane_name(36, "Custom Kick"));
        let key_entry = core
            .key_event_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.key_event_redo_history.lock().unwrap().push(key_entry);
        let repeat_entry = core
            .repeat_section_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.repeat_section_redo_history
            .lock()
            .unwrap()
            .push(repeat_entry);
        let drum_entry = core
            .drum_lane_history
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        core.drum_lane_redo_history.lock().unwrap().push(drum_entry);
        // Synthetic comping entry (default orchestrator both sides):
        // enough to prove the stack is seeded/cleared/preserved; the
        // entry shape matches CompingHistoryEntry exactly.
        let comping_entry = crate::CompingHistoryEntry {
            before: crate::comping::CompingOrchestrator::default(),
            after: crate::comping::CompingOrchestrator::default(),
            native_undo_depth: Some(0),
        };
        core.comping_history.lock().unwrap().push(comping_entry.clone());
        core.comping_redo_history.lock().unwrap().push(comping_entry);
        assert_histories_seeded(core);
    }

    fn cleanup(path: &str) {
        for candidate in [
            path.to_owned(),
            format!("{path}.bak.1"),
            format!("{path}.before-restore"),
            format!("{path}.comping.json"),
            format!("{path}.midi-events.json"),
            format!("{path}.comping.json.bak.1"),
            format!("{path}.midi-events.json.bak.1"),
        ] {
            let _ = std::fs::remove_file(candidate);
        }
    }

    #[test]
    fn legacy_load_success_clears_marker_and_chord_histories() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let path = temp_project_path("legacy-marker-chord-history");
        assert!(core.save_project_legacy_native(&path));
        assert_histories_seeded(&core);

        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );
        assert_histories_cleared(&core);

        // The audit trigger: Undo at native depth 0 must not pop a
        // stale entry and install project A's table into B. (The
        // tables keep their pre-load contents — the documented
        // legacy table gap — but Undo must not move them.)
        let markers = core.markers_json();
        let chords = core.chord_track_json();
        let comping = core.comping_snapshot_json();
        let keys = core.key_signature_events_json();
        let repeats = core.repeat_sections_json();
        let drums = core.drum_lane_names_json();
        core.undo();
        assert_eq!(core.markers_json(), markers);
        assert_eq!(core.chord_track_json(), chords);
        assert_eq!(
            core.comping_snapshot_json(),
            comping,
            "undo at native depth 0 must not install a stale comping snapshot"
        );
        assert_eq!(core.key_signature_events_json(), keys);
        assert_eq!(core.repeat_sections_json(), repeats);
        assert_eq!(core.drum_lane_names_json(), drums);
        cleanup(&path);
    }

    #[test]
    fn backup_restore_success_clears_marker_and_chord_histories() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let path = temp_project_path("backup-marker-chord-history");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        // Second save rotates the first into `.bak.1`.
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        assert_histories_seeded(&core);

        assert_eq!(
            core.restore_project_backup_cancellable(&path, 1, &no_cancel()),
            Ok(())
        );
        assert_histories_cleared(&core);

        let markers = core.markers_json();
        let chords = core.chord_track_json();
        let comping = core.comping_snapshot_json();
        let keys = core.key_signature_events_json();
        let repeats = core.repeat_sections_json();
        let drums = core.drum_lane_names_json();
        core.undo();
        assert_eq!(core.markers_json(), markers);
        assert_eq!(core.chord_track_json(), chords);
        assert_eq!(
            core.comping_snapshot_json(),
            comping,
            "undo at native depth 0 must not install a stale comping snapshot"
        );
        assert_eq!(core.key_signature_events_json(), keys);
        assert_eq!(core.repeat_sections_json(), repeats);
        assert_eq!(core.drum_lane_names_json(), drums);
        cleanup(&path);
    }

    // Mid-hydration failure (midi sidecar parses as JSON but not as
    // events): the rollback tail reloads the checkpoint. The
    // outgoing project's histories and tables must survive intact —
    // and still replay, since that project is still the open one.
    #[test]
    fn legacy_failed_load_preserves_marker_and_chord_histories_and_tables() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let lens_before = history_lens(&core);
        let markers_before = core.markers_json();
        let chords_before = core.chord_track_json();
        let path = temp_project_path("legacy-failed-marker-chord-history");
        assert!(core.save_project_legacy_native(&path));

        std::fs::write(format!("{path}.midi-events.json"), "{\"bogus\":true}").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            history_lens(&core),
            lens_before,
            "a failed legacy load must preserve the outgoing marker/chord histories"
        );
        assert_eq!(core.markers_json(), markers_before);
        assert_eq!(core.chord_track_json(), chords_before);

        // Preservation is functional, not just structural: the
        // still-open project's own undo entries replay.
        core.undo();
        assert_ne!(core.markers_json(), markers_before);
        assert_ne!(core.chord_track_json(), chords_before);
        cleanup(&path);
    }

    // Backup restore failing at the comping stage (valid JSON,
    // wrong shape) flows through the same rollback tail: histories
    // and tables must survive.
    #[test]
    fn backup_failed_restore_preserves_marker_and_chord_histories_and_tables() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        seed_marker_and_chord_histories(&core);
        let lens_before = history_lens(&core);
        let markers_before = core.markers_json();
        let chords_before = core.chord_track_json();
        let path = temp_project_path("backup-failed-marker-chord-history");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());

        std::fs::write(
            format!("{path}.comping.json.bak.1"),
            "{\"takes\":\"bogus\",\"current_comp\":[]}",
        )
        .unwrap();
        assert_eq!(
            core.restore_project_backup_cancellable(&path, 1, &no_cancel()),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            history_lens(&core),
            lens_before,
            "a failed backup restore must preserve the outgoing marker/chord histories"
        );
        assert_eq!(core.markers_json(), markers_before);
        assert_eq!(core.chord_track_json(), chords_before);
        cleanup(&path);
    }

    #[test]
    fn legacy_load_converts_native_markers_clears_chords_and_save_syncs_edits() {
        // Round-36: ARUA tail markers convert into the Rust table on
        // legacy load (sequential ids, tempo-mapped beats, low-24-bit
        // colors), the format-absent chord table clears instead of
        // carrying the previous project's chords, and Rust marker
        // edits sync back into the arrangement document on legacy
        // save so they round-trip.
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.upsert_marker(7, "Chorus", 4.0, "#a1b2c3"));
        assert!(core.upsert_marker(8, "Verse", 20.0, "#445566"));
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let path = temp_project_path("legacy-marker-conversion");
        assert!(core.save_project_legacy_native(&path));

        // Fresh project carrying ONLY a wrong chord; its markers are
        // reset by new_project, the chord is not (seeded after it).
        core.new_project();
        assert!(core.add_chord_event(0, 62, vec![0, 3, 7], "Dm"));
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );

        let markers: serde_json::Value = serde_json::from_str(&core.markers_json()).unwrap();
        let markers = markers.as_array().expect("markers array");
        // The core seeds START/DEVELOPMENT defaults into the Rust
        // table at init, so the synced file carries those two plus
        // the seeded Chorus/Verse; conversion renumbers sequentially
        // in sample order.
        let by_label = |label: &str| {
            markers
                .iter()
                .find(|m| m["label"] == label)
                .unwrap_or_else(|| panic!("marker {label} missing: {markers:?}"))
        };
        assert_eq!(markers.len(), 4, "converted markers: {markers:?}");
        let chorus = by_label("Chorus");
        assert_eq!(chorus["color"], "#a1b2c3");
        assert!(
            (chorus["beat"].as_f64().unwrap() - 4.0).abs() < 0.01,
            "chorus beat: {}",
            chorus["beat"]
        );
        assert!(
            chorus.get("end_beat").is_none(),
            "native markers are points: {chorus}"
        );
        let verse = by_label("Verse");
        assert_eq!(verse["color"], "#445566");
        assert!(
            (verse["beat"].as_f64().unwrap() - 20.0).abs() < 0.01,
            "verse beat: {}",
            verse["beat"]
        );
        let chorus_id = chorus["id"].as_u64().unwrap() as u32;
        assert_eq!(by_label("START")["beat"], 0.0);
        assert_eq!(by_label("DEVELOPMENT")["beat"], 32.0);
        assert_eq!(
            core.chord_track_json(),
            "[]",
            "ARUA carries no chords: previous project's Dm must not survive the load"
        );

        // Edit in Rust, save legacy again (sync must carry the edit
        // into the arrangement document), reload into a fresh reset.
        assert!(core.move_marker(chorus_id, 6.0, None));
        assert!(core.save_project_legacy_native(&path));
        core.new_project();
        assert_eq!(
            core.load_project_with_outcome_cancellable(&path, &no_cancel()),
            Ok(())
        );
        let markers: serde_json::Value = serde_json::from_str(&core.markers_json()).unwrap();
        let chorus = markers
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["label"] == "Chorus")
            .expect("chorus marker survives the synced save");
        assert!(
            (chorus["beat"].as_f64().unwrap() - 6.0).abs() < 0.01,
            "synced edit must round-trip, beat: {}",
            chorus["beat"]
        );
        cleanup(&path);
    }
}
