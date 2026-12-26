

#[cfg(test)]
mod tests {
    use super::*;

    fn preroll_select(tree: &ame_ui::view::ViewTree) -> Option<(ame_ui::view::ViewId, String)> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Select {
                action_id,
                selected,
                ..
            } = &node.kind
            {
                if action_id.as_deref() == Some("audio.preroll") {
                    return Some((node.id, selected.clone()));
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn preroll_session_value_clamps_to_the_selector_domain() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.set_session_preroll_bars(9);
        assert_eq!(app.session_preroll_bars(), 4);
        app.set_session_preroll_bars(0);
        assert_eq!(app.session_preroll_bars(), 0);
    }

    #[test]
    fn preroll_selector_paints_persists_and_restores() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        // Pin the session value so the painted selection is
        // deterministic regardless of the machine's stored preference.
        app.set_session_preroll_bars(0);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1050,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        let (input, selected) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert_eq!(selected, "0", "no pre-roll until the user opts in");

        assert!(harness.choose_select_option(input, "2").unwrap());
        assert_eq!(
            harness.app().session_preroll_bars(),
            2,
            "a successful persist moves the session value"
        );
        assert_eq!(
            crate::settings::load_audio().map(|stored| stored.preroll_bars),
            Some(2),
            "the selector choice must be persisted"
        );
        harness.refresh().unwrap();
        let (_, selected) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert_eq!(selected, "2", "the selector repaints the chosen value");

        // Restore zero so the shared settings file returns to the
        // no-pre-roll default for other tests (the low-latency
        // toggle test restores the same way).
        let (input, _) = preroll_select(harness.tree()).expect("pre-roll selector");
        assert!(harness.choose_select_option(input, "0").unwrap());
        assert_eq!(harness.app().session_preroll_bars(), 0);
        assert_eq!(
            crate::settings::load_audio().map(|stored| stored.preroll_bars),
            Some(0)
        );
    }

    #[test]
    fn sync_fps_preset_cycles_the_wire_rates_through_auto() {
        // Declared cycle order: 24 strict → 25 → 29 → 30 strict →
        // AUTO → 24 strict … Strict picks carry auto-detect off.
        assert_eq!(next_sync_fps_preset(24, false), (25, false));
        assert_eq!(next_sync_fps_preset(25, false), (29, false));
        assert_eq!(next_sync_fps_preset(29, false), (30, false));
        // 30 strict → AUTO: auto-detect on, nominal 30 preserved.
        assert_eq!(next_sync_fps_preset(30, false), (30, true));
        // AUTO → 24 strict, whatever nominal was preserved.
        assert_eq!(next_sync_fps_preset(30, true), (24, false));
        assert_eq!(next_sync_fps_preset(24, true), (24, false));
        // Hand-edited in-between strict values cycle to the next
        // strict preset above them.
        assert_eq!(next_sync_fps_preset(26, false), (29, false));
        // An out-of-domain strict value still lands on AUTO with the
        // nominal fallback (validation would refuse the raw value).
        assert_eq!(next_sync_fps_preset(31, false), (30, true));
    }

    #[test]
    fn external_sync_restores_stored_fps_and_fps_cycler_persists() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        // Seed a stored strict-29, enabled MTC configuration: the
        // next app creation must restore it into the engine (and
        // the poll mirrors) instead of the legacy defaults.
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(1);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = true;
        seeded.timecode = TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps: 29,
        };
        seeded.mmc_device_id = 7;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(29, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            app.ext_sync_enabled.get(),
            "stored enabled sync restores at startup"
        );
        assert_eq!(app.ext_sync_protocol.get(), 1);
        // Index is the position in the dynamic entry list (batch 423):
        // MidiPort(1) is only on-list when an endpoint enumerates it.
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(
            &app.ext_sync_midi_endpoints.get(),
        );
        assert_eq!(
            app.ext_sync_source.get(),
            entries
                .iter()
                .position(|entry| *entry == SyncSource::MidiPort(1))
                .map(|position| position as u32)
                .unwrap_or(0),
            "stored source index mirrors its entry-list position"
        );
        assert_eq!(sync_fps_value(), (29, false));

        // Taller viewport than the pre-roll test: the sync row sits
        // low in the audio card, and the FPS row below it must
        // paint inside the harness viewport to be clickable.
        // (1500px: card growth in later batches pushed the button
        // to y=1403 in a 1400px viewport.)
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1500,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let fps_button = harness
            .find_button("FPS: 29")
            .expect("FPS cycler paints stored rate");
        let clicked = harness.click_button(fps_button).unwrap();
        assert!(
            clicked,
            "FPS cycler click must land (bounds {:?}, readout {:?})",
            harness.button_bounds(fps_button),
            harness.app().ext_sync_readout.get()
        );
        let stored = crate::settings::load_external_sync().expect("FPS cycle persists");
        assert_eq!(stored.timecode.project_fps, 30);
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "picked rate is strict"
        );
        assert!(stored.enabled, "FPS cycle re-applies current enabled state");
        assert_eq!(stored.mmc_device_id, 7, "stored MMC id preserved");
        assert_eq!(sync_fps_value(), (30, false));
        harness.refresh().unwrap();
        assert!(
            harness.find_button("FPS: 30").is_some(),
            "cycler repaints the picked rate"
        );

        // Toggling sync off persists disabled with the picked rate.
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("toggle persists");
        assert!(!stored.enabled);
        assert_eq!(stored.timecode.project_fps, 30);

        // External-edit + AUTO steps: re-enable sync, pin a stale
        // paint hint, then write strict-29 to the shared file behind
        // the session's back (what a hand edit or another surface
        // would do). The paint hint must refresh from the file, and
        // the next FPS press must compute from the file value
        // (29 → 30), not from the stale hint (24 → 25).
        harness.refresh().unwrap();
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("re-enable persists");
        assert!(stored.enabled);
        assert_eq!(stored.timecode.project_fps, 30);

        set_sync_fps_value(24, false);
        assert_eq!(
            sync_fps_value(),
            (24, false),
            "pinned hint paints until the file changes"
        );
        assert!(crate::settings::save_external_sync(&seeded));
        assert_eq!(
            sync_fps_value(),
            (29, false),
            "paint hint refreshes from the file after an external edit"
        );
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: 29")
            .expect("cycler repaints the externally edited rate");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("FPS cycle persists");
        assert_eq!(
            stored.timecode.project_fps, 30,
            "press computed next from the file value 29, not the stale hint 24"
        );
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "picked rate is strict"
        );
        assert_eq!(sync_fps_value(), (30, false));

        // 30 strict → AUTO: persists auto-detect with the nominal
        // rate preserved, paints AUTO, and cycles on to 24 strict.
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: 30")
            .expect("cycler paints strict 30");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("AUTO cycle persists");
        assert!(
            stored.timecode.auto_detect_frame_rate,
            "AUTO selection persists auto-detect on"
        );
        assert_eq!(
            stored.timecode.project_fps, 30,
            "AUTO preserves the nominal rate (ignored by the lock engine)"
        );
        assert!(
            stored.enabled,
            "AUTO cycle re-applies current enabled state"
        );
        assert_eq!(sync_fps_value(), (30, true));
        harness.refresh().unwrap();
        let fps_button = harness
            .find_button("FPS: AUTO")
            .expect("cycler paints AUTO");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("post-AUTO cycle persists");
        assert_eq!(
            stored.timecode.project_fps, 24,
            "AUTO cycles on to 24 strict"
        );
        assert!(
            !stored.timecode.auto_detect_frame_rate,
            "post-AUTO pick is strict again"
        );
        assert_eq!(sync_fps_value(), (24, false));
        harness.refresh().unwrap();
        assert!(
            harness.find_button("FPS: 24").is_some(),
            "cycler repaints the post-AUTO rate"
        );

        // Restore the previously stored block (or the disabled
        // defaults when none was valid) so the shared settings file
        // returns to its prior behavior for other tests.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }

    #[test]
    fn disabled_stored_external_sync_restores_paint_and_first_press_preserves() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        // Seed a disabled stored block (MTC on MIDI port 2, strict
        // 25 fps): startup must still route it through the engine
        // so the poll mirrors the stored protocol/source into the
        // painted cyclers — the first press must not overwrite the
        // stored choices with the engine defaults.
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(2);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = false;
        seeded.timecode = TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps: 25,
        };
        seeded.mmc_device_id = 9;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(25, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            !app.ext_sync_enabled.get(),
            "stored disabled sync stays disabled at startup"
        );
        assert_eq!(
            app.ext_sync_protocol.get(),
            1,
            "stored MTC paints after restart even while disabled"
        );
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(
            &app.ext_sync_midi_endpoints.get(),
        );
        assert_eq!(
            app.ext_sync_source.get(),
            entries
                .iter()
                .position(|entry| *entry == SyncSource::MidiPort(2))
                .map(|position| position as u32)
                .unwrap_or(0),
            "stored MIDI 2 source index mirrors its entry-list position (0 when unenumerated)"
        );
        assert_eq!(sync_fps_value(), (25, false));

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1800,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness.find_button("SYNC: MTC").is_some(),
            "protocol cycler paints the stored MTC choice"
        );
        assert!(
            harness.find_button("SRC: MIDI 2").is_some(),
            "source cycler paints the stored MIDI 2 choice"
        );
        assert!(
            harness.find_button("FPS: 25").is_some(),
            "FPS cycler paints the stored strict rate"
        );

        // First press (enable): the stored protocol/source/fps/MMC
        // id must survive, only `enabled` flips.
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("enable persists");
        assert!(stored.enabled, "first press enables sync");
        assert_eq!(
            stored.protocol,
            SyncProtocol::Mtc,
            "first press preserves the stored protocol"
        );
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(2),
            "first press preserves the stored source"
        );
        assert_eq!(stored.timecode.project_fps, 25);
        assert!(!stored.timecode.auto_detect_frame_rate);
        assert_eq!(stored.mmc_device_id, 9, "stored MMC id preserved");

        // Restore the previously stored block (or the disabled
        // defaults when none was valid), mirroring the enabled
        // restore test above.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }

    #[test]
    fn sync_source_entries_place_enumerated_endpoints_after_internal() {
        use hirari_core_bridge::sync_transport::SyncSource;
        // Entries are Internal, then enumerated MIDI endpoints
        // (host unique ids) — no Audio/Network tail (removed from
        // the cycler; stored values are off-entry, see below).
        let endpoints = vec![
            (777u32, "LaunchKey 49".to_owned()),
            (258, "MPK mini".to_owned()),
        ];
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(&endpoints);
        assert_eq!(
            entries,
            vec![
                SyncSource::Internal,
                SyncSource::MidiPort(777),
                SyncSource::MidiPort(258),
            ]
        );
        // Empty enumeration: Internal only (batch 425 removed the
        // dead AudioDevice/Network logical slots — stored values
        // still load/paint/preserve, they are just not selectable).
        let bare = crate::ameui::shell::polling_engine::sync_source_entries(&[]);
        assert_eq!(bare, vec![SyncSource::Internal]);
        // The readout source segment follows a source-cycler press
        // immediately (the paint derives off-table labels from it).
        assert_eq!(
            readout_with_source("MTC · MidiPort(99) · OFF · beat 0.0", SyncSource::Internal),
            "MTC · Internal · OFF · beat 0.0"
        );
        assert_eq!(
            readout_with_source("EXTERNAL SYNC OFF", SyncSource::MidiPort(1)),
            "EXTERNAL SYNC OFF",
            "segment-less default readouts pass through for the next poll"
        );
    }

    #[test]
    fn sync_press_fallback_warn_latches_once_per_episode() {
        // Batch 442: the press-fallback warning fires once per
        // failure episode and re-arms after a successful re-read.
        use std::sync::atomic::Ordering;
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
        assert!(
            !EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "first press of the episode warns"
        );
        assert!(
            EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "repeat presses in the same episode stay silent"
        );
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
        assert!(
            !EXT_SYNC_PRESS_WARNED.swap(true, Ordering::SeqCst),
            "a successful re-read re-arms the warning"
        );
        EXT_SYNC_PRESS_WARNED.store(false, Ordering::SeqCst);
    }

    #[test]
    fn sync_source_cycler_next_advances_entries_and_reports_off_entry() {
        use hirari_core_bridge::sync_transport::SyncSource;
        let endpoints = vec![(777u32, "LaunchKey 49".to_owned())];
        let entries = crate::ameui::shell::polling_engine::sync_source_entries(&endpoints);
        // On-list: advance one entry (wrapping), no entry reported.
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Internal),
            (SyncSource::MidiPort(777), None)
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::MidiPort(777)),
            (SyncSource::Internal, None),
            "last entry wraps to INTERNAL without an off-entry report"
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Network(8000)),
            (SyncSource::Internal, Some(SyncSource::Network(8000))),
            "stored-but-unselectable sources enter at INTERNAL with a report"
        );
        // Unlisted: enter at the first entry (INTERNAL) and report
        // the source jumped from, so the handler logs it.
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::MidiPort(99)),
            (SyncSource::Internal, Some(SyncSource::MidiPort(99)))
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::AudioDevice(3)),
            (SyncSource::Internal, Some(SyncSource::AudioDevice(3)))
        );
        assert_eq!(
            sync_source_cycler_next(&entries, SyncSource::Network(1234)),
            (SyncSource::Internal, Some(SyncSource::Network(1234)))
        );
    }

    #[test]
    fn off_table_stored_source_paints_raw_and_other_presses_preserve_it() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("audio-settings");
        use hirari_core_bridge::sync_transport::{
            SyncProtocol, SyncSource, TimecodeLockPreferences,
        };
        let previous = crate::settings::load_external_sync();
        let timecode = |project_fps: u8| TimecodeLockPreferences {
            lock_frames: 3,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps,
        };
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 1500,
        };
        let engine_status = |core: &hirari_core_bridge::HirariCore| {
            serde_json::from_str::<serde_json::Value>(&core.external_sync_status_json())
                .expect("sync status JSON")
        };

        // Seed a disabled stored block whose source is OFF the cycler
        // table (MidiPort(99)): startup restores it into the engine,
        // the poll keeps the previous (startup 0) index state, and
        // the readout honestly names MidiPort(99).
        let mut seeded = crate::settings::default_external_sync_settings();
        seeded.source = SyncSource::MidiPort(99);
        seeded.protocol = SyncProtocol::Mtc;
        seeded.enabled = false;
        seeded.timecode = timecode(25);
        seeded.mmc_device_id = 9;
        assert!(crate::settings::save_external_sync(&seeded));
        set_sync_fps_value(25, false);

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(!app.ext_sync_enabled.get(), "stored sync stays disabled");
        assert_eq!(app.ext_sync_protocol.get(), 1);
        assert!(
            app.ext_sync_readout.get().contains("MidiPort(99)"),
            "readout honestly names the off-table source: {}",
            app.ext_sync_readout.get()
        );
        let core = app.core.clone().expect("headless core must exist");

        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness.find_button("SRC: MIDI 99").is_some(),
            "off-table source paints its raw label, not the stale index"
        );
        assert!(
            harness.find_button("SRC: INTERNAL").is_none(),
            "stale painted INTERNAL must not show for MidiPort(99)"
        );
        assert!(harness.find_button("SYNC: MTC").is_some());

        // FPS press: only the frame rate changes (25 strict → 29);
        // MidiPort(99) must survive in the engine AND the file.
        let fps_button = harness.find_button("FPS: 25").expect("FPS paints 25");
        assert!(harness.click_button(fps_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("FPS press persists");
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "FPS press preserves source"
        );
        assert_eq!(stored.protocol, SyncProtocol::Mtc);
        assert!(!stored.enabled);
        assert_eq!(stored.timecode.project_fps, 29);
        assert_eq!(stored.mmc_device_id, 9, "stored MMC id preserved");
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");

        // Protocol press: MTC → LTC, source still MidiPort(99).
        harness.refresh().unwrap();
        let proto_button = harness
            .find_button("SYNC: MTC")
            .expect("protocol paints MTC");
        assert!(harness.click_button(proto_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("protocol press persists");
        assert_eq!(stored.protocol, SyncProtocol::Ltc);
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "protocol press preserves off-table source"
        );
        assert!(!stored.enabled);
        assert_eq!(
            stored.timecode.project_fps, 29,
            "FPS prefs survive protocol press"
        );
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");

        // Enable press: only `enabled` flips, source preserved.
        harness.refresh().unwrap();
        let toggle = harness.find_button("EXTERNAL SYNC").expect("toggle paints");
        assert!(harness.click_button(toggle).unwrap());
        let stored = crate::settings::load_external_sync().expect("enable persists");
        assert!(stored.enabled);
        assert_eq!(
            stored.source,
            SyncSource::MidiPort(99),
            "enable preserves source"
        );
        assert_eq!(stored.protocol, SyncProtocol::Ltc);
        assert_eq!(engine_status(&core)["source"], "MidiPort(99)");
        assert_eq!(engine_status(&core)["enabled"], true);

        // Disable again, then the SRC press — the one handler that
        // deliberately changes the source — enters the table at its
        // first entry (INTERNAL) from the off-table value.
        harness.refresh().unwrap();
        let toggle = harness
            .find_button("EXTERNAL SYNC")
            .expect("toggle repaints");
        assert!(harness.click_button(toggle).unwrap());
        harness.refresh().unwrap();
        let src_button = harness
            .find_button("SRC: MIDI 99")
            .expect("SRC still paints raw");
        assert!(harness.click_button(src_button).unwrap());
        let stored = crate::settings::load_external_sync().expect("SRC press persists");
        assert_eq!(
            stored.source,
            SyncSource::Internal,
            "SRC press enters table at INTERNAL"
        );
        assert_eq!(engine_status(&core)["source"], "Internal");
        harness.refresh().unwrap();
        assert!(
            harness.find_button("SRC: INTERNAL").is_some(),
            "SRC paint follows the deliberate source change immediately"
        );
        drop(harness);

        // The other off-table variants paint raw and survive an FPS
        // press (30 strict → AUTO) in engine and file alike.
        for (source, label, raw) in [
            (SyncSource::AudioDevice(3), "SRC: AUDIO 3", "AudioDevice(3)"),
            (SyncSource::Network(1234), "SRC: NET 1234", "Network(1234)"),
        ] {
            seeded.source = source;
            seeded.protocol = SyncProtocol::MidiClock;
            seeded.enabled = false;
            seeded.timecode = timecode(30);
            seeded.mmc_device_id = 3;
            assert!(crate::settings::save_external_sync(&seeded));
            set_sync_fps_value(30, false);

            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            app.workspace_screen.set("PROJECT".to_owned());
            app.show_genesis.set(false);
            for _ in 0..25 {
                app.poll_engine();
            }
            assert!(
                app.ext_sync_readout.get().contains(raw),
                "readout names {raw}: {}",
                app.ext_sync_readout.get()
            );
            let core = app.core.clone().expect("headless core must exist");
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            assert!(
                harness.find_button(label).is_some(),
                "{label} must paint for the off-table source"
            );
            assert!(harness.find_button("SRC: INTERNAL").is_none());
            let fps_button = harness.find_button("FPS: 30").expect("FPS paints 30");
            assert!(harness.click_button(fps_button).unwrap());
            let stored = crate::settings::load_external_sync().expect("FPS press persists");
            assert_eq!(stored.source, source, "FPS press preserves {raw}");
            assert_eq!(stored.protocol, SyncProtocol::MidiClock);
            assert!(!stored.enabled);
            assert!(
                stored.timecode.auto_detect_frame_rate,
                "30 strict cycles to AUTO"
            );
            assert_eq!(engine_status(&core)["source"], raw);
            drop(harness);
        }

        // Restore the previously stored block (or the disabled
        // defaults when none was valid), mirroring the tests above.
        match &previous {
            Some(previous) => {
                assert!(crate::settings::save_external_sync(previous));
                set_sync_fps_value(
                    previous.timecode.project_fps,
                    previous.timecode.auto_detect_frame_rate,
                );
            }
            None => {
                assert!(crate::settings::save_external_sync(
                    &crate::settings::default_external_sync_settings()
                ));
                set_sync_fps_value(30, true);
            }
        }
    }
}
