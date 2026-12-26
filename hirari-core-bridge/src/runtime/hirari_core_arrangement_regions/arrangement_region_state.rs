#[derive(Clone, Copy)]
struct ArrangementRegionState {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    sync_group: u32,
}

fn arrangement_region_states(core: &HirariCore) -> Option<Vec<ArrangementRegionState>> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).ok()?;
    let tracks = layout.as_array()?;
    let mut states = Vec::new();
    for track in tracks {
        let Some(track_id) = track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(regions) = track.get("regions").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for region in regions {
            let Some(region_id) = region
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            else {
                continue;
            };
            let Some(start_sample) = region.get("start").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            let sync_group = region
                .get("sync_group")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0);
            states.push(ArrangementRegionState {
                track_id,
                region_id,
                start_sample,
                sync_group,
            });
        }
    }
    Some(states)
}

fn shifted_sample(sample: u64, delta: i128) -> Option<u64> {
    if delta >= 0 {
        sample.checked_add(u64::try_from(delta).ok()?)
    } else {
        sample.checked_sub(u64::try_from(-delta).ok()?)
    }
}include!("move_audio_region_to_track.rs");
include!("quantize_region_sync_group_with_hitpoints_diagnostic_json.rs");


#[path = "../hirari_core_arrangement_regions_ext.rs"]
mod regions_ext;

#[cfg(test)]
mod region_range_edit_gain_tests {
    fn write_tone_wav(path: &std::path::Path, sample_rate: u32, frames: u32) {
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
        for i in 0..frames {
            let sample =
                (i as f32 / sample_rate as f32 * 440.0 * 2.0 * std::f32::consts::PI).sin() * 0.5;
            let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn stored_range_edit_gain(core: &crate::HirariCore) -> f32 {
        let document = core
            .project_document_snapshot_v2("candidate", core.get_tempo())
            .expect("project document snapshot must succeed");
        let edit = document
            .regions
            .iter()
            .flat_map(|region| region.range_edits.iter())
            .next()
            .expect("range edit must be stored");
        edit.gain
    }

    #[test]
    fn range_edit_gain_gate_matches_the_shared_engine_cap() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "hirari-range-edit-gain-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        let wav = directory.join("tone.wav");
        write_tone_wav(&wav, 48_000, 4_800);
        assert!(
            core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0),
            "fixture region must be created"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout must be JSON");
        let region_id = layout
            .as_array()
            .expect("layout must be an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(audio)))
            .and_then(|track| track["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .map(|id| id as u32)
            .expect("fixture region must exist in layout");

        // Gains above the old 4.0 authoring cap but within the shared
        // engine/document cap (16.0) must be admitted and stored.
        assert!(
            core.set_region_range_edit(audio, region_id, 100, 500, 8.0, 10, 20),
            "gain 8.0 must be admitted"
        );
        assert_eq!(stored_range_edit_gain(&core), 8.0);
        assert!(
            core.set_region_range_edit(audio, region_id, 100, 500, 16.0, 10, 20),
            "gain 16.0 at the shared cap must be admitted"
        );
        assert_eq!(stored_range_edit_gain(&core), 16.0);

        for rejected in [16.001f32, -0.1, f32::NAN, f32::INFINITY] {
            assert!(
                !core.set_region_range_edit(audio, region_id, 100, 500, rejected, 10, 20),
                "gain {rejected} must be refused"
            );
        }
        assert_eq!(
            stored_range_edit_gain(&core),
            16.0,
            "a refused gain must leave the stored edit untouched"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
