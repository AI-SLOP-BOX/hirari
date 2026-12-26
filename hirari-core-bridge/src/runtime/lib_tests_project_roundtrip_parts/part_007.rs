

// Declared move semantics: editor-open intent is keyed to the
// seeded (track, slot) + plug-in identity and does NOT travel
// with a moved plug-in. Moving the seeded plug-in to another
// slot closes both slots at save (the destination has its own
// entry or none, and a missing-plugin placeholder has no live
// editor for the union to rescue it with).
#[test]
fn moving_an_editor_open_plugin_does_not_carry_open_intent_to_its_new_slot() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-open-move");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/EditorOpenPlugin.vst3";
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "editor-open-plugin".to_owned(),
                binary_hash: "cd".repeat(32),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                parameter_values: Vec::new(),
                bypassed: false,
            },
            MissingSlotSpec {
                path: "builtin://passthrough".to_owned(),
                plugin_id: "passthrough".to_owned(),
                binary_hash: String::new(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: false,
                parameter_values: Vec::new(),
                bypassed: false,
            },
        ],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("editor-open project must reload");
    let native_track = fixture
        .document()
        .plugin_instances
        .iter()
        .find(|instance| instance.slot_index == 0)
        .expect("slot 0 instance survives reload")
        .track_id;
    assert!(fixture.core.move_plugin(native_track, 0, 1));
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "neither slot may attach-publish after the move: {open_slots}"
    );
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    assert_eq!(saved.plugin_instances.len(), 2, "both slots survive");
    let shifted = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 0)
        .expect("slot 0 instance survives");
    assert!(
        !shifted.editor_open,
        "the plug-in shifted into the seeded slot must stay closed: {shifted:?}"
    );
    let moved = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 1)
        .expect("slot 1 instance survives");
    assert_eq!(
        moved.bundle_path, gone_path,
        "slot 1 must hold the moved seeded plug-in: {moved:?}"
    );
    // (The stored plugin_id is not asserted here: placeholder
    // records are slot-keyed, so after a move the derived
    // instance falls back to the bundle file stem — pre-existing
    // placeholder behavior, orthogonal to editor-open.)
    assert!(
        !moved.editor_open,
        "open intent does not travel with a moved plug-in: {moved:?}"
    );
}

// Editor close affordance: closing a loaded editor-open slot clears
// the parent offer and removes the slot from the editor-open stash,
// so the next save stamps it closed (the stamp is stash ∪
// live-attached; this placeholder slot is never live-attached, so
// the stash entry is the only thing that could keep it open) and
// the shell publish loop no longer lists it for re-attach. A failed
// close (missing slot / invalid track) must not touch the stash,
// and a second close honestly reports already-closed instead of
// claiming a detach that never happened.
#[test]
fn closing_an_editor_open_slot_clears_stash_and_stamps_closed_on_save() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-close");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/EditorClosePlugin.vst3";
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "editor-close-plugin".to_owned(),
                binary_hash: "ef".repeat(32),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                parameter_values: Vec::new(),
                bypassed: false,
            },
            MissingSlotSpec {
                path: "builtin://passthrough".to_owned(),
                plugin_id: "passthrough".to_owned(),
                binary_hash: String::new(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: false,
                parameter_values: Vec::new(),
                bypassed: false,
            },
        ],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("editor-close project must reload");
    let native_track = fixture
        .document()
        .plugin_instances
        .iter()
        .find(|instance| instance.slot_index == 0)
        .expect("slot 0 instance survives reload")
        .track_id;
    // Poll briefly for the load worker's stash commit (same
    // hardening as the editor-open reload tests).
    let mut open_slots: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        open_slots = serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
        if open_slots["slots"].as_array().is_some_and(|slots| !slots.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([[native_track, 0]]),
        "flagged slot must seed the stash at load: {open_slots}"
    );
    // Refusals first: invalid track and missing slot fail honestly
    // and leave the stash untouched.
    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(0, 0)).unwrap();
    // The partial-rollback predicate (single-sourced in the bridge,
    // round-35 P3): only the exact partial shape yields a slot.
    assert_eq!(
        crate::HirariCore::ara2_close_partial_rollback_slot(
            "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\
             \"parent_restored\":false,\"stash_restored\":true,\"track_id\":3,\"plugin_index\":1}"
        ),
        Some((3, 1))
    );
    // Trigger B (round-36): parent restored but editor dead — also
    // stranded (re-offer re-attempts the restart under backoff).
    assert_eq!(
        crate::HirariCore::ara2_close_partial_rollback_slot(
            "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\
             \"parent_restored\":true,\"stash_restored\":true,\"editor_live\":false,\"track_id\":3,\"plugin_index\":1}"
        ),
        Some((3, 1))
    );
    for refused in [
        // Full rollback with a LIVE editor: attached-skip covers it.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":true,\"stash_restored\":true,\"editor_live\":true,\"track_id\":3,\"plugin_index\":1}",
        // Full rollback without the editor_live field (older core
        // JSON): no invalidation — cannot prove stranding.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":true,\"stash_restored\":true,\"track_id\":3,\"plugin_index\":1}",
        // Stash not restored: not the stranded shape.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":false,\"stash_restored\":false,\"track_id\":3,\"plugin_index\":1}",
        // Success / garbage / missing slot id.
        "{\"ok\":true}",
        "not json",
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":false,\"stash_restored\":true,\"track_id\":3}",
    ] {
        assert_eq!(
            crate::HirariCore::ara2_close_partial_rollback_slot(refused),
            None,
            "must not strand-invalidate: {refused}"
        );
    }
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");
    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 9)).unwrap();
    assert_eq!(missing["ok"], false, "missing slot close: {missing}");
    assert_eq!(missing["code"], "ara2_sandbox_slot_unavailable");
    assert_eq!(missing["detached"], false);
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([[native_track, 0]]),
        "failed closes must not clear the stash: {open_slots}"
    );
    // The close itself: parent offer cleared, stash entry removed.
    // The placeholder was never live-attached, so the result must
    // say was_attached/detached false rather than claiming a detach.
    let closed: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 0)).unwrap();
    assert_eq!(closed["ok"], true, "close result: {closed}");
    assert_eq!(closed["operation"], "ara2_close_editor");
    assert_eq!(closed["parent_handle"], 0);
    assert_eq!(closed["was_attached"], false, "close result: {closed}");
    assert_eq!(closed["detached"], false, "close result: {closed}");
    assert_eq!(closed["restarted"], false, "close result: {closed}");
    assert_eq!(closed["stash_removed"], true, "close result: {closed}");
    // The publish loop reads this envelope every poll: the closed
    // slot must be gone immediately, not re-attached next poll.
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "closed slot must leave the publish pending list: {open_slots}"
    );
    // Second close: honest already-closed, still ok, nothing removed.
    let again: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 0)).unwrap();
    assert_eq!(again["ok"], true, "second close: {again}");
    assert_eq!(again["was_attached"], false, "second close: {again}");
    assert_eq!(again["detached"], false, "second close: {again}");
    assert_eq!(again["stash_removed"], false, "second close: {again}");
    // Save stamps closed: the stash entry is gone and no
    // live-attached editor re-unions the slot.
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    for instance in &saved.plugin_instances {
        assert!(
            !instance.editor_open,
            "closed slot must stamp closed on save: {instance:?}"
        );
    }
}

// The region's editable state has a lock, and the engine refuses geometry
// edits on a locked region. The document had no field for it, so the lock was
// lost on every save: the region came back editable after a reopen.
#[test]
fn a_locked_region_stays_locked_across_a_reload() {
    let fixture = CoreProjectLoadFixture::new("region-locked");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-locked-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_locked(audio, region_id, true));
    let document = fixture.document();
    assert!(
        document.regions[0].locked,
        "the project snapshot must capture the region lock"
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let locked = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["locked"].as_bool());
    assert_eq!(locked, Some(true), "the region lock must survive the reload");
}

// Range edits (per-range clip gain and fades) are written to the native
// layout JSON, but the project document had no field for them. They were
// dropped on the first save after they were made.
#[test]
fn range_edits_survive_a_reload() {
    let fixture = CoreProjectLoadFixture::new("range-edits");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![crate::project::ProjectRangeEdit {
        start: 400,
        end: 2_000,
        gain: 0.25,
        fade_in: 100,
        fade_out: 200,
    }];
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let edits = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["range_edits"].as_array())
        .expect("the saved range edits must be restored");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["start"].as_u64(), Some(400));
    assert_eq!(edits[0]["end"].as_u64(), Some(2_000));
    assert!((edits[0]["gain"].as_f64().unwrap() - 0.25).abs() < 0.0001);
    assert_eq!(edits[0]["fade_in"].as_u64(), Some(100));
    assert_eq!(edits[0]["fade_out"].as_u64(), Some(200));
}

#[test]
fn an_invalid_range_edit_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("range-edits-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-invalid-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![crate::project::ProjectRangeEdit {
        start: 400,
        end: 200,
        gain: 1.0,
        fade_in: 0,
        fade_out: 0,
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a reversed range edit must be refused");
    assert!(
        error.to_string().contains("range edit"),
        "the refusal must name the range edit: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_range_edits_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("range-edits-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![
        crate::project::ProjectRangeEdit {
            start: 400,
            end: 600,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
        },
        crate::project::ProjectRangeEdit {
            start: 100,
            end: 300,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table the native store would sort must be refused");
    assert!(
        error.to_string().contains("range edit"),
        "the refusal must name the range edit order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// VariAudio curves were carried by the native layout but not by the project
// file, so a reload dropped every pitch/formant edit the user had drawn.
#[test]
fn audio_note_segments_survive_a_reload() {
    let fixture = CoreProjectLoadFixture::new("vari-audio");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![crate::project::ProjectAudioNoteSegment {
        start_seconds: 0.0,
        end_seconds: 0.1,
        detected_pitch_cents: 440.0,
        pitch_offset_cents: -25.0,
        formant_offset_cents: 10.0,
        anchors: vec![crate::project::ProjectAudioNoteAnchor {
            position_seconds: 0.05,
            pitch_cents: 100.0,
            formant_cents: 20.0,
        }],
    }];
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let segments = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["audio_note_segments"].as_array())
        .expect("the saved VariAudio table must be restored");
    assert_eq!(segments.len(), 1);
    assert!((segments[0]["detected_pitch_cents"].as_f64().unwrap() - 440.0).abs() < 0.001);
    assert!((segments[0]["pitch_offset_cents"].as_f64().unwrap() + 25.0).abs() < 0.001);
    let anchors = segments[0]["anchors"].as_array().expect("anchors must survive");
    assert_eq!(anchors.len(), 1);
    assert!((anchors[0]["pitch_cents"].as_f64().unwrap() - 100.0).abs() < 0.001);
}

#[test]
fn an_out_of_bounds_audio_note_anchor_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-invalid-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![crate::project::ProjectAudioNoteSegment {
        start_seconds: 0.0,
        end_seconds: 0.1,
        detected_pitch_cents: 440.0,
        pitch_offset_cents: 0.0,
        formant_offset_cents: 0.0,
        anchors: vec![crate::project::ProjectAudioNoteAnchor {
            position_seconds: 1.0,
            pitch_cents: 0.0,
            formant_cents: 0.0,
        }],
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an anchor outside its segment must be refused");
    assert!(
        error.to_string().contains("audio note anchor"),
        "the refusal must name the anchor: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_out_of_order_vari_audio_table_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![
        vari_segment(0.2, 0.3, &[0.25]),
        vari_segment(0.0, 0.1, &[0.05]),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table the store would sort must be refused");
    assert!(
        error.to_string().contains("audio note segment"),
        "the refusal must name the segment order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_overlapping_vari_audio_table_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-overlap");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-overlap-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![
        vari_segment(0.0, 0.2, &[0.1]),
        vari_segment(0.1, 0.3, &[0.2]),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("overlapping segments must be refused");
    assert!(
        error.to_string().contains("audio note segment"),
        "the refusal must name the segment overlap: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_vari_audio_anchors_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-anchor-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-anchor-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments =
        vec![vari_segment(0.0, 0.1, &[0.08, 0.02])];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a curve the store would sort must be refused");
    assert!(
        error.to_string().contains("audio note anchor"),
        "the refusal must name the anchor order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn unsorted_warp_markers_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("warp-marker-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-marker-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    let region_id = document.regions[0].id;
    document.warp_markers = vec![
        warp_marker("late", region_id, 1_000, 1_000),
        warp_marker("early", region_id, 500, 500),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a marker table the native setter would sort must be refused");
    assert!(
        error.to_string().contains("warp marker"),
        "the refusal must name the marker order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn warp_markers_from_multiple_regions_must_follow_document_order() {
    let fixture = CoreProjectLoadFixture::new("warp-marker-region-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-marker-region-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.1));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    let first = document.regions[0].clone();
    let second = document.regions[1].clone();
    document.warp_markers = vec![
        warp_marker(
            "second",
            second.id,
            second.source_offset + 500,
            second.start + 500,
        ),
        warp_marker(
            "first",
            first.id,
            first.source_offset + 500,
            first.start + 500,
        ),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved marker table must be refused");
    assert!(
        error.to_string().contains("canonical region order"),
        "the refusal must name the canonical order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The engine persists 3D pan in its own project state and the layout carries
// it, but neither the layout decoder nor the document had a field, so the
// position was reset to the origin on every save.
#[test]
fn a_track_spatial_position_survives_a_reload() {
    let fixture = CoreProjectLoadFixture::new("track-spatial");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture
        .core
        .set_spatial_position(audio, 12.5, -30.0, 24.0));
    let document = fixture.document();
    assert_eq!(document.tracks[0].spatial_x, 12.5);
    assert_eq!(document.tracks[0].spatial_y, -30.0);
    assert_eq!(document.tracks[0].spatial_z, 24.0);
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let track = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .expect("the track must exist after reload");
    assert_eq!(track["spatial_x"].as_f64(), Some(12.5));
    assert_eq!(track["spatial_y"].as_f64(), Some(-30.0));
    assert_eq!(track["spatial_z"].as_f64(), Some(24.0));
}

#[test]
fn an_out_of_range_spatial_position_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("track-spatial-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.tracks[0].spatial_x = 101.0;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a clamped spatial position must be refused");
    assert!(
        error.to_string().contains("spatial position"),
        "the refusal must name the spatial position: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// End-to-end through the real gather path: edits made on the engine must be
// captured by the snapshot, written to the project, and installed again.
#[test]
fn engine_made_region_edits_survive_the_full_save_load_cycle() {
    let fixture = CoreProjectLoadFixture::new("region-edits-e2e");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-edits-e2e-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture
        .core
        .set_region_range_edit(audio, region_id, 100, 500, 0.5, 10, 20));
    assert!(fixture
        .core
        .set_region_audio_note_segment(audio, region_id, 0.0, 0.1, -25.0, 10.0));
    let document = fixture.document();
    assert_eq!(document.regions[0].range_edits.len(), 1);
    assert_eq!(document.regions[0].audio_note_segments.len(), 1);
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let region = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .expect("the region must exist after reload");
    assert_eq!(region["range_edits"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        region["audio_note_segments"].as_array().map(Vec::len),
        Some(1)
    );
}

// The native VCA snapshot sorts groups by id, so a table in any other
// order would come back reordered from a reload and rewrite the file.
#[test]
fn vca_groups_out_of_id_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vca-order");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.vca_groups = vec![
        crate::project_contracts::VcaGroupContract {
            id: 20,
            gain: 1.0,
            track_ids: vec![audio],
        },
        crate::project_contracts::VcaGroupContract {
            id: 9,
            gain: 1.0,
            track_ids: vec![midi],
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a VCA table the native snapshot would sort must be refused");
    assert!(
        error.to_string().contains("canonical id order"),
        "the refusal must name the VCA order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}
