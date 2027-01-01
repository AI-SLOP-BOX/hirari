

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_bitrate_defaults_and_validates_against_options() {
        // Unknown core pointer: per-format defaults (MP3 320, AAC 256).
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 6), 320);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 7), 256);
        // Non-lossy formats carry no bitrate.
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 0), 0);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 4), 0);
        // A stored choice serves its own core/format only.
        set_queue_lossy_bitrate(4242, 128);
        assert_eq!(queue_lossy_bitrate(4242, 6), 128);
        assert_eq!(queue_lossy_bitrate(4242, 7), 128);
        assert_eq!(queue_lossy_bitrate(4243, 6), 320);
        // An out-of-options stored value falls back to the default.
        set_queue_lossy_bitrate(4242, 999);
        assert_eq!(queue_lossy_bitrate(4242, 6), 320);
    }

    #[test]
    fn queue_loudness_preset_defaults_off_and_is_keyed_by_core() {
        // Unknown core pointer: no normalize (today's behaviour).
        assert_eq!(queue_loudness_preset(usize::MAX - 1), None);
        // A stored choice serves its own core only, and Off clears it.
        set_queue_loudness_preset(4242, Some(QueueLoudnessPreset::Streaming));
        assert_eq!(
            queue_loudness_preset(4242),
            Some(QueueLoudnessPreset::Streaming)
        );
        assert_eq!(queue_loudness_preset(4243), None);
        set_queue_loudness_preset(4242, None);
        assert_eq!(queue_loudness_preset(4242), None);
    }

    #[test]
    fn export_card_paints_separate_stems_button() {
        // Batch 556: the classical center-stem separation entry
        // point paints in the export card's action row.
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|t| t == "Separate stems"),
            "separate-stems button must paint: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "Auto-split: Off"),
            "auto-split toggle must paint its off state: {texts:?}"
        );
        assert!(harness.find_button_by_action("export.cd_cue").is_some());
        assert!(harness
            .find_button_by_action("export.ddp_manifest")
            .is_some());
        assert!(harness
            .find_button_by_action("export.ddp_package")
            .is_some());
    }

    #[test]
    fn export_card_loudness_caption_discloses_stems_bypass_only_when_active() {
        // Stems are a momentary button action, not a card mode, so the
        // picker cannot be disabled for them: instead a caption in
        // the picker row names the bypass while a preset is active.
        // While Off the row carries no caption (byte-identical to the
        // pre-caption row) and in both states it keeps its height.
        const STEMS_CAPTION: &str = "Stems export unnormalized (loudness applies to Mix/Cycle)";

        fn loudness_select(
            tree: &ame_ui::view::ViewTree,
        ) -> Option<(ame_ui::view::ViewId, String, bool)> {
            let mut nodes = vec![&tree.root];
            while let Some(node) = nodes.pop() {
                if let ame_ui::view::ViewKind::Select {
                    action_id,
                    selected,
                    disabled,
                    ..
                } = &node.kind
                {
                    if action_id.as_deref() == Some("export.queue_loudness") {
                        return Some((node.id, selected.clone(), *disabled));
                    }
                }
                nodes.extend(&node.children);
            }
            None
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must initialize");
        let core_ptr = &*core as *const HirariCore as usize;
        // Explicit Off: no earlier test's choice may leak in through a
        // reused core address.
        set_queue_loudness_preset(core_ptr, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.export_format.set(0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // Upstream `texts()` (#132) replaces the local tree walk.
        let paint_texts = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| -> Vec<String> {
            harness.texts()
        };
        let stems_captions = |texts: &[String]| {
            texts
                .iter()
                .filter(|text| text.as_str() == STEMS_CAPTION)
                .count()
        };

        // Off: no caption text anywhere, and the picker itself is the
        // unchanged Off select (enabled; idle, not busy).
        assert_eq!(stems_captions(&paint_texts(&harness)), 0);
        let (select, selected, disabled) =
            loudness_select(harness.tree()).expect("loudness picker must paint");
        assert_eq!(selected, "off");
        assert!(!disabled, "idle picker must be enabled");

        // Choosing a preset through the picker stores it and brings
        // the honesty caption in — the picker stays enabled because
        // it still governs Mix/Cycle/Queue exports.
        assert!(harness.choose_select_option(select, "streaming").unwrap());
        assert_eq!(
            queue_loudness_preset(core_ptr),
            Some(QueueLoudnessPreset::Streaming)
        );
        harness.refresh().unwrap();
        assert_eq!(
            stems_captions(&paint_texts(&harness)),
            1,
            "active preset must carry exactly one stems-bypass caption"
        );
        let (_, selected, disabled) =
            loudness_select(harness.tree()).expect("loudness picker must repaint");
        assert_eq!(selected, "streaming");
        assert!(!disabled, "captioned design keeps the picker enabled");

        // Back to Off: the caption is gone again (the picker row
        // keeps its height across the toggle, so nothing below moves).
        let (select, _, _) = loudness_select(harness.tree()).expect("loudness picker must repaint");
        assert!(harness.choose_select_option(select, "off").unwrap());
        assert_eq!(queue_loudness_preset(core_ptr), None);
        harness.refresh().unwrap();
        assert_eq!(stems_captions(&paint_texts(&harness)), 0);
    }

    #[test]
    fn export_card_queue_button_applies_loudness_preset_to_every_codec() {
        // One fresh harness per format (switching formats changes the
        // card's row structure). The preset is stored explicitly for
        // the harness core's pointer so no earlier test's choice leaks
        // in through a reused address.
        for (format, codec, normalize, lufs_target) in [
            (6u32, "MP3", true, -14.0),
            (4, "FLAC", true, -14.0),
            // WAV jobs normalize at the poll settle (the published
            // WAV takes the gain before the job is confirmed), so
            // they carry the preset exactly like the encode jobs.
            (0, "WAV", true, -14.0),
            (3, "WAV", true, -14.0),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must initialize");
            let core_ptr = &*core as *const HirariCore as usize;
            set_queue_loudness_preset(core_ptr, Some(QueueLoudnessPreset::Streaming));
            let gain_before = core.master_gain();
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.export_format.set(format);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            let button = harness
                .find_button("Queue mix")
                .expect("queue button must paint");
            assert!(
                harness.click_button(button).unwrap(),
                "queue button must engage for {codec}"
            );
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            let jobs = snapshot["jobs"].as_array().unwrap();
            assert_eq!(jobs.len(), 1, "codec {codec}: {snapshot}");
            assert_eq!(jobs[0]["codec"], codec, "snapshot: {snapshot}");
            assert_eq!(jobs[0]["normalize"], normalize, "job: {}", jobs[0]);
            assert_eq!(
                jobs[0]["lufs_target"].as_f64().unwrap(),
                lufs_target,
                "job: {}",
                jobs[0]
            );
            // Normalizing an export must never move the project gain:
            // the gain lands on the exported copy only.
            assert_eq!(
                core.master_gain(),
                gain_before,
                "master gain moved for {codec}"
            );
            set_queue_loudness_preset(core_ptr, None);
        }
    }

    #[test]
    fn export_card_queue_button_enqueues_selected_codec() {
        // One fresh harness per format: switching formats changes the
        // card's row structure (bitrate row / queue caption), which a
        // single retained-layout harness cannot reconcile mid-test.
        for (format, codec, bitrate) in [
            (0u32, "WAV", None),
            (4, "FLAC", None),
            (6, "MP3", Some(320)),
            (7, "AAC", Some(256)),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must initialize");
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.export_format.set(format);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            let button = harness
                .find_button("Queue mix")
                .expect("queue button must paint");
            assert!(
                harness.click_button(button).unwrap(),
                "queue button must engage for {codec}"
            );
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            let jobs = snapshot["jobs"].as_array().unwrap();
            assert_eq!(jobs.len(), 1, "codec {codec}: {snapshot}");
            assert_eq!(jobs[0]["codec"], codec, "snapshot: {snapshot}");
            // Snapshot re-serializes the struct, so non-lossy jobs read
            // back bitrate 0 (the UI enqueues no bitrate field for them).
            let expected_bitrate = bitrate.unwrap_or(0);
            assert_eq!(
                jobs[0]["bitrate_kbps"], expected_bitrate,
                "job: {}",
                jobs[0]
            );
        }
    }

    #[test]
    fn export_dialog_buttons_report_while_another_file_dialog_is_open() {
        // The Separate stems button already refuses a second dialog
        // with a status line; the MusicXML, MIDI and Run queue
        // buttons in this card must do the same instead of returning
        // silently, and none of them may launch a dialog behind the
        // already-open one. One fresh harness per button: a click
        // rebuilds the retained layout.
        for (action_id, expected_status) in [
            (
                "export.musicxml",
                "MUSICXML EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            ("export.midi", "MIDI EXPORT: ANOTHER FILE DIALOG IS OPEN"),
            (
                "export.markers",
                "MARKERS EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.queue_run",
                "RUN EXPORT QUEUE: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.cd_cue",
                "CUE EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.ddp_manifest",
                "DDP EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.ddp_package",
                "DDP PACKAGE: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.bwf_embed",
                "BWF EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            // Run queue is disabled while the queue is empty.
            app.export_queue_count.set(1);
            app.status.set(String::new());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            harness.app().save_dialog_open.set(true);
            let _ = harness.refresh();
            let button = harness
                .find_button_by_action(action_id)
                .expect("export dialog button must paint");
            let _ = harness.click_button(button);
            assert_eq!(
                harness.app().status.get(),
                expected_status,
                "{action_id} must report the dialog conflict"
            );
            let slot_empty = match action_id {
                "export.musicxml" => harness.app().pending_musicxml.borrow().is_empty(),
                "export.midi" => harness.app().pending_midi.borrow().is_empty(),
                "export.markers" => harness.app().pending_marker_export.borrow().is_empty(),
                "export.cd_cue" | "export.ddp_manifest" | "export.bwf_embed" => {
                    harness.app().pending_cd_delivery.borrow().is_empty()
                }
                "export.ddp_package" => harness.app().pending_ddp_package.borrow().is_empty(),
                _ => harness.app().pending_export_queue.borrow().is_empty(),
            };
            assert!(
                slot_empty,
                "{action_id} must not launch a dialog behind the open one"
            );
        }
    }

    #[test]
    fn export_ranged_markers_writes_one_wav_per_range_and_skips_others() {
        let context = ame_ui::app::StateContext::default();
        let app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
        assert!(core.upsert_marker_with_end_beat(1, "Chorus", 0.5, "#646496", Some(1.5)));
        assert!(core.upsert_marker_with_end_beat(2, "サビ B", 2.0, "#646496", Some(3.0)));
        assert!(core.upsert_marker(3, "Point", 4.0, "#646496"));
        let dir = std::env::temp_dir().join(format!(
            "hirari-marker-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let written =
            export_ranged_markers_to_directory(&core, &dir).expect("ranged markers must export");
        assert_eq!(written, 2);
        let mut wavs: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("wav"))
            .collect();
        wavs.sort();
        assert_eq!(wavs.len(), 2, "one WAV per ranged marker: {wavs:?}");
        assert!(wavs.iter().all(|path| {
            std::fs::metadata(path).is_ok_and(|meta| meta.len() > 44)
                && core.validate_render_output(path.to_str().unwrap(), false)
        }));
        // A second batch must not overwrite the first: names gain _2.
        let written_again = export_ranged_markers_to_directory(&core, &dir)
            .expect("second export must suffix collisions");
        assert_eq!(written_again, 2);
        let count = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("wav"))
            .count();
        assert_eq!(count, 4, "collision suffix must keep both batches");
        // Only point markers left => explicit refusal.
        assert_eq!(core.clear_markers(), 3);
        assert_eq!(
            export_ranged_markers_to_directory(&core, &dir),
            Err("No ranged markers to export".to_owned())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn ddp_package_dialog_packages_master_wav_and_reports_failure() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must initialize");
        assert!(core.apply_audio_config(44_100, 512));
        assert!(core.upsert_marker_with_end_beat(1, "Intro", 0.0, "#646496", Some(4.0)));
        let root = std::env::temp_dir().join(format!(
            "hirari-ui-ddp-package-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let wav = root.join("master.wav");
        let frames = 88_200u32;
        let data_len = frames * 4;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&176_400u32.to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.resize(44 + data_len as usize, 0);
        std::fs::write(&wav, bytes).expect("wav must write");
        let handle = ame_ui::platform::FileDialogHandle::new();
        handle.push(ame_ui::platform::DialogOutcome::Picked(wav.clone()));
        app.pending_ddp_package.borrow_mut().push_back(handle);
        app.poll_ddp_package(&core);
        assert_eq!(app.status.get(), "DDP PACKAGE EXPORTED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("DDP PACKAGE SAVED") && feedback.contains("1 TRACKS")
                && feedback.contains("150 SECTORS"),
            "feedback: {feedback}"
        );
        let package = root.join("master-ddp-package");
        for file in ["manifest.json", "tracks.cue", "image.bin", "master.wav"] {
            assert!(package.join(file).is_file(), "{file} must exist");
        }
        let missing = root.join("missing.wav");
        let handle = ame_ui::platform::FileDialogHandle::new();
        handle.push(ame_ui::platform::DialogOutcome::Picked(missing));
        app.pending_ddp_package.borrow_mut().push_back(handle);
        app.status.set(String::new());
        app.poll_ddp_package(&core);
        assert_eq!(app.status.get(), "DDP PACKAGE FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("DDP PACKAGE FAILED: io_failed"),
            "feedback: {feedback}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
