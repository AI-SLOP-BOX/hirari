#[cfg(test)]
mod ableton_import_tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn write_test_wav(path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("sample dir");
        }
        let samples = vec![0.0_f32; 240];
        crate::export::write_wav_pcm16(path, &samples, 48_000, 2).expect("test wav must write");
    }

    fn live_set_xml() -> &'static str {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Ableton LiveSet="11.0">
  <LiveSet>
    <MasterTrack>
      <Tempo><Tempo Value="128"/></Tempo>
    </MasterTrack>
    <Locators>
      <Locator><Name Value="Intro"/><Time Value="8"/></Locator>
    </Locators>
    <Tracks>
      <AudioTrack Id="0">
        <Name><EffectiveName Value="Drums"/></Name>
        <Mixer>
          <Volume><Manual Value="0.8"/></Volume>
          <Pan><Manual Value="-0.25"/></Pan>
          <TrackActivator><Manual Value="true"/></TrackActivator>
        </Mixer>
        <ClipSlotList>
          <ClipSlot>
            <ClipSlot>
              <Value>
                <AudioClip Id="0">
                  <CurrentStart Value="4"/>
                  <CurrentEnd Value="12"/>
                  <FileRef>
                    <RelativePath Value="Samples/kick.wav"/>
                    <Path Value="/nonexistent/kick.wav"/>
                  </FileRef>
                </AudioClip>
              </Value>
            </ClipSlot>
          </ClipSlot>
          <ClipSlot>
            <ClipSlot>
              <Value>
                <AudioClip Id="1">
                  <CurrentStart Value="16"/>
                  <FileRef>
                    <RelativePath Value="Samples/missing.wav"/>
                    <Path Value="/nonexistent/missing.wav"/>
                  </FileRef>
                </AudioClip>
              </Value>
            </ClipSlot>
          </ClipSlot>
        </ClipSlotList>
      </AudioTrack>
      <MidiTrack Id="1">
        <Name><EffectiveName Value="Synth"/></Name>
        <Mixer>
          <Volume><Manual Value="1.0"/></Volume>
          <Pan><Manual Value="0.0"/></Pan>
          <TrackActivator><Manual Value="false"/></TrackActivator>
        </Mixer>
        <ClipSlotList>
          <ClipSlot>
            <ClipSlot>
              <Value>
                <MidiClip Id="0">
                  <CurrentStart Value="2"/>
                  <CurrentEnd Value="6"/>
                  <Notes>
                    <KeyTracks>
                      <KeyTrack>
                        <MidiKey Value="60"/>
                        <Notes>
                          <MidiNote Id="0">
                            <Time Value="0"/>
                            <Duration Value="1"/>
                            <Velocity Value="110"/>
                          </MidiNote>
                          <MidiNote Id="1">
                            <Time Value="1"/>
                            <Duration Value="0.5"/>
                            <Velocity Value="90"/>
                          </MidiNote>
                        </Notes>
                      </KeyTrack>
                    </KeyTracks>
                  </Notes>
                </MidiClip>
              </Value>
            </ClipSlot>
          </ClipSlot>
        </ClipSlotList>
      </MidiTrack>
    </Tracks>
  </LiveSet>
</Ableton>
"#
    }

    fn temp_base(tag: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!(
            "hirari-als-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::create_dir_all(&base).expect("temp dir");
        base
    }

    #[test]
    fn ableton_live_set_imports_gzip_tracks_clips_notes_tempo_and_markers() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let base = temp_base("main");
        write_test_wav(&base.join("Samples/kick.wav"));
        let als = base.join("session.als");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(live_set_xml().as_bytes())
            .expect("gzip write");
        std::fs::write(&als, encoder.finish().expect("gzip finish")).expect("als write");

        let report: serde_json::Value =
            serde_json::from_str(&core.import_ableton_live_set_diagnostic_json(
                als.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["tracks"], 2);
        assert_eq!(report["regions"], 1);
        assert_eq!(report["midi_notes"], 2);
        assert_eq!(report["markers"], 1);
        assert_eq!(report["tempo_imported"], true);
        assert_eq!(report["missing_files"][0], "Samples/missing.wav");
        assert!((core.get_tempo() - 128.0).abs() < 0.01);
        assert!(core.markers_json().contains("Intro"));

        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
            .expect("layout JSON");
        let tracks = layout.as_array().expect("tracks");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["name"], "Drums");
        assert_eq!(tracks[1]["name"], "Synth");
        assert_eq!(tracks[0]["regions"].as_array().map_or(0, Vec::len), 1);
        let synth_id = tracks[1]["id"].as_u64().expect("synth id");
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let mut synth_notes: Vec<&serde_json::Value> = notes
            .as_array()
            .expect("notes")
            .iter()
            .filter(|note| note["track_id"].as_u64() == Some(synth_id))
            .collect();
        synth_notes.sort_by_key(|note| note["start_sample"].as_u64().unwrap_or(0));
        assert_eq!(synth_notes.len(), 2);
        // 2 beats at 128 BPM and 48 kHz = 45,000 samples; 1 beat = 22,500.
        assert_eq!(synth_notes[0]["pitch"], 60);
        assert_eq!(synth_notes[0]["velocity"], 110);
        assert_eq!(synth_notes[0]["start_sample"], 45_000);
        assert_eq!(synth_notes[0]["length_samples"], 22_500);
        assert_eq!(synth_notes[1]["start_sample"], 67_500);
        assert_eq!(synth_notes[1]["length_samples"], 11_250);
        assert_eq!(synth_notes[1]["velocity"], 90);

        // Plain (uncompressed) XML is accepted too.
        let plain = base.join("plain.als");
        std::fs::write(&plain, live_set_xml()).expect("plain als write");
        let plain_report: serde_json::Value =
            serde_json::from_str(&core.import_ableton_live_set_diagnostic_json(
                plain.to_str().expect("path"),
            ))
            .expect("plain import JSON");
        assert_eq!(plain_report["ok"], true, "{plain_report}");
        assert_eq!(plain_report["tracks"], 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ableton_live_set_refuses_invalid_xml_empty_sets_and_missing_files() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let base = temp_base("invalid");
        let bad = base.join("bad.als");
        std::fs::write(&bad, "not xml at all").expect("bad write");
        let response: serde_json::Value =
            serde_json::from_str(&core.import_ableton_live_set_diagnostic_json(
                bad.to_str().expect("path"),
            ))
            .expect("bad JSON");
        assert_eq!(response["ok"], false);
        assert_eq!(response["code"], "invalid_als");
        let empty = base.join("empty.als");
        std::fs::write(&empty, "<Ableton><LiveSet></LiveSet></Ableton>").expect("empty write");
        let response: serde_json::Value =
            serde_json::from_str(&core.import_ableton_live_set_diagnostic_json(
                empty.to_str().expect("path"),
            ))
            .expect("empty JSON");
        assert_eq!(response["code"], "empty_import");
        let missing: serde_json::Value =
            serde_json::from_str(&core.import_ableton_live_set_diagnostic_json(
                base.join("missing.als").to_str().expect("path"),
            ))
            .expect("missing JSON");
        assert_eq!(missing["code"], "read_failed");
        let _ = std::fs::remove_dir_all(&base);
    }
}
