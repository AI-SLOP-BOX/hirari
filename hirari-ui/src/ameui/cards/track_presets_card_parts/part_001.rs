
    use super::*;

    fn sample_row() -> TrackPresetRow {
        TrackPresetRow {
            name: "VocalChain".to_owned(),
            kind: "Audio".to_owned(),
            path: "/presets/VocalChain.trackpreset".to_owned(),
            plugin_count: 2,
            source_track_name: "Source Vox".to_owned(),
        }
    }

    #[test]
    fn parse_list_reads_preset_rows_and_rejects_unavailable() {
        let parsed = parse_list_track_presets(
            "{\"ok\":true,\"presets\":[{\"name\":\"VocalChain\",\"kind\":\"Audio\",\
             \"path\":\"/presets/VocalChain.trackpreset\",\"plugin_count\":2,\
             \"source_track_name\":\"Source Vox\"}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed, vec![sample_row()]);

        assert_eq!(
            parse_list_track_presets("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_list_track_presets("not json"), None);
        assert_eq!(
            parse_list_track_presets("{\"ok\":true,\"presets\":[]}"),
            Some(Vec::new()),
            "an empty readable list stays distinct from unavailable"
        );
    }

    #[test]
    fn row_labels_and_footers_name_kind_count_source_and_empty_state() {
        let label = track_preset_row_label(&sample_row());
        assert!(label.contains("VocalChain"), "{label}");
        assert!(label.contains("Audio"), "{label}");
        assert!(label.contains("2 plugin(s)"), "{label}");
        assert!(label.contains("Source Vox"), "{label}");

        assert_eq!(
            track_presets_footer(&None, 0, 0),
            "Track presets unavailable — engine not ready."
        );
        assert!(track_presets_footer(&Some(Vec::new()), 0, 0).starts_with("No track presets yet"));
        let overflow_rows = vec![sample_row(); TRACK_PRESET_VISIBLE_ROWS + 1];
        let (page_start, page_end) = track_presets_page_range(0, overflow_rows.len());
        let overflow = track_presets_footer(&Some(overflow_rows), page_start, page_end);
        assert!(
            overflow.contains(&format!(
                "Showing track presets 1–{} of {}",
                page_end,
                TRACK_PRESET_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
        let some = track_presets_footer(&Some(vec![sample_row()]), 0, 1);
        assert!(some.contains("1 track preset(s)"), "{some}");
    }

    #[test]
    fn track_preset_page_navigation_matrix() {
        let total = 2 * TRACK_PRESET_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            track_presets_page_range(0, total),
            (0, TRACK_PRESET_VISIBLE_ROWS)
        );
        assert_eq!(
            track_presets_next_page_start(0, total),
            Some(TRACK_PRESET_VISIBLE_ROWS)
        );
        assert_eq!(track_presets_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            track_presets_page_range(TRACK_PRESET_VISIBLE_ROWS + 2, total),
            (TRACK_PRESET_VISIBLE_ROWS, 2 * TRACK_PRESET_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * TRACK_PRESET_VISIBLE_ROWS;
        assert_eq!(track_presets_page_range(last, total), (last, total));
        assert_eq!(track_presets_next_page_start(last, total), None);
        assert_eq!(
            track_presets_previous_page_start(last, total),
            Some(TRACK_PRESET_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(track_presets_page_range(usize::MAX, total), (last, total));
        assert_eq!(track_presets_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(track_presets_page_range(0, 0), (0, 0));
        assert_eq!(track_presets_next_page_start(0, 0), None);
        assert_eq!(track_presets_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(track_presets_page_range(0, 3), (0, 3));
        assert_eq!(track_presets_next_page_start(0, 3), None);
        assert_eq!(track_presets_previous_page_start(0, 3), None);
    }

    /// Serializes the tests in this module that mutate the
    /// process-global `HIRARI_TRACK_PRESETS_DIR` env var.
    static TRACK_PRESET_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn track_preset_env_lock() -> std::sync::MutexGuard<'static, ()> {
        TRACK_PRESET_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn restore_env_var(name: &str, previous: Option<std::ffi::OsString>) {
        match previous {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }

    fn unique_preset_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-presets-card-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("preset card fixture dir");
        dir
    }

    fn document_plugin_types(core: &HirariCore, track_id: u32) -> Vec<u32> {
        let document = core
            .project_document_snapshot_v2("Track Presets Card Test", core.get_tempo())
            .expect("document snapshot must succeed");
        document
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .map(|track| track.plugin_types.clone())
            .unwrap_or_default()
    }

    /// Tall enough that the trailing presets card's rows lay out inside
    /// the viewport (the plugin-manager card's 4000px precedent, plus
    /// this card's own rows below it).
    fn preset_viewport() -> ame_ui::app::Viewport {
        ame_ui::app::Viewport {
            width: 1600,
            height: 12000,
        }
    }

    #[test]
    fn card_save_paints_empty_state_then_saves_the_selected_track() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("save");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                core.set_track_fader(source, 0.42);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(source);
                // The page scroll view sizes its clip from this state,
                // which the harness viewport alone does not update
                // (the flex-card test precedent); match the harness.
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();

                // Empty state: the name field and SAVE paint, no APPLY row.
                assert!(
                    harness.find_text_field("track preset name").is_some(),
                    "the preset-name field must paint"
                );
                assert!(
                    harness
                        .find_button_by_action("track_presets.save")
                        .is_some(),
                    "SAVE CURRENT AS PRESET must paint"
                );
                assert!(
                    harness
                        .find_button_by_action("track_presets.apply.0")
                        .is_none(),
                    "no preset row can paint before anything is saved"
                );

                assert!(harness
                    .type_text_in_field("track preset name", "MyChain")
                    .unwrap());
                let save = harness
                    .find_button_by_action("track_presets.save")
                    .expect("SAVE button must paint beside the name field");
                let _ = harness.click_button(save);
                assert_eq!(harness.app().status.get(), "TRACK PRESET SAVED · MyChain");
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert!(
                    dir.join("MyChain.trackpreset").is_file(),
                    "the save must write the preset file into the presets dir"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("track_presets.apply.0")
                        .is_some(),
                    "APPLY must paint on the saved preset row after the save"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn card_apply_changes_the_selected_track_and_reports_kind_mismatch() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("apply");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();

                // Seed the preset file through the core (the card's own
                // SAVE path is covered by the save test above). The
                // selection is fixed before harness creation in each
                // phase — changing it mid-harness rebuilds the strip
                // above this card and drops its button bounds.
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                core.set_track_fader(source, 0.42);
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target"));
                let saved =
                    core.save_track_preset_json_in_dir(source, "MyChain", &dir.to_string_lossy());
                assert!(diagnostic_ok(&saved), "seed save must succeed: {saved}");

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(target);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                // This card trails the plugin manager below the fold of
                // the page scroll view; scroll it into the painted
                // slice or its buttons have no bounds (the flex-card
                // test precedent).
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on the seeded preset row");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · MyChain → Target"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    document_plugin_types(&core, target),
                    vec![1],
                    "the target chain must come from the saved preset"
                );
                let document = core
                    .project_document_snapshot_v2("Track Presets Card Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let applied_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == target)
                    .expect("target must be in the document snapshot");
                assert!(
                    (applied_track.volume - 0.42).abs() < 1e-4,
                    "the captured fader must apply too: {}",
                    applied_track.volume
                );
                drop(harness);

                // Kind mismatch: an instrument track can never accept
                // the audio preset, and the refusal names the core code.
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(instrument);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint for the mismatch attempt");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(harness.app().status.get(), "TRACK PRESET APPLY FAILED");
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("track_preset_kind_mismatch")),
                    "the refusal must surface the core code: {feedback:?}"
                );
                assert!(
                    document_plugin_types(&core, instrument).is_empty(),
                    "the refused apply must leave the instrument chain untouched"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the preset past the first page: NEXT paints it
    /// in slot 0 and APPLY there targets that preset, and PREVIOUS
    /// returns the slot window to the first page.
    #[test]
    fn card_paging_reaches_presets_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("paging");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();
                set_track_preset_page_start(0);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                // Seed one preset past the first page; the listing is
                // name-sorted, so EchoChain sits alone on page two.
                for name in [
                    "AlphaChain",
                    "BravoChain",
                    "CharlieChain",
                    "DeltaChain",
                    "EchoChain",
                ] {
                    let saved =
                        core.save_track_preset_json_in_dir(source, name, &dir.to_string_lossy());
                    assert!(
                        diagnostic_ok(&saved),
                        "seed save of {name} must succeed: {saved}"
                    );
                }
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target"));

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(target);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                // This card trails the plugin manager below the fold;
                // scroll it into the painted slice (the apply test
                // precedent above).
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                assert_eq!(
                    track_preset_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("track_presets.next")
                    .expect("NEXT PRESETS must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    track_preset_page_start(),
                    TRACK_PRESET_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on page-two slot 0");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "page-two APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · EchoChain → Target"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("track_presets.previous")
                    .expect("PREVIOUS PRESETS must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    track_preset_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on first-page slot 0 again");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "first-page APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · AlphaChain → Target"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paste-to-self through the real clipboard paths: the helper the
    /// track-header context menu calls, and the mixer PASTE STRIP
    /// button on the source strip itself, both refuse by name (the
    /// core's source-track refusal surfaced in feedback), record no
    /// undo entry, and leave post-copy tweaks in place — a chain
    /// rebuild would have reverted them to the captured values.
    #[test]
    fn strip_paste_to_source_track_refuses_by_name_via_helper_and_mixer_button() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
                core.set_track_fader(source, 0.42);

                // Context-menu path: copy, tweak after the copy, then
                // paste back onto the same track through the helper.
                assert!(copy_strip_settings(
                    &core,
                    source,
                    &app.strip_settings_clipboard,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(core.set_plugin_parameter(source, 0, 0, 0.9));
                core.set_track_fader(source, 0.11);
                let depth_before = core.undo_depth();
                assert!(!paste_strip_settings(
                    &core,
                    &app.strip_settings_clipboard,
                    &[source],
                    false,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("Source Vox refused: already the source track — nothing pasted")),
                    "the self-paste refusal must name the source track: {feedback:?}"
                );
                assert_eq!(
                    core.undo_depth(),
                    depth_before,
                    "a refused self-paste must record no undo entry"
                );
                let document = core
                    .project_document_snapshot_v2("Strip Paste Self Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let source_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == source)
                    .expect("source must be in the document snapshot");
                let parameter = source_track
                    .plugin_parameter_values
                    .first()
                    .and_then(|values| values.first())
                    .copied();
                assert!(
                    parameter.is_some_and(|value| (value - 0.9).abs() < 1e-4),
                    "the post-copy parameter tweak must survive: {parameter:?}"
                );
                assert!(
                    (source_track.volume - 0.11).abs() < 1e-4,
                    "the post-copy fader tweak must survive: {}",
                    source_track.volume
                );

                // Mixer path: real COPY STRIP / PASTE STRIP clicks on
                // the source strip itself.
                app.workspace_screen.set("MIXER".to_owned());
                app.show_native_mixer_controls.set(true);
                app.show_genesis.set(false);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();
                let _ = harness.refresh();
                let copy = harness
                    .find_button_by_action(&format!("mixer.strip_copy.{source}"))
                    .expect("COPY STRIP must paint on the source strip");
                let bounds = harness.button_bounds(copy);
                assert!(
                    matches!(harness.click_button(copy), Ok(true)),
                    "COPY STRIP click must land (bounds={bounds:?})"
                );
                assert!(
                    harness
                        .app()
                        .status
                        .get()
                        .starts_with("STRIP SETTINGS COPIED"),
                    "copy must report: {}",
                    harness.app().status.get()
                );
                core.set_track_fader(source, 0.23);
                let depth_before = core.undo_depth();
                let _ = harness.refresh();
                let paste = harness
                    .find_button_by_action(&format!("mixer.strip_paste.{source}"))
                    .expect("PASTE STRIP must paint on the source strip");
                let bounds = harness.button_bounds(paste);
                assert!(
                    matches!(harness.click_button(paste), Ok(true)),
                    "PASTE STRIP click must land (bounds={bounds:?})"
                );
                assert_eq!(harness.app().status.get(), "STRIP PASTE FAILED");
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("Source Vox refused: already the source track — nothing pasted")),
                    "the mixer self-paste must refuse by name: {feedback:?}"
                );
                assert_eq!(
                    core.undo_depth(),
                    depth_before,
                    "the mixer self-paste must record no undo entry"
                );
                let document = core
                    .project_document_snapshot_v2("Strip Paste Self Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let source_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == source)
                    .expect("source must be in the document snapshot");
                assert!(
                    (source_track.volume - 0.23).abs() < 1e-4,
                    "the post-copy fader tweak must survive the mixer self-paste: {}",
                    source_track.volume
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Failure feedback leads with the core detail (message, else
    /// code) beside the skipped sentences, and a `rolled_back ==
    /// false` refusal whose detail does not already say so gains the
    /// partial-application warning explicitly.
    #[test]
    fn strip_paste_failure_feedback_surfaces_core_detail_beside_skips() {
        let skipped = vec![serde_json::json!({
            "track_id": 9,
            "track_name": "Keys Inst",
            "code": "track_preset_kind_mismatch",
            "preset_kind": "Audio",
            "track_kind": "Instrument",
        })];
        let refused_sentence =
            "Keys Inst refused: kind mismatch (Audio settings do not fit a Instrument track)";

        let unavailable = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_transaction_unavailable",
            "skipped": skipped,
            "message": "an undo transaction is already active; nothing was applied",
        });
        let feedback = strip_paste_failure_feedback(&unavailable, &skipped);
        assert!(
            feedback.contains("an undo transaction is already active; nothing was applied"),
            "the core message must surface beside the skip: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");

        let code_only = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_no_applicable_tracks",
            "skipped": skipped,
        });
        let feedback = strip_paste_failure_feedback(&code_only, &skipped);
        assert!(
            feedback.contains("track_strip_paste_no_applicable_tracks"),
            "the core code must surface when there is no message: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");

        let abort_failed = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_failed",
            "rolled_back": false,
            "skipped": skipped,
        });
        let feedback = strip_paste_failure_feedback(&abort_failed, &skipped);
        assert!(
            feedback.contains("track_strip_paste_failed"),
            "the core code must surface: {feedback}"
        );
        assert!(
            feedback.contains("partially applied without undo grouping"),
            "rolled_back=false must state the partial-application risk: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");
    }
