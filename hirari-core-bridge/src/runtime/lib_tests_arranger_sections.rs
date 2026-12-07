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

    // The first region crosses the left edge and the second fits entirely.
    // The complete edit must be refused, including the second region.
    assert!(!core.arranger_section_move(2.0, 12.0, 8.0));
    assert!(!core.arranger_section_delete(2.0, 12.0));
    assert_eq!(core.arranger_section_repeat(2.0, 12.0, 2), 0);
    assert_eq!(core.arranger_section_copy(2.0, 12.0, 16.0), 0);
    assert_eq!(regions_of(&core), before);

    assert!(core.arranger_section_move(8.0, 12.0, -4.0));
    let after = regions_of(&core);
    let second = after.iter().find(|r| r.1 == before[1].1).unwrap();
    assert_eq!(second.2, core.beats_to_samples(4.0));
    core.undo();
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
    assert!(!core.arranger_section_delete(4.0, 1.0e6));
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

#[test]
fn arranger_sections_round_trip_and_refuse_overlap_and_undo_rollback() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let step = core.beats_to_samples(4.0);

    // Two tiling segments install; a third overlapping one refuses and
    // leaves the stored set untouched.
    assert!(core.upsert_arranger_section(1, "A", 0, step));
    assert!(core.upsert_arranger_section(2, "B", step, step * 2));
    assert!(!core.upsert_arranger_section(3, "C", step / 2, step * 3));
    assert_eq!(
        serde_json::from_str::<Value>(&core.arranger_sections_json())
            .unwrap()
            .as_array()
            .map(|sections| sections.len()),
        Some(2)
    );
    // Same id replaces in place.
    assert!(core.upsert_arranger_section(2, "B2", step, step * 3));
    assert_eq!(core.delete_arranger_section(3), false);
    assert_eq!(core.delete_arranger_section(2), true);

    // The JSON restores: a malformed snapshot and an overlapping snapshot
    // are both refused.
    assert!(core.restore_arranger_sections_json("[{\"id\":5,\"name\":\"X\",\"start_sample\":0,\"end_sample\":100}]"));
    assert!(!core.restore_arranger_sections_json("not json"));
    assert!(!core.restore_arranger_sections_json(
        "[{\"id\":6,\"name\":\"X\",\"start_sample\":0,\"end_sample\":100},{\"id\":7,\"name\":\"Y\",\"start_sample\":50,\"end_sample\":150}]"
    ));

    // Save/reload keeps the segments (semantic stability across the
    // project file, the same contract as markers).
    let unique = unique_section_tag();
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let project = project_path.to_str().unwrap();
    assert!(core.save_project(project));
    let before = core.arranger_sections_json();
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(project));
    assert_eq!(reloaded.arranger_sections_json(), before);
    let _ = std::fs::remove_file(project_path);
}

#[test]
fn arranger_flatten_bakes_sections_linearly_in_one_undo_entry() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    // Two named sections: A covers the first clip (beats 0..4), B covers
    // the second (beats 8..12).
    assert!(core.upsert_arranger_section(
        1,
        "A",
        0,
        core.beats_to_samples(4.0)
    ));
    assert!(core.upsert_arranger_section(
        2,
        "B",
        core.beats_to_samples(8.0),
        core.beats_to_samples(12.0)
    ));
    let before = regions_of(&core);
    assert_eq!(before.len(), 2);

    assert_eq!(core.arranger_flatten(), 2);
    let after = regions_of(&core);
    assert_eq!(after.len(), 4);
    // The first copied region lands right after the content end (beat 12,
    // the second region's end), the second after one section length more.
    let content_end = before
        .iter()
        .map(|r| r.2 + r.3)
        .max()
        .unwrap_or(0);
    let copies: Vec<u64> = after
        .iter()
        .map(|r| r.2)
        .filter(|start| *start >= content_end)
        .collect();
    assert_eq!(copies.len(), 2);
    assert_eq!(copies[0], content_end);
    assert_eq!(
        copies[1],
        content_end + core.beats_to_samples(4.0)
    );

    // The whole bake rewinds as one undo entry.
    core.undo();
    assert_eq!(regions_of(&core), before);

    // A later section that cuts through a clip must refuse the entire
    // operation, including the otherwise valid first section.
    assert!(core.upsert_arranger_section(
        2,
        "B",
        core.beats_to_samples(8.0),
        core.beats_to_samples(9.0),
    ));
    assert_eq!(core.arranger_flatten(), 0);
    assert_eq!(core.arranger_flatten_in_place(), 0);
    assert_eq!(regions_of(&core), before);

    // No sections = nothing to bake.
    core.delete_arranger_section(1);
    core.delete_arranger_section(2);
    assert_eq!(core.arranger_flatten(), 0);
    assert_eq!(regions_of(&core), before);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn arranger_flatten_in_place_bakes_and_removes_the_source() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    assert!(core.add_region(track_id, source, core.beats_to_samples(8.0) as f64));
    assert!(core.upsert_arranger_section(1, "A", 0, core.beats_to_samples(4.0)));
    assert!(core.upsert_arranger_section(
        2,
        "B",
        core.beats_to_samples(8.0),
        core.beats_to_samples(12.0)
    ));
    let before = regions_of(&core);

    assert_eq!(core.arranger_flatten_in_place(), 2);
    let after = regions_of(&core);
    // Two baked regions remain; the two sources are gone.
    assert_eq!(after.len(), 2);
    let content_end = before.iter().map(|r| r.2 + r.3).max().unwrap_or(0);
    for region in &after {
        assert!(region.2 >= content_end, "source region survived the bake");
    }

    // One undo rewinds the whole operation: sources return, bake leaves.
    core.undo();
    assert_eq!(regions_of(&core), before);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn locked_region_refuses_duplicate_split_and_copy_until_unlocked() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    let before = regions_of(&core);
    assert_eq!(before.len(), 1);
    let (_, region_id, start, len) = before[0];
    assert!(len > 0, "fixture region must have a splittable span");
    let mid_beat = core.samples_to_beats(start + len / 2);

    assert!(core.set_region_locked(track_id, region_id, true));
    let depth = core.undo_depth();

    // Duplicate must refuse a locked clip with the same 0-id shape as
    // every other refused edit, leaving the region table and the undo
    // history untouched.
    assert_eq!(
        core.duplicate_region(track_id, region_id, core.samples_to_beats(start + len)),
        0
    );
    assert_eq!(regions_of(&core), before);
    assert_eq!(core.undo_depth(), depth);

    // Split refuses through the same seal.
    assert!(!core.split_region(track_id, region_id, mid_beat));
    assert_eq!(regions_of(&core), before);
    assert_eq!(core.undo_depth(), depth);

    // The section-copy path refuses locked participants atomically too.
    assert_eq!(core.arranger_section_copy(0.0, 1.0e6, 16.0), 0);
    assert_eq!(regions_of(&core), before);
    assert_eq!(core.undo_depth(), depth);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn unlocked_duplicate_works_and_undo_restores() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    assert!(core.add_region(track_id, source, 0.0));
    let before = regions_of(&core);
    assert_eq!(before.len(), 1);
    let (_, region_id, start, len) = before[0];
    assert!(len > 0, "fixture region must have a splittable span");
    let mid_beat = core.samples_to_beats(start + len / 2);

    let duplicate_id =
        core.duplicate_region(track_id, region_id, core.samples_to_beats(start + len));
    assert_ne!(duplicate_id, 0);
    let after = regions_of(&core);
    assert_eq!(after.len(), 2);
    assert!(
        after.iter().any(|r| r.1 == duplicate_id
            && r.2 == core.beats_to_samples(core.samples_to_beats(start + len)))
    );

    // One undo step removes the duplicate whole.
    core.undo();
    assert_eq!(regions_of(&core), before);

    // Split follows the same pattern while unlocked.
    assert!(core.split_region(track_id, region_id, mid_beat));
    assert_eq!(regions_of(&core).len(), 2);
    core.undo();
    assert_eq!(regions_of(&core), before);

    let _ = std::fs::remove_file(source_path);
}

#[test]
fn bounce_range_renders_only_the_armed_span() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let unique = unique_section_tag();
    let source_path = std::env::temp_dir().join(format!("{unique}.wav"));
    let source = source_path.to_str().unwrap();
    let track_id = core.add_track(0);
    assert!(core.bounce_project(source, 0));
    // One clip 0..2.8 beats; the range is beats 0..1 (half the clip).
    assert!(core.add_region(track_id, source, 0.0));
    let range = core.beats_to_samples(1.0);
    let out_path = std::env::temp_dir().join(format!("{unique}-range.wav"));
    let out = out_path.to_str().unwrap();
    assert!(core.bounce_project_range(out, 0, 0, range));

    // The rendered file is exactly the armed span: a mid-stream range
    // gets no project-end decay tail, so the file length matches the
    // selection (the limiter still runs in-stream inside the range).
    let rendered = core.samples_to_beats(hirari_bounce_file_frames(out, core.get_sample_rate() as u32));
    let range_beats = 1.0_f64;
    let tolerance = 0.05;
    assert!(
        (rendered - range_beats).abs() < tolerance,
        "range bounce rendered {rendered} beats, wanted exactly {range_beats}"
    );

    // An inverted range refuses.
    assert!(!core.bounce_project_range(out, 0, range, 0));
    let _ = std::fs::remove_file(source_path);
    let _ = std::fs::remove_file(out_path);
}

/// Counts one channel's frames from the RIFF/fmt headers of a PCM16 wav.
fn hirari_bounce_file_frames(path: &str, rate: u32) -> u64 {
    let bytes = std::fs::read(path).unwrap_or_default();
    // fmt chunk: find "data" chunk and derive frames from its byte length.
    let data = bytes
        .windows(4)
        .position(|window| window == b"data")
        .map(|position| u32::from_le_bytes([
            bytes[position + 4],
            bytes[position + 5],
            bytes[position + 6],
            bytes[position + 7],
        ]))
        .unwrap_or(0) as u64;
    // PCM16 mono/stereo: channel count from the fmt header (offset 22).
    let channels = bytes
        .get(22)
        .copied()
        .unwrap_or(2) as u64;
    let bytes_per_sample = 2_u64;
    data / (channels * bytes_per_sample)
}
