

// Batch 526: the let-ring flag persists on the note contract
// (additive field): marked notes serialize with
// `"let_ring":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_let_ring_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("let_ring"),
        "plain note must not serialize let_ring: {plain}"
    );
    note.let_ring = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"let_ring\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.let_ring);
    let legacy = marked.replace(",\"let_ring\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.let_ring);
}

// Batch 531: the slash-head flag persists on the note
// contract (additive field): marked notes serialize with
// `"slash_head":true`, plain notes (and legacy documents
// without the field) stay byte-identical and load unmarked.
#[test]
fn note_slash_head_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("slash_head"),
        "plain note must not serialize slash_head: {plain}"
    );
    note.slash_head = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"slash_head\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.slash_head);
    let legacy = marked.replace(",\"slash_head\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.slash_head);
}

// Batch 532: the string number persists on the note contract
// (additive field): nonzero digits serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the digit to 0..=6.
#[test]
fn note_string_number_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("string_number"),
        "plain note must not serialize string_number: {plain}"
    );
    assert!(note.validate().is_ok());
    note.string_number = 4;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"string_number\":4"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.string_number, 4);
    let legacy = marked.replace(",\"string_number\":4", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.string_number, 0);
    note.string_number = 7;
    assert!(note.validate().is_err(), "string 7 must refuse validation");
}

// Batch 533: the parenthesized flag persists on the note
// contract (additive field): marked notes serialize with
// `"parenthesized":true`, plain notes (and legacy documents
// without the field) stay byte-identical and load unmarked.
#[test]
fn note_parenthesized_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
        lyric: String::new(),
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
    
        muted: false,};
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"parenthesized\""),
        "plain note must not serialize parenthesized: {plain}"
    );
    note.parenthesized = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"parenthesized\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.parenthesized);
    let legacy = marked.replace(",\"parenthesized\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.parenthesized);
}

// ARA2 region binding: the endpoint binds to a live engine region's
// real metadata, and unknown regions refuse.
#[test]
fn ara2_bind_region_document_uses_engine_metadata() {
    let fixture = CoreProjectLoadFixture::new("ara2-bind-region");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    assert_eq!(bound["sample_count"], 4_800);
    assert_eq!(bound["channels"], 2);
    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(
        snapshot["document"]["region_id"],
        format!("track:{audio}:region:{region_id}")
    );
    assert_eq!(snapshot["document"]["sample_count"], 4_800);

    // The bound document accepts the analysis lifecycle.
    let requested = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":4800}",
    );
    assert!(requested.contains("\"ok\":true"), "analysis request: {requested}");

    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, 999))
            .unwrap();
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["code"], "ara2_source_unavailable");
}

// ARA2 pitch publishing: VariAudio segments become the bound
// document's note segments with sample-domain bounds and semitone
// pitches; publishing before binding refuses.
#[test]
fn ara2_publish_region_pitch_segments_from_vari_audio() {
    let fixture = CoreProjectLoadFixture::new("ara2-publish");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-publish-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 1200.0));

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(unbound["ok"], false, "publish before bind must refuse: {unbound}");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let published: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(published["ok"], true, "publish must succeed: {published}");
    assert_eq!(published["segments"], 2);

    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    let segments = snapshot["document"]["note_segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0]["start_sample"], 0);
    assert_eq!(segments[0]["end_sample"], 2_400);
    assert_eq!(segments[0]["pitch"], 12.0);
    assert_eq!(segments[1]["start_sample"], 2_400);
    assert_eq!(segments[1]["pitch"], 13.0);
    assert_eq!(segments[1]["formant"], 2.0);
}

// ARA2 replay: edited partner segments land back in the VariAudio
// store (pitch becomes detected, formant ratio becomes offset) as one
// undo step; replaying against a different region refuses.
#[test]
fn ara2_apply_region_pitch_segments_replays_into_the_store() {
    let fixture = CoreProjectLoadFixture::new("ara2-apply");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-apply-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 1200.0));

    // Unbound endpoint refuses.
    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let edited = fixture.core.ara2_set_note_segments_json(
        "[{\"id\":\"n1\",\"start_sample\":0,\"end_sample\":2400,\"pitch\":24.0,\"gain_db\":0.0,\"formant\":2.0},\
         {\"id\":\"n2\",\"start_sample\":2400,\"end_sample\":4800,\"pitch\":36.0,\"gain_db\":0.0,\"formant\":0.5}]",
    );
    assert!(edited.contains("\"ok\":true"), "set segments: {edited}");

    let applied: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
    assert_eq!(applied["segments"], 2);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].detected_pitch_cents, 2400.0);
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 1200.0);
    assert_eq!(segments[1].detected_pitch_cents, 3600.0);
    assert_eq!(segments[1].formant_offset_cents, -1200.0);

    // Wrong region refuses without changes.
    let mismatch: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, 999))
            .unwrap();
    assert_eq!(mismatch["code"], "ara2_document_mismatch");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].detected_pitch_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 1200.0);
    assert_eq!(segments[1].pitch_offset_cents, 1300.0);
}

/// Linux-only: the X11 root window id (the parent the real plugin's
/// editor view attaches under in this test). Returns None on
/// non-Linux targets or when no display is reachable — the test
/// then skips, exactly like the multi-out fixture guard.
#[cfg(target_os = "linux")]
fn x11_root_window_id() -> Option<u64> {
    use std::ffi::c_void;
    #[link(name = "X11")]
    extern "C" {
        fn XOpenDisplay(display_name: *const std::ffi::c_char) -> *mut c_void;
        fn XDefaultRootWindow(display: *mut c_void) -> u64;
        fn XCloseDisplay(display: *mut c_void) -> i32;
    }
    unsafe {
        let display = XOpenDisplay(std::ptr::null());
        if display.is_null() {
            return None;
        }
        let root = XDefaultRootWindow(display);
        let _ = XCloseDisplay(display);
        (root != 0).then_some(root)
    }
}

/// Batch 451: real-fixture ARA editor lifecycle end to end.
/// Inserts the vendored ARATestPlugInAra2.vst3 (real ARA factory,
/// editor view, playback renderer) into the sandbox, binds the
/// live session to a real region, publishes a nonzero X11 parent,
/// and proves the whole chain through the public JSON surface:
/// worker probe reports the ARA factory, the live session binds
/// on restart, the editor view becomes available/created/
/// attached under the parent, and close detaches it honestly
/// (restarted away, stash cleared). Skips cleanly when the
/// fixture, the SDK worker, or an X display is unavailable.
#[cfg(target_os = "linux")]
#[test]
fn ara2_real_fixture_editor_lifecycle_attach_and_close() {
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
        eprintln!("ARA lifecycle test skipped: no HIRARI_ARA_FIXTURE");
        return;
    };
    let Some(parent_handle) = x11_root_window_id() else {
        eprintln!("ARA lifecycle test skipped: no X11 display");
        return;
    };
    // Same admission contract as the multi-out fixture test: the
    // parent dir must be a scan root before admission runs.
    if let Some(parent) = fixture_path.parent() {
        let existing = std::env::var("HIRARI_PLUGIN_PATHS").unwrap_or_default();
        std::env::set_var(
            "HIRARI_PLUGIN_PATHS",
            if existing.is_empty() {
                parent.to_string_lossy().into_owned()
            } else {
                format!("{existing}:{}", parent.to_string_lossy())
            },
        );
    }
    let fixture = CoreProjectLoadFixture::new("ara2-lifecycle");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-lifecycle-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .apply_audio_config(48_000, 512));
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    // Factory probe first: the worker must report the ARA factory
    // for this exact bundle (the capability gate auto-bind uses).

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

    // Bind the live session to the region (endpoint + worker cache).
    let bound_doc: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_bind_region_document_json("Aratest", audio, region_id),
    )
    .unwrap();
    assert_eq!(bound_doc["ok"], true, "endpoint bind: {bound_doc}");
    let bound_session: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(bound_session["ok"], true, "session bind: {bound_session}");

    // Publish the parent: this restarts the worker, which rebinds
    // the session and attaches the editor view under the parent.
    let parented: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, parent_handle))
            .unwrap();
    assert_eq!(parented["ok"], true, "parent publish: {parented}");

    // Poll the mailbox view state until the attach lands (the worker
    // restart + bind is asynchronous).
    let mut state: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        state =
            serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if state["available"] == true && state["created"] == true && state["attached"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(state["ok"], true, "editor view state: {state}");
    assert_eq!(state["available"], true, "editor view must be available: {state}");
    assert_eq!(state["created"], true, "editor view must be created: {state}");
    assert_eq!(state["attached"], true, "editor view must attach under the parent: {state}");

    // Close: the live-attached editor must be restarted away, not
    // merely reported closed.
    let closed: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(audio, 0)).unwrap();
    assert_eq!(closed["ok"], true, "close: {closed}");
    assert_eq!(closed["was_attached"], true, "close must see the live editor: {closed}");
    assert_eq!(closed["detached"], true, "close must detach: {closed}");
    assert_eq!(closed["restarted"], true, "close must restart the worker: {closed}");

    // And the view state agrees afterwards (no longer attached).
    let mut after: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        after = serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if after["attached"] != true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_ne!(after["attached"], true, "editor must stay detached after close: {after}");
}
