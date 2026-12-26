

#[test]
fn clip_controller_lanes_set_get_replace_and_dedup() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-lanes");
    let (track, region) = seed_hitpoint_region(&fixture);
    // Whole-lane replace sorts by sample and leaves other lanes alone.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 2_400, -1_000),
            clip_bend_event(track, region, 1_200, 500),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 11 },
        vec![clip_cc_event(track, 0, 11, 0, 64)],
    ));
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(
        bend.iter().map(|event| event.sample).collect::<Vec<_>>(),
        vec![1_200, 2_400]
    );
    // Duplicate samples collapse last-wins within the lane replace.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, 1),
            clip_bend_event(track, region, 1_200, 2),
        ],
    ));
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(bend.len(), 1);
    assert_eq!(bend[0].value, 2);
    // Replacing one lane with an empty batch clears only that lane.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        Vec::new(),
    ));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::Cc { number: 7 })
            .is_empty()
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 11 })
            .len(),
        1,
        "the track-scoped lane must survive the region lane clear"
    );
    let whole: Vec<crate::project_contracts::ClipControllerEventContract> =
        serde_json::from_str(&fixture.core.clip_controller_events_json()).unwrap();
    assert_eq!(whole.len(), 2);
}

#[test]
fn clip_controller_invalid_values_are_refused() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-invalid");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 0)],
    ));
    let refused = [
        // Bend out of range in both directions.
        vec![clip_bend_event(track, region, 1_200, 8_192)],
        vec![clip_bend_event(track, region, 1_200, -8_193)],
        // Row belonging to a different lane than the replace target.
        vec![clip_bend_event(track, 0, 1_200, 0)],
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ];
    for events in refused {
        assert!(!fixture.core.set_clip_controller_events(
            track,
            region,
            ClipControllerKind::PitchBend,
            events,
        ));
    }
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 128)],
    ));
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, -1)],
    ));
    let mut bad_number = clip_cc_event(track, region, 7, 1_200, 100);
    bad_number.kind = ClipControllerKind::Cc { number: 128 };
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 128 },
        vec![bad_number],
    ));
    // Unknown track / region lanes are refused fail-closed.
    assert!(!fixture.core.set_clip_controller_events(
        999_999,
        0,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(999_999, 0, 0, 0)],
    ));
    assert!(!fixture.core.set_clip_controller_events(
        track,
        999_999,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, 999_999, 0, 0)],
    ));
    // The diagnostic envelope names the refusal; the mirror is untouched.
    let diagnostic: serde_json::Value = serde_json::from_str(
        &fixture.core.set_clip_controller_events_diagnostic_json(
            track,
            region,
            ClipControllerKind::PitchBend,
            &[clip_bend_event(track, region, 1_200, 8_192)],
        ),
    )
    .unwrap();
    assert_eq!(diagnostic["ok"], false);
    assert_eq!(diagnostic["code"], "clip_controller_rejected");
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(bend.len(), 1, "refused replaces must not mutate the lane");
    assert_eq!(bend[0].value, 0);
}

#[test]
fn clip_controller_events_survive_document_and_core_round_trip() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-roundtrip");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, -2_000),
            clip_bend_event(track, region, 2_400, 2_000),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 1 },
        vec![clip_cc_event(track, 0, 1, 0, 127)],
    ));

    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 3);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("clip_controller_events") && raw.contains("pitch_bend"),
        "controller events must serialize: {raw}"
    );

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.clip_controller_events, document.clip_controller_events);

    // Hydration through the Core restores the mirror with ids remapped
    // to the fresh native graph; the track-scoped lane keeps region 0.
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let new_track = fixture.layout()[0]["id"].as_u64().unwrap() as u32;
    let new_region = fixture.region_id(new_track);
    let bend = fixture
        .core
        .clip_controller_events_lane(new_track, new_region, ClipControllerKind::PitchBend);
    assert_eq!(
        bend,
        vec![
            clip_bend_event(new_track, new_region, 1_200, -2_000),
            clip_bend_event(new_track, new_region, 2_400, 2_000),
        ]
    );
    let cc = fixture
        .core
        .clip_controller_events_lane(new_track, 0, ClipControllerKind::Cc { number: 1 });
    assert_eq!(cc, vec![clip_cc_event(new_track, 0, 1, 0, 127)]);
}

#[test]
fn clip_controller_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("clip-controller-legacy");
    let document = fixture.document();
    assert!(document.clip_controller_events.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("clip_controller_events"),
        "an empty controller set must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn invalid_clip_controller_documents_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("clip-controller-doc-invalid");
    let (track, region) = seed_hitpoint_region(&fixture);
    let other_track = fixture.core.add_audio_track();
    assert_ne!(other_track, 0);
    let cases: Vec<Vec<crate::project_contracts::ClipControllerEventContract>> = vec![
        vec![clip_bend_event(track, region, 1_200, 8_192)],
        vec![clip_bend_event(track, region, 1_200, -8_193)],
        vec![clip_cc_event(track, region, 7, 1_200, 128)],
        vec![{
            let mut event = clip_cc_event(track, region, 7, 1_200, 100);
            event.kind = crate::project_contracts::ClipControllerKind::Cc { number: 128 };
            event
        }],
        vec![clip_bend_event(999_999, 0, 0, 0)],
        vec![clip_bend_event(track, 999_999, 0, 0)],
        // Region bound to a different track than the row claims.
        vec![clip_bend_event(other_track, region, 1_200, 0)],
        // Not in canonical (track, region, kind, sample) order.
        vec![
            clip_bend_event(track, region, 2_400, 0),
            clip_bend_event(track, region, 1_200, 0),
        ],
        // Duplicate (track, region, kind, sample) key.
        vec![
            clip_bend_event(track, region, 1_200, 0),
            clip_bend_event(track, region, 1_200, 1),
        ],
    ];
    for events in cases {
        let _ = std::fs::remove_file(&fixture.path);
        let mut document = fixture.document();
        document.clip_controller_events = events;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid controller set must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn clip_controller_remove_region_purges_and_save_stays_valid() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-remove-region");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, 0, 7, 0, 90)],
    ));
    assert!(fixture.core.remove_region(track, region));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .is_empty(),
        "remove_region must purge region-bound rows"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 7 })
            .len(),
        1,
        "track-scoped rows must survive region removal"
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_region");
}

#[test]
fn clip_controller_remove_track_purges_and_save_stays_valid() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-remove-track");
    let (track, region) = seed_hitpoint_region(&fixture);
    let other_track = fixture.core.add_audio_track();
    assert_ne!(other_track, 0);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        other_track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(other_track, 0, 7, 0, 90)],
    ));
    assert!(fixture.core.remove_track(track));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .is_empty(),
        "remove_track must purge the track's controller rows"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(other_track, 0, ClipControllerKind::Cc { number: 7 })
            .len(),
        1,
        "other tracks' rows must survive"
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track");
}

#[test]
fn clip_controller_duplicate_region_clones_and_undo_filters() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-duplicate");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, -500),
            clip_bend_event(track, region, 2_400, 500),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ));
    let duplicate_id = fixture.core.duplicate_region(track, region, 4.0);
    assert_ne!(duplicate_id, 0, "duplicate_region must succeed");
    assert_ne!(duplicate_id, region);
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, duplicate_id, ClipControllerKind::PitchBend),
        vec![
            clip_bend_event(track, duplicate_id, 1_200, -500),
            clip_bend_event(track, duplicate_id, 2_400, 500),
        ],
        "the duplicate must carry the bend lane verbatim under its new id"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(
                track,
                duplicate_id,
                ClipControllerKind::Cc { number: 7 }
            ),
        vec![clip_cc_event(track, duplicate_id, 7, 1_200, 100)]
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 6);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the duplicated controller lanes");
    fixture.core.undo();
    // The duplicate region is gone; its cloned rows are stranded in the
    // mirror and must be filtered out of the document at save.
    let document = fixture.document();
    assert_eq!(
        document.clip_controller_events.len(),
        3,
        "only the original region's events may be saved after undo: {:?}",
        document.clip_controller_events
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the duplicate");
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .len(),
        2,
        "the mirror stays intact so a redo can re-validate the clones"
    );
}

#[test]
fn clip_controller_new_project_clears_mirror() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-new-project");
    let (track, _region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, 0, 7, 0, 90)],
    ));
    fixture.core.new_project();
    assert_eq!(fixture.core.clip_controller_events_json(), "[]");
}

// The engine stores expression-map JSON as opaque bytes, so document
// order inside ExpressionMapPro (articulations and sound slots) must
// survive a full save/load cycle untouched. Lock that in: if the store
// ever starts normalizing, this fails instead of silently reordering.
#[test]
fn expression_map_pro_order_survives_a_reload() {
    use crate::expression_map::{ProArticulation, SoundSlot};
    let fixture = CoreProjectLoadFixture::new("expression-pro-order");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let articulation = |id: &str, name: &str| ProArticulation {
        id: id.to_string(),
        name: name.to_string(),
        role: crate::expression_map::ArticulationRole::Direction,
        group: 1,
        playback_technique: name.to_lowercase(),
        alias_for: None,
        fallback: None,
        remote_trigger: None,
    };
    let slot = |id: &str, articulation_id: &str| SoundSlot {
        id: id.to_string(),
        name: id.to_string(),
        articulation_ids: vec![articulation_id.to_string()],
        outputs: vec![crate::expression_map::MidiOutput::KeySwitch {
            note: 24,
            velocity: 100,
            length_ticks: 120,
        }],
        off_outputs: Vec::new(),
        channel: None,
        transpose: 0,
        velocity_scale: 1.0,
        pitch_range: None,
        velocity_range: None,
        add_on: false,
        note_length_ticks: None,
        attack_compensation_ticks: 0,
        separation_ticks: 0,
    };
    let mut document = fixture.document();
    document.tracks[0].expression_map_pro = Some(crate::expression_map::ExpressionMapPro {
        name: "Strings".to_string(),
        // Deliberately not alphabetical: order is authoring order.
        articulations: vec![
            articulation("pizz", "Pizzicato"),
            articulation("legato", "Legato"),
        ],
        sound_slots: vec![slot("pizz-slot", "pizz"), slot("legato-slot", "legato")],
        default_slot: Some("legato-slot".to_string()),
        remote_trigger_mode: crate::expression_map::RemoteTriggerMode::KeySwitch,
        latch_remote_triggers: false,
    });
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    let pro = reloaded.tracks[0]
        .expression_map_pro
        .as_ref()
        .expect("rich expression map must survive hydration");
    let articulation_ids: Vec<&str> = pro
        .articulations
        .iter()
        .map(|articulation| articulation.id.as_str())
        .collect();
    assert_eq!(articulation_ids, vec!["pizz", "legato"]);
    let slot_ids: Vec<&str> = pro
        .sound_slots
        .iter()
        .map(|slot| slot.id.as_str())
        .collect();
    assert_eq!(slot_ids, vec!["pizz-slot", "legato-slot"]);
}

// VariAudio pitch quantize: offsets snap so each segment's base pitch
// lands on the nearest project-scale tone (default C major), as one
// undo step, and re-running it is a no-op.
#[test]
fn quantize_region_audio_note_pitch_snaps_offsets_to_the_scale() {
    let fixture = CoreProjectLoadFixture::new("pitch-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Singular edits start segments with detected pitch 0, so the pitch
    // offset is the effective pitch: +40c snaps down to C, +150c is
    // equidistant between D and E and snaps up (quantize_note's rule).
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 150.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(&fixture), vec![40.0, 150.0]);
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);

    fixture.core.undo();
    assert_eq!(
        offsets(&fixture),
        vec![40.0, 150.0],
        "quantize must be a single undo step"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(0),
        "already-quantized segments must be untouched"
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);
}

// Chromatic quantize snaps to the semitone grid, ignoring the project
// scale: a C# segment stays put even though C major would move it.
#[test]
fn quantize_region_audio_note_pitch_chromatic_ignores_the_scale() {
    let fixture = CoreProjectLoadFixture::new("pitch-quantize-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("quantize-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // +1300c is exactly C# (out of the default C-major scale); +40c is
    // between C and C#/D and snaps down to C on either grid.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch_chromatic(audio, region_id),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 0.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);
    // The scale-based quantize moves both (C# is out of C major).
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 0.0]);
}

// Formant flatten: anchor formant deviations zero out (pitch anchors
// preserved) as one undo step.
#[test]
fn flatten_region_audio_note_formant_zeroes_deviations_keeps_pitch() {
    let fixture = CoreProjectLoadFixture::new("segment-flatten-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("flatten-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 100.0));
    for (position, pitch, formant) in [(0.5, 0.0, 10.0), (1.0, 100.0, 30.0), (1.5, 0.0, 10.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }
    // Already-flat second segment must not count.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));

    assert_eq!(
        fixture.core.flatten_region_audio_note_formant(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 0.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "pitch anchors must survive");
    assert_eq!(segments[0].formant_offset_cents, 100.0);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 30.0, 10.0], "flatten must undo in one step");
}

// Formant smoothing: one [1,2,1]/4 pass over anchor formant deviations
// (endpoints fixed), pitch anchors untouched, one undo step.
#[test]
fn smooth_region_audio_note_formant_softens_anchor_jitter() {
    let fixture = CoreProjectLoadFixture::new("segment-smooth-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("smooth-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 0.0, 80.0));
    for (position, pitch, formant) in [(0.5, 100.0, 10.0), (1.0, 0.0, 50.0), (1.5, 100.0, 10.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_formant(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 30.0, 10.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![100.0, 0.0, 100.0], "pitch anchors must survive");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 50.0, 10.0], "smooth must undo in one step");
}
