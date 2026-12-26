

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_types(tracks: &[ArrangeTrack], track_id: u32) -> Vec<u32> {
        tracks
            .iter()
            .find(|track| track.id == track_id)
            .map(|track| track.plugin_types.clone())
            .unwrap_or_default()
    }

    #[test]
    fn plugin_move_buttons_reorder_chain_and_selection_follows() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 2), "first plugin slot");
                assert!(core.add_plugin(track, 3), "second plugin slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert_eq!(plugin_types(&app.tracks.get(), track), vec![2, 3]);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                // End buttons paint disabled rather than vanishing.
                assert!(harness.find_button("plugin.move_up.0").is_some());
                assert!(harness.find_button("plugin.move_down.1").is_some());
                let down = harness
                    .find_button("plugin.move_down.0")
                    .expect("move-down button for the first plugin must paint");
                assert!(harness.click_button(down).unwrap());
                assert_eq!(
                    plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                    vec![3, 2],
                    "core chain order must swap"
                );
                assert_eq!(
                    plugin_types(&harness.app().tracks.get(), track),
                    vec![3, 2],
                    "handler must refresh the mirrored tracks"
                );
                assert_eq!(
                    harness.app().selected_plugin.get(),
                    1,
                    "selection must follow the moved plugin"
                );

                let up = harness
                    .find_button("plugin.move_up.1")
                    .expect("move-up button for the moved plugin must paint");
                assert!(harness.click_button(up).unwrap());
                assert_eq!(
                    plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                    vec![2, 3],
                    "moving back up must restore the chain order"
                );
                assert_eq!(
                    harness.app().selected_plugin.get(),
                    0,
                    "selection must follow the plugin back up"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn bypass_remove_and_add_report_lock_and_core_refusals() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 2), "first plugin slot");
                assert!(core.add_plugin(track, 3), "second plugin slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.arrange_locked.set(true);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert_eq!(plugin_types(&app.tracks.get(), track), vec![2, 3]);
                let bypass_flags = |core: &HirariCore| {
                    HirariAmeApp::read_arrange_tracks(core)
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.plugin_bypass.clone())
                        .unwrap_or_default()
                };
                let bypass_before = bypass_flags(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();

                // While locked, each chain button is refused in the
                // status line (the move buttons' idiom) and the chain
                // is untouched — never a silent dead click.
                for (action, expected) in [
                    ("plugin.bypass.0", "PLUGIN BYPASS REJECTED"),
                    ("plugin.remove.0", "PLUGIN REMOVE REJECTED"),
                    ("plugin.add", "PLUGIN ADD REJECTED"),
                ] {
                    harness.app().status.set("IDLE".to_owned());
                    let button = harness
                        .find_button_by_action(action)
                        .expect("chain button must paint on the plugin row");
                    assert!(harness.click_button(button).unwrap());
                    assert_eq!(harness.app().status.get(), expected);
                    assert_eq!(
                        plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                        vec![2, 3],
                        "a locked {action} click must not touch the chain"
                    );
                }
                assert_eq!(
                    bypass_flags(&core),
                    bypass_before,
                    "a locked bypass click must not touch the bypass flags"
                );

                // Unlocked, the bypass still applies and reports nothing.
                harness.app().arrange_locked.set(false);
                let _ = harness.refresh();
                harness.app().status.set("IDLE".to_owned());
                let bypass = harness
                    .find_button_by_action("plugin.bypass.0")
                    .expect("bypass button must paint on the plugin row");
                assert!(harness.click_button(bypass).unwrap());
                assert_eq!(harness.app().status.get(), "IDLE");
                assert_eq!(
                    bypass_flags(&core).first().copied().unwrap_or(false),
                    true,
                    "an unlocked bypass click must flip the flag in the core"
                );

                // Core refusal: drop the track under the painted row;
                // the same click must now report instead of vanishing.
                assert!(core.remove_track(track));
                harness.app().status.set("IDLE".to_owned());
                let bypass = harness
                    .find_button_by_action("plugin.bypass.0")
                    .expect("painted row must still resolve before any refresh");
                let _ = harness.click_button(bypass);
                assert_eq!(harness.app().status.get(), "PLUGIN BYPASS REJECTED");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn catalog_favorite(core: &HirariCore, path: &str) -> Option<bool> {
        parse_plugin_favorite_catalog(&core.installed_plugin_catalog_json())
            .get(path)
            .map(|entry| entry.favorite)
    }

    #[test]
    fn favorite_star_toggles_limiter_in_core_catalog_and_restores() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 0), "limiter slot");
                // Snapshot whatever the shared favorites file holds so
                // the test restores it instead of assuming `false`.
                let initial = catalog_favorite(&core, "Hirari/Limiter")
                    .expect("limiter must have a catalog entry with a favorite flag");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                let star = harness
                    .find_button_by_action("plugin.favorite.0")
                    .expect("favorite star must paint on the limiter row");
                let _ = harness.click_button(star);
                let after_first = catalog_favorite(&core, "Hirari/Limiter");
                let _ = harness.refresh();
                let star = harness
                    .find_button_by_action("plugin.favorite.0")
                    .expect("favorite star must still paint after the toggle");
                let _ = harness.click_button(star);
                let after_second = catalog_favorite(&core, "Hirari/Limiter");
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    after_first,
                    Some(!initial),
                    "first star click must flip the core catalog favorite"
                );
                assert_eq!(
                    after_second,
                    Some(initial),
                    "second star click must restore the initial favorite"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn refused_favorite_set_leaves_catalog_and_cache_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let initial = catalog_favorite(&core, "Hirari/Limiter")
                    .expect("limiter must have a catalog entry with a favorite flag");
                // Populate the paint cache, then force the refusal
                // the button itself cannot force (it only carries
                // catalog ids): an empty id is rejected by the core.
                let cached_before = cached_plugin_favorites(&core)
                    .get("Hirari/Limiter")
                    .map(|entry| entry.favorite);
                assert_eq!(cached_before, Some(initial));
                assert!(
                    !set_plugin_favorite_checked(&core, "", true),
                    "empty plugin id must be refused"
                );
                assert_eq!(catalog_favorite(&core, "Hirari/Limiter"), Some(initial));
                assert_eq!(
                    cached_plugin_favorites(&core)
                        .get("Hirari/Limiter")
                        .map(|entry| entry.favorite),
                    Some(initial),
                    "a refused set must not move the cached star"
                );
                // The gate internal path has no catalog entry at all,
                // which is why its row's star is disabled: there is
                // no favorite flag to read for it in any core JSON.
                assert!(
                    !parse_plugin_favorite_catalog(&core.installed_plugin_catalog_json())
                        .contains_key("Hirari/Gate"),
                    "gate must stay absent from the catalog JSON"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn output_bus_rows_parse_manifest_and_skip_unavailable_slots() {
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":true,"routing":"not_yet_routed","output_buses":[
                {"index":0,"name":"Main","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"main","flags":1},
                {"index":1,"name":"","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"aux","flags":0},
                {"index":2,"channels":6,"layout":"custom"}
            ]}"#,
        );
        assert!(ok);
        assert_eq!(
            rows,
            vec![
                "Out 1 · Main · stereo · main · 2ch".to_owned(),
                "Out 2 · stereo · aux · 2ch".to_owned(),
                "Out 3 · custom · 6ch".to_owned(),
            ]
        );
        assert_eq!(routing, "not_yet_routed");
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":true,"routing":"aux_routed","aux_bindings":[{"bus_index":1,"destination_id":9,"gain":1.0}],"output_buses":[]}"#,
        );
        assert!(ok);
        assert_eq!(
            routing, "aux_routed",
            "the ENABLE readback must survive parsing for the strip caption"
        );
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":false,"code":"sandbox_slot_unavailable","output_buses":[]}"#,
        );
        assert!(!ok);
        assert!(rows.is_empty());
        assert_eq!(
            routing, "not_yet_routed",
            "an absent routing field reads as the honest default"
        );
        let (ok, rows, _) = parse_plugin_output_bus_rows(r#"{"ok":true,"output_buses":[]}"#);
        assert!(ok, "probed-but-unknown manifest is still a probe answer");
        assert!(rows.is_empty());
    }

    #[test]
    fn builtin_plugin_row_paints_no_output_bus_section() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 0), "builtin limiter slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_button_by_action("plugin.output_buses_reprobe.0")
                        .is_none(),
                    "built-in inserts have no probe manifest to show or re-probe"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    // --- ARA section -------------------------------------------------
    //
    // No ARA-capable sandbox fixture exists in the hirari-ui tests
    // (the only `ara2` uses here read region audio), and planting
    // one would need a real ARA plug-in binary, so the painted
    // picker/BIND path is covered by the pure gating, parsing,
    // resolution, and cycling helpers below plus the thread-local
    // pick store the picker button writes. The checked wrappers
    // the buttons call are exercised against a real headless core,
    // and the harness test pins that a non-ARA track paints no
    // ARA section at all.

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

    fn ara_fixture_directory(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "hirari-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    fn seed_audio_regions(core: &HirariCore, directory: &std::path::Path) -> (u32, Vec<u32>) {
        assert!(
            core.apply_audio_config(48_000, 512),
            "offline engine must accept the fixture sample rate"
        );
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        for (index, at_beat) in [(1u32, 0.0f64), (2u32, 4.0f64)] {
            let wav = directory.join(format!("ara-strip-take-{index}.wav"));
            write_constant_wav(&wav, 4_800, 8192);
            assert!(
                core.add_region(track, wav.to_str().expect("wav path"), at_beat),
                "fixture region {index} must import"
            );
        }
        let regions = HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|candidate| candidate.id == track)
            .map(ara_audio_regions)
            .unwrap_or_default();
        assert_eq!(regions.len(), 2, "mirror must carry both audio regions");
        (track, regions.into_iter().map(|(id, _)| id).collect())
    }

    #[test]
    fn ara_editor_state_gate_requires_available_sandbox_slot() {
        let capable = parse_ara_editor_state(
            r#"{"ok":true,"available":true,"created":true,"selection_notified":true,"attached":false}"#,
        );
        assert!(ara_editor_state_is_capable(&capable));
        // A sandbox slot without a bound ARA session reports ok
        // with available false: present, but not ARA-capable.
        let unbound = parse_ara_editor_state(r#"{"ok":true,"available":false}"#);
        assert!(!ara_editor_state_is_capable(&unbound));
        // A built-in insert has no sandbox slot at all.
        let missing =
            parse_ara_editor_state(r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#);
        assert!(!ara_editor_state_is_capable(&missing));
        assert!(!ara_editor_state_is_capable(&parse_ara_editor_state(
            "not json"
        )));
        assert!(!ara_editor_state_is_capable(&parse_ara_editor_state("")));
    }

    #[test]
    fn ara_bound_document_region_parses_track_scoped_region() {
        let bound =
            r#"{"ok":true,"document":{"plugin_id":"Melodyne","region_id":"track:3:region:7"}}"#;
        assert_eq!(ara_bound_document_region(bound, 3), Some(7));
        assert_eq!(ara_bound_document_region(bound, 4), None);
        assert_eq!(
            ara_bound_document_region(r#"{"ok":true,"document":null}"#, 3),
            None
        );
        assert_eq!(
            ara_bound_document_region(
                r#"{"ok":true,"document":{"region_id":"track:3:region:0"}}"#,
                3
            ),
            None
        );
        assert_eq!(ara_bound_document_region("not json", 3), None);
    }

    fn ara_clip(id: i32, name: &str, midi: bool) -> crate::ui_shared::arrange_model::ArrangeClip {
        crate::ui_shared::arrange_model::ArrangeClip {
            id,
            name: name.to_owned(),
            start_beat: 0.0,
            length_beats: 4.0,
            midi,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 4_800,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: Vec::new(),
        }
    }

    fn ara_track(clips: Vec<crate::ui_shared::arrange_model::ArrangeClip>) -> ArrangeTrack {
        ArrangeTrack {
            id: 5,
            name: "Vox".to_owned(),
            kind: "Audio".to_owned(),
            color: [120, 130, 140],
            clips,
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: vec![u32::MAX],
            plugin_bypass: vec![false],
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }
    }

    #[test]
    fn ara_audio_regions_skip_midi_and_label_unnamed_clips() {
        let track = ara_track(vec![
            ara_clip(7, "Lead Vocal", false),
            ara_clip(-1, "", true),
            ara_clip(9, "", false),
            ara_clip(7, "Lead Vocal (dup)", false),
            ara_clip(0, "Zero", false),
        ]);
        assert_eq!(
            ara_audio_regions(&track),
            vec![(7, "Lead Vocal".to_owned()), (9, "Region 9".to_owned())]
        );
        assert!(ara_audio_regions(&ara_track(vec![ara_clip(-2, "", true)])).is_empty());
    }

    #[test]
    fn ara_region_resolution_prefers_pick_then_bound_then_first_and_cycles() {
        let regions = vec![
            (7, "A".to_owned()),
            (9, "B".to_owned()),
            (11, "C".to_owned()),
        ];
        assert_eq!(resolve_ara_region(&regions, None, Some(9)).unwrap().0, 9);
        assert_eq!(
            resolve_ara_region(&regions, Some(11), Some(9)).unwrap().0,
            11
        );
        // A stale pick (region deleted) falls back to the bound
        // region, then to the first region.
        assert_eq!(
            resolve_ara_region(&regions, Some(99), Some(9)).unwrap().0,
            9
        );
        assert_eq!(resolve_ara_region(&regions, Some(99), None).unwrap().0, 7);
        assert_eq!(resolve_ara_region(&regions, None, None).unwrap().0, 7);
        assert_eq!(resolve_ara_region(&[], Some(7), Some(7)), None);
        assert_eq!(next_ara_region(&regions, Some(7)), Some(9));
        assert_eq!(next_ara_region(&regions, Some(9)), Some(11));
        assert_eq!(next_ara_region(&regions, Some(11)), Some(7), "picker wraps");
        assert_eq!(next_ara_region(&regions, Some(99)), Some(7));
        assert_eq!(next_ara_region(&regions, None), Some(7));
        assert_eq!(next_ara_region(&[], Some(7)), None);
        // The thread-local store the picker button writes survives
        // a repaint resolution and is scoped per (core, track, slot).
        note_ara_region_picked(4242, 5, 0, 11);
        assert_eq!(ara_picked_region(4242, 5, 0), Some(11));
        assert_eq!(ara_picked_region(4242, 5, 1), None);
        assert_eq!(ara_picked_region(7, 5, 0), None);
        assert_eq!(
            resolve_ara_region(&regions, ara_picked_region(4242, 5, 0), Some(9))
                .unwrap()
                .0,
            11
        );
    }

    #[test]
    fn ara_diagnostic_parse_carries_counts_codes_and_messages() {
        let bound = parse_ara_diagnostic(
            r#"{"ok":true,"operation":"ara2_bind_region_document","track_id":3,"region_id":7,"sample_count":4800}"#,
        );
        assert!(bound.ok);
        assert_eq!(bound.region_id, Some(7));
        assert_eq!(ara_diagnostic_suffix(&bound), "");
        let harvested = parse_ara_diagnostic(
            r#"{"ok":true,"operation":"ara2_harvest_and_apply","region_id":7,"segments":12}"#,
        );
        assert!(harvested.ok);
        assert_eq!(harvested.segments, Some(12));
        let refused = parse_ara_diagnostic(
            r#"{"ok":false,"code":"ara2_source_unavailable","message":"no frames"}"#,
        );
        assert!(!refused.ok);
        assert_eq!(
            ara_diagnostic_suffix(&refused),
            " · ara2_source_unavailable · no frames"
        );
        let garbage = parse_ara_diagnostic("not json");
        assert!(!garbage.ok);
        assert_eq!(ara_diagnostic_suffix(&garbage), "");
    }

    #[test]
    fn ara_checked_calls_reach_core_diagnostics() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = ara_fixture_directory("ara-strip-checked");
                let (track, region_ids) = seed_audio_regions(&core, &directory);
                let (first, second) = (region_ids[0], region_ids[1]);
                // BIND reaches the real endpoint bind for either
                // region, and the bound document is then the
                // picker's default source.
                let bound = ara_bind_region_checked(&core, "Test ARA", track, first);
                assert!(bound.ok, "bind must succeed: {bound:?}");
                assert_eq!(bound.region_id, Some(first));
                assert_eq!(
                    ara_bound_document_region(&core.ara2_document_snapshot_json(), track),
                    Some(first)
                );
                let rebound = ara_bind_region_checked(&core, "Test ARA", track, second);
                assert!(rebound.ok, "rebind to the second region must succeed");
                assert_eq!(
                    ara_bound_document_region(&core.ara2_document_snapshot_json(), track),
                    Some(second)
                );
                let unknown = ara_bind_region_checked(&core, "Test ARA", track, 999);
                assert!(!unknown.ok);
                assert_eq!(unknown.code.as_deref(), Some("ara2_source_unavailable"));
                // With the document bound but no sandbox slot, the
                // harvest and session-unbind calls report the
                // missing slot instead of inventing success.
                let harvest = ara_harvest_and_apply_checked(&core, track, 0, second);
                assert!(!harvest.ok);
                assert_eq!(
                    harvest.code.as_deref(),
                    Some("ara2_sandbox_slot_unavailable")
                );
                let unbind = ara_unbind_session_checked(&core, track, 0, second);
                assert!(!unbind.ok);
                assert_eq!(
                    unbind.code.as_deref(),
                    Some("ara2_sandbox_slot_unavailable")
                );
                // And the gating signal agrees: no sandbox slot on
                // this track is editor-capable.
                let editor_state =
                    parse_ara_editor_state(&core.ara2_editor_view_state_json(track, 0));
                assert!(!ara_editor_state_is_capable(&editor_state));
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ara_section_absent_for_non_ara_track() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = ara_fixture_directory("ara-strip-absent");
                let (track, _) = seed_audio_regions(&core, &directory);
                assert!(core.add_plugin(track, 0), "built-in limiter slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                assert!(
                    harness.find_button_by_action("plugin.add").is_some(),
                    "the plugin strip itself must paint"
                );
                for action in [
                    "plugin.ara_region",
                    "plugin.ara_bind",
                    "plugin.ara_unbind",
                    "plugin.ara_harvest",
                ] {
                    assert!(
                        harness.find_button_by_action(action).is_none(),
                        "non-ARA track must paint no {action} control"
                    );
                }
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
