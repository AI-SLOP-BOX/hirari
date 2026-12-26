

    #[test]
    fn host_wrappers_disabled_report_no_position_and_no_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        assert!(!host_poll_external_sync_timeout(24 * 20_833 + 3_000_000));
        let snapshot = host_external_sync_snapshot();
        assert!(!snapshot.enabled && !snapshot.running && !snapshot.locked);
        assert_eq!(snapshot.beat, 0.0);
    }

    #[test]
    fn host_wrappers_match_direct_follower_mtc_position_and_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::Mtc, true, 0x7f, TimecodeLockPreferences::default());
        // The host seam configures with default timecode preferences
        // (30 fps project, 16-frame lock), matching a default direct
        // follower.
        let mut direct = ExternalSyncFollower::new(SyncSource::MidiPort(1), SyncProtocol::Mtc, true);
        let mut last_completed_us = 0u64;
        for frame in 0..16u8 {
            let tc = Timecode {
                hours: 0,
                minutes: 0,
                seconds: 0,
                frames: frame,
                fps: 30,
            };
            let start_us = u64::from(frame) * 33_333;
            feed_mtc_tc(&mut direct, tc, start_us);
            for part in 0..8u8 {
                let data = tc.mtc_quarter_frame(part).unwrap();
                feed_external_sync_from_host(&[0xf1, data], start_us + u64::from(part) * 1_000);
            }
            last_completed_us = start_us + 7_000;
            assert_eq!(
                host_transport_position(48_000.0, 120.0),
                direct.transport_position(48_000.0, 120.0),
                "frame {frame}"
            );
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        assert_eq!(snapshot.source, SyncSource::MidiPort(1));
        assert_eq!(snapshot.protocol, SyncProtocol::Mtc);
        assert_eq!(snapshot.timecode.unwrap().frames, 15);
        assert_eq!(snapshot.bpm, None);
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert_eq!(host_transport_position(48_000.0, 120.0).unwrap().samples, 24_000);
        assert_eq!(snapshot, direct.snapshot());
        // MTC dropout through the wrapper mirrors the direct follower.
        assert_eq!(
            host_poll_external_sync_timeout(last_completed_us + 1_000_000),
            direct.poll_timeout(last_completed_us + 1_000_000)
        );
        assert!(!host_poll_external_sync_timeout(last_completed_us + 1_000_000));
        assert_eq!(
            host_poll_external_sync_timeout(last_completed_us + 3_000_000),
            direct.poll_timeout(last_completed_us + 3_000_000)
        );
        let dropped = host_external_sync_snapshot();
        assert!(!dropped.running && !dropped.locked, "{dropped:?}");
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        reset_host_external_sync();
    }

    #[test]
    fn protocol_switch_clears_stale_clock_and_timecode_state() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 2.0).abs() < 1e-9 && locked.bpm.is_some());
        assert_eq!(locked.clock_ticks, 48);
        // MidiClock -> MTC: no stale beat/bpm/lock/timecode survives.
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::Mtc, true);
        let switched = follower.snapshot();
        assert_eq!(switched.protocol, SyncProtocol::Mtc);
        assert!(switched.enabled && !switched.running && !switched.locked);
        assert_eq!(switched.beat, 0.0);
        assert_eq!(switched.bpm, None);
        assert_eq!(switched.timecode, None);
        assert_eq!(switched.clock_ticks, 0);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // Assemble an MTC timecode, then switch back: it is cleared too.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        feed_mtc_tc(&mut follower, tc, 2_000_000);
        assert_eq!(follower.snapshot().timecode, Some(tc));
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        let back = follower.snapshot();
        assert_eq!(back.timecode, None);
        assert_eq!(back.beat, 0.0);
        assert!(!back.running && !back.locked && back.bpm.is_none());
        // Relock requires 24 fresh pulses at the old tempo, not fewer.
        follower.feed(&[0xfa], 3_000_000);
        for index in 1..=23u64 {
            follower.feed(&[0xf8], 3_000_000 + index * 20_833);
        }
        assert!(!follower.snapshot().locked, "23 fresh pulses must not relock");
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xf8], 3_000_000 + 24 * 20_833);
        assert!(follower.snapshot().locked);
        // A source-only switch is a reconfiguration and resets as well.
        follower.configure(SyncSource::MidiPort(2), SyncProtocol::MidiClock, true);
        let source_switched = follower.snapshot();
        assert_eq!(source_switched.source, SyncSource::MidiPort(2));
        assert!(!source_switched.running && !source_switched.locked);
        assert_eq!(source_switched.beat, 0.0);
        assert_eq!(source_switched.bpm, None);
    }

    #[test]
    fn mmc_fast_forward_after_stop_does_not_resurrect_stale_timing() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        let last_us = 48 * 20_833;
        let stop = encode_mmc(0x7f, MmcCommand::Stop).unwrap();
        follower.feed(&stop, last_us + 20_833);
        let stopped = follower.snapshot();
        assert!(!stopped.running && !stopped.locked && stopped.bpm.is_none());
        // FastForward <2 s after the pre-stop pulses: the old code set
        // clock.running directly and relocked on the very next pulse.
        let ff = encode_mmc(0x7f, MmcCommand::FastForward).unwrap();
        follower.feed(&ff, last_us + 41_666);
        let forwarded = follower.snapshot();
        assert!(forwarded.running && !forwarded.locked);
        assert_eq!(forwarded.bpm, None);
        assert!((forwarded.beat - 6.0).abs() < 1e-9, "beat {}", forwarded.beat);
        follower.feed(&[0xf8], last_us + 62_499);
        assert!(!follower.snapshot().locked, "first post-FF pulse must not relock");
        for tick in 2..=23u64 {
            follower.feed(&[0xf8], last_us + 41_666 + tick * 20_833);
        }
        assert!(!follower.snapshot().locked, "23 fresh pulses must not relock");
        follower.feed(&[0xf8], last_us + 41_666 + 24 * 20_833);
        assert!(follower.snapshot().locked);
        // MMC Play after Stop likewise goes through continue_playback:
        // timing resets, so one tick cannot relock either.
        follower.feed(&stop, last_us + 1_000_000);
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        follower.feed(&play, last_us + 1_020_833);
        assert!(!follower.snapshot().locked && follower.snapshot().bpm.is_none());
        follower.feed(&[0xf8], last_us + 1_041_666);
        assert!(!follower.snapshot().locked);
    }

    #[test]
    fn drop_frame_stream_stays_locked_across_minute_boundary() {
        // project_fps=29 must match decoded DF frames (fps=29).
        let mut follower = ExternalSyncFollower::from_settings(&mtc_settings(29, 3)).unwrap();
        let labels: [(u8, u8, u8); 5] = [
            (0, 59, 27),
            (0, 59, 28),
            (0, 59, 29),
            (1, 0, 2),
            (1, 0, 3),
        ];
        let mut boundary_position: Option<u64> = None;
        for (index, (minutes, seconds, frames)) in labels.iter().enumerate() {
            let tc = Timecode {
                hours: 0,
                minutes: *minutes,
                seconds: *seconds,
                frames: *frames,
                fps: 29,
            };
            feed_mtc_tc(&mut follower, tc, index as u64 * 40_000);
            let snapshot = follower.snapshot();
            assert_eq!(snapshot.timecode, Some(tc), "frame {index}");
            if index >= 2 {
                assert!(snapshot.locked && snapshot.running, "frame {index}: {snapshot:?}");
            } else {
                assert!(!snapshot.locked, "frame {index} below 3-frame lock");
            }
            if index == 2 {
                boundary_position = Some(
                    follower
                        .transport_position(48_000.0, 120.0)
                        .unwrap()
                        .samples,
                );
            }
            if index == 3 {
                let after = follower.transport_position(48_000.0, 120.0).unwrap();
                let delta = after.samples - boundary_position.unwrap();
                // One real 29.97 frame at 48 kHz = 1601.6 samples, not the
                // nominal 3-label jump (~4805 samples at 29.97).
                assert!((1600..=1603).contains(&delta), "position delta {delta}");
                assert_eq!(after.timecode, Some(tc));
            }
        }
        // Full-frame DF round-trips through the SysEx decoder as fps=29.
        let tc = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert_eq!(
            decode_mtc_full_frame(&tc.mtc_full_frame(0x7f).unwrap()),
            Some(tc)
        );
    }

    #[test]
    fn sourced_feed_port2_ignores_port1_clock_and_locks_on_port2() {
        let mut follower = ExternalSyncFollower::new(
            SyncSource::MidiPort(2),
            SyncProtocol::MidiClock,
            true,
        );
        // Port 1 chatter (a whole start + 48 ticks) never registers.
        assert!(follower.feed_sourced(&[0xfa], 0, Some(1)).is_empty());
        for index in 1..=48u64 {
            assert!(follower
                .feed_sourced(&[0xf8], index * 20_833, Some(1))
                .is_empty());
        }
        let ignored = follower.snapshot();
        assert!(!ignored.running && !ignored.locked);
        assert_eq!(ignored.beat, 0.0);
        assert_eq!(ignored.clock_ticks, 0);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // The configured port 2 locks normally.
        assert_eq!(
            follower.feed_sourced(&[0xfa], 0, Some(2)),
            vec![ExternalSyncFeedEvent::Started]
        );
        for index in 1..=24u64 {
            follower.feed_sourced(&[0xf8], index * 20_833, Some(2));
        }
        let locked = follower.snapshot();
        assert!(locked.running && locked.locked);
        assert_eq!(locked.clock_ticks, 24);
        assert!(follower.transport_position(48_000.0, 120.0).is_some());
    }

    #[test]
    fn sourced_feed_wrong_port_does_not_assemble_mtc() {
        // `mtc_settings` configures MidiPort(1); a full timecode from
        // port 2 must not assemble (packet-level drop, no partials).
        let mut follower = ExternalSyncFollower::from_settings(&mtc_settings(25, 1)).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            assert!(follower
                .feed_sourced(&[0xf1, data], u64::from(part) * 1_000, Some(2))
                .is_empty());
        }
        assert_eq!(follower.snapshot().timecode, None);
        let events = {
            let mut events = Vec::new();
            for part in 0..8u8 {
                let data = tc.mtc_quarter_frame(part).unwrap();
                events.extend(
                    follower.feed_sourced(&[0xf1, data], u64::from(part) * 1_000, Some(1)),
                );
            }
            events
        };
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        assert_eq!(follower.snapshot().timecode, Some(tc));
    }

    #[test]
    fn sourced_feed_non_midi_port_sources_accept_any_tag() {
        // Only MidiPort filters by port: Internal/Network/AudioDevice
        // configurations accept every origin tag.
        for source in [
            SyncSource::Internal,
            SyncSource::Network(8000),
            SyncSource::AudioDevice(3),
        ] {
            let mut follower =
                ExternalSyncFollower::new(source, SyncProtocol::MidiClock, true);
            follower.feed_sourced(&[0xfa], 0, Some(999));
            for index in 1..=24u64 {
                follower.feed_sourced(&[0xf8], index * 20_833, Some(4242));
            }
            let snapshot = follower.snapshot();
            assert!(snapshot.running && snapshot.locked, "{source:?}: {snapshot:?}");
        }
    }

    #[test]
    fn untagged_feed_is_unchanged_for_midi_port_configuration() {
        let mut follower = ExternalSyncFollower::new(
            SyncSource::MidiPort(2),
            SyncProtocol::MidiClock,
            true,
        );
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
    }

    #[test]
    fn mmc_device_id_filters_other_devices_but_accepts_broadcast_and_matching() {
        let mut follower = clock_follower();
        follower.configure_with_mmc_device_id(
            SyncSource::MidiPort(1),
            SyncProtocol::MidiClock,
            true,
            7,
        );
        assert_eq!(follower.snapshot().mmc_device_id, 7);
        // Addressed to device 8: ignored entirely (no event, no state).
        let wrong_play = encode_mmc(8, MmcCommand::Play).unwrap();
        assert!(follower.feed(&wrong_play, 0).is_empty());
        assert!(!follower.snapshot().running);
        // Broadcast 0x7F: accepted per MMC spec.
        let broadcast_play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        assert_eq!(
            follower.feed(&broadcast_play, 1_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert!(follower.snapshot().running);
        // Wrong-device Stop must not stop us; matching Stop does.
        let wrong_stop = encode_mmc(8, MmcCommand::Stop).unwrap();
        assert!(follower.feed(&wrong_stop, 2_000).is_empty());
        assert!(follower.snapshot().running);
        let matching_stop = encode_mmc(7, MmcCommand::Stop).unwrap();
        assert_eq!(
            follower.feed(&matching_stop, 3_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Stop)]
        );
        assert!(!follower.snapshot().running);
        // Locate honors the same filter.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let wrong_locate = encode_mmc_locate(9, tc, 0).unwrap();
        assert!(follower.feed(&wrong_locate, 4_000).is_empty());
        assert_eq!(follower.snapshot().timecode, None);
        let matching_locate = encode_mmc_locate(7, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&matching_locate, 5_000),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        assert_eq!(follower.snapshot().timecode, Some(tc));
        // Broadcast-configured (the default) accepts any addressed
        // device, preserving the pre-filter behavior for settings
        // that never named a device.
        let mut any_device = clock_follower();
        assert_eq!(any_device.snapshot().mmc_device_id, 0x7f);
        let addressed_play = encode_mmc(3, MmcCommand::Play).unwrap();
        assert_eq!(
            any_device.feed(&addressed_play, 0),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        // Plain `configure` is a full reset back to broadcast/any.
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        assert_eq!(follower.snapshot().mmc_device_id, 0x7f);
        // `from_settings` carries the settings device id through.
        let mut settings = mtc_settings(30, 1);
        settings.mmc_device_id = 7;
        let from_settings = ExternalSyncFollower::from_settings(&settings).unwrap();
        assert_eq!(from_settings.snapshot().mmc_device_id, 7);
    }

    #[test]
    fn mtc_full_frame_honors_device_filter_in_mtc_mode_quarter_frames_unchanged() {
        // Semantics table (MTC mode, lock_frames=1 so a single accepted
        // frame locks — any ingest of a rejected frame would show):
        // configured=7: wire 8 ignored, wire 7 accepted, wire 0x7f
        // accepted; unconfigured (0x7f): wire 8 accepted. Quarter
        // frames have no device byte and stay unfiltered.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        let mtc_follower = |mmc_device_id: u8| {
            let mut settings = mtc_settings(25, 1);
            settings.mmc_device_id = mmc_device_id;
            ExternalSyncFollower::from_settings(&settings).unwrap()
        };
        // Wrong device: no event, no timecode record, no lock ingest.
        let mut wrong = mtc_follower(7);
        let wrong_frame = tc.mtc_full_frame(8).unwrap().to_vec();
        assert!(wrong.feed(&wrong_frame, 0).is_empty());
        let ignored = wrong.snapshot();
        assert_eq!(ignored.timecode, None);
        assert!(!ignored.running && !ignored.locked);
        assert!(wrong.transport_position(48_000.0, 120.0).is_none());
        // Matching device and broadcast both accepted when configured.
        for wire_device in [7, 0x7f] {
            let mut accepted = mtc_follower(7);
            let frame = tc.mtc_full_frame(wire_device).unwrap().to_vec();
            assert_eq!(
                accepted.feed(&frame, 0),
                vec![ExternalSyncFeedEvent::MtcTimecode(tc)],
                "wire device {wire_device:#x}"
            );
            let snapshot = accepted.snapshot();
            assert_eq!(snapshot.timecode, Some(tc));
            assert!(snapshot.running && snapshot.locked);
            assert_eq!(
                accepted
                    .transport_position(48_000.0, 120.0)
                    .unwrap()
                    .timecode,
                Some(tc)
            );
        }
        // Unconfigured (broadcast default): any addressed device accepted.
        let mut any_device = mtc_follower(0x7f);
        assert_eq!(any_device.snapshot().mmc_device_id, 0x7f);
        let frame = tc.mtc_full_frame(8).unwrap().to_vec();
        assert_eq!(
            any_device.feed(&frame, 0),
            vec![ExternalSyncFeedEvent::MtcTimecode(tc)]
        );
        assert!(any_device.snapshot().locked);
        // Port filter still gates full frames before device assembly:
        // matching device on the wrong port is dropped whole.
        let mut wrong_port = mtc_follower(7);
        let frame = tc.mtc_full_frame(7).unwrap().to_vec();
        assert!(wrong_port.feed_sourced(&frame, 0, Some(2)).is_empty());
        assert_eq!(wrong_port.snapshot().timecode, None);
        assert!(!wrong_port.snapshot().locked);
        // Quarter frames carry no device byte: unchanged, still
        // assemble and lock a device-configured follower.
        let mut quarter = mtc_follower(7);
        let events = feed_mtc_tc(&mut quarter, tc, 0);
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        assert!(quarter.snapshot().locked);
        assert_eq!(quarter.snapshot().timecode, Some(tc));
    }

    #[test]
    fn host_sourced_seam_filters_wrong_port_and_stores_mmc_device() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(2), SyncProtocol::MidiClock, true, 7, TimecodeLockPreferences::default());
        assert_eq!(host_external_sync_snapshot().mmc_device_id, 7);
        // Port 1 through the sourced seam: no start, no lock, no ticks.
        feed_external_sync_from_host_sourced(&[0xfa], 0, Some(1));
        for index in 1..=24u64 {
            feed_external_sync_from_host_sourced(&[0xf8], index * 20_833, Some(1));
        }
        let ignored = host_external_sync_snapshot();
        assert!(!ignored.running && !ignored.locked);
        assert_eq!(ignored.clock_ticks, 0);
        // Port 2 locks; the device filter applies even untagged.
        feed_external_sync_from_host_sourced(&[0xfa], 0, Some(2));
        for index in 1..=24u64 {
            feed_external_sync_from_host_sourced(&[0xf8], index * 20_833, Some(2));
        }
        assert!(host_external_sync_snapshot().locked);
        let wrong_stop = encode_mmc(8, MmcCommand::Stop).unwrap();
        feed_external_sync_from_host(&wrong_stop, 600_000);
        assert!(host_external_sync_snapshot().running);
        let matching_stop = encode_mmc(7, MmcCommand::Stop).unwrap();
        feed_external_sync_from_host(&matching_stop, 620_000);
        assert!(!host_external_sync_snapshot().running);
        reset_host_external_sync();
    }

    fn feed_host_mtc_tc(tc: Timecode, start_us: u64) {
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            feed_external_sync_from_host(&[0xf1, data], start_us + u64::from(part) * 1_000);
        }
    }

    #[test]
    fn host_configure_seam_locks_drop_frame_stream_via_auto_detect() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // The host fallback route (no project rate carried by the
        // caller): nominal 30, auto-detect on. A DF wire stream
        // (fps=29) must lock against adopted 29, unlike the old
        // strict-default seam which rejected every DF frame.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                ..TimecodeLockPreferences::host_auto_detect()
            },
        );
        let labels: [(u8, u8, u8); 5] = [(0, 59, 27), (0, 59, 28), (0, 59, 29), (1, 0, 2), (1, 0, 3)];
        let mut boundary_position: Option<u64> = None;
        for (index, (minutes, seconds, frames)) in labels.iter().enumerate() {
            let tc = Timecode {
                hours: 0,
                minutes: *minutes,
                seconds: *seconds,
                frames: *frames,
                fps: 29,
            };
            feed_host_mtc_tc(tc, 1_000_000 + index as u64 * 40_000);
            let snapshot = host_external_sync_snapshot();
            assert_eq!(snapshot.project_fps, 30, "nominal default stands");
            assert_eq!(snapshot.detected_fps, Some(29), "frame {index}");
            if index >= 2 {
                assert!(snapshot.locked && snapshot.running, "frame {index}: {snapshot:?}");
            } else {
                assert!(!snapshot.locked, "frame {index} below 3-frame lock");
            }
            if index == 2 {
                boundary_position = Some(
                    host_transport_position(48_000.0, 120.0).unwrap().samples,
                );
            }
            if index == 3 {
                let after = host_transport_position(48_000.0, 120.0).unwrap();
                let delta = after.samples - boundary_position.unwrap();
                assert!((1600..=1603).contains(&delta), "DF boundary delta {delta}");
                assert_eq!(after.timecode, Some(tc));
            }
        }
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_locks_24_and_25fps_streams_via_auto_detect() {
        let _guard = crate::tests::native_engine_test_guard();
        for fps in [24u8, 25u8] {
            reset_host_external_sync();
            configure_host_external_sync(
                SyncSource::MidiPort(1),
                SyncProtocol::Mtc,
                true,
                0x7f,
                TimecodeLockPreferences {
                    lock_frames: 3,
                    ..TimecodeLockPreferences::host_auto_detect()
                },
            );
            for index in 0..3u64 {
                let tc = Timecode::from_frame_index(100 + index, fps).unwrap();
                feed_host_mtc_tc(tc, 2_000_000 + index * 40_000);
            }
            let snapshot = host_external_sync_snapshot();
            assert!(snapshot.enabled && snapshot.running && snapshot.locked, "fps {fps}: {snapshot:?}");
            assert_eq!(snapshot.detected_fps, Some(fps), "fps {fps}");
            let expected = ((102.0 * 48_000.0) / f64::from(fps)).round() as u64;
            assert_eq!(
                host_transport_position(48_000.0, 120.0).unwrap().samples,
                expected,
                "fps {fps}"
            );
        }
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_strict_30_rejects_drop_frame_honestly() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // Declared design for explicit preferences: strict
        // project_fps=30 + auto-detect off (a caller that really did
        // carry a 30 fps project) + a DF stream => honest idle, never
        // a false lock; the assembled timecode is still tracked.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                ..TimecodeLockPreferences::default()
            },
        );
        let mut last_tc = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..5u64 {
            last_tc = Timecode::from_frame_index(1_795 + index, 29).unwrap();
            feed_host_mtc_tc(last_tc, 3_000_000 + index * 40_000);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && !snapshot.locked, "DF vs strict 30: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 30);
        assert_eq!(snapshot.detected_fps, None);
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        // The same follower locks a genuine 30 fps stream, so the
        // idle above is rate honesty, not a broken seam.
        for index in 0..3u64 {
            let tc = Timecode::from_frame_index(900 + index, 30).unwrap();
            feed_host_mtc_tc(tc, 4_000_000 + index * 33_333);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.locked && snapshot.running, "{snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(30));
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_explicit_29_preferences_lock_drop_frame() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // Preferred plumbing: preferences carrying a real project
        // rate route through the seam verbatim and lock DF strictly.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                project_fps: 29,
                ..TimecodeLockPreferences::default()
            },
        );
        for index in 0..3u64 {
            let tc = Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_mtc_tc(tc, 5_000_000 + index * 40_000);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.locked && snapshot.running, "{snapshot:?}");
        assert_eq!(snapshot.project_fps, 29);
        assert_eq!(snapshot.detected_fps, Some(29));
        assert!(host_transport_position(48_000.0, 120.0).is_some());
        reset_host_external_sync();
    }
