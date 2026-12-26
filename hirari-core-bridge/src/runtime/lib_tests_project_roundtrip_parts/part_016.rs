

/// Batch 454: real-fixture ARA live-session data round trip.
/// Same fixture/bind/attach chain as batch 451, then proves the
/// two data paths the lifecycle test did not touch:
/// 1. harvest: publish the region audio window, request analysis
///    through the live session, harvest the plug-in's analyzed
///    notes and apply them into the region VariAudio store
///    (segments land with the test plug-in's pitch/gain);
/// 2. archive: store the live document archive, verify the
///    endpoint snapshot carries id+bytes, save the project,
///    reload into a fresh core, and verify the archive survived
///    the document round trip (seeded at the fresh bind).
/// Skips cleanly without the fixture, SDK worker, or X display.
#[cfg(target_os = "linux")]
#[test]
fn ara2_real_fixture_harvest_and_archive_round_trip() {
    // No explicit guard here: CoreProjectLoadFixture::new takes
    // native_engine_test_guard itself (the mutex is non-reentrant).
    let fixture_path = std::env::var_os("HIRARI_ARA_FIXTURE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .or_else(|| {
            let candidate = std::path::PathBuf::from(
                "/home/aislopbox/work/Hirari-ara2test/plugins/ARATestPlugInAra2.vst3",
            );
            candidate.exists().then_some(candidate)
        });
    let Some(fixture_path) = fixture_path else {
        eprintln!("ARA harvest/archive test skipped: no HIRARI_ARA_FIXTURE");
        return;
    };
    let Some(parent_handle) = x11_root_window_id() else {
        eprintln!("ARA harvest/archive test skipped: no X11 display");
        return;
    };
    if let Some(parent) = fixture_path.parent() {
        let existing = std::env::var("HIRARI_PLUGIN_PATHS").unwrap_or_default();
        if !existing.split(':').any(|p| p == parent.to_string_lossy()) {
            std::env::set_var(
                "HIRARI_PLUGIN_PATHS",
                if existing.is_empty() {
                    parent.to_string_lossy().into_owned()
                } else {
                    format!("{existing}:{}", parent.to_string_lossy())
                },
            );
        }
    }
    let fixture = CoreProjectLoadFixture::new("ara2-harvest-archive");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-harvest-tone.wav");
    // 880 Hz-ish test tone at 48 kHz for a full second: long enough
    // for the plug-in analysis + harvest cycle to stage segments.
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(fixture.core.apply_audio_config(48_000, 512));
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let probed = crate::plugin_catalog::probe_worker_parameters(
        fixture_path.to_str().expect("fixture path is UTF-8"),
    )
    .expect("worker probe must answer for the ARA fixture");
    let probe_value: serde_json::Value =
        serde_json::from_str(&probed).expect("probe JSON parses");
    assert!(
        probe_value["ara_factory_id"]
            .as_str()
            .is_some_and(|id| id.contains("testplugin")),
        "probe must report the ARA test factory: {probe_value}"
    );
    assert!(
        fixture
            .core
            .add_sandboxed_plugin_silent(audio, fixture_path.to_str().unwrap()),
        "ARA fixture must insert into the sandbox"
    );
    let bound_doc: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_bind_region_document_json("Aratest", audio, region_id),
    )
    .unwrap();
    assert_eq!(bound_doc["ok"], true, "endpoint bind: {bound_doc}");
    let bound_session: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(bound_session["ok"], true, "session bind: {bound_session}");
    let parented: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, parent_handle))
            .unwrap();
    assert_eq!(parented["ok"], true, "parent publish: {parented}");

    // Poll until the editor/session is live (same async restart as 451).
    let mut state: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        state =
            serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if state["available"] == true && state["created"] == true && state["attached"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(state["attached"], true, "editor must attach first: {state}");

    // 1) Harvest: publish the audio window, request pitch analysis,
    //    then harvest+apply (retrying while the worker stages it).
    let window: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_publish_region_audio_window_json(audio, 0, region_id, 0, 8_192),
    )
    .unwrap();
    assert_eq!(window["ok"], true, "audio window publish: {window}");
    let analysis = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":8192}",
    );
    assert!(analysis.contains("\"ok\":true"), "analysis request: {analysis}");
    // Harvest is two-phase (ara2_harvest_and_apply_json doc): the
    // first call arms the mailbox flag (and copies the still-empty
    // staging); the worker stages on its process blocks and (batch
    // 454 worker fix) keeps the flag armed while the async analysis
    // is still running instead of publishing an empty snapshot. So:
    // arm, then drive process blocks (bounces) until the staged
    // snapshot is non-empty, polling the copy side between drives.
    let mut harvested: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    if harvested["ok"] != true {
        assert_eq!(
            harvested["code"], "ara2_no_harvested_segments",
            "first call must arm the request honestly: {harvested}"
        );
        for iter in 0..24 {
            let bounce_path = fixture
                .directory
                .join(format!("harvest-drive-{iter}.wav"));
            assert!(
                fixture.core.bounce_project(bounce_path.to_str().unwrap(), 0),
                "drive bounce must render through the ARA slot"
            );
            harvested = serde_json::from_str(
                &fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id),
            )
            .unwrap();
            if harvested["ok"] == true {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    assert_eq!(harvested["ok"], true, "harvest+apply must succeed: {harvested}");
    let harvested_count = harvested["segments"].as_u64().expect("segments count");
    assert!(harvested_count >= 1, "plug-in must stage >=1 segment: {harvested}");
    // The harvested segments landed in the region VariAudio store.
    let stored = fixture.document().regions[0].audio_note_segments.clone();
    assert!(
        stored.len() as u64 >= harvested_count,
        "VariAudio store must carry the harvested segments: {stored:?}"
    );
    assert!(
        stored.iter().any(|seg| seg.detected_pitch_cents > 0.0),
        "harvested pitch must be positive: {stored:?}"
    );
    // Batch 466: re-harvesting the identical worker snapshot is a
    // deduped no-op (ok + unchanged, no second apply), both via
    // the direct call and via the bound-session poll entry point
    // the UI poll drives.
    let again: serde_json::Value = serde_json::from_str(
        &fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id),
    )
    .unwrap();
    assert_eq!(again["ok"], true, "repeat harvest must succeed: {again}");
    assert_eq!(
        again["unchanged"], true,
        "identical snapshot must dedup: {again}"
    );
    assert_eq!(again["segments"], harvested_count);
    let bound_poll: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_bound_session_json()).unwrap();
    assert_eq!(bound_poll["ok"], true, "bound poll harvest: {bound_poll}");
    assert_eq!(
        bound_poll["unchanged"], true,
        "bound poll must dedup too: {bound_poll}"
    );
    // Batch 480: the bound-session archive store the poll/close
    // paths auto-drive resolves the same slot and stores.
    let bound_store: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_bound_session_archive_json()).unwrap();
    assert_eq!(bound_store["ok"], true, "bound archive store: {bound_store}");
    assert!(
        bound_store["archive_bytes"].as_u64().is_some_and(|n| n > 0),
        "bound store must carry bytes: {bound_store}"
    );

    // 2) Archive: store from the live session, verify the endpoint
    //    snapshot carries a non-empty archive, then prove it
    //    survives save -> fresh load -> rebind seeding.
    // Archive stores run on the worker idle tick (no audio drive
    // needed — and a second drive bounce deadlocks against the
    // analysis thread, see the harvest note above), so just poll.
    let mut stored_archive: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_store_session_archive_json(audio, 0, region_id),
    )
    .unwrap();
    if stored_archive["ok"] != true {
        for _ in 0..120 {
            stored_archive = serde_json::from_str(
                &fixture
                    .core
                    .ara2_store_session_archive_json(audio, 0, region_id),
            )
            .unwrap();
            if stored_archive["ok"] == true {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    assert_eq!(stored_archive["ok"], true, "archive store: {stored_archive}");
    let archive_bytes = stored_archive["archive_bytes"]
        .as_u64()
        .expect("archive byte count");
    assert!(archive_bytes > 0, "archive must be non-empty: {stored_archive}");

    assert!(fixture.core.save_project(&fixture.path));
    let fresh = crate::HirariCore::new_offline().expect("fresh offline core");
    fresh
        .load_project_v2(&fixture.path)
        .expect("ARA project must load into a fresh core");
    let snapshot: serde_json::Value =
        serde_json::from_str(&fresh.ara2_document_snapshot_json()).unwrap();
    let archive_id = snapshot["document"]["archive_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        archive_id.contains("testplugin"),
        "archive id must survive the reload: {snapshot}"
    );
    // Rebind the session in the fresh core: the persisted archive
    // must seed the fresh worker (archive_bytes > 0 reported).
    let fresh_layout: serde_json::Value =
        serde_json::from_str(&fresh.get_project_layout_json()).unwrap();
    let fresh_track = fresh_layout
        .as_array()
        .expect("layout array")
        .iter()
        .find(|track| track["id"].as_u64() == Some(u64::from(audio)) || track["regions"].is_array())
        .and_then(|track| track["id"].as_u64())
        .map(|id| id as u32)
        .unwrap_or(audio);
    let fresh_region = fresh
        .get_project_layout_json()
        .parse::<serde_json::Value>()
        .ok()
        .and_then(|layout| {
            layout
                .as_array()?
                .iter()
                .find(|track| track["id"].as_u64() == Some(u64::from(fresh_track)))
                .and_then(|track| track["regions"].as_array())
                .and_then(|regions| regions.first())
                .and_then(|region| region["id"].as_u64())
                .map(|id| id as u32)
        })
        .unwrap_or(region_id);
    let rebound: serde_json::Value =
        serde_json::from_str(&fresh.ara2_bind_session_json(fresh_track, 0, fresh_region)).unwrap();
    assert_eq!(rebound["ok"], true, "fresh rebind: {rebound}");
    assert!(
        rebound["archive_bytes"].as_u64().is_some_and(|n| n > 0),
        "persisted archive must seed the fresh bind: {rebound}"
    );
}

// ARA2 session persistence: the bound document (with published
// segments) is part of the project file and comes back on load;
// invalid persisted state refuses at save.
#[test]
fn ara2_document_persists_with_the_project() {
    let fixture = CoreProjectLoadFixture::new("ara2-persist");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-persist-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let published: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(published["ok"], true, "publish must succeed: {published}");

    let mut document = fixture.document();
    let saved = document.ara2_document.clone().expect("build must carry ARA2 state");
    assert_eq!(saved.note_segments.len(), 1);
    assert_eq!(saved.note_segments[0].pitch, 12.0);
    document.save_atomic(&fixture.path).unwrap();

    fixture.core.ara2_unbind_document_json();
    assert!(fixture.core.ara2_document_snapshot_json().contains("\"document\":null"));
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project must hydrate");
    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(snapshot["document"]["note_segments"][0]["pitch"], 12.0);

    // A persisted segment outside the bound sample count refuses at save.
    let mut invalid = fixture.document();
    invalid.ara2_document.as_mut().unwrap().sample_count = 10;
    let bad_path = fixture.directory.join("bad.hirari");
    let error = invalid
        .save_atomic(bad_path.to_str().unwrap())
        .expect_err("out-of-range ARA2 segments must refuse");
    assert!(
        error.to_string().contains("ARA2"),
        "the refusal must name the ARA2 state: {error}"
    );
    assert!(!bad_path.exists());
}

// Analysis finalize drives the bound ARA2 document: pitch analysis
// becomes Ready and the fresh segments are published automatically.
#[test]
fn ara2_analysis_finalize_publishes_pitch_segments() {
    let fixture = CoreProjectLoadFixture::new("ara2-auto-publish");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-analysis-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let requested = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":48000}",
    );
    assert!(requested.contains("\"ok\":true"), "request: {requested}");

    assert!(fixture
        .core
        .analyze_region_audio_note_segments(audio, region_id, 48_000.0));

    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(snapshot["document"]["analyses"]["pitch"], "Ready");
    let segments = snapshot["document"]["note_segments"].as_array().unwrap();
    assert!(!segments.is_empty(), "analysis must publish segments: {snapshot}");
    let pitch = segments[0]["pitch"].as_f64().unwrap();
    assert!(
        (pitch - 69.0).abs() < 1.0,
        "440 Hz tone must publish near A4 (69), got {pitch}"
    );
}

// ARA2 mailbox window publish: argument bounds refuse first, an
// out-of-range window refuses, and a track without a sandbox plug-in
// reports the missing slot instead of pretending to publish.
#[test]
fn ara2_publish_region_audio_window_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-publish-window");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-window-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 0,
        ))
        .unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let oversized: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 8_193,
        ))
        .unwrap();
    assert_eq!(oversized["code"], "invalid_ara2_audio_request");

    let out_of_bounds: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 4_700, 512,
        ))
        .unwrap();
    assert_eq!(out_of_bounds["code"], "ara2_range_out_of_bounds");
    assert_eq!(out_of_bounds["available_frames"], 4_800);

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 512,
        ))
        .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 live-session request: invalid ids refuse, unknown regions
// refuse, and a track without a sandbox plug-in reports the missing
// slot (the request would otherwise land in the worker mailbox).
#[test]
fn ara2_bind_session_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-bind-session");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-session-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let missing_region: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, 999)).unwrap();
    assert_eq!(missing_region["code"], "ara2_source_unavailable");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");

    let unbind_missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_unbind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(unbind_missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 harvest-and-apply: invalid ids refuse, an unbound endpoint
// refuses, and a bound document without a sandbox plug-in reports
// the missing slot.
#[test]
fn ara2_harvest_and_apply_validates_binding_and_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-harvest-window");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-harvest-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 archive store: invalid ids refuse, an unbound endpoint
// refuses, and a bound document without a sandbox plug-in reports
// the missing slot.
#[test]
fn ara2_store_session_archive_validates_binding_and_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-store-archive");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-archive-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 editor-view state: an invalid track refuses, and a track
// without a sandbox plug-in reports the missing slot.
#[test]
fn ara2_editor_view_state_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-editor-view");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_editor_view_state_json(0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");

    let invalid_parent: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(0, 0, 42)).unwrap();
    assert_eq!(invalid_parent["code"], "invalid_ara2_audio_request");
    let missing_parent_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, 42)).unwrap();
    assert_eq!(missing_parent_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 editor content-scale publish + resize ack: invalid inputs
// refuse before slot resolution and a missing slot reports the
// slot code for both new diagnostics.
#[test]
fn ara2_editor_content_scale_and_resize_ack_diagnostics() {
    let fixture = CoreProjectLoadFixture::new("ara2-editor-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let invalid_track: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(0, 0, 1.5)).unwrap();
    assert_eq!(invalid_track["code"], "invalid_ara2_audio_request");
    let invalid_track_ack: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_ack_editor_resize_json(0, 0)).unwrap();
    assert_eq!(invalid_track_ack["code"], "invalid_ara2_audio_request");

    // Rejected scales never reach slot resolution: non-finite and
    // out-of-window values keep the previously published scale.
    for scale in [f64::NAN, f64::INFINITY, 0.0, 0.1, 100.0] {
        let rejected: serde_json::Value =
            serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(audio, 0, scale))
                .unwrap();
        assert_eq!(
            rejected["code"], "invalid_ara2_editor_content_scale",
            "scale {scale} must be rejected"
        );
    }

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(audio, 0, 1.5))
            .unwrap();
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
    let missing_ack_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_ack_editor_resize_json(audio, 0)).unwrap();
    assert_eq!(missing_ack_slot["code"], "ara2_sandbox_slot_unavailable");

    // The ok-path handshake fields (`content_scale`,
    // `resize_requested` in `ara2_editor_view_state_json`) forward
    // the host-level size state proven by the sandbox-host tests;
    // a live slot needs the plugin-edit fixture context this
    // project fixture does not provide, so this test pins the
    // refusal surface deterministically.
}

// Tempo detection: a 126 BPM click region detects within tolerance,
// detection alone leaves the project tempo untouched, and applying
// moves the project tempo to the detected value.
#[test]
fn detect_region_tempo_finds_click_tempo_and_applies() {
    let fixture = CoreProjectLoadFixture::new("tempo-detect");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let sample_rate = 48_000u32;
    let frames = sample_rate * 8;
    let beat = sample_rate as f64 * 60.0 / 126.0;
    let mut mono = vec![0.0f32; frames as usize];
    let mut position = 0.0f64;
    while (position as usize) < frames as usize {
        let start = position as usize;
        for i in 0..(sample_rate as usize * 3 / 100) {
            if start + i >= mono.len() {
                break;
            }
            let decay = (-(i as f64) / (sample_rate as f64 * 0.008)).exp();
            let noise = ((i * 37 + 11) % 13) as f32 / 13.0 - 0.5;
            mono[start + i] = (0.9 * decay as f32) * (0.5 + noise);
        }
        position += beat;
    }
    let mut wav = Vec::with_capacity(44 + frames as usize * 4);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(frames * 4).to_le_bytes());
    for sample in &mono {
        let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    let wav_path = fixture.directory.join("tempo-clicks.wav");
    std::fs::write(&wav_path, &wav).expect("fixture wav must be writable");
    assert!(fixture
        .core
        .add_region(audio, wav_path.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(0, 0, false)).unwrap();
    assert_eq!(invalid["code"], "invalid_tempo_detection_request");
    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, 999, false)).unwrap();
    assert_eq!(missing["code"], "tempo_source_unavailable");

    let before = fixture.core.get_tempo();
    let detected: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, region_id, false))
            .unwrap();
    assert_eq!(detected["ok"], true, "detection must succeed: {detected}");
    let bpm = detected["bpm"].as_f64().expect("bpm field");
    assert!((bpm - 126.0).abs() <= 2.0, "expected ~126 BPM, got {bpm}");
    assert!(detected["confidence"].as_f64().unwrap() > 0.5);
    assert_eq!(detected["applied"], false);
    assert_eq!(fixture.core.get_tempo(), before);

    let applied: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, region_id, true))
            .unwrap();
    assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
    assert_eq!(applied["applied"], true);
    assert!((f64::from(fixture.core.get_tempo()) - 126.0).abs() <= 2.0);
}

// Video track kind: creation accepts code 5, rejects 6, layout
// reports the Video type, and the kind survives a project save/load.
#[test]
fn video_track_kind_persists_and_round_trips() {
    let fixture = CoreProjectLoadFixture::new("video-track-kind");

    let unsupported: serde_json::Value =
        serde_json::from_str(&fixture.core.add_track_diagnostic_json(6)).unwrap();
    assert_eq!(unsupported["code"], "unsupported_track_type");

    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let layout: serde_json::Value =
        serde_json::from_str(&fixture.core.get_project_layout_json()).unwrap();
    let tracks = layout.as_array().expect("layout tracks array");
    let track = tracks
        .iter()
        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(video)))
        .expect("video track in layout");
    assert_eq!(track["type"], "Video");

    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("project save must succeed");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project load must succeed");
    let layout: serde_json::Value =
        serde_json::from_str(&fixture.core.get_project_layout_json()).unwrap();
    let tracks = layout.as_array().expect("layout tracks array after load");
    let track = tracks
        .iter()
        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(video)))
        .expect("video track in layout after load");
    assert_eq!(track["type"], "Video");
}
