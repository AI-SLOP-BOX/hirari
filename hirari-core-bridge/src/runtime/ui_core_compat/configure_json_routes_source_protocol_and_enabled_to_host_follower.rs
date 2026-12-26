

#[cfg(test)]
mod host_external_sync_activation_tests {
    use super::*;
    use crate::sync_transport::{SyncProtocol, SyncSource};

    fn host_snapshot() -> crate::sync_transport::ExternalSyncSnapshot {
        crate::sync_transport::host_external_sync_snapshot()
    }

    fn configure(core: &HirariCore, protocol: &str, source: &str, enabled: bool) -> serde_json::Value {
        serde_json::from_str(&core.configure_external_sync_json(protocol, source, enabled))
            .expect("sync configuration JSON")
    }

    #[test]
    fn configure_json_routes_source_protocol_and_enabled_to_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // JSON protocol aliases and source strings map onto the same
        // enums the host follower stores (the AUDIO card's cycler
        // strings are a subset of these).
        let cases = [
            ("midi_clock", "midi:2", SyncSource::MidiPort(2), SyncProtocol::MidiClock),
            ("midi", "network:8000", SyncSource::Network(8000), SyncProtocol::MidiClock),
            ("mtc", "midi:1", SyncSource::MidiPort(1), SyncProtocol::Mtc),
            ("ltc", "audio:1", SyncSource::AudioDevice(1), SyncProtocol::Ltc),
        ];
        for (protocol, source, expected_source, expected_protocol) in cases {
            let configured = configure(&core, protocol, source, true);
            assert_eq!(configured["ok"], true, "configure {protocol}/{source}: {configured}");
            let snapshot = host_snapshot();
            assert_eq!(snapshot.source, expected_source, "{protocol}/{source}");
            assert_eq!(snapshot.protocol, expected_protocol, "{protocol}/{source}");
            assert!(snapshot.enabled, "{protocol}/{source}");
        }
        // A rejected combination (enabled internal + MTC) must not
        // reroute the host follower: the last accepted routing stands.
        let rejected = configure(&core, "mtc", "internal", true);
        assert_eq!(rejected["ok"], false, "rejected: {rejected}");
        let snapshot = host_snapshot();
        assert_eq!(snapshot.source, SyncSource::AudioDevice(1));
        assert_eq!(snapshot.protocol, SyncProtocol::Ltc);
        assert!(snapshot.enabled);
        // Disabling resets the host follower to its disabled default.
        let disabled = configure(&core, "ltc", "audio:1", false);
        assert_eq!(disabled["ok"], true, "disabled: {disabled}");
        let snapshot = host_snapshot();
        assert!(!snapshot.enabled);
        assert!(!snapshot.running);
        assert!(!snapshot.locked);
        assert_eq!(snapshot.source, SyncSource::Internal);
        assert_eq!(snapshot.protocol, SyncProtocol::MidiClock);
    }

    #[test]
    fn locked_clock_poll_chases_playhead_without_touching_engine_tempo() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        assert!(engine_tempo.is_finite() && engine_tempo > 0.0);
        core.set_playhead(777);
        // Master at ~60 BPM (41_667 us per 24th-note pulse): the
        // follower locks at 24 pulses with its own ~60 BPM estimate,
        // while the conversion must use the engine tempo and leave
        // it untouched. 48 pulses = 2 follower beats.
        // Feed timestamps ride the real monotonic epoch (the poll
        // evaluates timeouts against it), ending ~1s ago.
        let base = host_sync_monotonic_us().saturating_sub(3_500_000);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        let follower_bpm = snapshot.bpm.expect("locked clock estimates a tempo");
        assert!((follower_bpm - 60.0).abs() < 0.5, "follower bpm {follower_bpm}");
        assert!(core.apply_host_external_sync_poll());
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(core.get_tempo(), engine_tempo, "engine tempo must not be written");
        // Declared semantics change (round-23 S3#2): this offline
        // core has no running audio driver, so the first poll's
        // `try_set_playing` failed and `is_playing` stayed false —
        // the playhead move above was the driverless edge
        // apply-once, NOT steady-state chase. (The old code reset
        // the edge on a failed start, so this test's second poll
        // moved again through that retry path; the retry fought
        // manual scrubbing while stopped and is removed.) The
        // further-beat advance below is therefore exercised
        // through the playing branch: simulate a running transport
        // at the native block layer (the driver gate lives inside
        // `try_set_playing`; the poll reads the block flag), the
        // same simulation `lib_tests_render_verification` uses.
        assert!(!core.is_playing(), "offline driverless precondition");
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_playing(
                core.engine_opt().unwrap().get_core().block(),
                1,
            );
        }
        assert!(core.is_playing());
        // A further beat of pulses advances the chased playhead again.
        for index in 49..=72u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(core.apply_host_external_sync_poll());
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(core.get_tempo(), engine_tempo);
        assert!(core.try_set_playing(false), "cleanup simulated playing");
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    #[test]
    fn locked_mtc_poll_chases_timecode_position() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // The host follower's default lock preferences are 30 fps /
        // 16 consecutive frames: feed frame indexes 30..=45
        // (00:00:01:00 ..= 00:00:01:15) as quarter frames.
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 30..=45u64 {
            let timecode = crate::sync_transport::Timecode::from_frame_index(index, 30).unwrap();
            let frame_start_us = (index - 30) * 33_333;
            for part in 0..8u8 {
                let data = timecode.mtc_quarter_frame(part).unwrap();
                crate::sync_transport::feed_external_sync_from_host(
                    &[0xf1, data],
                    base + frame_start_us + u64::from(part) * 1_000,
                );
            }
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        assert!(core.apply_host_external_sync_poll());
        let expected = 45.0 * sample_rate / 30.0;
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn disabled_acquiring_or_stopped_poll_leaves_playhead_untouched() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        core.set_playhead(1_234);
        // Disabled: host bytes are ignored and the poll applies nothing.
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert!(!host_snapshot().enabled);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        // Enabled but still acquiring (below the 24-pulse lock): the
        // follower tracks position without moving the engine.
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=5u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && !snapshot.locked, "{snapshot:?}");
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        // Master stopped: running drops, the poll stays a no-op.
        crate::sync_transport::feed_external_sync_from_host(&[0xfc], 200_000);
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && !snapshot.running && !snapshot.locked, "{snapshot:?}");
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 1_234);
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    fn feed_host_timecode_frames(tc: crate::sync_transport::Timecode, start_us: u64) {
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            crate::sync_transport::feed_external_sync_from_host(
                &[0xf1, data],
                start_us + u64::from(part) * 1_000,
            );
        }
    }

    #[test]
    fn legacy_configure_route_locks_drop_frame_and_chases_it() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // The AUDIO-card route carries no project fps: host
        // auto-detect must adopt the DF wire rate (29) instead of
        // rejecting every frame against the old strict 30 default.
        let configured = configure(&core, "mtc", "midi:1", true);
        assert_eq!(configured["ok"], true, "configure: {configured}");
        assert_eq!(configured["auto_detect_frame_rate"], true);
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // 16 consecutive DF frames (the default lock count) across
        // the 00:00:59;29 -> 00:01:00;02 boundary.
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        let mut last_tc = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..16u64 {
            last_tc = crate::sync_transport::Timecode::from_frame_index(1_790 + index, 29).unwrap();
            feed_host_timecode_frames(last_tc, base + index * 33_333);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "DF via legacy route: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(29));
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert!(core.apply_host_external_sync_poll());
        let expected = (last_tc.frame_index() as f64 * sample_rate / last_tc.effective_frame_rate()).round();
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected} (29.97 DF)",
            core.get_playhead()
        );
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn legacy_configure_route_locks_25fps_stream() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 0..16u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(200 + index, 25).unwrap();
            feed_host_timecode_frames(tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "25fps via legacy route: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(25));
        let position = crate::sync_transport::host_transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, (215.0f64 * 48_000.0 / 25.0).round() as u64);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn prefs_route_strict_30_honestly_idles_on_drop_frame_and_explicit_29_locks() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        let configure_prefs = |protocol: &str, prefs: &str| -> serde_json::Value {
            serde_json::from_str(
                &core.configure_external_sync_with_prefs_json(protocol, "midi:1", true, Some(prefs)),
            )
            .expect("sync preferences JSON")
        };
        // Explicit strict preferences are honored verbatim: a DF
        // stream against project_fps=30 with auto-detect off never
        // locks (declared mismatch behavior), though assembly and
        // the snapshot still track the stream.
        let configured =
            configure_prefs("mtc", r#"{"project_fps":30,"auto_detect_frame_rate":false,"lock_frames":3}"#);
        assert_eq!(configured["ok"], true, "strict configure: {configured}");
        assert_eq!(configured["project_fps"], 30);
        assert_eq!(configured["auto_detect_frame_rate"], false);
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        let mut last_tc = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..5u64 {
            last_tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(last_tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.enabled && !snapshot.locked, "DF vs strict 30: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 30);
        assert_eq!(snapshot.detected_fps, None);
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert_eq!(crate::sync_transport::host_transport_position(48_000.0, 120.0), None);
        // The same DF stream locks once the carried project rate
        // matches it (preferred plumbing path).
        let configured =
            configure_prefs("mtc", r#"{"project_fps":29,"auto_detect":false,"lock_frames":3}"#);
        assert_eq!(configured["ok"], true, "explicit-29 configure: {configured}");
        assert_eq!(configured["project_fps"], 29);
        for index in 0..3u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(tc, base + 500_000 + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "DF vs explicit 29: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 29);
        assert_eq!(snapshot.detected_fps, Some(29));
        // A full SyncProjectSettings document routes through its
        // nested timecode prefs.
        let settings = crate::sync_transport::SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: crate::sync_transport::TimecodeLockPreferences {
                lock_frames: 2,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: 25,
            },
            midi_clock: crate::sync_transport::MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 0x7f,
        };
        let settings_json = settings.to_json().unwrap();
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json("mtc", "midi:1", true, Some(&settings_json)),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "settings-doc configure: {configured}");
        assert_eq!(configured["project_fps"], 25);
        for index in 0..2u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(50 + index, 25).unwrap();
            feed_host_timecode_frames(tc, base + 900_000 + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked, "25fps vs settings-doc 25: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 25);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn prefs_route_rejects_invalid_preferences_without_touching_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "mtc", "midi:1", true)["ok"], true);
        let before = host_snapshot();
        for prefs in [
            r#"{"project_fps":26}"#,
            r#"{"project_fps":"29"}"#,
            r#"{"lock_frames":0}"#,
            r#"{"auto_detect_frame_rate":"yes"}"#,
            "{not json",
            r#"{"timecode":{"project_fps":99}}"#,
        ] {
            let rejected: serde_json::Value = serde_json::from_str(
                &core.configure_external_sync_with_prefs_json("mtc", "midi:2", true, Some(prefs)),
            )
            .unwrap();
            assert_eq!(rejected["ok"], false, "prefs {prefs}: {rejected}");
            assert_eq!(rejected["code"], "invalid_sync_preferences", "prefs {prefs}");
            assert_eq!(host_snapshot(), before, "host follower untouched by {prefs}");
        }
        // Absent/empty preferences are the legacy host auto-detect route.
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json("mtc", "midi:1", true, None),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "None prefs: {configured}");
        assert_eq!(configured["auto_detect_frame_rate"], true);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    #[test]
    fn stored_settings_route_threads_project_fps_and_mmc_to_host_follower() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        // The persisted production shape: a full
        // `SyncProjectSettings` document with a real project rate
        // (29 = 29.97 DF, strict) and a device-specific MMC id.
        let stored = crate::sync_transport::SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: crate::sync_transport::TimecodeLockPreferences {
                lock_frames: 3,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: 29,
            },
            midi_clock: crate::sync_transport::MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 7,
        };
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_from_settings_json(&stored.to_json().unwrap()),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "stored settings: {configured}");
        assert_eq!(configured["project_fps"], 29);
        assert_eq!(configured["auto_detect_frame_rate"], false);
        assert_eq!(configured["mmc_device_id"], 7);
        let snapshot = host_snapshot();
        assert_eq!(snapshot.project_fps, 29, "stored fps reaches follower: {snapshot:?}");
        assert_eq!(snapshot.mmc_device_id, 7, "stored MMC id reaches follower");
        // The stored strict-29 prefs lock the DF wire stream (the
        // load -> configure production path replacing auto-detect).
        let base = host_sync_monotonic_us().saturating_sub(800_000);
        for index in 0..3u64 {
            let tc = crate::sync_transport::Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_timecode_frames(tc, base + index * 40_000);
        }
        let snapshot = host_snapshot();
        assert!(snapshot.locked && snapshot.running, "DF vs stored 29: {snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(29));
        // Invalid stored documents reject before either side moves.
        let before = host_snapshot();
        let mut poisoned: serde_json::Value =
            serde_json::from_str(&stored.to_json().unwrap()).unwrap();
        poisoned["mmc_device_id"] = serde_json::json!(0x80);
        for document in [
            "{not json".to_owned(),
            poisoned.to_string(),
        ] {
            let rejected: serde_json::Value = serde_json::from_str(
                &core.configure_external_sync_from_settings_json(&document),
            )
            .unwrap();
            assert_eq!(rejected["ok"], false, "document {document}: {rejected}");
            assert_eq!(rejected["code"], "invalid_sync_preferences");
            assert_eq!(host_snapshot(), before, "host follower untouched");
        }
        // A flat prefs fragment carrying `mmc_device_id` threads it too.
        let configured: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_with_prefs_json(
                "mtc",
                "midi:1",
                true,
                Some(r#"{"project_fps":29,"auto_detect":false,"lock_frames":3,"mmc_device_id":9}"#),
            ),
        )
        .unwrap();
        assert_eq!(configured["ok"], true, "flat fragment: {configured}");
        assert_eq!(host_snapshot().mmc_device_id, 9);
        assert_eq!(configure(&core, "mtc", "midi:1", false)["ok"], true);
    }

    // --- Round-23 S3 edge-state residuals ---

    fn poll_decision(
        timed_out: bool,
        preview: bool,
        chaseable: bool,
        engine_and_position_available: bool,
        playing: bool,
        was_chaseable: bool,
    ) -> (HostSyncPollAction, Option<bool>) {
        host_sync_poll_decision(
            HostSyncPollInputs {
                timed_out,
                preview,
                chaseable,
                engine_and_position_available,
                playing,
            },
            was_chaseable,
        )
    }

    /// S3#1 (decision level): a chaseable poll whose engine or
    /// position is unavailable must not consume the edge. The
    /// production `engine_opt` is always present on a live core, so
    /// the absent-engine half of the availability gate is exercised
    /// here at the decision seam both halves feed; the next poll
    /// with engine+position available fires the same edge.
    #[test]
    fn unavailable_poll_preserves_chase_edge_for_next_poll() {
        let (action, new_was) = poll_decision(false, false, true, false, false, false);
        assert_eq!(action, HostSyncPollAction::NoOp);
        assert_eq!(new_was, None, "edge preserved: was stays false for the next poll");
        // Next poll, engine+position now available: the preserved
        // edge auto-starts exactly once.
        let (action, new_was) = poll_decision(false, false, true, true, false, false);
        assert_eq!(action, HostSyncPollAction::ChaseStartOnce);
        assert_eq!(new_was, Some(true));
        // Unavailability after the edge was consumed also preserves it.
        let (action, new_was) = poll_decision(false, false, true, false, false, true);
        assert_eq!(action, HostSyncPollAction::NoOp);
        assert_eq!(new_was, None, "consumed edge preserved under unavailability");
    }

    /// S3#2 (decision level): a failed driverless start applies its
    /// position once on the edge poll, then suppresses while still
    /// stopped; playing later resumes steady-state chase.
    #[test]
    fn failed_driverless_start_applies_once_then_suppresses_while_stopped() {
        let (action, new_was) = poll_decision(false, false, true, true, false, false);
        assert_eq!(action, HostSyncPollAction::ChaseStartOnce);
        assert_eq!(new_was, Some(true), "failed start must not reset the edge");
        for _ in 0..2 {
            assert_eq!(
                poll_decision(false, false, true, true, false, true),
                (HostSyncPollAction::SuppressBeyondEdge, Some(true))
            );
        }
        assert_eq!(
            poll_decision(false, false, true, true, true, true),
            (HostSyncPollAction::ApplyPosition, Some(true))
        );
    }

    /// S3#3 (decision level): preview polls track the snapshot
    /// chaseable value without applying, and a timeout during
    /// preview neither clears the edge nor requests a stop.
    #[test]
    fn preview_and_timeout_decisions_keep_edge_consistent() {
        // Timeout during preview: edge preserved, engine not stopped.
        assert_eq!(
            poll_decision(true, true, false, false, false, true),
            (HostSyncPollAction::NoOp, None)
        );
        // Timeout outside preview: edge cleared, chase stopped.
        assert_eq!(
            poll_decision(true, false, false, false, false, true),
            (HostSyncPollAction::StopOnTimeout, Some(false))
        );
        // Lock acquired during preview is consumed as observed.
        assert_eq!(
            poll_decision(false, true, true, false, false, false),
            (HostSyncPollAction::NoOp, Some(true))
        );
        // Lock lost during preview resets the edge.
        assert_eq!(
            poll_decision(false, true, false, false, false, true),
            (HostSyncPollAction::NoOp, Some(false))
        );
    }

    fn feed_locked_midi_clock(ending_us_ago: u64) {
        // 48 pulses (2 beats at ~60 BPM) ending `ending_us_ago`
        // before now, so polls run before the ~2s follower timeout.
        let base = host_sync_monotonic_us().saturating_sub(ending_us_ago + 48 * 41_667);
        crate::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            crate::sync_transport::feed_external_sync_from_host(&[0xf8], base + index * 41_667);
        }
        let snapshot = host_snapshot();
        assert!(
            snapshot.enabled && snapshot.running && snapshot.locked,
            "{snapshot:?}"
        );
    }

    /// S3#2 (integration): on a driverless offline core the chase
    /// edge applies once; repeated polls while stopped must not
    /// fight a manual scrub (the playhead sentinel survives).
    #[test]
    fn driverless_chase_edge_applies_once_and_does_not_fight_manual_scrub() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        feed_locked_midi_clock(1_500_000);
        core.set_playhead(777);
        assert!(core.apply_host_external_sync_poll(), "edge poll applies once");
        // Driverless precondition: the edge start could not take.
        assert!(!core.is_playing(), "offline core must stay stopped (no driver)");
        let snapshot = host_snapshot();
        let expected = snapshot.beat * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected}",
            core.get_playhead()
        );
        // Manual scrub while stopped: later polls must leave it alone.
        core.set_playhead(424_242);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 424_242);
        assert!(!core.apply_host_external_sync_poll());
        assert_eq!(core.get_playhead(), 424_242);
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }

    /// S3#3 (integration): a lock acquired, observed, and locally
    /// stopped during recording preview must not be seen as a fresh
    /// edge (and auto-restarted) after preview ends.
    #[test]
    fn local_stop_during_recording_preview_is_not_auto_restarted_after_preview() {
        let _guard = crate::tests::native_engine_test_guard();
        crate::sync_transport::reset_host_external_sync();
        let core = HirariCore::new_offline().unwrap();
        assert_eq!(configure(&core, "midi_clock", "midi:1", true)["ok"], true);
        let sample_rate = core.get_sample_rate();
        core.start_recording_capture(sample_rate as f32, 2, 128, 0)
            .unwrap();
        assert!(core.recording_preview_active());
        // Lock lands while preview suppresses application.
        feed_locked_midi_clock(800_000);
        // Local stop pressed during preview.
        assert!(core.try_set_playing(false));
        assert!(!core.apply_host_external_sync_poll(), "preview poll applies nothing");
        let _ = core.stop_recording_preview();
        assert!(!core.recording_preview_active());
        // Preview pins the playhead at the capture start, so the
        // sentinel (the stopped transport's resting position) is
        // placed here, after preview ends.
        core.set_playhead(555_555);
        assert_eq!(core.get_playhead(), 555_555);
        // Post-preview: no fresh edge, no restart, sentinel survives.
        assert!(
            !core.apply_host_external_sync_poll(),
            "preview-window lock must not auto-restart after preview"
        );
        assert_eq!(core.get_playhead(), 555_555);
        assert!(!core.is_playing());
        assert_eq!(configure(&core, "midi_clock", "midi:1", false)["ok"], true);
    }
}
