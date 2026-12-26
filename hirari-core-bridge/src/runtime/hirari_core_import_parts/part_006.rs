

#[cfg(test)]
mod reaper_import_tests {
    use super::*;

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
        let rpp = base.join("session.RPP");
        let text = r#"<REAPER_PROJECT 0.1 "7.0/linux-x86_64" 123
  TEMPO 96
  MARKER 1 4 "Chorus" 0 0 1 B {646496}
  <TRACK {GUID-1}
    NAME "Drums"
    VOLPAN 0.5 0.25 -1 -1
    MUTESOLO 0 1 0
    <ITEM
      POSITION 2
      LENGTH 1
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
        assert_eq!(report["tempo_imported"], true);
        assert_eq!(report["missing_files"][0], "missing.wav");
        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
            .expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["name"], "Drums");
        assert_eq!(tracks[1]["name"], "Bass Notes");
        let regions = tracks[0]["regions"].as_array().expect("regions");
        assert_eq!(regions.len(), 1);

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
}
