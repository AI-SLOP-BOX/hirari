use super::*;

#[test]
fn audio_track_versions_card_captures_renames_recalls_and_deletes() {
    let context = ame_ui::app::StateContext::default();
    let mut app = create_app(&context, None, None);
    let core = app.core.clone().expect("headless core must exist");
    let directory = std::env::temp_dir().join(format!(
        "hirari-audio-versions-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let wav_a = directory.join("a.wav");
    let wav_b = directory.join("b.wav");
    let samples_a: Vec<f32> = (0..1_200).flat_map(|_| [0.1f32, 0.1f32]).collect();
    let samples_b: Vec<f32> = (0..1_200).flat_map(|_| [0.2f32, 0.2f32]).collect();
    assert!(hirari_core_bridge::export::write_wav_pcm16(&wav_a, &samples_a, 48_000, 2).is_ok());
    assert!(hirari_core_bridge::export::write_wav_pcm16(&wav_b, &samples_b, 48_000, 2).is_ok());
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    assert!(core.add_region(track, &wav_a.to_string_lossy(), 0.0));
    app.show_genesis.set(false);
    app.workspace_screen.set("AUDIO".to_owned());
    for _ in 0..12 {
        app.poll_engine();
    }
    let clip_id = app
        .tracks
        .get()
        .iter()
        .find(|item| item.id == track)
        .and_then(|item| item.clips.first())
        .map(|clip| clip.id)
        .expect("audio clip must exist");
    app.piano_track.set(track);
    app.selected_clip.set(Some((track, clip_id)));
    let mut harness = ame_ui::testing::UiTestHarness::new(
        app,
        ame_ui::app::Viewport {
            width: 1600,
            height: 3000,
        },
    )
    .unwrap();
    assert!(harness
        .find_button_by_action("audio_track_version.capture")
        .is_some());
    assert!(core.add_region(track, &wav_b.to_string_lossy(), 0.0));
    let capture = harness
        .find_button_by_action("audio_track_version.capture")
        .expect("NEW VERSION button must paint");
    assert!(harness.click_button(capture).unwrap());
    harness.refresh().unwrap();
    assert_eq!(
        harness.app().status.get(),
        "AUDIO TRACK VERSION 2 CAPTURED"
    );
    let listed: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(listed["versions"].as_array().expect("versions").len(), 2);
    assert_eq!(listed["versions"][1]["region_count"], 2);
    assert_eq!(listed["active"], 2);

    assert!(harness
        .type_text_in_field("rename active audio version (Enter)", "Alt Mix")
        .unwrap());
    harness.press_enter().unwrap();
    harness.refresh().unwrap();
    let renamed: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert!(renamed["versions"][1]["name"]
        .as_str()
        .expect("renamed version name")
        .contains("Alt Mix"));
    assert_eq!(
        harness.app().status.get(),
        "AUDIO TRACK VERSION 2 RENAMED"
    );

    let recall_one = harness
        .find_button_by_action("audio_track_version.recall.1")
        .expect("recall version 1 button must paint");
    assert!(harness.click_button(recall_one).unwrap());
    harness.refresh().unwrap();
    assert_eq!(
        harness.app().status.get(),
        "AUDIO TRACK VERSION 1 RECALLED · Version 1"
    );
    let layout: serde_json::Value =
        serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
    let region_count = layout
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
        })
        .and_then(|entry| entry["regions"].as_array().map(Vec::len))
        .unwrap_or(0);
    assert_eq!(region_count, 1);

    let recall_two = harness
        .find_button_by_action("audio_track_version.recall.2")
        .expect("recall version 2 button must paint");
    assert!(harness.click_button(recall_two).unwrap());
    harness.refresh().unwrap();
    assert!(harness
        .app()
        .status
        .get()
        .starts_with("AUDIO TRACK VERSION 2 RECALLED"));
    let delete_two = harness
        .find_button_by_action("audio_track_version.delete.2")
        .expect("delete version 2 button must paint");
    assert!(harness.click_button(delete_two).unwrap());
    harness.refresh().unwrap();
    assert_eq!(
        harness.app().status.get(),
        "AUDIO TRACK VERSION 2 DELETED"
    );
    let listed: serde_json::Value =
        serde_json::from_str(&core.audio_track_versions_json(track)).expect("versions JSON");
    assert_eq!(listed["versions"].as_array().expect("versions").len(), 1);
    assert_eq!(listed["active"], 1);
    let _ = std::fs::remove_dir_all(&directory);
}
