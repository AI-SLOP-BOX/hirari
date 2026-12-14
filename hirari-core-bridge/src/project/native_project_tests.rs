//! Tests split out of native_project.rs.

use super::*;
use std::io::Write;

#[test]
fn inspects_version_28_header_and_crc() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&MAGIC.to_le_bytes());
    bytes.extend_from_slice(&28u32.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&120.0f64.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    let checksum = crc32(&bytes);
    bytes.extend_from_slice(&checksum.to_le_bytes());
    let path = std::env::temp_dir().join(format!(
        "hirari-native-inspect-{}.hirari",
        std::process::id()
    ));
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let result = inspect(&path).unwrap();
    assert_eq!(result.format, "hirari-native-binary");
    assert_eq!(result.version, 28);
    assert_eq!(result.sample_rate, 48_000);
    assert_eq!(result.track_count, Some(3));
    assert!(result.checksum_valid);
    let _ = std::fs::remove_file(path);
}

#[test]
fn inspects_current_container_versions_and_counts() {
    use crate::ffi::{NativeAutomationPoint, NativeBlob, NativePluginAutomationLane};

    // The layout stamper writes v42 and non-default fade shapes force
    // v43; `inspect` must accept every version the codec writes and
    // still walk the versioned track records to the region count.
    let mut state = v42_document();
    // Exercise the post-v28 track fields the count walker must skip:
    // delay samples/automation (v29/v30), GUI states (v32) and plugin
    // automation lanes (v37).
    state.tracks[0].trackDelaySamples = 17;
    state.tracks[0].volumeAutomation = vec![NativeAutomationPoint {
        time: 0.0,
        value: 0.5,
        curve: 0.0,
    }];
    state.tracks[0].trackDelayAutomation = vec![NativeAutomationPoint {
        time: 0.0,
        value: 17.0,
        curve: 0.0,
    }];
    state.tracks[1].pluginStates = vec![NativeBlob { bytes: vec![1, 2, 3] }];
    state.tracks[1].pluginGuiStates = vec![NativeBlob { bytes: vec![4, 5] }];
    state.tracks[1].pluginAutomation = vec![NativePluginAutomationLane {
        pluginIndex: 0,
        parameterId: 9,
        points: vec![
            NativeAutomationPoint {
                time: 0.0,
                value: 0.25,
                curve: 0.0,
            },
            NativeAutomationPoint {
                time: 480.0,
                value: 0.75,
                curve: 0.0,
            },
        ],
    }];

    let path = native_project_path("inspect-current");
    let path_text = path.to_string_lossy().into_owned();
    assert!(native_project_save(&path_text, &state));
    let result = inspect(&path).unwrap();
    assert_eq!(result.version, 42);
    assert_eq!(result.track_count, Some(3));
    assert_eq!(result.region_count, Some(1));
    assert!(result.checksum_valid);

    // A non-default fade shape forces v43, which inspect accepts too.
    state.regions[0].fadeInShape = 3;
    assert!(native_project_save(&path_text, &state));
    let result = inspect(&path).unwrap();
    assert_eq!(result.version, 43);
    assert_eq!(result.track_count, Some(3));
    assert_eq!(result.region_count, Some(1));

    // Past the codec maximum is still refused.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[4..8].copy_from_slice(&(MAX_PROJECT_VERSION + 1).to_le_bytes());
    let checksum = crc32(&bytes[..bytes.len() - 4]);
    let tail_start = bytes.len() - 4;
    bytes[tail_start..].copy_from_slice(&checksum.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    assert!(inspect(&path).is_err());

    let _ = std::fs::remove_file(path);
}

#[test]
fn rejects_torn_native_container() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&MAGIC.to_le_bytes());
    bytes.extend_from_slice(&28u32.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&120.0f64.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let path = std::env::temp_dir().join(format!(
        "hirari-native-inspect-corrupt-{}.hirari",
        std::process::id()
    ));
    std::fs::write(&path, bytes).unwrap();
    let error = inspect(&path).unwrap_err().to_string();
    assert!(error.contains("checksum") || error.contains("trailer"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn rejects_native_project_sample_rate_below_audio_floor() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&MAGIC.to_le_bytes());
    bytes.extend_from_slice(&28u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&120.0f64.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let checksum = crc32(&bytes);
    bytes.extend_from_slice(&checksum.to_le_bytes());
    let path = std::env::temp_dir().join(format!(
        "hirari-native-inspect-invalid-rate-{}.hirari",
        std::process::id()
    ));
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    assert!(inspect(&path).is_err());
    let _ = std::fs::remove_file(path);
}

fn native_project_path(suffix: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "hirari-native-contract-{}-{}.hirari",
        std::process::id(),
        suffix
    ))
}

// The retired C++ contract exercised these rejections through
// `ProjectSerializer`. They belong to the Rust codec now, so assert the
// same behavior at the entrypoints the engine actually calls.
#[test]
fn rejects_duplicate_tracks_orphan_regions_corruption_and_oversize() {
    use crate::ffi::{NativeRegionState, NativeTrackState};

    let track = NativeTrackState {
        id: 7,
        volume: 1.0,
        ..Default::default()
    };
    let region = NativeRegionState {
        id: 9001,
        trackId: 7,
        samplePosition: 0,
        sampleLength: 128,
        filePath: "contract.wav".into(),
        warpRatio: 1.0,
        loopCount: 1,
        ..Default::default()
    };
    let state = NativeProjectState {
        version: 28,
        sampleRate: 48_000,
        bpm: 120.0,
        tracks: vec![track.clone()],
        regions: vec![region],
        ..Default::default()
    };

    let path = native_project_path("roundtrip");
    let path_text = path.to_string_lossy().into_owned();
    assert!(native_project_save(&path_text, &state));
    let restored = native_project_load(&path_text);
    assert!(restored.valid);
    assert_eq!(restored.regions.len(), 1);
    assert_eq!(restored.regions[0].id, 9001);

    let mut duplicate = state.clone();
    duplicate.tracks = vec![track.clone(), track];
    assert!(native_project_save(&path_text, &duplicate));
    assert!(
        !native_project_load(&path_text).valid,
        "a container with duplicate track ids must be rejected on load"
    );

    let mut orphan = state.clone();
    orphan.regions[0].trackId = 999;
    assert!(native_project_save(&path_text, &orphan));
    assert!(
        !native_project_load(&path_text).valid,
        "a region whose track is absent must be rejected on load"
    );

    assert!(native_project_save(&path_text, &state));
    let mut bytes = std::fs::read(&path).expect("saved container is readable");
    bytes[12] ^= 0x5a;
    std::fs::write(&path, &bytes).expect("corrupted container is writable");
    assert!(
        !native_project_load(&path_text).valid,
        "a checksum mismatch must be rejected on load"
    );

    let oversized = native_project_path("oversized");
    let oversized_text = oversized.to_string_lossy().into_owned();
    let file = std::fs::File::create(&oversized).expect("oversized container is creatable");
    file.set_len(MAX_PROJECT_BYTES as u64 + 1)
        .expect("sparse container is sized");
    drop(file);
    assert!(
        !native_project_load(&oversized_text).valid,
        "an oversized container must be rejected before reading"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&oversized);
}

fn v42_document() -> NativeProjectState {
    use crate::ffi::{NativeRegionState, NativeRouteState, NativeSidechainState, NativeTrackState};
    let audio = |id: u32| NativeTrackState {
        id,
        trackType: 0,
        volume: 1.0,
        ..Default::default()
    };
    let mut destination = audio(8);
    destination.pluginData = vec![0, 0, 0, 0];
    NativeProjectState {
        version: 42,
        sampleRate: 48_000,
        bpm: 120.0,
        tracks: vec![
            audio(7),
            destination,
            NativeTrackState {
                id: 9,
                trackType: 3,
                volume: 1.0,
                ..Default::default()
            },
        ],
        regions: vec![NativeRegionState {
            id: 9001,
            trackId: 7,
            samplePosition: 0,
            sampleLength: 128,
            sourceLength: 128,
            sourceSampleRate: 48_000,
            baseLength: 128,
            filePath: "contract.wav".into(),
            warpRatio: 1.0,
            loopCount: 1,
            ..Default::default()
        }],
        sidechains: vec![NativeSidechainState {
            sourceId: 7,
            destinationId: 8,
            pluginIndex: 0,
            tapPoint: 0,
        }],
        routes: vec![
            NativeRouteState {
                sourceId: 7,
                destinationId: 9,
                gain: 1.0,
                send: true,
                preFader: false,
            },
            NativeRouteState {
                sourceId: 8,
                destinationId: 7,
                gain: 1.0,
                send: false,
                preFader: false,
            },
        ],
        ..Default::default()
    }
}

#[test]
fn fade_shapes_survive_v43_round_trip_and_v42_reads_linear() {
    // A v42 container decodes with the default Linear shapes.
    let legacy = v42_document();
    let path = native_project_path("fade-shapes");
    let path_text = path.to_string_lossy().into_owned();
    assert!(native_project_save(&path_text, &legacy));
    let restored = native_project_load(&path_text);
    assert!(restored.valid);
    assert_eq!(restored.version, 42);
    assert_eq!(restored.regions[0].fadeInShape, 0);
    assert_eq!(restored.regions[0].fadeOutShape, 0);

    // Non-default shapes force the container to v43 (the stamper writes
    // 42), and the shapes survive the round trip.
    let mut shaped = v42_document();
    shaped.regions[0].fadeInShape = 3;
    shaped.regions[0].fadeOutShape = 1;
    assert_eq!(shaped.version, 42);
    assert!(native_project_save(&path_text, &shaped));
    let restored = native_project_load(&path_text);
    assert!(restored.valid, "v43 container must hydrate");
    assert_eq!(restored.version, 43);
    assert_eq!(restored.regions[0].fadeInShape, 3);
    assert_eq!(restored.regions[0].fadeOutShape, 1);

    // An explicit v43 state round-trips identically.
    let mut explicit = v42_document();
    explicit.version = 43;
    explicit.regions[0].fadeInShape = 3;
    explicit.regions[0].fadeOutShape = 1;
    assert!(native_project_save(&path_text, &explicit));
    let restored = native_project_load(&path_text);
    assert!(restored.valid);
    assert_eq!(restored.version, 43);
    assert_eq!(restored.regions[0].fadeInShape, 3);
    assert_eq!(restored.regions[0].fadeOutShape, 1);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn rejects_cross_section_inconsistencies_at_load() {
    let state = v42_document();
    let path = native_project_path("cross-validation");
    let path_text = path.to_string_lossy().into_owned();
    assert!(native_project_save(&path_text, &state));
    let restored = native_project_load(&path_text);
    assert!(restored.valid, "the baseline document must hydrate");
    assert_eq!(restored.routes.len(), 2);
    assert_eq!(restored.sidechains.len(), 1);

    let assert_rejected = |candidate: NativeProjectState, what: &str| {
        assert!(native_project_save(&path_text, &candidate));
        assert!(
            !native_project_load(&path_text).valid,
            "a document with {what} must be rejected on load"
        );
    };

    let mut sentinel = v42_document();
    sentinel.regions.clear();
    sentinel.sidechains.clear();
    sentinel.routes.clear();
    let second_track = sentinel.tracks[1].clone();
    sentinel.tracks = vec![
        crate::ffi::NativeTrackState {
            id: u32::MAX,
            ..Default::default()
        },
        second_track,
    ];
    assert_rejected(sentinel, "the invalid track id sentinel");

    let mut odd_plugin_data = v42_document();
    odd_plugin_data.tracks[1].pluginData.push(0);
    assert_rejected(odd_plugin_data, "a partial plugin id word");

    let mut excess_states = v42_document();
    excess_states.tracks[1].pluginStates = vec![crate::ffi::NativeBlob::default(); 2];
    excess_states.tracks[1].pluginGuiStates = vec![crate::ffi::NativeBlob::default(); 2];
    assert_rejected(excess_states, "more plugin states than slots");

    let mut missing_sandbox_path = v42_document();
    missing_sandbox_path.tracks[1].pluginData = vec![0xff, 0xff, 0xff, 0xff];
    assert_rejected(missing_sandbox_path, "a sandbox marker without a path");

    let mut unknown_route = v42_document();
    unknown_route.routes[1].destinationId = 999;
    assert_rejected(unknown_route, "a route to an absent track");

    let mut out_of_range_node = v42_document();
    out_of_range_node.routes[1].destinationId = 128;
    assert_rejected(out_of_range_node, "a route node at the graph limit");

    let mut send_to_audio = v42_document();
    send_to_audio.routes[0].sourceId = 8;
    send_to_audio.routes[0].destinationId = 7;
    assert_rejected(send_to_audio, "a send routed to a non-bus track");

    let mut unknown_sidechain = v42_document();
    unknown_sidechain.sidechains[0].sourceId = 999;
    assert_rejected(unknown_sidechain, "a sidechain from an absent track");

    let mut cyclic_sidechain = v42_document();
    cyclic_sidechain
        .sidechains
        .push(crate::ffi::NativeSidechainState {
            sourceId: 8,
            destinationId: 7,
            pluginIndex: 0,
            tapPoint: 0,
        });
    assert_rejected(cyclic_sidechain, "a cyclic sidechain topology");

    let _ = std::fs::remove_file(&path);
}

#[test]
fn binary_encoders_reject_oversize_and_invalid_instead_of_truncating() {
    use crate::ffi::{
        NativeArrangerPartState, NativeMarkerState, NativeNoteAnchor, NativeNoteSegment,
        NativeProcessingStep, NativeRangeEdit, NativeWarpMarker,
    };

    let sentinel: &[u8] = b"pre-existing-project-bytes";
    // Mirrors save_state: a non-default fade shape forces v43.
    let effective_version = |candidate: &NativeProjectState| {
        if candidate.version < 43
            && candidate
                .regions
                .iter()
                .any(|region| region.fadeInShape != 0 || region.fadeOutShape != 0)
        {
            43
        } else {
            candidate.version
        }
    };
    let assert_region_rejected = |candidate: &NativeProjectState, suffix: &str, what: &str| {
        assert!(
            crate::project_region_decoder::encode_regions(
                effective_version(candidate),
                candidate.sampleRate,
                &candidate.regions,
            )
            .is_none(),
            "encode_regions must reject {what}"
        );
        let path = native_project_path(suffix);
        std::fs::write(&path, sentinel).expect("pre-existing file is writable");
        let path_text = path.to_string_lossy().into_owned();
        assert!(
            !native_project_save(&path_text, candidate),
            "native_project_save must reject {what}"
        );
        assert_eq!(
            std::fs::read(&path).expect("pre-existing file is readable"),
            sentinel,
            "pre-existing file must be unchanged after rejecting {what}"
        );
        let _ = std::fs::remove_file(&path);
    };
    let assert_tail_rejected = |candidate: &NativeProjectState, suffix: &str, what: &str| {
        assert!(
            crate::project_tail_decoder::encode_tail(
                effective_version(candidate),
                &candidate.sidechains,
                &candidate.routes,
                &candidate.markers,
                &candidate.arrangerParts,
                &candidate.tempoEvents,
            )
            .is_none(),
            "encode_tail must reject {what}"
        );
        let path = native_project_path(suffix);
        std::fs::write(&path, sentinel).expect("pre-existing file is writable");
        let path_text = path.to_string_lossy().into_owned();
        assert!(
            !native_project_save(&path_text, candidate),
            "native_project_save must reject {what}"
        );
        assert_eq!(
            std::fs::read(&path).expect("pre-existing file is readable"),
            sentinel,
            "pre-existing file must be unchanged after rejecting {what}"
        );
        let _ = std::fs::remove_file(&path);
    };

    let mut candidate = v42_document();
    candidate.regions[0].audioNoteSegments = vec![NativeNoteSegment::default(); 100_001];
    assert_region_rejected(&candidate, "encoder-segments", "100001 segments");

    let mut candidate = v42_document();
    let mut segment = NativeNoteSegment::default();
    segment.anchors = vec![NativeNoteAnchor::default(); 10_001];
    candidate.regions[0].audioNoteSegments = vec![segment];
    assert_region_rejected(&candidate, "encoder-anchors", "10001 anchors");

    let mut candidate = v42_document();
    candidate.regions[0].processingHistory = vec![
        NativeProcessingStep {
            id: 1,
            operation: "op".into(),
            parameter: 0.0,
            enabled: true,
        };
        4097
    ];
    assert_region_rejected(&candidate, "encoder-history", "4097 history steps");

    let mut candidate = v42_document();
    candidate.regions[0].processingHistory = vec![NativeProcessingStep {
        id: 1,
        operation: "x".repeat(257),
        parameter: 0.0,
        enabled: true,
    }];
    assert_region_rejected(&candidate, "encoder-operation", "a 257-byte operation");

    let mut candidate = v42_document();
    candidate.regions[0].rangeEdits = vec![NativeRangeEdit {
        start: 0,
        end: 10,
        gain: f32::NAN,
        fadeIn: 0,
        fadeOut: 0,
    }];
    assert_region_rejected(&candidate, "encoder-invalid-edit", "a NaN-gain range edit");

    let mut candidate = v42_document();
    candidate.regions[0].rangeEdits = vec![
        NativeRangeEdit {
            start: 0,
            end: 10,
            gain: 1.0,
            fadeIn: 0,
            fadeOut: 0,
        };
        4097
    ];
    assert_region_rejected(&candidate, "encoder-range-edits", "4097 range edits");

    let mut candidate = v42_document();
    candidate.regions[0].warpMarkers = vec![NativeWarpMarker::default(); 100_001];
    assert_region_rejected(&candidate, "encoder-warp-markers", "100001 warp markers");

    let mut candidate = v42_document();
    candidate.regions[0].fadeInShape = 4;
    assert_region_rejected(&candidate, "encoder-fade-shape", "fade shape code 4");

    let mut candidate = v42_document();
    candidate.markers = (0..100_001u64)
        .map(|sample| NativeMarkerState {
            sample,
            name: "m".into(),
            color: 0,
        })
        .collect();
    assert_tail_rejected(&candidate, "encoder-tail-markers", "100001 tail markers");

    let mut candidate = v42_document();
    candidate.arrangerParts = vec![NativeArrangerPartState {
        start: 0,
        length: 1,
        name: "x".repeat(1025),
        repeats: 1,
    }];
    assert_tail_rejected(&candidate, "encoder-part-name", "a 1025-byte part name");

    let mut candidate = v42_document();
    candidate.markers = vec![NativeMarkerState {
        sample: 0,
        name: "x".repeat(1025),
        color: 0,
    }];
    assert_tail_rejected(&candidate, "encoder-marker-name", "a 1025-byte marker name");
}
