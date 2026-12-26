/// Outcome of a successful comp flatten: where the rendered region landed.
struct FlattenedCompRegion {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    frames: u64,
}include!("next_comp_take_id.rs");
include!("set_comp_segments_diagnostic_json.rs");


#[cfg(test)]
mod comp_flatten_tests {
    use super::*;

    /// Writes a minimal mono PCM16 WAV filled with one constant sample.
    fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn layout_regions(core: &HirariCore, track_id: u32) -> Vec<serde_json::Value> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// Seeds two takes (constant +0.25 / -0.25) over 0..4800 and a comp that
    /// splices take 1's first half to take 2's second half.
    fn seed_comp(core: &HirariCore, directory: &std::path::Path) -> (u32, Vec<u32>) {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut region_ids = Vec::new();
        for (index, sample) in [(1u32, 8192i16), (2u32, -8192i16)] {
            let wav = directory.join(format!("flatten-take-{index}.wav"));
            write_constant_wav(&wav, 4_800, sample);
            assert!(
                core.add_region(track, wav.to_str().expect("wav path"), 0.0),
                "take {index} region import must succeed"
            );
            let known: std::collections::HashSet<u64> = region_ids
                .iter()
                .map(|id| u64::from(*id))
                .collect();
            let region_id = layout_regions(core, track)
                .iter()
                .filter_map(|region| region["id"].as_u64())
                .find(|id| !known.contains(id))
                .expect("imported region must appear in layout");
            region_ids.push(region_id as u32);
        }
        assert!(core.register_comp_take_with_regions(
            1,
            "Flatten Take 1",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: region_ids[0],
            }],
        ));
        assert!(core.register_comp_take_with_regions(
            2,
            "Flatten Take 2",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: region_ids[1],
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 2_400, 0), (2, 2_400, 2_400, 0)]));
        (track, region_ids)
    }

    #[test]
    fn flatten_comp_to_region_creates_region_at_comp_start_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let unique = format!(
            "hirari-comp-flatten-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let directory = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        let (track, seed_regions) = seed_comp(&core, &directory);
        assert_eq!(layout_regions(&core, track).len(), 2);

        let flattened = core
            .flatten_comp_to_region(0, None)
            .expect("flatten must succeed on a seeded comp");
        assert_eq!(flattened, 4_800);

        let regions = layout_regions(&core, track);
        assert_eq!(regions.len(), 3, "flatten must add exactly one region");
        let new_region = regions
            .iter()
            .find(|region| {
                !seed_regions
                    .iter()
                    .any(|id| Some(u64::from(*id)) == region["id"].as_u64())
            })
            .expect("flattened region must be present");
        assert_eq!(new_region["start"].as_u64(), Some(0));
        assert_eq!(new_region["len"].as_u64(), Some(4_800));
        let new_region_id = new_region["id"].as_u64().expect("region id") as u32;

        // The splice must be audible in the flattened audio itself: take 1
        // (+0.25) before the splice, take 2 (-0.25) after it.
        for (frame, expected) in [(0u64, 0.25f32), (2_400, -0.25)] {
            let response =
                core.ara2_read_region_audio_json(track, new_region_id, frame, 1, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            let sample = value["samples"][0]
                .as_f64()
                .unwrap_or(f64::NAN) as f32;
            assert!(
                (sample - expected).abs() < 0.01,
                "frame {frame} must render {expected}, got {sample} ({response})"
            );
        }

        // One undo removes the flattened region and nothing else.
        core.undo();
        let regions = layout_regions(&core, track);
        assert_eq!(regions.len(), 2, "one undo must remove the flattened region");
        assert!(
            regions
                .iter()
                .all(|region| region["id"].as_u64() != Some(u64::from(new_region_id))),
            "flattened region must be gone after one undo"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn midi_lane_take_registration_is_refused_without_fake_comp() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let before = core.comping_snapshot_json();
        let depth_before = core.undo_depth();

        // A cycle pass on the track lane (`region_id == 0`) cannot be
        // registered: the registry refuses lane takes, so no segment
        // is recorded for playback to ignore. Pinning this keeps the
        // folded MIDI commit honest until note-level comp filtering
        // exists (see `apply_comping_audio_masks`).
        assert!(!core.register_comp_take_with_regions(
            1,
            "MIDI Cycle Pass",
            0,
            4_800,
            vec![comping::TakeRegion {
                track_id: track,
                region_id: 0,
            }],
        ));
        assert_eq!(core.comping_snapshot_json(), before);
        assert_eq!(core.resolve_comp_at(100), (0, 0));
        assert_eq!(core.undo_depth(), depth_before);
        assert!(
            core.comping_history.lock().expect("history lock").is_empty(),
            "a refused lane take records no comping history"
        );
    }

    #[test]
    fn lane_take_removal_skips_audio_mask_clear_and_undoes_cleanly() {
        // Batch 430: lane takes (region_id == 0 binding) must be
        // removable — their region has no audio masks to clear, and
        // the removal records a comping-history step the depth-0
        // undo replays.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let snapshot = serde_json::json!({
            "takes": [{
                "id": 5, "name": "MIDI Pass 1", "start_sample": 0,
                "end_sample": 48000, "lane": true,
                "regions": [{"track_id": track, "region_id": 0}]
            }],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        assert!(core.remove_comp_take(5), "lane take removal must succeed");
        let after: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(after["takes"].as_array().unwrap().len(), 0);
        core.undo();
        let restored: serde_json::Value =
            serde_json::from_str(&core.comping_snapshot_json()).unwrap();
        assert_eq!(
            restored["takes"].as_array().unwrap().len(),
            1,
            "undo must restore the lane take: {restored}"
        );
        assert_eq!(restored["takes"][0]["lane"], true);
    }

    #[test]
    fn comp_snapshot_and_bulk_replace_refuse_past_the_admission_caps() {
        // Document admission caps the comp table at
        // `MAX_PROJECT_COMP_SEGMENTS` segments; a snapshot restore or a
        // bulk segment replace past that cap must refuse wholesale
        // (leaving the live comp untouched) instead of admitting a
        // state no save could write back. The lane take keeps the
        // audio-mask path out of the picture.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let snapshot = serde_json::json!({
            "takes": [{
                "id": 5, "name": "MIDI Pass 1", "start_sample": 0,
                "end_sample": 48000, "lane": true,
                "regions": [{"track_id": track, "region_id": 0}]
            }],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        let before = core.comping_snapshot_json();

        let oversized = comping::CompingOrchestrator {
            takes: vec![comping::Take {
                id: 5,
                name: "MIDI Pass 1".into(),
                start_sample: 0,
                end_sample: 4_800_000,
                regions: vec![comping::TakeRegion {
                    track_id: track,
                    region_id: 0,
                }],
                lane: true,
            }],
            current_comp: (0..=crate::project::MAX_PROJECT_COMP_SEGMENTS)
                .map(|index| comping::CompSegment {
                    take_id: 5,
                    start: index as u64,
                    len: 1,
                    crossfade_samples: 0,
                })
                .collect(),
        };
        let oversized_json = serde_json::to_string(&oversized).expect("oversized snapshot");
        assert!(
            !core.restore_comping_snapshot_json(&oversized_json),
            "a snapshot past the segment cap must be refused"
        );
        assert_eq!(
            core.comping_snapshot_json(),
            before,
            "a refused restore must leave the live comp untouched"
        );

        let bulk: Vec<(u32, u64, u64, u32)> = (0..=crate::project::MAX_PROJECT_COMP_SEGMENTS)
            .map(|index| (5, index as u64, 1, 0))
            .collect();
        assert!(
            !core.set_comp_segments(&bulk),
            "a bulk replace past the segment cap must be refused"
        );
        assert_eq!(
            core.comping_snapshot_json(),
            before,
            "a refused bulk replace must leave the live comp untouched"
        );
    }

    #[test]
    fn flatten_comp_without_segments_or_track_is_refused_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);

        // No comp segments at all.
        assert_eq!(core.flatten_comp_to_region(0, None), None);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.flatten_comp_to_region_diagnostic_json(0, None))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "no_comp_segments");
        assert!(layout_regions(&core, track).is_empty());

        // Takes registered without regions also refuse (no comp track).
        assert!(core.register_comp_take(1, "Regionless Take", 0, 4_800));
        assert!(core.select_comp_take(1));
        assert_eq!(core.flatten_comp_to_region(0, None), None);
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.flatten_comp_to_region_diagnostic_json(0, None))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "take_without_regions");
    }
}
