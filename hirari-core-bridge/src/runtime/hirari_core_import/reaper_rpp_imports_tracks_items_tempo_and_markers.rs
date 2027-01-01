

#[cfg(test)]
mod reaper_import_tests {
    use super::*;

    fn write_test_midi(path: &std::path::Path) {
        let mut data = Vec::new();
        data.extend_from_slice(b"MThd");
        data.extend_from_slice(&6u32.to_be_bytes());
        data.extend_from_slice(&0u16.to_be_bytes());
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&480u16.to_be_bytes());
        let track: [u8; 13] = [
            0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 0, 0x00, 0xFF, 0x2F, 0x00,
        ];
        data.extend_from_slice(b"MTrk");
        data.extend_from_slice(&(track.len() as u32).to_be_bytes());
        data.extend_from_slice(&track);
        std::fs::write(path, data).expect("midi must write");
    }

    fn write_test_wav(path: &std::path::Path, frames: u32) {
        let sample_rate = 48_000.0_f64;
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
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * 440.0 * time).sin() * 0.5;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("test wav must be writable");
    }

    #[test]
    fn reaper_rpp_imports_tracks_items_tempo_and_markers() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let base = std::env::temp_dir().join(format!(
            "hirari-rpp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("temp dir must create");
        let wav = base.join("kick.wav");
        write_test_wav(&wav, 24_000);
        let midi = base.join("notes.mid");
        write_test_midi(&midi);
        let rpp = base.join("session.RPP");
        let text = r#"<REAPER_PROJECT 0.1 "7.0/linux-x86_64" 123
  TEMPO 96
  MARKER 1 4 "Chorus" 0 0 1 B {646496}
  <TRACK {GUID-1}
    NAME "Drums"
    VOLPAN 0.5 0.25 -1 -1
    MUTESOLO 0 1 0
    <VOLENV2
      ACT 1 -1
      DEFSHAPE 0 -1 -1
      VOLTYPE 1
      PT 0 1 0 0 0 0 0
      PT 0.5 0.5 0 0 0 0 0
    >
    <PANENV2
      ACT 1 -1
      PT 0 0 0 0 0 0 0
      PT 1 0.5 0 0 0 0 0
    >
    <ITEM
      POSITION 2
      LENGTH 0.25
      SOFFS 0.125
      VOLPAN 0.5 0
      FADEIN 1 0.05 0 1 0 0 0
      FADEOUT 1 0.025 0 1 0 0 0
      NAME "Kick"
      <SOURCE WAVE
        FILE "kick.wav"
      >
    >
    <ITEM
      POSITION 3
      LENGTH 1
      NAME "Missing"
      <SOURCE WAVE
        FILE "missing.wav"
      >
    >
  >
  <TRACK {GUID-2}
    NAME "Bass Notes"
    <ITEM
      POSITION 0
      LENGTH 1
      NAME "MIDI Take"
      <SOURCE MIDI
        FILE "notes.mid"
      >
    >
    <ITEM
      POSITION 4
      LENGTH 1
      NAME "Missing MIDI"
      <SOURCE MIDI
        FILE "missing.mid"
      >
    >
  >
>
"#;
        std::fs::write(&rpp, text).expect("rpp must write");
        let report: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                rpp.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["tracks"], 2);
        assert_eq!(report["regions"], 1);
        assert_eq!(report["markers"], 1);
        assert_eq!(report["skipped_items"], 1);
        assert_eq!(report["midi_notes"], 1);
        assert_eq!(report["automation_envelopes"], 2);
        assert_eq!(report["automation_points"], 4);
        assert_eq!(report["item_edits"], 1);
        assert_eq!(report["tempo_imported"], true);
        assert_eq!(report["missing_files"][0], "missing.wav");
        assert_eq!(report["missing_files"][1], "missing.mid");
        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
            .expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["name"], "Drums");
        assert_eq!(tracks[1]["name"], "Bass Notes");
        let regions = tracks[0]["regions"].as_array().expect("regions");
        assert_eq!(regions.len(), 1);
        let region = &regions[0];
        // kick.wav is 24,000 frames at 48 kHz (0.5 s); SOFFS 0.125 s and
        // LENGTH 0.25 s trim to [0.25, 0.75] and VOLPAN 0.5 sets clip gain.
        assert_eq!(region["len"].as_f64(), Some(12_000.0));
        assert_eq!(region["source_offset"].as_f64(), Some(6_000.0));
        assert_eq!(region["clip_gain"].as_f64(), Some(0.5));
        // 0.05 s fade-in and 0.025 s fade-out over the 0.25 s item.
        assert_eq!(region["fade_in_samples"].as_u64(), Some(2_400));
        assert_eq!(region["fade_out_samples"].as_u64(), Some(1_200));
        let volume_envelope = tracks[0]["volume_automation"]
            .as_array()
            .expect("volume automation");
        assert_eq!(volume_envelope.len(), 2);
        assert_eq!(volume_envelope[0]["value"], 1.0);
        assert_eq!(volume_envelope[1]["value"], 0.5);
        let pan_envelope = tracks[0]["pan_automation"]
            .as_array()
            .expect("pan automation");
        assert_eq!(pan_envelope.len(), 2);
        assert_eq!(pan_envelope[0]["value"], 0.0);
        assert_eq!(pan_envelope[1]["value"], 0.5);
        let bass_id = tracks[1]["id"].as_u64().expect("bass id") as u64;
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let note = notes
            .as_array()
            .expect("notes")
            .iter()
            .find(|note| note["track_id"].as_u64() == Some(bass_id))
            .expect("imported REAPER MIDI item note");
        assert_eq!(note["pitch"], 60);
        assert_eq!(note["velocity"], 100);
        assert_eq!(note["start_sample"], 0);
        let length = note["length_samples"].as_u64().expect("length");
        assert!(
            length.abs_diff(30_000) <= 1,
            "480 ticks at 96 BPM is one beat (30000 samples), got {length}"
        );

        // A file that is not an RPP is refused with a stable code.
        let bogus = base.join("bogus.txt");
        std::fs::write(&bogus, "not a project").expect("bogus must write");
        let rejected: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                bogus.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["code"], "not_reaper_project");
        let missing: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                base.join("missing.RPP").to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(missing["code"], "read_failed");
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn reaper_rpp_imports_inline_midi_source_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let base = std::env::temp_dir().join(format!(
            "hirari-rpp-inline-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("temp dir must create");
        let rpp = base.join("inline.RPP");
        let text = r#"<REAPER_PROJECT 0.1 "7.0/linux-x86_64" 456
  TEMPO 120
  <TRACK {GUID-INLINE}
    NAME "Inline Synth"
    <ITEM
      POSITION 0
      LENGTH 2
      <SOURCE MIDI
        HASDATA 1 960 QN
        CCINTERP 32
        E 0 90 3c 64
        E 960 80 3c 00
        E 960 90 3e 50
        E 1920 90 3e 00
        E 1920 90 40 7f
        E 2880 90 40 00
        E 2880 90 41 60
      >
    >
  >
>
"#;
        std::fs::write(&rpp, text).expect("rpp must write");
        let report: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                rpp.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["tracks"], 1);
        assert_eq!(report["midi_notes"], 4);
        assert_eq!(report["regions"], 0);
        assert_eq!(report["missing_files"].as_array().map(Vec::len), Some(0));
        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
            .expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["name"], "Inline Synth");
        let track_id = tracks[0]["id"].as_u64().expect("track id");
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let mut imported: Vec<(u64, u64, u64, u64)> = notes
            .as_array()
            .expect("notes")
            .iter()
            .filter(|note| note["track_id"].as_u64() == Some(track_id))
            .map(|note| {
                (
                    note["pitch"].as_u64().unwrap_or(0),
                    note["velocity"].as_u64().unwrap_or(0),
                    note["start_sample"].as_u64().unwrap_or(0),
                    note["length_samples"].as_u64().unwrap_or(0),
                )
            })
            .collect();
        imported.sort_by_key(|note| note.2);
        assert_eq!(
            imported,
            vec![
                (60, 100, 0, 24_000),
                (62, 80, 24_000, 24_000),
                (64, 127, 48_000, 24_000),
                (65, 96, 72_000, 24_000),
            ]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
