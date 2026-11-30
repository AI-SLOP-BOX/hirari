// End-to-end coverage for the arranger section primitives. Every assertion
// goes through HirariCore's public section API against a real native engine,
// so the atomicity contract (whole section lands whole or nothing changes)
// is exercised through the store, undo and note contracts together.


fn unique_section_tag() -> String {
    format!(
        "hirari-arranger-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn regions_of(core: &crate::HirariCore) -> Vec<(u32, u32, u64, u64)> {
    let layout: Value = serde_json::from_str(&core.get_project_layout_json()).unwrap();
    layout
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|track| {
            let track_id = track["id"].as_u64().unwrap() as u32;
            track
                .get("regions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(move |region| {
                    (
                        track_id,
                        region["id"].as_u64().unwrap() as u32,
                        region["start"].as_u64().unwrap(),
                        region["len"].as_u64().unwrap(),
                    )
                })
        })
        .collect()
}

#[test]
fn arranger_section_move_shifts_a_whole_range_atomically() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    let before = regions_of(&core);
    assert_eq!(before.len(), 2);

    // Move the second half: every region from beat 4 on shifts by 8 beats.
    assert!(core.arranger_section_move(4.0, 1.0e6, 8.0));
    let after = regions_of(&core);
    let first = after.iter().find(|r| r.0 == before[0].0).unwrap();
    assert_eq!(first.2, before[0].2, "the region before the section stays");
    let second = after.iter().find(|r| r.1 == before[1].1).unwrap();
    assert_eq!(second.2, before[1].2 + core.beats_to_samples(8.0));

    // One undo step rewinds the whole section.
    core.undo();
    assert_eq!(regions_of(&core), before);

    // A region crossing the section edge refuses the move atomically.
    assert!(!core.arranger_section_move(2.0, 6.0, 8.0));
    assert_eq!(regions_of(&core), before);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn arranger_section_delete_removes_inside_regions_and_keeps_the_rest() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    let before = regions_of(&core);

    assert!(core.arranger_section_delete(4.0, 1.0e6));
    let after = regions_of(&core);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].2, before[0].2);
    core.undo();
    assert_eq!(regions_of(&core), before);

    // A locked region inside the section refuses the delete atomically.
    let second_id = before[1].1;
    assert!(core.set_region_locked(track_id, second_id, true));
    assert!(!core.arranger_section_delete(2.0, 1.0e6));
    assert_eq!(regions_of(&core).len(), 2);
    assert!(core.set_region_locked(track_id, second_id, false));

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn arranger_section_repeat_appends_copies_in_one_undo_entry() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    let before = regions_of(&core);
    assert_eq!(before.len(), 2);

    assert_eq!(core.arranger_section_repeat(4.0, 12.0, 2), 1);
    let after = regions_of(&core);
    assert_eq!(after.len(), 3);
    let copied = after.iter().find(|r| !before.contains(r)).copied()
        .expect("one repeated region must exist");
    assert_eq!(copied.2, before[1].2 + core.beats_to_samples(8.0));

    // The whole repeat rewinds as one undo entry.
    core.undo();
    assert_eq!(regions_of(&core), before);

    // A crossing region refuses the repeat atomically.
    assert_eq!(core.arranger_section_repeat(2.0, 6.0, 2), 0);
    assert_eq!(regions_of(&core), before);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn arranger_dbg_dump() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    let parsed = crate::regions_ext::section_regions(&core);
    eprintln!("parsed={parsed:?}");
    eprintln!("section_start={}", core.beats_to_samples(4.0));
    let picked = crate::regions_ext::section_participants(
        parsed.as_ref().unwrap(),
        core.beats_to_samples(4.0),
        1_000_000_000_000,
    );
    eprintln!("picked={picked:?}");
    let _ = std::fs::remove_file(source_path);
}
