

#[test]
fn marker_move_retimes_and_resizes_in_one_undo_step() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.upsert_marker_with_end_beat(7, "Chorus", 4.0, "#646496", Some(12.0)));
    let before = core.markers_json();

    // Unknown ids and invalid candidates refuse without touching the
    // table (an end at or before the start fails validation).
    assert!(!core.move_marker(999, 8.0, Some(16.0)));
    assert!(!core.move_marker(7, 8.0, Some(8.0)));
    assert!(!core.move_marker(7, -1.0, None));
    assert_eq!(core.markers_json(), before);

    // A no-op move records no history: the first undo below must reach
    // the real move, not a phantom entry.
    assert!(core.move_marker(7, 4.0, Some(12.0)));

    // Move preserves label/color and shifts an explicit end the caller
    // passes; one undo restores the pre-move table exactly, redo
    // reapplies it.
    assert!(core.move_marker(7, 8.0, Some(16.0)));
    let moved: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    let marker = moved
        .iter()
        .find(|marker| marker["id"].as_u64() == Some(7))
        .expect("marker 7 must survive the move");
    assert_eq!(marker["label"], "Chorus");
    assert_eq!(marker["beat"].as_f64(), Some(8.0));
    assert_eq!(marker["end_beat"].as_f64(), Some(16.0));
    core.undo();
    assert_eq!(
        core.markers_json(),
        before,
        "one undo must restore the pre-move marker table"
    );
    core.redo();
    let redone: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    assert_eq!(
        redone
            .iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .and_then(|marker| marker["beat"].as_f64()),
        Some(8.0),
        "redo must reapply the move"
    );

    // Resize-only: same start, new end, also exactly one undo step.
    assert!(core.move_marker(7, 8.0, Some(20.0)));
    core.undo();
    let restored: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    assert_eq!(
        restored
            .iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .and_then(|marker| marker["end_beat"].as_f64()),
        Some(16.0),
        "one undo must restore the pre-resize end"
    );
}

#[test]
fn marker_rename_preserves_row_and_undoes_in_one_step() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.upsert_marker_with_end_beat(7, "Chorus", 4.0, "#123456", Some(12.0)));
    assert!(core.upsert_marker(8, "Verse", 20.0, "#abcdef"));
    let before = core.markers_json();
    let marker_json = |core: &crate::HirariCore, id: u64| {
        let markers: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
        markers
            .into_iter()
            .find(|marker| marker["id"].as_u64() == Some(id))
            .expect("seeded marker must exist")
    };

    // Unknown ids and invalid labels refuse without touching the table.
    assert!(!core.rename_marker(999, "Nope"));
    assert!(!core.rename_marker(7, "   "));
    assert!(!core.rename_marker(7, &"x".repeat(129)));
    assert!(!core.rename_marker(7, "Bad\0Name"));
    assert_eq!(core.markers_json(), before);

    // Rename preserves beat, end and color exactly as stored; the
    // neighbouring marker is untouched.
    assert!(core.rename_marker(7, "Refrain"));
    let renamed = marker_json(&core, 7);
    assert_eq!(renamed["label"], "Refrain");
    assert_eq!(renamed["beat"].as_f64(), Some(4.0));
    assert_eq!(renamed["end_beat"].as_f64(), Some(12.0));
    assert_eq!(renamed["color"], "#123456");
    assert_eq!(marker_json(&core, 8)["label"], "Verse");

    // One undo step restores the pre-rename table; redo reapplies.
    core.undo();
    assert_eq!(
        core.markers_json(),
        before,
        "one undo must restore the pre-rename marker table"
    );
    core.redo();
    assert_eq!(marker_json(&core, 7)["label"], "Refrain");

    // A same-label rename records no phantom entry: the next undo
    // still reaches the pre-rename table.
    assert!(core.rename_marker(7, "Refrain"));
    core.undo();
    assert_eq!(core.markers_json(), before);

    // Duplicate labels are allowed (validation has no uniqueness rule).
    assert!(core.rename_marker(8, "Chorus"));
    assert_eq!(marker_json(&core, 7)["label"], "Chorus");
    assert_eq!(marker_json(&core, 8)["label"], "Chorus");
}

/// Drains any native steps a fresh core already holds so the marker
/// depth assertions below are deterministic (markers are seeded after
/// the drain, so the drain cannot consume marker history).
fn drain_native_history(core: &crate::HirariCore) {
    for _ in 0..64 {
        if core.undo_depth() == 0 {
            break;
        }
        core.undo();
    }
    assert_eq!(core.undo_depth(), 0, "drain must reach native depth 0");
}

/// Seeds the bundled-group baseline table (the fresh-core START and
/// DEVELOPMENT rows plus markers 7 and 8) through the restore path,
/// which records no marker history — the grouped-edit tests below then
/// measure only the moves they make, exactly as a loaded project's
/// table starts with cleared histories. Returns the seeded table.
fn seed_marker_table_without_history(core: &crate::HirariCore) -> String {
    assert!(core.restore_markers_json(
        "[{\"id\":1,\"label\":\"START\",\"beat\":0.0,\"color\":\"#646496\"},\
         {\"id\":2,\"label\":\"DEVELOPMENT\",\"beat\":32.0,\"color\":\"#966464\"},\
         {\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"},\
         {\"id\":8,\"label\":\"Verse\",\"beat\":20.0,\"color\":\"#abcdef\"}]"
    ));
    assert!(
        core.marker_history.lock().unwrap().is_empty(),
        "restore seeding must record no marker history"
    );
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.markers_json()
}

/// Commits exactly one native undo step (a tempo change inside a named
/// transaction), so subsequent marker moves are stamped with the new
/// depth.
fn seed_one_native_step(core: &crate::HirariCore) {
    let depth_before = core.undo_depth();
    core.begin_undo_transaction("Marker Native Depth Seed");
    assert!(
        core.set_tempo(core.get_tempo() + 1.0),
        "seed tempo change must apply"
    );
    assert!(
        core.end_undo_transaction(),
        "seed transaction must commit one entry"
    );
    assert_eq!(
        core.undo_depth(),
        depth_before + 1,
        "seed must add exactly one native depth"
    );
}

#[test]
fn marker_moves_at_one_native_depth_undo_as_one_consumed_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _ = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    let before_moves = core.markers_json();

    assert!(core.move_marker(7, 8.0, None));
    assert!(core.move_marker(8, 24.0, None));
    let after_moves = core.markers_json();
    assert_ne!(after_moves, before_moves);

    // One bundled undo reverts both moves and consumes the whole
    // group: nothing stays in marker history to resurrect later.
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "one bundled undo must revert both moves"
    );
    assert!(
        core.marker_history.lock().unwrap().is_empty(),
        "bundled undo must consume the marker group"
    );
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 2);

    // A further undo leaves the table exactly as the bundled undo left
    // it (regression: the unconsumed first move used to resurrect here
    // when its sibling was popped at depth 0).
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "second undo must not resurrect an undone move"
    );

    // One bundled redo restores the latest entry's table, i.e. both
    // moves, and returns the group to history.
    let redo: serde_json::Value = serde_json::from_str(&core.redo_diagnostic_json()).unwrap();
    assert_eq!(redo["ok"], serde_json::json!(true), "redo twin must succeed: {redo}");
    assert_eq!(
        core.markers_json(),
        after_moves,
        "bundled redo must restore the second move too"
    );
    assert_eq!(core.marker_history.lock().unwrap().len(), 2);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // The diagnostic undo twin consumes the group the same way, and a
    // following plain undo still does not resurrect anything.
    let undo: serde_json::Value = serde_json::from_str(&core.undo_diagnostic_json()).unwrap();
    assert_eq!(undo["ok"], serde_json::json!(true), "undo twin must succeed: {undo}");
    assert_eq!(core.markers_json(), before_moves);
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "no resurrection after diagnostic bundled undo"
    );
}

#[test]
fn marker_single_move_at_native_depth_bundled_undo_redo_unchanged() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _ = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    let before = core.markers_json();

    assert!(core.move_marker(7, 8.0, None));
    let after = core.markers_json();
    assert_ne!(after, before);

    core.undo();
    assert_eq!(core.markers_json(), before, "bundled undo must restore the pre-move table");
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);

    core.redo();
    assert_eq!(core.markers_json(), after, "bundled redo must reapply the move");
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

#[test]
fn marker_moves_at_depth_zero_undo_redo_sequentially() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let table0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    let table1 = core.markers_json();
    assert!(core.move_marker(8, 24.0, None));
    let table2 = core.markers_json();
    assert_eq!(core.undo_depth(), 0, "marker moves must not add native depth");

    // Depth-0 entries keep the sequential pop semantics: one entry per
    // undo/redo press, in reverse/forward order.
    core.undo();
    assert_eq!(core.markers_json(), table1);
    core.undo();
    assert_eq!(core.markers_json(), table0);
    core.redo();
    assert_eq!(core.markers_json(), table1);
    core.redo();
    assert_eq!(core.markers_json(), table2);
}

#[test]
fn marker_new_native_edit_at_reused_depth_does_not_restore_stale_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let before_moves = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    assert!(core.move_marker(8, 24.0, None));

    // Bundled undo consumes the group at this depth.
    core.undo();
    assert_eq!(core.markers_json(), before_moves);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 2);

    // A new native edit reuses the same numeric depth. The upsert that
    // follows is a recorded marker edit at that depth (round-34 P2-1):
    // recording it clears the stale redo group, and undoing the new
    // native step undoes the upsert as its own one-entry bundled
    // group — the consumed moves stay undone throughout.
    seed_one_native_step(&core);
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let with_upsert = core.markers_json();
    assert!(
        core.marker_redo_history.lock().unwrap().is_empty(),
        "the recorded upsert must drop the stale redo group"
    );
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "undo at a reused depth must undo the upsert, not resurrect the stale moves"
    );
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(
        core.markers_json(),
        with_upsert,
        "redo at a reused depth must reapply only the upsert"
    );
}

/// Round-34 P2-1: every marker mutator records one history entry, so
/// at native depth 0 (sequential pops) undo/redo walk the edits in
/// strict chronological order. Declared sequence from the seeded
/// table t0: move 7 (t1) -> upsert 9 (t2) -> delete 8 (t3) ->
/// set-range 7 (t4); four undos return t3, t2, t1, t0 and four redos
/// replay t1..t4. Before this fix only the move recorded, so the
/// first undo wholesale-installed its pre-move table and the upsert
/// vanished (and the delete would have resurrected).
#[test]
fn marker_mutators_undo_redo_chronologically_at_depth_zero() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let t0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    let t1 = core.markers_json();
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let t2 = core.markers_json();
    assert!(core.delete_marker(8));
    let t3 = core.markers_json();
    assert!(core.set_marker_range(7, Some(16.0)));
    let t4 = core.markers_json();
    for (label, table) in [("t1", &t1), ("t2", &t2), ("t3", &t3), ("t4", &t4)] {
        assert_ne!(*table, t0, "{label} must differ from the seeded table");
    }
    assert_eq!(core.marker_history.lock().unwrap().len(), 4);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // An identical rewrite mutates nothing and mints no phantom entry:
    // the next undo still reaches the set-range step.
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    assert_eq!(core.markers_json(), t4);
    assert_eq!(core.marker_history.lock().unwrap().len(), 4);

    core.undo();
    assert_eq!(core.markers_json(), t3, "undo 1 must revert only the set-range");
    core.undo();
    assert_eq!(core.markers_json(), t2, "undo 2 must restore the deleted marker");
    core.undo();
    assert_eq!(core.markers_json(), t1, "undo 3 must remove the upserted marker");
    core.undo();
    assert_eq!(core.markers_json(), t0, "undo 4 must revert the move");

    core.redo();
    assert_eq!(core.markers_json(), t1, "redo 1 must reapply the move");
    core.redo();
    assert_eq!(core.markers_json(), t2, "redo 2 must reapply the upsert");
    core.redo();
    assert_eq!(core.markers_json(), t3, "redo 3 must reapply the delete");
    core.redo();
    assert_eq!(core.markers_json(), t4, "redo 4 must reapply the set-range");
}

/// Round-34 P2-1 (redo side): a recorded mutation after an undo
/// branches away from the undone future — it clears marker redo, so
/// the following redo neither resurrects the undone edit nor erases
/// the new one. Exercised for upsert, delete and set-range in turn;
/// refusals and identical rewrites are not mutations and keep the
/// armed redo alive.
#[test]
fn marker_mutation_after_undo_clears_redo_without_resurrecting() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let t0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);

    // Upsert branch: redo cleared, redo is a no-op over the new table.
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let t_upsert = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(
        core.markers_json(),
        t_upsert,
        "redo must not resurrect the undone move or erase the upsert"
    );

    // A refused delete is not a mutation: the armed redo survives it.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(!core.delete_marker(999));
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(core.markers_json(), t_upsert);

    // Delete branch.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.delete_marker(8));
    let t_delete = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(core.markers_json(), t_delete);

    // Set-range branch.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.set_marker_range(7, Some(12.0)));
    let t_range = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(core.markers_json(), t_range);

    // An identical rewrite is not a mutation either: redo survives.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(core.markers_json(), t_range);
}

/// The restore path is the load/rollback boundary and must stay
/// unrecorded (round-34 P2-1): `restore_markers_json` replaces the
/// table without minting or clearing history — load finalize and
/// `new_project` own clearing, and project rollback restores the
/// captured histories around this call.
#[test]
fn marker_restore_json_records_no_history() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.restore_markers_json(
        "[{\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"}]"
    ));
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // The mutator boundary records from here on; a later restore
    // still neither records nor clears that entry.
    assert!(core.upsert_marker(8, "Verse", 20.0, "#abcdef"));
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.restore_markers_json(
        "[{\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"}]"
    ));
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-35 P2-1 (pure trim): marker trimming drains exactly to
/// the cap from the oldest end, regardless of `depth_after` group
/// boundaries. A partially drained oldest group keeps its surviving
/// entries (they still bundle on undo, installing the earliest
/// survivor's `before`); only entries past the cap are gone. The
/// former sole-group partial drain is subsumed by this uniform rule.
#[test]
fn marker_history_trim_drains_exactly_to_cap() {
    let entry = |depth_after: u32| crate::MarkerHistoryEntry {
        depth_after,
        before: Vec::new(),
        after: Vec::new(),
    };
    let depths = |history: &[crate::MarkerHistoryEntry]| {
        history
            .iter()
            .map(|entry| entry.depth_after)
            .collect::<Vec<_>>()
    };

    // Excess 1 straddles the oldest group of 2: exactly one entry
    // drains, leaving one survivor of that group at the cap.
    let mut history: Vec<_> = [1, 1, 2, 2, 2, 3].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 5);
    assert_eq!(depths(&history), [1, 2, 2, 2, 3]);

    // Excess 1 exactly equals the oldest group: lands on the cap.
    let mut history: Vec<_> = [1, 2, 2, 3, 3].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 4);
    assert_eq!(depths(&history), [2, 2, 3, 3]);

    // A sole group over the cap drains oldest-first to the cap.
    let mut history: Vec<_> = [7, 7, 7, 7, 7, 7].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 4);
    assert_eq!(depths(&history), [7, 7, 7, 7]);

    // Round-35 P2-1 trigger: 20 depth-1 entries + 1 depth-2 entry at
    // cap 8 keeps the 7 newest depth-1 entries plus the depth-2
    // entry. Whole-group draining would leave only the depth-2 entry.
    let mut history: Vec<_> = (0..20).map(|_| entry(1)).collect();
    history.push(entry(2));
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 8);
    assert_eq!(depths(&history), [1, 1, 1, 1, 1, 1, 1, 2]);

    // Under the cap (and at cap 0) the rule is total.
    let mut history: Vec<_> = [1, 2].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 8);
    assert_eq!(depths(&history), [1, 2]);
    let mut history: Vec<_> = [1, 2, 2].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 0);
    assert!(history.is_empty());
}

/// Round-34 P3-11 (pure trim): chord entries are depth-0 pop-only,
/// so trimming drains the oldest entries freely to the cap.
#[test]
fn chord_history_trim_drains_oldest_entries() {
    let chord = |tick: u64| crate::harmonic::ChordEvent {
        tick,
        root: 60,
        intervals: vec![0, 4, 7],
        name: format!("C{tick}"),
    };
    let entry = |tick: u64| crate::ChordHistoryEntry {
        depth_after: 0,
        before: vec![chord(tick)],
        after: vec![chord(tick + 100)],
    };

    let mut history: Vec<_> = (0..6).map(entry).collect();
    crate::HirariCore::trim_chord_history_to_cap(&mut history, 4);
    let remaining: Vec<u64> = history
        .iter()
        .map(|entry| entry.before[0].tick)
        .collect();
    assert_eq!(remaining, [2, 3, 4, 5], "oldest two entries must be gone");

    let mut history: Vec<_> = (0..2).map(entry).collect();
    crate::HirariCore::trim_chord_history_to_cap(&mut history, 8);
    assert_eq!(history.len(), 2, "under-cap history stays untouched");
}

/// Round-34 P3-11: recording past the undo-depth cap (8 here, via
/// the live setter seam) trims the marker stack oldest-first; undo
/// walks exactly the surviving entries and redo restores them, with
/// the redo stack bounded by the same entries it came from.
#[test]
fn marker_history_is_trimmed_to_undo_depth_cap() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    assert_eq!(core.undo_max_depth(), 8);
    let mut tables = vec![seed_marker_table_without_history(&core)];

    for step in 0..12 {
        assert!(core.move_marker(7, 5.0 + f64::from(step), None));
        tables.push(core.markers_json());
    }
    let history = core.marker_history.lock().unwrap();
    assert_eq!(history.len(), 8, "marker history must stop at the cap");
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[4],
        "the four oldest entries must be trimmed away"
    );
    drop(history);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // Eight undos walk the surviving entries back to tables[4]; a
    // ninth is inert because the trimmed entries are gone for good.
    for expected in (4..12).rev() {
        core.undo();
        assert_eq!(core.markers_json(), tables[expected]);
    }
    core.undo();
    assert_eq!(core.markers_json(), tables[4]);
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        8,
        "redo holds exactly the entries undo moved out of the capped history"
    );

    for expected in 5..=12 {
        core.redo();
        assert_eq!(core.markers_json(), tables[expected]);
    }
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-35 P2-1 (group boundary, integrated): nine marker moves in
/// three native-depth groups of 2/2/5 against a cap of 8 drain
/// exactly one oldest entry, partially draining the depth-1 group;
/// bundled undo/redo then walk the survivors exactly.
#[test]
fn marker_history_trim_partially_drains_oldest_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    let _ = seed_marker_table_without_history(&core);

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    let after_first_depth1_move = core.markers_json();
    assert!(core.move_marker(8, 24.0, None));
    let after_first_group = core.markers_json();

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 10.0, None));
    assert!(core.move_marker(8, 26.0, None));
    let after_second_group = core.markers_json();

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 12.0, None));
    assert!(core.move_marker(8, 28.0, None));
    assert!(core.move_marker(7, 14.0, None));
    assert!(core.move_marker(8, 30.0, None));
    assert!(core.move_marker(7, 16.0, None));
    let after_third_group = core.markers_json();

    let history = core.marker_history.lock().unwrap();
    let depths: Vec<u32> = history
        .iter()
        .map(|entry| entry.depth_after)
        .collect();
    assert_eq!(
        depths,
        [1, 2, 2, 3, 3, 3, 3, 3],
        "trim must drain exactly to the cap, not a whole group past it"
    );
    drop(history);

    core.undo();
    assert_eq!(core.markers_json(), after_second_group);
    core.undo();
    assert_eq!(core.markers_json(), after_first_group);
    // Undoing the depth-1 native step bundles its one survivor,
    // installing that survivor's `before`: the trimmed first move
    // (marker 7 to beat 8) stays applied, the survivor's move
    // (marker 8 to beat 24) is undone.
    core.undo();
    assert_eq!(core.markers_json(), after_first_depth1_move);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 8);

    core.redo();
    assert_eq!(core.markers_json(), after_first_group);
    core.redo();
    assert_eq!(core.markers_json(), after_second_group);
    core.redo();
    assert_eq!(core.markers_json(), after_third_group);
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Poisons a mutex by panicking while holding its guard (dev/test
/// profiles unwind; release is panic=abort so this is test-only).
fn poison_test_mutex<T>(mutex: &std::sync::Mutex<T>) {
    // Dev/test profiles unwind (release is panic=abort), so a panic
    // while holding the guard poisons it for real.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = mutex.lock().unwrap();
        panic!("intentional poison for marker history parity test");
    }));
}

#[test]
fn marker_record_with_poisoned_history_preserves_redo() {
    // Round-35 P3: a dropped snapshot (poisoned history lock) must
    // not clear the redo stack — recording nothing destroys nothing.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _seeded = seed_marker_table_without_history(&core);
    assert!(core.move_marker(7, 8.0, None));
    core.undo();
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "seed: one redo entry armed"
    );
    poison_test_mutex(&core.marker_history);
    assert!(core.move_marker(7, 12.0, None), "the edit itself applies");
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "poisoned history drops the snapshot but must preserve redo"
    );
}

#[test]
fn chord_record_with_poisoned_history_preserves_redo() {
    // Round-35 P3 chord parity (batch 410 markers): a dropped
    // snapshot (poisoned chord_history) must not clear chord redo.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
    assert!(core.move_chord_event(0, 480));
    core.undo();
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        1,
        "seed: one chord redo entry armed"
    );
    poison_test_mutex(&core.chord_history);
    // After the undo the chord is back at tick 0; moving it applies
    // the edit (its snapshot recording is what the poison drops).
    assert!(core.move_chord_event(0, 960), "the edit itself applies");
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        1,
        "poisoned history drops the snapshot but must preserve redo"
    );
}

#[test]
fn chord_diagnostic_undo_with_poisoned_track_restores_entry_and_reports_failure() {
    // Round-35 P3 chord parity: install failure at depth 0 returns
    // the entry to history and reports chord_undo_restore_failed
    // instead of ok:true over a stack-hop that did not happen.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
    assert!(core.move_chord_event(0, 480));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = core.chord_track.lock_recover();
        panic!("intentional poison for chord install failure");
    }));
    let result: serde_json::Value =
        serde_json::from_str(&core.undo_diagnostic_json()).unwrap();
    assert_eq!(result["ok"], false, "diagnostic undo: {result}");
    assert_eq!(result["code"], "chord_undo_restore_failed");
    assert_eq!(result["retryable"], true);
    assert_eq!(
        core.chord_history.lock().unwrap().len(),
        2,
        "failed install must return the entry to chord history"
    );
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        0,
        "failed install must not stack-hop into redo"
    );
}
