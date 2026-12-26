

#[test]
fn track_stack_save_prunes_stranded_member() {
    let fixture = CoreProjectLoadFixture::new("stack-strand");
    let keeper = fixture.core.add_audio_track();
    let gone = fixture.core.add_audio_track();
    assert_ne!(keeper, 0);
    assert_ne!(gone, 0);
    assert!(fixture
        .core
        .upsert_track_stack(743, "Strand Stack", &[keeper, gone], 1.0, false));
    let mut both = vec![keeper, gone];
    both.sort_unstable();

    // Delete through the engine directly so the Core stack mirror is
    // stranded with a dead member (the purge bypass).
    assert!(
        fixture
            .core
            .engine_opt()
            .expect("engine must exist")
            .remove_track(gone),
        "direct engine delete must succeed and strand the stack member"
    );
    let mirror: Vec<crate::project_contracts::TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert_eq!(
        mirror[0].member_track_ids, both,
        "precondition: the mirror still lists the dead member"
    );

    let document = fixture.document();
    assert_eq!(document.track_stacks.len(), 1);
    assert_eq!(
        document.track_stacks[0].member_track_ids,
        vec![keeper],
        "save must prune the dead stack member: {:?}",
        document.track_stacks[0].member_track_ids
    );
    assert_eq!(document.track_stack_base_volumes.len(), 1);
    assert_eq!(document.track_stack_base_volumes[0].track_id, keeper);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the stranded stack member pruned");
    let mirror_after: Vec<crate::project_contracts::TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert_eq!(
        mirror_after[0].member_track_ids, both,
        "the save-time prune must not rewrite the stack mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.track_stacks.len(), 1);
    assert_eq!(reloaded.track_stacks[0].member_track_ids.len(), 1);
    assert!(
        reloaded
            .tracks
            .iter()
            .any(|track| track.id == reloaded.track_stacks[0].member_track_ids[0]),
        "the reloaded stack member must reference a live track"
    );
}

// Track visuals (packed color + hide) mirror the chord-follow lifecycle:
// the core mirror overlays the document tracks at save, load rebuilds it
// with native-id remapping, and legacy documents stay byte-identical.
#[test]
fn track_visuals_survive_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("track-visual-roundtrip");
    let colored = fixture.core.add_audio_track();
    let hidden_only = fixture.core.add_midi_track();
    let plain = fixture.core.add_audio_track();
    assert_ne!(colored, 0);
    assert_ne!(hidden_only, 0);
    assert_ne!(plain, 0);
    assert!(fixture.core.set_track_name(colored, "Visual Colored"));
    assert!(fixture.core.set_track_name(hidden_only, "Visual Hidden"));
    assert!(fixture.core.set_track_name(plain, "Visual Plain"));
    assert!(fixture.core.set_track_color(colored, 0x33_66_CC));
    assert!(fixture.core.set_track_hidden(colored, true));
    assert!(fixture.core.set_track_hidden(hidden_only, true));
    assert_eq!(fixture.core.track_color(colored), Some(0x33_66_CC));
    assert!(fixture.core.track_hidden(colored));
    assert_eq!(fixture.core.track_color(hidden_only), None);
    assert!(fixture.core.track_hidden(hidden_only));
    assert_eq!(fixture.core.track_color(plain), None);
    assert!(!fixture.core.track_hidden(plain));

    // The saved document carries the attributes on the tracks only.
    let mut document = fixture.document();
    let saved_colored = document
        .tracks
        .iter()
        .find(|track| track.id == colored)
        .expect("the colored track must be in the document");
    assert_eq!(saved_colored.color, Some(0x33_66_CC));
    assert!(saved_colored.hidden);
    let saved_hidden = document
        .tracks
        .iter()
        .find(|track| track.id == hidden_only)
        .expect("the hidden track must be in the document");
    assert_eq!(saved_hidden.color, None);
    assert!(saved_hidden.hidden);
    let saved_plain = document
        .tracks
        .iter()
        .find(|track| track.id == plain)
        .expect("the plain track must be in the document");
    assert_eq!(saved_plain.color, None);
    assert!(!saved_plain.hidden);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("\"color\": 3368652"), "color must serialize: {raw}");
    assert!(raw.contains("\"hidden\": true"), "hide must serialize: {raw}");

    // Reload remaps native track ids; the mirror follows the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with track visuals must hydrate");
    let reloaded_colored = fixture.track_id("Visual Colored");
    let reloaded_hidden = fixture.track_id("Visual Hidden");
    let reloaded_plain = fixture.track_id("Visual Plain");
    assert_eq!(fixture.core.track_color(reloaded_colored), Some(0x33_66_CC));
    assert!(fixture.core.track_hidden(reloaded_colored));
    assert_eq!(fixture.core.track_color(reloaded_hidden), None);
    assert!(fixture.core.track_hidden(reloaded_hidden));
    assert_eq!(fixture.core.track_color(reloaded_plain), None);
    assert!(!fixture.core.track_hidden(reloaded_plain));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 2, "exactly the two non-default tracks: {mirror:?}");
    assert!(mirror.iter().any(|row| row.track_id == reloaded_colored
        && row.color == Some(0x33_66_CC)
        && row.hidden));
    assert!(mirror.iter().any(|row| row.track_id == reloaded_hidden
        && row.color.is_none()
        && row.hidden));

    // Legacy document: no color/hidden keys in the layout, fields load
    // as defaults and reserialize without the keys (byte-stable).
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert_eq!(legacy.tracks[0].color, None);
    assert!(!legacy.tracks[0].hidden);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    let value: serde_json::Value = serde_json::from_str(&reserialized).unwrap();
    let track = value["tracks"][0].as_object().expect("track object");
    assert!(!track.contains_key("color"), "legacy track must stay key-free: {track:?}");
    assert!(!track.contains_key("hidden"), "legacy track must stay key-free: {track:?}");
    assert!(!reserialized.contains("\"hidden\""), "legacy document must stay byte-stable");
    document = legacy;
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.tracks[0].color, None);
    assert!(!loaded.tracks[0].hidden);
    let second_path = fixture
        .directory
        .join("resaved-legacy-visual.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn track_visual_setters_reject_invalid_color_and_unknown_track() {
    let fixture = CoreProjectLoadFixture::new("track-visual-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    // Packed 0x00RRGGBB only: the top byte must be zero.
    assert!(!fixture.core.set_track_color(audio, 0x1_000000));
    let rejected: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_color_diagnostic_json(audio, 0x1_000000))
            .unwrap();
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "invalid_track_color");
    assert_eq!(fixture.core.track_color(audio), None);
    assert_eq!(fixture.core.track_visuals_json(), "[]");

    // The boundary itself is accepted.
    assert!(fixture.core.set_track_color(audio, 0xFF_FFFF));
    assert_eq!(fixture.core.track_color(audio), Some(0xFF_FFFF));

    // Unknown and zero tracks are refused by both setters.
    assert!(!fixture.core.set_track_color(999_999, 0x112233));
    assert!(!fixture.core.set_track_hidden(999_999, true));
    assert!(!fixture.core.set_track_color(0, 0x112233));
    assert!(!fixture.core.set_track_hidden(0, true));
    let unknown: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_hidden_diagnostic_json(999_999, true))
            .unwrap();
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["code"], "track_not_found");
    let invalid_id: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_color_diagnostic_json(0, 0x112233)).unwrap();
    assert_eq!(invalid_id["code"], "invalid_track_id");

    // Unhiding a colored track keeps its color row; unhiding a
    // colorless track drops the row entirely.
    assert!(fixture.core.set_track_hidden(audio, true));
    assert!(fixture.core.set_track_hidden(audio, false));
    assert_eq!(fixture.core.track_color(audio), Some(0xFF_FFFF));
    assert!(!fixture.core.track_hidden(audio));
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    assert!(fixture.core.set_track_hidden(midi, true));
    assert!(fixture.core.set_track_hidden(midi, false));
    let mirror: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert!(
        mirror.iter().all(|row| row["track_id"].as_u64() != Some(u64::from(midi))),
        "a cleared colorless row must be dropped: {mirror:?}"
    );

    // The document validator is fail-closed at the same bound.
    let mut document = fixture.document();
    document.tracks[0].color = Some(0x1_000000);
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range track color must be refused");
    assert!(
        error.to_string().contains("color"),
        "the refusal must name the color: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn track_visuals_follow_track_lifetime() {
    let fixture = CoreProjectLoadFixture::new("track-visual-lifetime");
    let removed = fixture.core.add_audio_track();
    let kept = fixture.core.add_midi_track();
    assert_ne!(removed, 0);
    assert_ne!(kept, 0);
    assert!(fixture.core.set_track_color(removed, 0xAA_BB_CC));
    assert!(fixture.core.set_track_hidden(removed, true));
    assert!(fixture.core.set_track_color(kept, 0x11_2233));

    assert!(fixture.core.remove_track(removed));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 1, "removal must purge the mirror row: {mirror:?}");
    assert_eq!(mirror[0].track_id, kept);
    assert_eq!(mirror[0].color, Some(0x11_2233));

    // Saving after the removal stays valid and carries no stale row.
    let document = fixture.document();
    assert!(document.tracks.iter().all(|track| track.id != removed));
    assert!(document
        .tracks
        .iter()
        .all(|track| track.color.is_none_or(|color| color <= 0xFF_FFFF)));
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project saved after removal must hydrate");
    // Native ids are remapped on load (the kept track may reuse the
    // removed track's old id), so address the survivor through the
    // reloaded document instead of the stale pre-remap id.
    let reloaded = fixture.document();
    assert_eq!(reloaded.tracks.len(), 1);
    let survivor = reloaded.tracks[0].id;
    assert_eq!(fixture.core.track_color(survivor), Some(0x11_2233));
    assert!(!fixture.core.track_hidden(survivor));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 1);
    assert_eq!(mirror[0].track_id, survivor);

    // new_project clears the mirror.
    assert!(fixture.core.set_track_hidden(survivor, true));
    fixture.core.new_project();
    assert_eq!(fixture.core.track_visuals_json(), "[]");
    assert_eq!(fixture.core.track_color(survivor), None);
    assert!(!fixture.core.track_hidden(survivor));
}

// Input-monitor tri-state (Auto/In/Off): the engine runtime is the
// live truth, the core mirror + document track field persist it. Non-
// Auto modes serialize on the track; legacy documents stay key-free.
#[test]
fn input_monitor_modes_survive_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("input-monitor-roundtrip");
    let off_track = fixture.core.add_audio_track();
    let in_track = fixture.core.add_audio_track();
    let auto_track = fixture.core.add_midi_track();
    assert_ne!(off_track, 0);
    assert_ne!(in_track, 0);
    assert_ne!(auto_track, 0);
    assert!(fixture.core.set_track_name(off_track, "Monitor Off"));
    assert!(fixture.core.set_track_name(in_track, "Monitor In"));
    assert!(fixture.core.set_track_name(auto_track, "Monitor Auto"));

    // Fresh tracks read Auto from the engine, never a guessed default.
    assert_eq!(fixture.core.track_input_monitor_mode(off_track), Some(0));

    // Diagnostic twin accepts Off and reports the stored mode back.
    let accepted: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(off_track, 2, 0, 1),
    )
    .unwrap();
    assert_eq!(accepted["ok"], true, "diagnostic must accept: {accepted}");
    assert_eq!(accepted["input_monitor_mode"], 2);
    let read_back: serde_json::Value =
        serde_json::from_str(&fixture.core.track_input_monitor_mode_diagnostic_json(off_track))
            .unwrap();
    assert_eq!(read_back["ok"], true);
    assert_eq!(read_back["input_monitor_mode"], 2);

    assert!(fixture.core.set_track_input_monitor_mode_channels(in_track, 1, 0, 1));
    assert_eq!(fixture.core.track_input_monitor_mode(off_track), Some(2));
    assert_eq!(fixture.core.track_input_monitor_mode(in_track), Some(1));
    assert_eq!(fixture.core.track_input_monitor_mode(auto_track), Some(0));

    // Invalid mode / unknown track are refused by setter and diagnostic.
    assert!(!fixture.core.set_track_input_monitor_mode_channels(in_track, 3, 0, 1));
    assert_eq!(fixture.core.track_input_monitor_mode(in_track), Some(1));
    let invalid_mode: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(in_track, 3, 0, 1),
    )
    .unwrap();
    assert_eq!(invalid_mode["ok"], false);
    assert_eq!(invalid_mode["code"], "invalid_input_monitor_mode");
    assert!(!fixture.core.set_track_input_monitor_mode_channels(999_999, 1, 0, 1));
    let unknown: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(999_999, 1, 0, 1),
    )
    .unwrap();
    assert_eq!(unknown["code"], "track_not_found");
    assert_eq!(fixture.core.track_input_monitor_mode(999_999), None);

    // The saved document carries the modes on exactly the non-Auto tracks.
    let document = fixture.document();
    let saved_off = document
        .tracks
        .iter()
        .find(|track| track.id == off_track)
        .expect("the Off track must be in the document");
    assert_eq!(saved_off.input_monitor_mode, 2);
    let saved_in = document
        .tracks
        .iter()
        .find(|track| track.id == in_track)
        .expect("the In track must be in the document");
    assert_eq!(saved_in.input_monitor_mode, 1);
    let saved_auto = document
        .tracks
        .iter()
        .find(|track| track.id == auto_track)
        .expect("the Auto track must be in the document");
    assert_eq!(saved_auto.input_monitor_mode, 0);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("\"input_monitor_mode\": 2"),
        "Off mode must serialize: {raw}"
    );

    // Reload remaps native ids; mirror and engine both follow the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with monitor modes must hydrate");
    let reloaded_off = fixture.track_id("Monitor Off");
    let reloaded_in = fixture.track_id("Monitor In");
    let reloaded_auto = fixture.track_id("Monitor Auto");
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_off), Some(2));
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_in), Some(1));
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_auto), Some(0));
    let mirror: Vec<crate::project_contracts::TrackInputMonitorContract> =
        serde_json::from_str(&fixture.core.input_monitor_modes_json()).unwrap();
    assert_eq!(mirror.len(), 2, "exactly the two non-Auto tracks: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_off && row.input_monitor_mode == 2));
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_in && row.input_monitor_mode == 1));

    // Removal purges the mirror row; new_project clears the table.
    assert!(fixture.core.remove_track(reloaded_off));
    let mirror: Vec<crate::project_contracts::TrackInputMonitorContract> =
        serde_json::from_str(&fixture.core.input_monitor_modes_json()).unwrap();
    assert_eq!(mirror.len(), 1, "removal must purge the mirror row: {mirror:?}");
    assert_eq!(mirror[0].track_id, reloaded_in);
    fixture.core.new_project();
    assert_eq!(fixture.core.input_monitor_modes_json(), "[]");

    // Legacy document: no mode key, loads as Auto, resaves key-free.
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert_eq!(legacy.tracks[0].input_monitor_mode, 0);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    assert!(
        !reserialized.contains("input_monitor_mode"),
        "legacy document must stay byte-stable: {reserialized}"
    );

    // The document validator refuses an out-of-range mode fail-closed.
    let mut invalid = legacy.clone();
    invalid.tracks[0].input_monitor_mode = 3;
    let error = invalid
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range monitor mode must be refused");
    assert!(
        error.to_string().contains("input monitor"),
        "the refusal must name the mode: {error}"
    );
}

// Track deactivation (round-14 P3): the engine runtime is the live
// truth, the core mirror + document track field persist it. Deactivated
// tracks serialize on the track; legacy documents stay key-free.
#[test]
fn track_deactivation_survives_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("track-deactivate-roundtrip");
    let off_track = fixture.core.add_audio_track();
    let live_track = fixture.core.add_midi_track();
    assert_ne!(off_track, 0);
    assert_ne!(live_track, 0);
    assert!(fixture.core.set_track_name(off_track, "Deactivated"));
    assert!(fixture.core.set_track_name(live_track, "Live"));

    // Fresh tracks read active from the engine, never a guessed default.
    assert_eq!(fixture.core.track_deactivated(off_track), Some(false));
    assert_eq!(fixture.core.track_deactivated(live_track), Some(false));

    // Diagnostic twin accepts deactivation and reports the flag back.
    let accepted: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_deactivated_diagnostic_json(off_track, true),
    )
    .unwrap();
    assert_eq!(accepted["ok"], true, "diagnostic must accept: {accepted}");
    assert_eq!(accepted["deactivated"], true);
    let read_back: serde_json::Value =
        serde_json::from_str(&fixture.core.track_deactivated_diagnostic_json(off_track)).unwrap();
    assert_eq!(read_back["ok"], true);
    assert_eq!(read_back["deactivated"], true);

    // The bool facade reads/writes the same engine flag; the mirror
    // follows every bridge write path.
    assert!(fixture.core.set_track_deactivated(live_track, true));
    assert!(fixture.core.set_track_deactivated(live_track, false));
    assert_eq!(fixture.core.track_deactivated(off_track), Some(true));
    assert_eq!(fixture.core.track_deactivated(live_track), Some(false));
    let mirror: Vec<crate::project_contracts::TrackDeactivatedContract> =
        serde_json::from_str(&fixture.core.deactivated_tracks_json()).unwrap();
    assert_eq!(mirror.len(), 1, "exactly the deactivated track: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == off_track && row.deactivated));

    // Unknown tracks are refused by the facade, the diagnostic setter
    // and the diagnostic getter.
    assert!(!fixture.core.set_track_deactivated(999_999, true));
    let unknown: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_deactivated_diagnostic_json(999_999, true),
    )
    .unwrap();
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["code"], "track_not_found");
    assert_eq!(fixture.core.track_deactivated(999_999), None);
    let unknown_read: serde_json::Value =
        serde_json::from_str(&fixture.core.track_deactivated_diagnostic_json(999_999)).unwrap();
    assert_eq!(unknown_read["code"], "track_not_found");

    // The saved document carries the flag on exactly the deactivated track.
    let document = fixture.document();
    let saved_off = document
        .tracks
        .iter()
        .find(|track| track.id == off_track)
        .expect("the deactivated track must be in the document");
    assert!(saved_off.deactivated);
    let saved_live = document
        .tracks
        .iter()
        .find(|track| track.id == live_track)
        .expect("the live track must be in the document");
    assert!(!saved_live.deactivated);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("\"deactivated\": true"),
        "deactivation must serialize: {raw}"
    );

    // Reload remaps native ids; mirror and engine both follow the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with deactivation must hydrate");
    let reloaded_off = fixture.track_id("Deactivated");
    let reloaded_live = fixture.track_id("Live");
    assert_eq!(fixture.core.track_deactivated(reloaded_off), Some(true));
    assert_eq!(fixture.core.track_deactivated(reloaded_live), Some(false));
    let mirror: Vec<crate::project_contracts::TrackDeactivatedContract> =
        serde_json::from_str(&fixture.core.deactivated_tracks_json()).unwrap();
    assert_eq!(mirror.len(), 1, "exactly the deactivated track: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_off && row.deactivated));

    // Reactivation writes through the engine and clears the mirror row.
    assert!(fixture.core.set_track_deactivated(reloaded_off, false));
    assert_eq!(fixture.core.track_deactivated(reloaded_off), Some(false));
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");
    assert!(fixture.core.set_track_deactivated(reloaded_off, true));

    // Removal purges the mirror row; new_project clears the table.
    assert!(fixture.core.remove_track(reloaded_off));
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");
    assert!(fixture.core.set_track_deactivated(reloaded_live, true));
    fixture.core.new_project();
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");

    // Legacy document: no deactivated key, loads as active, resaves
    // key-free (byte-identical for this field).
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert!(!legacy.tracks[0].deactivated);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    assert!(
        !reserialized.contains("deactivated"),
        "legacy document must stay byte-stable: {reserialized}"
    );
}

// --- Missing / changed plugin placeholders (round-14 P1-1) ---

struct MissingSlotSpec {
    path: String,
    plugin_id: String,
    binary_hash: String,
    vendor: Option<String>,
    plugin_version: String,
    state_blob: Vec<u8>,
    gui_state: Vec<u8>,
    editor_open: bool,
    parameter_values: Vec<f32>,
    bypassed: bool,
}

fn plugin_format_for_test_path(path: &str) -> crate::project_contracts::PluginFormat {
    use crate::project_contracts::PluginFormat;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".clap") {
        PluginFormat::Clap
    } else if lower.ends_with(".vst3") {
        PluginFormat::Vst3
    } else if lower.ends_with(".component") {
        PluginFormat::AudioUnit
    } else {
        PluginFormat::BuiltIn
    }
}

fn document_with_sandbox_slots(
    fixture: &CoreProjectLoadFixture,
    audio: u32,
    slots: Vec<MissingSlotSpec>,
) -> crate::project::ProjectDocument {
    let mut document = fixture.document();
    let schema = crate::project::PLUGIN_STATE_SCHEMA_VERSION;
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the audio track must be in the document");
    track.plugin_types = vec![u32::MAX; slots.len()];
    track.plugin_bypasses = slots.iter().map(|slot| slot.bypassed).collect();
    track.plugin_parameter_values = slots
        .iter()
        .map(|slot| slot.parameter_values.clone())
        .collect();
    track.plugin_states = vec![Vec::new(); slots.len()];
    track.plugin_gui_states = slots.iter().map(|slot| slot.gui_state.clone()).collect();
    track.plugin_state_versions = vec![schema; slots.len()];
    track.sandbox_plugin_paths = slots.iter().map(|slot| slot.path.clone()).collect();
    track.sandbox_plugin_states = slots.iter().map(|slot| slot.state_blob.clone()).collect();
    track.sandbox_plugin_state_versions = vec![schema; slots.len()];
    document
        .plugin_instances
        .retain(|instance| instance.track_id != audio);
    for (slot_index, spec) in slots.into_iter().enumerate() {
        document.plugin_instances.push(crate::project_contracts::PluginInstanceContract {
            instance_id: format!("track:{audio}:slot:{slot_index}"),
            track_id: audio,
            slot_index: slot_index as u32,
            format: plugin_format_for_test_path(&spec.path),
            bundle_path: spec.path,
            plugin_id: spec.plugin_id,
            bus_layout: Vec::new(),
            output_buses: Vec::new(),
            component_ids: Vec::new(),
            input_channels: 0,
            output_channels: 2,
            sidechain_channels: 0,
            parameter_ids: Vec::new(),
            parameter_values: spec.parameter_values,
            latency_samples: 0,
            state_blob: spec.state_blob,
            gui_state: spec.gui_state,
            editor_open: spec.editor_open,
            bypassed: spec.bypassed,
            offline: false,
            quarantined: false,
            binary_hash: spec.binary_hash,
            capability: "sandbox".to_owned(),
            vendor: spec.vendor.clone(),
            plugin_version: spec.plugin_version.clone(),
            architecture: std::env::consts::ARCH.to_owned(),
            state_schema_version: schema,
            state_generation: 0,
            kind: None,
        });
    }
    document
}

fn copy_plugin_fixture(source: &std::path::Path, destination: &std::path::Path) {
    if source.is_dir() {
        std::fs::create_dir_all(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            copy_plugin_fixture(&entry.path(), &destination.join(entry.file_name()));
        }
    } else {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::copy(source, destination).unwrap();
    }
}

struct PluginPathsGuard(Option<std::ffi::OsString>);

impl PluginPathsGuard {
    fn set(value: &str) -> Self {
        let previous = std::env::var_os("HIRARI_PLUGIN_PATHS");
        std::env::set_var("HIRARI_PLUGIN_PATHS", value);
        Self(previous)
    }
}

impl Drop for PluginPathsGuard {
    fn drop(&mut self) {
        match &self.0 {
            Some(previous) => std::env::set_var("HIRARI_PLUGIN_PATHS", previous),
            None => std::env::remove_var("HIRARI_PLUGIN_PATHS"),
        }
    }
}

fn missing_plugins(fixture: &CoreProjectLoadFixture) -> serde_json::Value {
    serde_json::from_str(&fixture.core.missing_plugins_json()).expect("missing diagnostic is JSON")
}

fn changed_plugins(fixture: &CoreProjectLoadFixture) -> serde_json::Value {
    serde_json::from_str(&fixture.core.changed_plugins_json()).expect("changed diagnostic is JSON")
}

fn sandbox_fixture_env() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("HIRARI_CLAP_FIXTURE")
        .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))?;
    let path = std::path::PathBuf::from(path);
    path.exists().then_some(path)
}
